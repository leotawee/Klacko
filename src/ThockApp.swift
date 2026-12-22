// Thock — menu bar app and settings window for the thock daemon.
//
// Thock owns no audio or event code: it writes the shared preferences domain,
// keeps its two LaunchAgents in place and drives the daemon's agent with
// launchctl. The daemon (thock.c) reads those preferences at start and
// re-reads the volume on SIGHUP.
//
// Preferences (domain io.github.vactuzx-dot.thock):
//   enabled  Bool    sound on/off — off = agent booted out and disabled
//   volume   Double  0...1
//   pack     String  folder name under <support>/thock/packs

import Cocoa
import Darwin

private let kDomain = "io.github.vactuzx-dot.thock"
private let kDaemonLabel = kDomain
private let kMenubarLabel = kDomain + ".menubar"
private let kMenubarExecutable = Bundle.main.bundlePath + "/Contents/MacOS/Thock"
private let kShowSettings = Notification.Name(kDomain + ".showSettings")
private let kUID = getuid()
private let kHome = FileManager.default.homeDirectoryForCurrentUser
// The daemon ships inside Thock.app and is installed beside it as its own bundle (Daemon.install).
private let kDaemonSource = Bundle.main.bundleURL.appendingPathComponent("Contents/Resources/ThockDaemon.app", isDirectory: true)
private let kDaemonBundle = kHome.appendingPathComponent("Applications/ThockDaemon.app", isDirectory: true)
private let kDaemonExecutable = kDaemonBundle.path + "/Contents/MacOS/thockd"
private let kAgentPlist = kHome.appendingPathComponent("Library/LaunchAgents/\(kDaemonLabel).plist")
private let kMenubarPlist = kHome.appendingPathComponent("Library/LaunchAgents/\(kMenubarLabel).plist")
private let kSupport = kHome.appendingPathComponent("Library/Application Support/thock", isDirectory: true)
private let kPacksDir = kSupport.appendingPathComponent("packs", isDirectory: true)
private let kPrivacyPane = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")!
// kDomain is this app's bundle id, so `standard` is the domain the daemon reads.
// (UserDefaults(suiteName:) returns nil for an app's own bundle id.)
private let prefs = UserDefaults.standard

@discardableResult
private func launchctl(_ arguments: [String]) -> (code: Int32, output: String) {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/bin/launchctl")
    process.arguments = arguments
    let pipe = Pipe()
    process.standardOutput = pipe
    process.standardError = pipe
    do {
        try process.run()
        process.waitUntilExit()
    } catch {
        return (-1, error.localizedDescription)
    }
    return (process.terminationStatus, String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self))
}

private enum Daemon {
    enum State {
        case on, off, needsPermission, needsPack
    }

    static func state() -> State {
        let (code, output) = launchctl(["print", "gui/\(kUID)/\(kDaemonLabel)"])
        guard code == 0 else { return .off }
        if output.contains("state = running") { return .on }
        // thockd exits 2 while it has no Accessibility grant and 3 while it has no sound pack.
        if output.contains("last exit code = 2") { return .needsPermission }
        return output.contains("last exit code = 3") ? .needsPack : .off
    }

    // macOS ties an Accessibility grant to the signature of the bundle around the executable, so a
    // daemon inside Thock.app would lose its grant on every Thock rebuild. ThockDaemon.app is its
    // own bundle: put the shipped copy beside Thock.app whenever it differs. True when replaced.
    static func install() -> Bool {
        let shipped = kDaemonSource.appendingPathComponent("Contents/MacOS/thockd").path
        let installed = FileManager.default.fileExists(atPath: kDaemonExecutable)
            && FileManager.default.contentsEqual(atPath: shipped, andPath: kDaemonExecutable)
        guard !installed else { return false }
        do {
            try? FileManager.default.removeItem(at: kDaemonBundle) // usually not there yet
            try FileManager.default.createDirectory(at: kDaemonBundle.deletingLastPathComponent(), withIntermediateDirectories: true)
            try FileManager.default.copyItem(at: kDaemonSource, to: kDaemonBundle)
            return true
        } catch {
            return false
        }
    }

