// ThocKey — menu bar app hosting the thock engine in its own process.
//
// ThocKey drives the engine (thock.c, bridged through thock.h) directly on its
// main thread: thock_start / thock_stop / thock_set_volume. One binary, one
// bundle, one Accessibility entry ("ThocKey"). The only LaunchAgent left is the
// menu bar's own login agent; pre-0.1.1 daemon agents are migrated away on
// launch (migrateLegacyDaemon).
//
// Preferences (domain io.github.vactuzx-dot.thock):
//   enabled  Bool    sound on/off — off = engine stopped
//   volume   Double  0...1
//   pack     String  folder name under <support>/thock/packs

import Cocoa
import CryptoKit
import Darwin

private let kDomain = "io.github.vactuzx-dot.thock"
private let kDaemonLabel = kDomain
private let kMenubarLabel = kDomain + ".menubar"
private let kMenubarExecutable = Bundle.main.bundlePath + "/Contents/MacOS/ThocKey"
private let kShowSettings = Notification.Name(kDomain + ".showSettings")
private let kUID = getuid()
private let kHome = FileManager.default.homeDirectoryForCurrentUser
// Left behind by pre-0.1.1 installs: a daemon LaunchAgent and its own bundle.
private let kLegacyAgentPlist = kHome.appendingPathComponent("Library/LaunchAgents/\(kDaemonLabel).plist")
private let kLegacyDaemonBundle = kHome.appendingPathComponent("Applications/ThockDaemon.app", isDirectory: true)
private let kMenubarPlist = kHome.appendingPathComponent("Library/LaunchAgents/\(kMenubarLabel).plist")
private let kSupport = kHome.appendingPathComponent("Library/Application Support/thock", isDirectory: true)
private let kPacksDir = kSupport.appendingPathComponent("packs", isDirectory: true)
private let kPrivacyPane = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")!
// Sounds come from Monkeytype's GPL-3.0 repository, never from monkeytype.com (its terms forbid
// automated requests). Pinned to one commit so a pack cannot change under us.
private let kSoundsBase = "https://raw.githubusercontent.com/monkeytypegame/monkeytype/"
    + "b03a2876651ae88743037329418e94128a29a317/frontend/static/sounds/"
// kDomain is this app's bundle id, so `standard` is the domain the engine reads.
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

// One app, one process: the engine runs on the main thread, so "state" is just
// the result of the last thock_start attempt, interpreted against `enabled`.
private enum EngineState {
    case on, off, needsPermission, needsPack, noAudio
}

// Keeps the menu bar's login agent in place, so a plain copy of the app is a
// complete install.
private enum Agents {
    // Replaces the plist only when its contents differ, so launchd is not reloaded needlessly.
    static func syncMenubar() {
        let body: [String: Any] = [
            "Label": kMenubarLabel, "ProgramArguments": [kMenubarExecutable], "RunAtLoad": true,
            "KeepAlive": ["SuccessfulExit": false],
            "AbandonProcessGroup": true, // lets the helper that reopens ThocKey after an update live on
        ]
        do {
            let data = try PropertyListSerialization.data(fromPropertyList: body, format: .xml, options: 0)
            if (try? Data(contentsOf: kMenubarPlist)) == data { return }
            try FileManager.default.createDirectory(at: kMenubarPlist.deletingLastPathComponent(), withIntermediateDirectories: true)
            try data.write(to: kMenubarPlist, options: .atomic)
        } catch {}
    }
}

// Older installs ran the engine as a launchd daemon with its own bundle. Remove
// that layout once, on launch: boot out the agent, delete the plist and bundle.
private func migrateLegacyDaemon() {
    guard FileManager.default.fileExists(atPath: kLegacyAgentPlist.path) else { return }
    launchctl(["bootout", "gui/\(kUID)/\(kDaemonLabel)"])
    try? FileManager.default.removeItem(at: kLegacyAgentPlist)
    try? FileManager.default.removeItem(at: kLegacyDaemonBundle)
}

