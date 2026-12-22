// Thock — menu bar app and settings window for the thock daemon.
//
// Thock owns no audio or event code: it writes the shared preferences domain
// and drives the daemon's LaunchAgent with launchctl. The daemon (thock.c)
// reads those preferences at start and re-reads the volume on SIGHUP.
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
private let kShowSettings = Notification.Name(kDomain + ".showSettings")
private let kUID = getuid()
private let kHome = FileManager.default.homeDirectoryForCurrentUser
private let kAgentPlist = kHome.appendingPathComponent("Library/LaunchAgents/\(kDaemonLabel).plist")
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
        case on, off, needsPermission
    }

    static func state() -> State {
        let (code, output) = launchctl(["print", "gui/\(kUID)/\(kDaemonLabel)"])
        guard code == 0 else { return .off }
        if output.contains("state = running") { return .on }
        // thock exits 2 while it has no Accessibility grant.
        return output.contains("last exit code = 2") ? .needsPermission : .off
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
            .sorted()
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

private func volumePercent(_ slider: NSSlider) -> Int { Int(slider.doubleValue.rounded()) }

private func separator() -> NSBox {
    let box = NSBox()
    box.boxType = .separator
    return box
}

final class AppDelegate: NSObject, NSApplicationDelegate, NSMenuDelegate {
    private var statusItem: NSStatusItem!
    private let menu = NSMenu()
    private let toggleItem = NSMenuItem(title: "", action: #selector(toggleSound), keyEquivalent: "")
    private let privacyItem = NSMenuItem(title: "Accessibility permission needed — open Settings…",
                                         action: #selector(openPrivacy), keyEquivalent: "")
    private let slider = NSSlider(value: 40, minValue: 0, maxValue: 100, target: nil, action: #selector(sliderMoved))
    private let sliderLabel = NSTextField(labelWithString: "")
    private var settings: SettingsWindowController!
    private var timer: Timer?

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)

        // launchd and Finder can both start the app; keep one menu bar icon.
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
        if prefs.bool(forKey: "enabled"), Daemon.state() != .on {
            Daemon.start()
        }

        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        statusItem.button?.image = NSImage(systemSymbolName: "keyboard", accessibilityDescription: "Thock")
        menu.delegate = self
        menu.addItem(toggleItem)
        menu.addItem(volumeItem())
        menu.addItem(.separator())
        menu.addItem(privacyItem)
        menu.addItem(NSMenuItem(title: "Settings…", action: #selector(openSettings), keyEquivalent: ","))
        menu.addItem(NSMenuItem(title: "Quit Thock", action: #selector(quit), keyEquivalent: "q"))
        statusItem.menu = menu

        settings = SettingsWindowController()
        refresh()
        timer = Timer.scheduledTimer(withTimeInterval: 5, repeats: true) { [weak self] _ in self?.refresh() }
    }

    private func volumeItem() -> NSMenuItem {
        let item = NSMenuItem(title: "Volume", action: nil, keyEquivalent: "")
        let view = NSView(frame: NSRect(x: 0, y: 0, width: 220, height: 26))
        let label = NSTextField(labelWithString: "Volume")
        label.frame = NSRect(x: 16, y: 3, width: 60, height: 20)
        slider.frame = NSRect(x: 80, y: 0, width: 110, height: 26)
        slider.isContinuous = true
        slider.target = self
        sliderLabel.frame = NSRect(x: 190, y: 3, width: 28, height: 20)
        sliderLabel.alignment = .right
        for sub in [label, slider, sliderLabel] { view.addSubview(sub) }
        item.view = view
        return item
    }

    private func refresh() {
        toggleItem.title = prefs.bool(forKey: "enabled") ? "Typing sound: On" : "Typing sound: Off"
        privacyItem.isHidden = Daemon.state() == .needsPermission ? false : true
        slider.doubleValue = prefs.double(forKey: "volume") * 100
        sliderLabel.stringValue = "\(volumePercent(slider))%"
        settings?.refresh()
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
    private let statusDot = NSTextField(labelWithString: "")
    private let statusText = NSTextField(labelWithString: "")
    private let enableCheck = NSButton(checkboxWithTitle: "Play sound when I type", target: nil, action: #selector(enableChanged))
    private let slider = NSSlider(value: 40, minValue: 0, maxValue: 100, target: nil, action: #selector(sliderMoved))
    private let volumeLabel = NSTextField(labelWithString: "")
    private let packPopup = NSPopUpButton()
    private let morePopup = NSPopUpButton()
    private let spinner = NSProgressIndicator()
    private var downloading = false
    private let loginCheck = NSButton(checkboxWithTitle: "Show menu bar icon at login", target: nil, action: #selector(loginChanged))
    private let privacyButton = NSButton(title: "Open Privacy Settings…", target: nil, action: #selector(openPrivacy))

    init() {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 500),
                              styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.title = "Thock Settings"
        window.isReleasedWhenClosed = false
        super.init(window: window)
        build()
    }

    required init?(coder: NSCoder) { fatalError("not used") }

    private func build() {
        for control in [enableCheck, loginCheck, privacyButton] { control.target = self }
        packPopup.target = self
        packPopup.action = #selector(packChanged)
        morePopup.pullsDown = true
        morePopup.target = self
        morePopup.action = #selector(downloadChosen)
        spinner.style = .spinning
        spinner.controlSize = .small
        spinner.isDisplayedWhenStopped = false
        slider.isContinuous = true
        slider.target = self
        volumeLabel.alignment = .right

        let icon = NSImageView(image: NSApp.applicationIconImage)
        icon.imageScaling = .scaleProportionallyUpOrDown
        icon.widthAnchor.constraint(equalToConstant: 64).isActive = true
        icon.heightAnchor.constraint(equalToConstant: 64).isActive = true
        let title = NSTextField(labelWithString: "Thock")
        title.font = .systemFont(ofSize: 22, weight: .semibold)
        let subtitle = NSTextField(labelWithString: "Typing sound for every app, in the style of Monkeytype")
        subtitle.textColor = .secondaryLabelColor
        let titles = NSStackView(views: [title, subtitle])
        titles.orientation = .vertical
        titles.alignment = .leading
        let heading = NSStackView(views: [icon, titles])
        heading.orientation = .horizontal
        heading.spacing = 14

        let statusRow = NSStackView(views: [statusDot, statusText, NSView(), privacyButton])
        statusRow.orientation = .horizontal
        statusRow.spacing = 6
        statusRow.translatesAutoresizingMaskIntoConstraints = false
        statusRow.widthAnchor.constraint(greaterThanOrEqualToConstant: 340).isActive = true

        let buttons = NSStackView(views: [
            NSButton(title: "Show sounds folder", target: self, action: #selector(showFolder)),
            NSView(),
            NSButton(title: "Quit Thock", target: self, action: #selector(quit)),
        ])
        buttons.orientation = .horizontal

        let root = NSStackView(views: [
            heading,
            separator(),
            statusRow,
            enableCheck,
            row("Volume", slider, volumeLabel),
            row("Sound pack", packPopup),
            row("Get more", morePopup, spinner),
            separator(),
            loginCheck,
            buttons,
        ])
        root.orientation = .vertical
        root.alignment = .leading
        root.spacing = 14
        root.edgeInsets = NSEdgeInsets(top: 22, left: 24, bottom: 20, right: 24)

        let content = NSView()
        content.translatesAutoresizingMaskIntoConstraints = false
        content.addSubview(root)
        NSLayoutConstraint.activate([
            root.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            root.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            root.topAnchor.constraint(equalTo: content.topAnchor),
            root.bottomAnchor.constraint(equalTo: content.bottomAnchor),
            root.widthAnchor.constraint(equalToConstant: 440),
        ])
        window?.contentView = content
        window?.setContentSize(root.fittingSize)
        refresh()
    }

    private func row(_ label: String, _ second: NSView, _ third: NSView? = nil) -> NSView {
        let text = NSTextField(labelWithString: label)
        text.alignment = .right
        text.widthAnchor.constraint(equalToConstant: 80).isActive = true
        let stack = NSStackView(views: [text, second] + (third.map { [$0] } ?? []))
        stack.orientation = .horizontal
        stack.spacing = 10
        stack.alignment = .centerY
        return stack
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
        morePopup.addItems(withTitles: ["Download from Monkeytype…"] + Packs.monkeytype.map(\.name))
        morePopup.selectItem(at: 0)
    }

    func refresh() {
        switch Daemon.state() {
        case .on: set("Running", color: .systemGreen, privacy: false)
        case .needsPermission: set("Needs Accessibility permission", color: .systemOrange, privacy: true)
        case .off: set("Off", color: .secondaryLabelColor, privacy: false)
        }
        enableCheck.state = prefs.bool(forKey: "enabled") ? .on : .off
        slider.doubleValue = prefs.double(forKey: "volume") * 100
        volumeLabel.stringValue = "\(Int(slider.doubleValue.rounded()))%"
        loginCheck.state = Login.startsAtLogin ? .on : .off
        if downloading { return }
        reloadPacks()
    }

    private func set(_ text: String, color: NSColor, privacy: Bool) {
        statusDot.stringValue = "●"
        statusDot.textColor = color
        statusText.stringValue = text
        privacyButton.isHidden = !privacy
    }

    @objc private func enableChanged() {
        let on = enableCheck.state == .on
        prefs.set(on, forKey: "enabled")
        if on { Daemon.start() } else { Daemon.stop() }
        refresh()
    }

    @objc private func sliderMoved() {
        prefs.set(slider.doubleValue / 100, forKey: "volume")
        volumeLabel.stringValue = "\(Int(slider.doubleValue.rounded()))%"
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
        let pack = Packs.monkeytype[index - 1]
        download(pack)
    }

    // Counts up from 1.wav until monkeytype answers 404, so a pack that grew upstream still imports whole.
    private func download(_ pack: (id: Int, name: String)) {
        let folder = kPacksDir.appendingPathComponent(Packs.folderName(id: pack.id, name: pack.name), isDirectory: true)
        downloading = true
        spinner.startAnimation(nil)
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
                self.spinner.stopAnimation(nil)
                self.reloadPacks(select: count > 0 ? folder.lastPathComponent : nil)
                if count == 0 { self.alert("Could not download “\(pack.name)” from monkeytype.com.") }
                else {
                    self.packChanged()
                    self.alert("Downloaded \(count) recordings of “\(pack.name)”.")
                }
            }
        }
    }

    private func alert(_ text: String) {
        let alert = NSAlert()
        alert.messageText = text
        alert.beginSheetModal(for: window!) { _ in }
    }

    @objc private func loginChanged() { Login.set(loginCheck.state == .on) }

    @objc private func openPrivacy() { NSWorkspace.shared.open(kPrivacyPane) }

    @objc private func showFolder() {
        try? FileManager.default.createDirectory(at: kPacksDir, withIntermediateDirectories: true)
        NSWorkspace.shared.activateFileViewerSelecting([kPacksDir])
    }

    @objc private func quit() { NSApp.terminate(nil) }
}

// Entry point: no storyboard, no Xcode project.
let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.run()