    // Thock writes both agents itself, so a plain copy of the app is a complete install.
    // A rewritten daemon plist only takes effect once launchd loads the agent again.
    static func syncAgents() {
        let agents: [(plist: URL, body: [String: Any])] = [
            (kAgentPlist, [
                "Label": kDaemonLabel, "ProgramArguments": [kDaemonExecutable], "RunAtLoad": true,
                // Retried every second while the daemon lacks its Accessibility grant, so a
                // grant the user gives is picked up at once.
                "KeepAlive": true, "ThrottleInterval": 1,
                "StandardErrorPath": kHome.path + "/Library/Logs/thock.log",
            ]),
            (kMenubarPlist, [
                "Label": kMenubarLabel, "ProgramArguments": [kMenubarExecutable], "RunAtLoad": true,
                "KeepAlive": ["SuccessfulExit": false],
            ]),
        ]
        for agent in agents {
            if write(agent.body, to: agent.plist), agent.plist == kAgentPlist {
                launchctl(["bootout", "gui/\(kUID)/\(kDaemonLabel)"])
            }
        }
    }

    private static func write(_ body: [String: Any], to url: URL) -> Bool {
        do {
            let data = try PropertyListSerialization.data(fromPropertyList: body, format: .xml, options: 0)
            if (try? Data(contentsOf: url)) == data { return false }
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try data.write(to: url, options: .atomic)
            return true
        } catch {
            return false
        }
    }

    static func start() {
        launchctl(["enable", "gui/\(kUID)/\(kDaemonLabel)"])
        launchctl(["bootstrap", "gui/\(kUID)", kAgentPlist.path])
    }

    static func stop() {
        launchctl(["bootout", "gui/\(kUID)/\(kDaemonLabel)"])
        launchctl(["disable", "gui/\(kUID)/\(kDaemonLabel)"])
    }

    static func restart() { launchctl(["kickstart", "-k", "gui/\(kUID)/\(kDaemonLabel)"]) }

    static func reloadVolume() { launchctl(["kill", "SIGHUP", "gui/\(kUID)/\(kDaemonLabel)"]) }
}

private enum Packs {
    // Monkeytype "play sound on click" ids as of 2026-12; the web app plays
    // https://monkeytype.com/sounds/click<id>/<n>.wav, n counted from 1.
    static let monkeytype: [(id: Int, name: String)] = [
        (1, "click"), (2, "beep"), (3, "pop"), (4, "nk creams"), (5, "typewriter"), (6, "osu"),
        (7, "hitmarker"), (14, "fist fight"), (15, "rubber keys"), (16, "fart"),
        (17, "akko lavenders"), (18, "cherrymx black abs"), (19, "cherrymx black pbt"),
        (20, "cherrymx blue abs"), (21, "cherrymx blue pbt"), (22, "cherrymx brown pbt"),
        (23, "kailih box white"), (24, "razer green"), (25, "tealios v2"), (26, "trust gxt"),
    ]

    static func installed() -> [String] {
        let names = (try? FileManager.default.contentsOfDirectory(atPath: kPacksDir.path)) ?? []
        return names
            .filter { !$0.hasPrefix(".") }
            .filter { (try? kPacksDir.appendingPathComponent($0).resourceValues(forKeys: [.isDirectoryKey]))?.isDirectory == true }
            // A folder without recordings (an interrupted download) is not a pack.
            .filter { !wavs(in: kPacksDir.appendingPathComponent($0)).isEmpty }
            .sorted()
    }

    static func wavs(in folder: URL) -> [String] {
        ((try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []).filter { $0.hasSuffix(".wav") }
    }

    static func folderName(id: Int, name: String) -> String {
        "click\(id)-" + name.replacingOccurrences(of: " ", with: "-")
    }
}

private enum Login {
    static var startsAtLogin: Bool {
        !launchctl(["print-disabled", "gui/\(kUID)"]).output.contains("\"\(kMenubarLabel)\" => true")
    }

    static func set(_ on: Bool) {
        launchctl([on ? "enable" : "disable", "gui/\(kUID)/\(kMenubarLabel)"])
    }
}

// ---- look -----------------------------------------------------------------------
// Terminal brutalist: black, white, one grey. Monospace, ASCII marks, nothing rounded.

private enum Theme {
    static let bg = NSColor.black
    static let fg = NSColor.white
    static let dim = NSColor(white: 0.55, alpha: 1)
    static let line = NSColor(white: 0.25, alpha: 1)