private enum Packs {
    // Monkeytype "play sound on click" ids as of 2026-12; the web app plays
    // click<id>/<n>.wav under kSoundsBase, n counted from 1.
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

// `launchctl print-disabled` writes "=> disabled"; older macOS writes "=> true".
private func isDisabled(_ label: String, in listing: String) -> Bool {
    ["disabled", "true"].contains { listing.contains("\"\(label)\" => \($0)") }
}

private enum Login {
    static var startsAtLogin: Bool {
        !isDisabled(kMenubarLabel, in: launchctl(["print-disabled", "gui/\(kUID)"]).output)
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
    static let edge = NSColor(white: 0.4, alpha: 1) // control outlines: 3:1 against black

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
        control.layer?.borderColor = edge.cgColor
        control.font = mono(12)
        control.heightAnchor.constraint(equalToConstant: 24).isActive = true
        control.widthAnchor.constraint(greaterThanOrEqualToConstant: 28).isActive = true
    }

    // The one thing to do next: solid white.
    static func primary(_ control: NSButton) {
        control.layer?.backgroundColor = fg.cgColor
        control.layer?.borderColor = fg.cgColor
        control.attributedTitle = NSAttributedString(string: control.title,
                                                     attributes: [.foregroundColor: bg, .font: mono(12, bold: true)])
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
        title = "ThocKey Settings"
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
    private var engineStatus: ThockStatus? // result of the last thock_start attempt
    private var pending: Updater.Release?
    private var updating = false
    private let updateItem = NSMenuItem(title: "Check for updates", action: #selector(updatePressed), keyEquivalent: "")
    private let packMenuItem = NSMenuItem(title: "Sound pack", action: nil, keyEquivalent: "")
    private let downloadMenuItem = NSMenuItem(title: "Download a pack", action: nil, keyEquivalent: "")
    private var ticks = 0

    // The engine's state as the UI shows it. The settings controller reads this too.
    fileprivate func engineState() -> EngineState {
        guard prefs.bool(forKey: "enabled") else { return .off }
        switch engineStatus {
        case .THOCK_OK: return .on
        case .THOCK_NO_PERMISSION: return .needsPermission
        case .THOCK_NO_PACK: return .needsPack
        case .THOCK_NO_AUDIO: return .noAudio
        case nil: return .on
        }
    }

    // Starts (or restarts) the engine and records why it is not on, if it is not.
    private func attemptStart() {
        let before = engineState()
        engineStatus = thock_start()
        let after = engineState()
        if before == .needsPermission, after != .needsPermission {
            refresh()
            openSettings() // a missing grant just landed: show what is next, no manual restart
            if after == .needsPack { offerDefaultPack() }
        } else if before != after {
            refresh()
        }
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.appearance = NSAppearance(named: .darkAqua)

        // A regular app: Dock icon and ⌘Tab, plus this menu for when Settings is frontmost.
        let appMenu = NSMenu()
        appMenu.addItem(withTitle: "Settings…", action: #selector(openSettings), keyEquivalent: ",")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Hide ThocKey", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Quit ThocKey", action: #selector(quit), keyEquivalent: "q")
        let appItem = NSMenuItem(title: "ThocKey", action: nil, keyEquivalent: "")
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
        migrateLegacyDaemon()
        Agents.syncMenubar()

        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        statusItem.button?.image = Ascii.menuBar
        menu.delegate = self
        menu.addItem(toggleItem)
        menu.addItem(volumeItem())
        menu.addItem(.separator())
        menu.addItem(packMenuItem)
        menu.addItem(downloadMenuItem)
        menu.addItem(NSMenuItem(title: "Open sounds folder", action: #selector(openSoundsFolder), keyEquivalent: ""))
        menu.addItem(NSMenuItem(title: "About ThocKey", action: #selector(showAbout), keyEquivalent: ""))
        menu.addItem(.separator())
        menu.addItem(privacyItem)
        menu.addItem(packItem)
        menu.addItem(NSMenuItem(title: "Settings…", action: #selector(openSettings), keyEquivalent: ","))
        menu.addItem(updateItem)
        menu.addItem(NSMenuItem(title: "Quit ThocKey", action: #selector(quit), keyEquivalent: "q"))
        statusItem.menu = menu

        settings = SettingsWindowController()
        settings.appOwner = self
        // Only now: a start attempt refreshes the menu and the Settings window.
        if prefs.bool(forKey: "enabled") { attemptStart() }
        refresh()
        timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in self?.tick() }
        timer?.tolerance = 0.5 // lets macOS batch the wake-up with others
        showAfterUpdate()
        firstRun()
        scheduleUpdates()
    }

    // The first launch of a new version shows Settings, so an update does not end hidden in the
    // menu bar. Decided by the new copy: the one that restarts it is the old version.
    private func showAfterUpdate() {
        let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String
        guard version != prefs.string(forKey: "lastVersion") else { return }
        prefs.set(version, forKey: "lastVersion")
        openSettings()
    }

    // Only an installed copy updates itself; a build folder or a disk image is left alone.
    private func scheduleUpdates() {
        let folder = Bundle.main.bundleURL.deletingLastPathComponent().path
        guard folder == "/Applications" || folder == kHome.path + "/Applications" else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 10) { [weak self] in self?.checkForUpdates(asked: false) }
        let daily = Timer.scheduledTimer(withTimeInterval: 86400, repeats: true) { [weak self] _ in
            self?.checkForUpdates(asked: false)
        }
        daily.tolerance = 3600
    }

    // Nothing is installed without a press on "Update". `asked`: the user wants to hear the answer.
    fileprivate func checkForUpdates(asked: Bool) {
        guard !updating else { return }
        if asked { report("checking for updates…") }
        let app = Bundle.main.bundleURL
        DispatchQueue.global(qos: .utility).async { [weak self] in
            let answer = Updater.check(for: app)
            DispatchQueue.main.async { self?.checked(answer, asked: asked) }
        }
    }

    private func checked(_ answer: Updater.Answer, asked: Bool) {
        switch answer {
        case .failed:
            if asked { report("could not check for updates") }
        case .current:
            if asked { report("you have the latest version") }
        case .newer(let release):
            let announced = pending?.version == release.version
            pending = release
            updateItem.title = "Update to \(release.version)…"
            report("version \(release.version) is available")
            if asked || !announced { promptUpdate() } // once per version unless asked
        }
    }

    // The menu item and the Settings button: install what is known, else look.
    @objc fileprivate func updatePressed() {
        if pending == nil { checkForUpdates(asked: true) } else { promptUpdate() }
    }

    private func promptUpdate() {
        guard !updating, let release = pending else { return }
        let alert = NSAlert()
        alert.messageText = "ThocKey \(release.version) is available"
        alert.informativeText = "ThocKey downloads it, installs it and restarts."
        alert.addButton(withTitle: "Update")
        alert.addButton(withTitle: "Later")
        NSApp.activate(ignoringOtherApps: true)
        if alert.runModal() == .alertFirstButtonReturn { install(release) }
    }

    private func install(_ release: Updater.Release) {
        updating = true
        report("downloading \(release.version)…")
        let app = Bundle.main.bundleURL
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let zip = httpGet(release.zip), signature = httpGet(release.signature)
            var installed = false
            if zip.status == 200, signature.status == 200, let data = zip.data, let sig = signature.data {
                installed = Updater.install(zip: data, signature: sig, key: kUpdateKey, over: app)
            }
            DispatchQueue.main.async {
                guard let self else { return }
                self.updating = false
                if installed { self.relaunch() } else { self.updateFailed(release.version) }
            }
        }
    }

    private func report(_ text: String) {
        settings.showUpdate(text, button: pending.map { "update to \($0.version)" } ?? "check for updates")
    }

    private func relaunch() {
        let helper = Process()
        helper.executableURL = URL(fileURLWithPath: "/bin/sh")
        // Waits for this process to end, or the new copy would see it and quit at once.
        helper.arguments = ["-c", "while kill -0 \"$0\" 2>/dev/null; do sleep 0.2; done; open \"$1\"",
                            "\(getpid())", Bundle.main.bundlePath]
        if (try? helper.run()) != nil { NSApp.terminate(nil) }
    }

    // The app could not replace itself (no write access, bad download): leave it to the user.
    private func updateFailed(_ version: String) {
        report("could not install \(version)")
        let alert = NSAlert()
        alert.messageText = "The update could not be installed"
        alert.informativeText = "Download ThocKey \(version) from GitHub and install it yourself."
        alert.addButton(withTitle: "Open downloads")
        alert.addButton(withTitle: "Cancel")
        if alert.runModal() == .alertFirstButtonReturn { NSWorkspace.shared.open(kReleases) }
    }

    // The engine is retried every second wherever it is not running: while it lacks its
    // Accessibility grant, a grant the user gives in System Settings shows up here at once.
    private func tick() {
        if prefs.bool(forKey: "enabled"), !thock_running() { attemptStart() }
        guard settings.window?.isVisible == true else { return }
        if ticks % 5 == 0 { refresh() }
        ticks += 1
    }

    // The Accessibility grant comes first; the sound pack is offered once it is there.
    private func firstRun() {
        guard prefs.bool(forKey: "enabled"), engineState() != .on else { return }
        openSettings() // shows what is missing
        if engineState() == .needsPermission {
            // The system dialog also adds ThocKey to the Accessibility list, ready to switch on.
            let prompt = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
            _ = AXIsProcessTrustedWithOptions([prompt: true] as CFDictionary)
        } else if engineState() == .needsPack {
            offerDefaultPack()
        }
    }

    private func offerDefaultPack() {
        guard Packs.installed().isEmpty else { return }
        let alert = NSAlert()
        alert.messageText = "Download the default sound pack?"
        alert.informativeText = "ThocKey plays Monkeytype’s “nk creams” recordings: 6 short WAV files "
            + "downloaded from Monkeytype’s repository on GitHub. Other packs are in Settings."
        alert.addButton(withTitle: "Download")
        alert.addButton(withTitle: "Not now")
        if alert.runModal() == .alertFirstButtonReturn { settings.downloadDefaultPack() }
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
        let state = engineState()
        toggleItem.title = prefs.bool(forKey: "enabled") ? "Typing sound: On" : "Typing sound: Off"
        privacyItem.isHidden = state != .needsPermission
        packItem.isHidden = state != .needsPack
        slider.doubleValue = prefs.double(forKey: "volume") * 100
        sliderLabel.stringValue = "\(volumePercent(slider))%"
        // Hidden, the window shows nothing; refreshing it would rescan the packs once more.
        if settings.window?.isVisible == true { settings.refresh(state: state) }
    }

    // Built on every open: the disk is scanned once per open, not by the one-second tick.
    func menuNeedsUpdate(_ menu: NSMenu) {
        refresh()
        reloadPackMenus()
    }

    private func reloadPackMenus() {
        let installed = Packs.installed()
        let packs = NSMenu()
        let current = prefs.string(forKey: "pack")
        for folder in installed {
            let item = NSMenuItem(title: packTitle(folder), action: #selector(packChosen(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = folder
            item.state = folder == current ? .on : .off
            packs.addItem(item)
        }
        packMenuItem.submenu = packs
        packMenuItem.isEnabled = !installed.isEmpty

        let downloads = NSMenu()
        for (index, pack) in Packs.monkeytype.enumerated() {
            let item = NSMenuItem(title: pack.name, action: #selector(menuDownloadChosen(_:)), keyEquivalent: "")
            item.target = self
            item.tag = index
            downloads.addItem(item)
        }
        downloadMenuItem.submenu = downloads
        downloadMenuItem.isEnabled = !settings.downloading
    }

    @objc private func packChosen(_ sender: NSMenuItem) {
        guard let folder = sender.representedObject as? String else { return }
        prefs.set(folder, forKey: "pack")
        restartEngine() // a pack change takes a fresh start
    }

    // Settings opens first: it shows the spinner and the result when the download ends.
    @objc private func menuDownloadChosen(_ sender: NSMenuItem) {
        openSettings()
        settings.download(Packs.monkeytype[sender.tag])
    }

    @objc private func openSoundsFolder() { settings.showFolder() }

    @objc private func showAbout() { settings.showInfo() }

    // Opening ThocKey.app while it is already running shows Settings.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        openSettings()
        return true
    }

    @objc private func toggleSound() {
        applyEnabled(!prefs.bool(forKey: "enabled"))
    }

    // Shared by the menu toggle and the Settings checkbox.
    func applyEnabled(_ on: Bool) {
        prefs.set(on, forKey: "enabled")
        if on { attemptStart() } else { engineStatus = nil; thock_stop() }
        refresh()
    }

    // A pack (or other engine-affecting preference) change takes a fresh start.
    func restartEngine() { attemptStart() }

    @objc private func sliderMoved() {
        let volume = slider.doubleValue / 100
        prefs.set(volume, forKey: "volume")
        thock_set_volume(volume) // live: the engine applies it without a restart
        sliderLabel.stringValue = "\(volumePercent(slider))%"
    }

    @objc private func openPrivacy() { NSWorkspace.shared.open(kPrivacyPane) }

    @objc private func openSettings() {
        settings.refresh()
        settings.showWindow(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    @objc private func quit() { NSApp.terminate(nil) }
}

// Blocking GET for a background queue; status 0 means the request itself failed.
private func httpGet(_ url: URL) -> (status: Int, data: Data?) {
    var request = URLRequest(url: url)
    request.timeoutInterval = 15
    var data: Data?
    var status = 0
    let done = DispatchSemaphore(value: 0)
    URLSession.shared.dataTask(with: request) { body, response, error in
        if error == nil { (data, status) = (body, (response as? HTTPURLResponse)?.statusCode ?? 0) }
        done.signal()
    }.resume()
    done.wait()
    return (status, data)
}

// ---- updates --------------------------------------------------------------------
// A release is installed only when its zip carries a signature from the key that stays on the
// developer's Mac (tools/update-key.swift): a stolen GitHub account cannot ship code.

private let kUpdateKey = "BbJs7ek4Nj+Blqe5zFx9Vcj1rZfHfs8+F8woDgiCIq8="
private let kReleases = URL(string: "https://github.com/leotawee/ThocKey/releases/latest")!

private enum Updater {
    static func isNewer(_ version: String, than current: String) -> Bool {
        version.compare(current, options: .numeric) == .orderedDescending
    }

    private static func info(_ app: URL) -> (id: String, version: String)? {
        let plist = NSDictionary(contentsOf: app.appendingPathComponent("Contents/Info.plist"))
        guard let id = plist?["CFBundleIdentifier"] as? String,
              let version = plist?["CFBundleVersion"] as? String else { return nil }
        return (id, version)
    }

    private static func run(_ tool: String, _ arguments: [String]) -> Bool {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: tool)
        process.arguments = arguments
        guard (try? process.run()) != nil else { return false }
        process.waitUntilExit()
        return process.terminationStatus == 0
    }

    struct Release { let version: String; let zip: URL; let signature: URL }
    enum Answer { case failed, current, newer(Release) }

    // Compares the newest release with `app`.
    static func check(for app: URL) -> Answer {
        let latest = URL(string: "https://api.github.com/repos/leotawee/ThocKey/releases/latest")!
        let (status, data) = httpGet(latest)
        guard status == 200, let data, let current = info(app)?.version,
              let release = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let tag = release["tag_name"] as? String, tag.hasPrefix("v"),
              let assets = release["assets"] as? [[String: Any]] else { return .failed }
        guard isNewer(String(tag.dropFirst()), than: current) else { return .current }
        func asset(_ suffix: String) -> URL? {
            assets.first { ($0["name"] as? String)?.hasSuffix(suffix) == true }
                .flatMap { $0["browser_download_url"] as? String }.flatMap(URL.init(string:))
        }
        guard let zip = asset(".zip"), let signature = asset(".zip.sig") else { return .failed }
        return .newer(Release(version: String(tag.dropFirst()), zip: zip, signature: signature))
    }

    // Replaces `app` with the bundle inside `zip`. Nothing changes unless the signature, the
    // bundle id, a newer version (no replaying old releases) and the code seal all check out.
    static func install(zip: Data, signature: Data, key: String, over app: URL) -> Bool {
        guard let raw = Data(base64Encoded: key),
              let publicKey = try? Curve25519.Signing.PublicKey(rawRepresentation: raw),
              publicKey.isValidSignature(signature, for: zip),
              let work = try? FileManager.default.url(for: .itemReplacementDirectory, in: .userDomainMask,
                                                      appropriateFor: app, create: true) else { return false }
        defer { try? FileManager.default.removeItem(at: work) }
        let archive = work.appendingPathComponent("update.zip")
        let fresh = work.appendingPathComponent("ThocKey.app")
        guard (try? zip.write(to: archive)) != nil,
              run("/usr/bin/ditto", ["-x", "-k", archive.path, work.path]),
              let old = info(app), let new = info(fresh), new.id == old.id, isNewer(new.version, than: old.version),
              run("/usr/bin/codesign", ["--verify", "--deep", "--strict", fresh.path]) else { return false }
        return (try? FileManager.default.replaceItemAt(app, withItemAt: fresh)) != nil
    }
}

// Fetches 1.wav, 2.wav, … until the server answers 404. Returns the number of recordings, or 0
// when anything else goes wrong; `folder` is only touched once the whole pack has arrived.
private func fetchPack(from base: URL, name: String, into folder: URL) -> Int {
    var files: [Data] = []
    for number in 1...200 {
        let (status, data) = httpGet(base.appendingPathComponent("\(number).wav"))
        if status == 404 { break }
        guard status == 200, let data, data.count > 44, data.starts(with: Array("RIFF".utf8)) else { return 0 }
        files.append(data)
    }
    guard !files.isEmpty else { return 0 }
    let createdHere = !FileManager.default.fileExists(atPath: folder.path)
    do {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for (index, data) in files.enumerated() {
            try data.write(to: folder.appendingPathComponent("\(index + 1).wav"), options: .atomic)
        }
    } catch {
        // A half-written new folder would be listed as a pack.
        if createdHere { try? FileManager.default.removeItem(at: folder) }
        return 0
    }
    let source = "Source: \(base.absoluteString) — Monkeytype \"\(name)\"\nLicence: GPL-3.0 — https://github.com/monkeytypegame/monkeytype\n"
    try? source.write(to: folder.appendingPathComponent("SOURCE.txt"), atomically: true, encoding: .utf8)
    return files.count
}

// "click4-nk-creams" reads as "nk creams"; the folder name itself stays on the item.
fileprivate func packTitle(_ folder: String) -> String {
    folder.replacingOccurrences(of: "^click[0-9]+-", with: "", options: .regularExpression)
        .replacingOccurrences(of: "-", with: " ")
}

// The [i] window: who made this, whose sounds these are, and where to ask for a removal.
private enum About {
    static func panel() -> NSWindow {
        let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
        let lines: [(String, NSColor)] = [
            ("ThocKey \(version)", Theme.fg),
            ("made by leotawee", Theme.fg),
            ("", Theme.dim),
            ("sounds: monkeytype (GPL-3.0)", Theme.dim),
            ("nk creams recorded by Glarses", Theme.dim),
            ("not affiliated with monkeytype", Theme.dim),
            ("", Theme.dim),
            ("made for fun, with no harmful intent.", Theme.fg),
            ("your keys are never stored or sent.", Theme.dim),
            ("", Theme.dim),
            ("want something removed?", Theme.dim),
            ("contact@meo.in.th", Theme.fg),
        ]
        let panel = Panel()
        panel.title = "About ThocKey"
        panel.level = .floating // stays above Settings
        let close = Theme.button("close", target: panel, action: #selector(NSWindow.close))
        let stack = NSStackView(views: lines.map { Theme.label($0.0, $0.1, size: 12) } + [close])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 6
        stack.edgeInsets = NSEdgeInsets(top: 24, left: 24, bottom: 24, right: 24)
        stack.wantsLayer = true
        stack.layer?.borderWidth = 1 // separates it from the black Settings window behind
        stack.layer?.borderColor = Theme.line.cgColor
        panel.contentView = stack
        panel.setContentSize(NSSize(width: 340, height: stack.fittingSize.height))
        return panel
    }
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
    fileprivate var downloading = false
    private let notice = Theme.label("", Theme.dim, size: 12)
    private let updateText = Theme.label("", Theme.dim, size: 12)
    private let updateButton = Theme.button("check for updates", target: nil, action: #selector(updatePressed))
    private let accessRow = NSStackView()
    private var soundRows: [NSView] = []
    private var root: NSStackView?
    private let loginCheck = Theme.checkbox("start ThocKey at login", target: nil, action: #selector(loginChanged))
    private let privacyButton = Theme.button("open privacy settings", target: nil, action: #selector(openPrivacy))
    private let revealButton = Theme.button("show ThocKey in finder", target: nil, action: #selector(revealThock))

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

        let title = Theme.label("ThocKey", size: 20, bold: true)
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
        // Shown only while the engine waits for its grant.
        Theme.primary(privacyButton)
        for view in [Theme.label("1. press the white button", size: 12), Theme.label("2. switch on ThocKey", size: 12),
                     privacyButton, revealButton] as [NSView] {
            accessRow.addArrangedSubview(view)
        }
        accessRow.orientation = .vertical
        accessRow.alignment = .leading
        notice.isHidden = true

        let buttons = wide(NSStackView(views: [
            Theme.button("show sounds folder", target: self, action: #selector(showFolder)),
            NSView(),
            Theme.button("quit ThocKey", target: self, action: #selector(quit)),
        ]))

        let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
        updateText.stringValue = "version \(version)"
        let updates = wide(NSStackView(views: [updateText, NSView(), updateButton]))
        updateButton.target = self

        soundRows = [row("volume", slider, volumeLabel), row("sound pack", packPopup), row("get more", morePopup, spinner)]
        let root = NSStackView(views: [
            heading,
            separator(),
            statusRow,
            accessRow,
            enableCheck,
            soundRows[0],
            soundRows[1],
            soundRows[2],
            notice,
            separator(),
            loginCheck,
            updates,
            buttons,
        ])
        root.orientation = .vertical
        root.alignment = .leading
        root.spacing = 12
        root.edgeInsets = NSEdgeInsets(top: 20, left: 24, bottom: 20, right: 24)

        let close = Theme.button("x", target: self, action: #selector(closePanel))
        let info = Theme.button("i", target: self, action: #selector(showInfo))
        info.setAccessibilityLabel("About ThocKey")

        // The content view keeps its autoresizing mask: it is what follows the window's size.
        let content = NSView()
        content.addSubview(root)
        content.addSubview(close)
        content.addSubview(info)
        info.translatesAutoresizingMaskIntoConstraints = false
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
            info.trailingAnchor.constraint(equalTo: close.leadingAnchor, constant: -8),
            info.topAnchor.constraint(equalTo: close.topAnchor),
        ])
        window?.contentView = content
        self.root = root
        refresh()
        window?.center()
    }

    // Rows come and go with the state, so the window follows their height, top edge in place.
    private func fit() {
        guard let window, let root else { return }
        window.contentView?.layoutSubtreeIfNeeded()
        let top = window.frame.maxY
        window.setContentSize(NSSize(width: 420, height: root.fittingSize.height))
        window.setFrameOrigin(NSPoint(x: window.frame.minX, y: top - window.frame.height))
    }

    fileprivate func showUpdate(_ text: String, button: String) {
        updateText.stringValue = text
        updateButton.title = " \(button) "
        fit()
    }

    @objc private func updatePressed() { appOwner?.updatePressed() }

    private func say(_ text: String) {
        notice.stringValue = text
        notice.isHidden = text.isEmpty
        fit()
    }

    // Until the grant is there, the sound controls are dimmed: only the permission matters.
    private func gate(_ waiting: Bool) {
        for row in soundRows { row.alphaValue = waiting ? 0.35 : 1 }
        slider.isEnabled = !waiting
        packPopup.isEnabled = !waiting && packPopup.numberOfItems > 0
        morePopup.isEnabled = !waiting
        fit()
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
        // "click4-nk-creams" reads as "nk creams"; the folder name stays on the item.
        for folder in installed {
            let item = NSMenuItem(title: packTitle(folder), action: nil, keyEquivalent: "")
            item.representedObject = folder
            packPopup.menu?.addItem(item)
        }
        packPopup.isEnabled = !installed.isEmpty
        let wanted = name ?? prefs.string(forKey: "pack") ?? installed.first
        packPopup.selectItem(at: installed.firstIndex(where: { $0 == wanted }) ?? 0)
        if let current = packPopup.selectedItem?.representedObject as? String, prefs.string(forKey: "pack") != current {
            prefs.set(current, forKey: "pack")
        }
        morePopup.removeAllItems()
        morePopup.addItems(withTitles: ["download a monkeytype pack"] + Packs.monkeytype.map(\.name))
        morePopup.selectItem(at: 0)
    }

    fileprivate func refresh(state: EngineState? = nil) {
        // No state passed: ask the owner (the AppDelegate) for the engine's current one.
        let now = state ?? appOwner.map({ $0.engineState() }) ?? .off
        switch now {
        case .on: set("[x]", "running", privacy: false)
        case .needsPermission: set("[!]", "needs accessibility permission", privacy: true)
        case .needsPack: set("[!]", "no sound pack — download one below", privacy: false)
        case .noAudio: set("[!]", "no audio output available", privacy: false)
        case .off: set("[ ]", "off", privacy: false)
        }
        enableCheck.state = prefs.bool(forKey: "enabled") ? .on : .off
        slider.doubleValue = prefs.double(forKey: "volume") * 100
        volumeLabel.stringValue = "\(volumePercent(slider))%"
        loginCheck.state = Login.startsAtLogin ? .on : .off
        if !downloading { reloadPacks() }
        gate(now == .needsPermission)
    }

    private func set(_ mark: String, _ text: String, privacy: Bool) {
        statusMark.stringValue = mark
        statusText.stringValue = text
        accessRow.isHidden = !privacy
    }

    // The controller asks its owner (the AppDelegate) for the engine's state and actions.
    fileprivate weak var appOwner: AppDelegate?

    @objc private func enableChanged() {
        appOwner?.applyEnabled(enableCheck.state == .on)
        refresh()
    }

    @objc private func sliderMoved() {
        let volume = slider.doubleValue / 100
        prefs.set(volume, forKey: "volume")
        thock_set_volume(volume) // live: the engine applies it without a restart
        volumeLabel.stringValue = "\(volumePercent(slider))%"
    }

    @objc private func packChanged() {
        prefs.set(packPopup.selectedItem?.representedObject as? String, forKey: "pack")
        appOwner?.restartEngine() // a pack change takes a fresh start
    }

    @objc private func downloadChosen() {
        let index = morePopup.indexOfSelectedItem
        morePopup.selectItem(at: 0)
        guard index > 0 else { return }
        download(Packs.monkeytype[index - 1])
    }

    // The spinner runs while fetchPack works off the main thread. Also called from the tray menu.
    fileprivate func download(_ pack: (id: Int, name: String)) {
        guard !downloading else { return } // the menu and Settings both lead here
        let folder = kPacksDir.appendingPathComponent(Packs.folderName(id: pack.id, name: pack.name), isDirectory: true)
        downloading = true
        spin(true)
        DispatchQueue.global(qos: .userInitiated).async {
            let base = URL(string: "\(kSoundsBase)click\(pack.id)/")!
            let count = fetchPack(from: base, name: pack.name, into: folder)
            DispatchQueue.main.async {
                self.downloading = false
                self.spin(false)
                self.reloadPacks(select: count > 0 ? folder.lastPathComponent : nil)
                if count == 0 { self.say("could not download “\(pack.name)” from github.com") }
                else {
                    self.packChanged()
                    self.say("downloaded \(count) recordings of “\(pack.name)”")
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

    @objc private func revealThock() {
        // Only "ThocKey" needs the Accessibility grant now: show the app itself, so the user can
        // drag it into the Accessibility list (the "+" dialog only browses apps).
        NSWorkspace.shared.activateFileViewerSelecting([Bundle.main.bundleURL])
    }

    func downloadDefaultPack() { download((id: 4, name: "nk creams")) }

    @objc fileprivate func showFolder() {
        try? FileManager.default.createDirectory(at: kPacksDir, withIntermediateDirectories: true)
        NSWorkspace.shared.activateFileViewerSelecting([kPacksDir])
    }

    @objc private func closePanel() { window?.close() }

    private lazy var about = About.panel()

    @objc fileprivate func showInfo() {
        about.center()
        about.makeKeyAndOrderFront(nil)
    }

    @objc private func quit() { NSApp.terminate(nil) }
}

// Entry point: no storyboard, no Xcode project. `ThocKey -t [dir]` runs the engine's
// self-test and exits before any UI is created.
let arguments = CommandLine.arguments
if let index = arguments.firstIndex(of: "-t") {
    let dir = index + 1 < arguments.count && !arguments[index + 1].hasPrefix("-") ? arguments[index + 1] : nil
    exit(thock_selftest(dir))
}
let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.run()