    // JetBrains Mono when it is installed, the system monospace otherwise; both draw box lines.
    static func mono(_ size: CGFloat, bold: Bool = false) -> NSFont {
        NSFont(name: bold ? "JetBrainsMono-Bold" : "JetBrainsMono-Regular", size: size)
            ?? .monospacedSystemFont(ofSize: size, weight: bold ? .bold : .regular)
    }

    static func label(_ text: String, _ color: NSColor = fg, size: CGFloat = 13, bold: Bool = false) -> NSTextField {
        let field = NSTextField(labelWithString: text)
        field.font = mono(size, bold: bold)
        field.textColor = color
        return field
    }

    // A square outline from the layer: the bracket look shared by every control.
    // Padding is a space on each side of the monospace title.
    private static func frame(_ control: NSButton) {
        control.isBordered = false
        control.wantsLayer = true
        control.layer?.borderWidth = 1
        control.layer?.borderColor = line.cgColor
        control.font = mono(12)
    }

    static func button(_ title: String, target: AnyObject?, action: Selector?) -> NSButton {
        let control = NSButton(title: " \(title) ", target: target, action: action)
        frame(control)
        return control
    }

    static func popup(_ control: NSPopUpButton) {
        frame(control)
        control.menu?.font = mono(12)
    }

    // [ ] and [x] stand in for the checkbox's own box, which has rounded corners.
    static func checkbox(_ title: String, target: AnyObject?, action: Selector?) -> NSButton {
        let control = NSButton(checkboxWithTitle: " " + title, target: target, action: action) // a gap after the box
        control.image = box(false)
        control.alternateImage = box(true)
        control.font = mono(12)
        return control
    }

    private static func box(_ checked: Bool) -> NSImage {
        let image = NSImage(size: NSSize(width: 14, height: 14), flipped: false) { _ in
            let pen = NSBezierPath(rect: NSRect(x: 1.5, y: 1.5, width: 11, height: 11))
            pen.lineWidth = 1
            NSColor.black.setStroke()
            pen.stroke()
            if checked {
                let cross = NSBezierPath()
                cross.move(to: NSPoint(x: 4.5, y: 4.5))
                cross.line(to: NSPoint(x: 9.5, y: 9.5))
                cross.move(to: NSPoint(x: 4.5, y: 9.5))
                cross.line(to: NSPoint(x: 9.5, y: 4.5))
                cross.stroke()
            }
            return true
        }
        image.isTemplate = true
        return image
    }
}

private func volumePercent(_ slider: NSSlider) -> Int { Int(slider.doubleValue.rounded()) }

private func separator() -> NSBox {
    let box = NSBox()
    box.boxType = .separator
    return box
}

// A square knob on a 2 pt track.
private final class SquareSliderCell: NSSliderCell {
    private let side: CGFloat = 12
    private var ratio: CGFloat { CGFloat((doubleValue - minValue) / (maxValue - minValue)) }

    override func drawBar(inside rect: NSRect, flipped: Bool) {
        let track = NSRect(x: rect.minX, y: rect.midY - 1, width: rect.width, height: 2)
        Theme.line.setFill()
        track.fill()
        Theme.fg.setFill()
        NSRect(x: track.minX, y: track.minY, width: track.width * ratio, height: 2).fill()
    }

    override func drawKnob(_ knobRect: NSRect) {
        Theme.fg.setFill()
        NSRect(x: knobRect.midX - side / 2, y: knobRect.midY - side / 2, width: side, height: side).fill()
    }

    override func knobRect(flipped: Bool) -> NSRect {
        let track = barRect(flipped: flipped)
        return NSRect(x: track.minX + (track.width - side) * ratio, y: track.midY - side / 2, width: side, height: side)
    }
}

private func squareSlider() -> NSSlider {
    let slider = NSSlider(value: 40, minValue: 0, maxValue: 100, target: nil, action: nil)
    slider.cell = SquareSliderCell()
    slider.minValue = 0
    slider.maxValue = 100
    slider.doubleValue = 40
    slider.isContinuous = true
    return slider
}

// The logo: a keyboard drawn in box-drawing characters. One key is down, the cursor blinks.
private enum Ascii {
    static func keyboard(pressed: Int, cursor: Bool) -> String {
        let keys = (0..<5).map { $0 == pressed ? "██" : "  " }
        var space = Array("           ")
        if cursor { space[6] = "▌" }
        return [
            "┌──┬──┬──┬──┬──┐",
            "│" + keys.joined(separator: "│") + "│",
            "├──┼──┼──┴──┴──┤",
            "│" + (pressed == 5 ? "██" : "  ") + "│" + String(space) + "│",
            "└──┴───────────┘",
        ].joined(separator: "\n")
    }

    // Menu bar template image (18 pt): two keys, the pressed one filled, a space bar with a cursor.
    static let menuBar: NSImage = {
        let image = NSImage(size: NSSize(width: 18, height: 18), flipped: false) { _ in
            let pen = NSBezierPath()
            pen.lineWidth = 1.5
            for x in [1.0, 12.5] { pen.appendRect(NSRect(x: x, y: 10.5, width: 4.5, height: 4.5)) }
            pen.appendRect(NSRect(x: 1, y: 2.5, width: 16, height: 4.5))
            NSColor.black.setStroke()
            pen.stroke()
            NSColor.black.setFill()
            NSRect(x: 6.75, y: 10.5, width: 4.5, height: 4.5).fill()
            NSRect(x: 13, y: 3.75, width: 2, height: 2).fill()
            return true
        }
        image.isTemplate = true
        return image
    }()
}

// The logo types by itself while Settings is on screen.
private final class KeyboardLogo: NSTextField {
    private var timer: Timer?
    private var tick = 0
    private let paragraph = NSMutableParagraphStyle()
    private let logoFont = Theme.mono(13, bold: true)

    init() {
        super.init(frame: .zero)
        isEditable = false
        isSelectable = false
        isBordered = false
        drawsBackground = false
        // A line is exactly one glyph cell tall, so the box-drawing rows touch.
        paragraph.minimumLineHeight = ceil(logoFont.ascender - logoFont.descender)
        paragraph.maximumLineHeight = paragraph.minimumLineHeight
        let text = NSAttributedString(string: Ascii.keyboard(pressed: 2, cursor: true),
                                      attributes: [.font: logoFont, .foregroundColor: Theme.fg, .paragraphStyle: paragraph])
        stringValue = ""
        attributedStringValue = text
        frame.size = text.size()
        setContentHuggingPriority(.required, for: .horizontal)
        setContentHuggingPriority(.required, for: .vertical)
        setContentCompressionResistancePriority(.required, for: .horizontal)
        setContentCompressionResistancePriority(.required, for: .vertical)
    }

    required init?(coder: NSCoder) { fatalError("not used") }

    func setTyping(_ on: Bool) {
        if on, timer == nil {
            timer = Timer.scheduledTimer(withTimeInterval: 0.14, repeats: true) { [weak self] _ in self?.step() }
        } else if !on {
            timer?.invalidate()
            timer = nil
        }
    }

    private func step() {
        tick += 1
        attributedStringValue = NSAttributedString(string: Ascii.keyboard(pressed: [2, 0, 4, 1, 5, 3, 2, 1][tick % 8],
                                                                         cursor: tick % 2 == 0),
                                                   attributes: [.font: logoFont, .foregroundColor: Theme.fg,
                                                                .paragraphStyle: paragraph])
    }
}

// Settings has no system frame: black edge to edge, its own [x], moved by dragging anywhere.
private final class Panel: NSWindow {
    init() {
        super.init(contentRect: NSRect(x: 0, y: 0, width: 420, height: 460), styleMask: [.borderless],
                   backing: .buffered, defer: false)
        title = "Thock Settings"
        isMovableByWindowBackground = true
        backgroundColor = Theme.bg
        isOpaque = true
        appearance = NSAppearance(named: .darkAqua)
        isReleasedWhenClosed = false
    }

    override var canBecomeKey: Bool { true }

    override func cancelOperation(_ sender: Any?) { close() }
}

final class AppDelegate: NSObject, NSApplicationDelegate, NSMenuDelegate {
    private var statusItem: NSStatusItem!
    private let menu = NSMenu()
    private let toggleItem = NSMenuItem(title: "", action: #selector(toggleSound), keyEquivalent: "")
    private let privacyItem = NSMenuItem(title: "Accessibility permission needed — open Settings…",
                                         action: #selector(openPrivacy), keyEquivalent: "")
    private let packItem = NSMenuItem(title: "No sound pack — open Settings…", action: #selector(openSettings), keyEquivalent: "")
    private let slider = squareSlider()
    private let sliderLabel = Theme.label("", Theme.dim, size: 12)
    private var settings: SettingsWindowController!
    private var timer: Timer?
    private var lastState: Daemon.State?
    private var ticks = 0

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.appearance = NSAppearance(named: .darkAqua)

        // A regular app: Dock icon and ⌘Tab, plus this menu for when Settings is frontmost.
        let appMenu = NSMenu()
        appMenu.addItem(withTitle: "Settings…", action: #selector(openSettings), keyEquivalent: ",")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Hide Thock", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Quit Thock", action: #selector(quit), keyEquivalent: "q")
        let appItem = NSMenuItem(title: "Thock", action: nil, keyEquivalent: "")
        appItem.submenu = appMenu
        let mainMenu = NSMenu()
        mainMenu.addItem(appItem)
        NSApp.mainMenu = mainMenu

        // launchd and Finder can both start the app; keep one icon in the menu bar.
        let others = NSRunningApplication.runningApplications(withBundleIdentifier: kDomain)
            .filter { $0 != .current }
        if !others.isEmpty {
            DistributedNotificationCenter.default().postNotificationName(kShowSettings, object: nil,
                                                                         deliverImmediately: true)
            NSApp.terminate(nil)
            return
        }
        DistributedNotificationCenter.default().addObserver(self, selector: #selector(openSettings),
                                                            name: kShowSettings, object: nil,
                                                            suspensionBehavior: .deliverImmediately)

        if prefs.object(forKey: "enabled") == nil { prefs.set(true, forKey: "enabled") }
        if prefs.object(forKey: "volume") == nil { prefs.set(0.4, forKey: "volume") }
        let daemonReplaced = Daemon.install()
        Daemon.syncAgents()
        if prefs.bool(forKey: "enabled") {
            if Daemon.state() != .on { Daemon.start() }
            else if daemonReplaced { Daemon.restart() }
        }

        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        statusItem.button?.image = Ascii.menuBar
        menu.delegate = self
        menu.addItem(toggleItem)
        menu.addItem(volumeItem())
        menu.addItem(.separator())
        menu.addItem(privacyItem)
        menu.addItem(packItem)
        menu.addItem(NSMenuItem(title: "Settings…", action: #selector(openSettings), keyEquivalent: ","))
        menu.addItem(NSMenuItem(title: "Quit Thock", action: #selector(quit), keyEquivalent: "q"))
        statusItem.menu = menu

        settings = SettingsWindowController()
        refresh()
        timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in self?.tick() }
        firstRun()
    }

    // Only a visible Settings window shows anything that changes on its own.
    private func tick() {
        guard settings.window?.isVisible == true else { return }
        // launchd restarts the daemon every second while it lacks its grant, so a grant the
        // user gives in System Settings shows up here within about a second.
        if lastState != .on, prefs.bool(forKey: "enabled"), Daemon.state() == .on {
            confirmGrantLanded()
            return
        }
        if ticks % 5 == 0 { refresh() }
        ticks += 1
    }

    // A second look half a second later: one that launchd has just restarted counts as running
    // for a few milliseconds before it exits 2 again, so only a daemon that stays up got its grant.
    private func confirmGrantLanded() {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { [weak self] in
            guard let self, Daemon.state() == .on else { return }
            self.refresh()
            self.openSettings() // back in front of System Settings, now showing "Running"
        }
    }

    // A fresh install needs two things from the user: a sound pack and the Accessibility grant.
    private func firstRun() {
        guard prefs.bool(forKey: "enabled") else { return }
        if Packs.installed().isEmpty {
            openSettings()
            let alert = NSAlert()
            alert.messageText = "Download the default sound pack?"
            alert.informativeText = "Thock plays Monkeytype’s “nk creams” recordings: 6 short WAV files "
                + "downloaded from monkeytype.com. Other packs are in Settings."
            alert.addButton(withTitle: "Download")
            alert.addButton(withTitle: "Not now")
            if alert.runModal() == .alertFirstButtonReturn { settings.downloadDefaultPack() }
        } else if Daemon.state() != .on {
            openSettings() // sound is on but the daemon is not running: show why
        }
    }

    private func volumeItem() -> NSMenuItem {
        let item = NSMenuItem(title: "Volume", action: nil, keyEquivalent: "")
        let view = NSView(frame: NSRect(x: 0, y: 0, width: 240, height: 26))
        let label = Theme.label("volume", Theme.dim, size: 12)
        label.frame = NSRect(x: 16, y: 5, width: 60, height: 16)
        slider.frame = NSRect(x: 80, y: 0, width: 124, height: 26)
        slider.target = self
        slider.action = #selector(sliderMoved)
        sliderLabel.frame = NSRect(x: 206, y: 5, width: 28, height: 16)
        sliderLabel.alignment = .right
        for sub in [label, slider, sliderLabel] { view.addSubview(sub) }
        item.view = view
        return item
    }

    private func refresh() {
        let state = Daemon.state()
        lastState = state
        toggleItem.title = prefs.bool(forKey: "enabled") ? "Typing sound: On" : "Typing sound: Off"
        privacyItem.isHidden = state != .needsPermission
        packItem.isHidden = state != .needsPack
        slider.doubleValue = prefs.double(forKey: "volume") * 100
        sliderLabel.stringValue = "\(volumePercent(slider))%"
        // Hidden, the window shows nothing; refreshing it would run launchctl once more.
        if settings.window?.isVisible == true { settings.refresh(daemon: state) }
    }

    func menuNeedsUpdate(_ menu: NSMenu) { refresh() }

    // Opening Thock.app while it is already running shows Settings.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        openSettings()
        return true
    }

    @objc private func toggleSound() {
        let on = !prefs.bool(forKey: "enabled")
        prefs.set(on, forKey: "enabled")
        if on { Daemon.start() } else { Daemon.stop() }
        refresh()
    }

    @objc private func sliderMoved() {
        prefs.set(slider.doubleValue / 100, forKey: "volume")
        sliderLabel.stringValue = "\(volumePercent(slider))%"
        // Apply on release only: a SIGHUP per drag tick would spawn a process each time.
        if let type = NSApp.currentEvent?.type, type == .leftMouseUp || type == .keyDown { Daemon.reloadVolume() }
    }

    @objc private func openPrivacy() { NSWorkspace.shared.open(kPrivacyPane) }

    @objc private func openSettings() {
        settings.refresh()
        settings.showWindow(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    @objc private func quit() { NSApp.terminate(nil) }
}

final class SettingsWindowController: NSWindowController {
    private let logo = KeyboardLogo()
    private let statusMark = Theme.label("[ ]", bold: true)
    private let statusText = Theme.label("", Theme.dim, size: 12)
    private let enableCheck = Theme.checkbox("play sound when i type", target: nil, action: #selector(enableChanged))
    private let slider = squareSlider()
    private let volumeLabel = Theme.label("", Theme.dim, size: 12)
    private let packPopup = NSPopUpButton()
    private let morePopup = NSPopUpButton()
    private let spinner = Theme.label("", Theme.dim, size: 12)
    private var spinnerTimer: Timer?
    private var downloading = false
    private let notice = Theme.label("", Theme.dim, size: 12)
    private let loginCheck = Theme.checkbox("start thock at login", target: nil, action: #selector(loginChanged))
    private let privacyButton = Theme.button("open privacy settings", target: nil, action: #selector(openPrivacy))
    private let revealButton = Theme.button("show thockdaemon in finder", target: nil, action: #selector(revealDaemon))

    init() {
        super.init(window: Panel())
        NotificationCenter.default.addObserver(self, selector: #selector(closed), name: NSWindow.willCloseNotification,
                                               object: nil)
        build()
        refresh()
    }

    required init?(coder: NSCoder) { fatalError("not used") }

    override func showWindow(_ sender: Any?) {
        super.showWindow(sender)
        logo.setTyping(true)
    }

    @objc private func closed() { logo.setTyping(false) }

    private func build() {
        for control in [enableCheck, loginCheck, privacyButton, revealButton] { control.target = self }
        slider.target = self
        slider.action = #selector(sliderMoved)
        for popup in [packPopup, morePopup] {
            Theme.popup(popup)
            popup.target = self
        }
        packPopup.action = #selector(packChanged)
        morePopup.pullsDown = true
        morePopup.action = #selector(downloadChosen)

        let title = Theme.label("thock", size: 20, bold: true)
        let subtitle = Theme.label("typing sound · monkeytype style", Theme.dim, size: 11)
        let titles = NSStackView(views: [title, subtitle])
        titles.orientation = .vertical
        titles.alignment = .leading
        let heading = NSStackView(views: [logo, titles])
        heading.orientation = .horizontal
        heading.alignment = .centerY
        heading.spacing = 16

        let statusRow = wide(NSStackView(views: [statusMark, statusText]))
        statusRow.spacing = 8
        // Shown only while the daemon waits for its grant.
        let accessRow = wide(NSStackView(views: [privacyButton, revealButton]))
        accessRow.orientation = .vertical
        accessRow.alignment = .leading

        let buttons = wide(NSStackView(views: [
            Theme.button("show sounds folder", target: self, action: #selector(showFolder)),
            NSView(),
            Theme.button("quit thock", target: self, action: #selector(quit)),
        ]))

        let root = NSStackView(views: [
            heading,
            separator(),
            statusRow,
            accessRow,
            enableCheck,
            row("volume", slider, volumeLabel),
            row("sound pack", packPopup),
            row("get more", morePopup, spinner),
            notice,
            separator(),
            loginCheck,
            buttons,
        ])
        root.orientation = .vertical
        root.alignment = .leading
        root.spacing = 12
        root.edgeInsets = NSEdgeInsets(top: 20, left: 24, bottom: 20, right: 24)

        let close = Theme.button("x", target: self, action: #selector(closePanel))

        // The content view keeps its autoresizing mask: it is what follows the window's size.
        let content = NSView()
        content.addSubview(root)
        content.addSubview(close)
        root.translatesAutoresizingMaskIntoConstraints = false
        close.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            root.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            root.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            root.topAnchor.constraint(equalTo: content.topAnchor),
            root.bottomAnchor.constraint(equalTo: content.bottomAnchor),
            root.widthAnchor.constraint(equalToConstant: 420),
            close.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -14),
            close.topAnchor.constraint(equalTo: content.topAnchor, constant: 14),
        ])
        window?.contentView = content
        content.layoutSubtreeIfNeeded()
        window?.setContentSize(NSSize(width: 420, height: root.fittingSize.height))
        window?.center()
        refresh()
    }

    // A full-width row: the spacer inside it pushes its trailing view to the right edge.
    private func wide(_ row: NSStackView) -> NSStackView {
        row.translatesAutoresizingMaskIntoConstraints = false
        row.widthAnchor.constraint(greaterThanOrEqualToConstant: 360).isActive = true
        return row
    }

    private func row(_ label: String, _ second: NSView, _ third: NSView? = nil) -> NSView {
        let text = Theme.label(label, Theme.dim, size: 12)
        text.alignment = .right
        text.widthAnchor.constraint(equalToConstant: 84).isActive = true
        let stack = NSStackView(views: [text, second] + (third.map { [$0] } ?? []))
        stack.orientation = .horizontal
        stack.spacing = 12
        stack.alignment = .centerY
        return wide(stack)
    }

    private func reloadPacks(select name: String? = nil) {
        let installed = Packs.installed()
        packPopup.removeAllItems()
        packPopup.addItems(withTitles: installed)
        packPopup.isEnabled = !installed.isEmpty
        let wanted = name ?? prefs.string(forKey: "pack") ?? installed.first
        packPopup.selectItem(at: installed.firstIndex(where: { $0 == wanted }) ?? 0)
        if let current = packPopup.titleOfSelectedItem, prefs.string(forKey: "pack") != current {
            prefs.set(current, forKey: "pack")
        }
        morePopup.removeAllItems()
        morePopup.addItems(withTitles: ["download from monkeytype"] + Packs.monkeytype.map(\.name))
        morePopup.selectItem(at: 0)
    }

    fileprivate func refresh(daemon: Daemon.State = Daemon.state()) {
        switch daemon {
        case .on: set("[x]", "running", privacy: false)
        case .needsPermission: set("[!]", "needs accessibility permission", privacy: true)
        case .needsPack: set("[!]", "no sound pack — download one below", privacy: false)
        case .off: set("[ ]", "off", privacy: false)
        }
        enableCheck.state = prefs.bool(forKey: "enabled") ? .on : .off
        slider.doubleValue = prefs.double(forKey: "volume") * 100
        volumeLabel.stringValue = "\(volumePercent(slider))%"
        loginCheck.state = Login.startsAtLogin ? .on : .off
        if downloading { return }
        reloadPacks()
    }

    private func set(_ mark: String, _ text: String, privacy: Bool) {
        statusMark.stringValue = mark
        statusText.stringValue = text
        privacyButton.isHidden = !privacy
        revealButton.isHidden = !privacy
    }

    @objc private func enableChanged() {
        let on = enableCheck.state == .on
        prefs.set(on, forKey: "enabled")
        if on { Daemon.start() } else { Daemon.stop() }
        refresh()
    }

    @objc private func sliderMoved() {
        prefs.set(slider.doubleValue / 100, forKey: "volume")
        volumeLabel.stringValue = "\(volumePercent(slider))%"
        if let type = NSApp.currentEvent?.type, type == .leftMouseUp || type == .keyDown { Daemon.reloadVolume() }
    }

    @objc private func packChanged() {
        prefs.set(packPopup.titleOfSelectedItem, forKey: "pack")
        Daemon.restart()
    }

    @objc private func downloadChosen() {
        let index = morePopup.indexOfSelectedItem
        morePopup.selectItem(at: 0)
        guard index > 0 else { return }
        download(Packs.monkeytype[index - 1])
    }

    // Counts up from 1.wav until monkeytype answers 404, so a pack that grew upstream still imports whole.
    private func download(_ pack: (id: Int, name: String)) {
        let folder = kPacksDir.appendingPathComponent(Packs.folderName(id: pack.id, name: pack.name), isDirectory: true)
        let createdHere = !FileManager.default.fileExists(atPath: folder.path)
        downloading = true
        spin(true)
        DispatchQueue.global(qos: .userInitiated).async {
            var count = 0
            try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            for number in 1...200 {
                guard let url = URL(string: "https://monkeytype.com/sounds/click\(pack.id)/\(number).wav"),
                      let data = try? Data(contentsOf: url), data.count > 44, data.starts(with: Array("RIFF".utf8)),
                      (try? data.write(to: folder.appendingPathComponent("\(number).wav"))) != nil else { break }
                count += 1
            }
            let source = "Source: https://monkeytype.com/sounds/click\(pack.id)/ — Monkeytype \"\(pack.name)\"\nLicence: GPL-3.0 — https://github.com/monkeytypegame/monkeytype\n"
            try? source.write(to: folder.appendingPathComponent("SOURCE.txt"), atomically: true, encoding: .utf8)
            DispatchQueue.main.async {
                self.downloading = false
                self.spin(false)
                // Leave no empty folder behind: it would still be listed as a pack.
                if count == 0, createdHere, Packs.wavs(in: folder).isEmpty {
                    try? FileManager.default.removeItem(at: folder)
                }
                self.reloadPacks(select: count > 0 ? folder.lastPathComponent : nil)
                if count == 0 { self.notice.stringValue = "could not download “\(pack.name)” from monkeytype.com" }
                else {
                    self.packChanged()
                    self.notice.stringValue = "downloaded \(count) recordings of “\(pack.name)”"
                }
            }
        }
    }

    // |, /, -, \ while a download runs.
    private func spin(_ on: Bool) {
        if on, spinnerTimer == nil {
            spinnerTimer = Timer.scheduledTimer(withTimeInterval: 0.12, repeats: true) { [weak self] _ in
                guard let self else { return }
                self.spinner.stringValue = String("|/-\\".map(Character.init)[Int(self.spinner.tag) % 4])
                self.spinner.tag += 1
            }
        } else if !on {
            spinnerTimer?.invalidate()
            spinnerTimer = nil
            spinner.stringValue = ""
        }
    }

    @objc private func loginChanged() { Login.set(loginCheck.state == .on) }

    @objc private func openPrivacy() { NSWorkspace.shared.open(kPrivacyPane) }

    @objc private func revealDaemon() {
        // The grant is per binary and the list's "+" dialog only browses apps: select the one
        // file that needs it, so the user can drag it into the Accessibility list.
        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: kDaemonExecutable)])
    }

    func downloadDefaultPack() { download((id: 4, name: "nk creams")) }

    @objc private func showFolder() {
        try? FileManager.default.createDirectory(at: kPacksDir, withIntermediateDirectories: true)
        NSWorkspace.shared.activateFileViewerSelecting([kPacksDir])
    }

    @objc private func closePanel() { window?.close() }

    @objc private func quit() { NSApp.terminate(nil) }
}

// Entry point: no storyboard, no Xcode project.
let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.run()
