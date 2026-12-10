import AppKit
import BlazerCore
import BlazerUI
import UniformTypeIdentifiers

/// Performs the side effects the engine asks for that only AppKit can do.
final class EffectPerformer {
    private let hud: HUD

    init(theme: Appearance) {
        hud = HUD(style: LauncherStyle(theme), seconds: theme.hudSeconds, bottomRatio: theme.hudBottomRatio)
    }

    func perform(_ effect: Effect) {
        switch effect {
        case let .open(target, app):
            open(target, with: app)
        case let .launchApp(path, toggle):
            FrameTiming.signposter.withIntervalSignpost("LaunchApp") { launchApp(at: URL(filePath: path), toggle: toggle) }
        case let .reveal(path):
            NSWorkspace.shared.activateFileViewerSelecting([URL(filePath: path)])
        case let .copy(content):
            Pasteboard.write(content)
        case let .paste(content):
            Pasteboard.write(content)
            guard AXIsProcessTrusted() else {
                // Synthesised ⌘V needs Accessibility: say so instead of failing silently.
                AccessibilityPermission.request()
                hud.show(String(localized: "Copied — allow Accessibility to paste"))
                return
            }
            Keystroke.paste(into: NSWorkspace.shared.frontmostApplication)
        case let .hud(text):
            hud.show(text)
        case let .toast(_, title, message):
            hud.show([title, message].compactMap(\.self).joined(separator: " — "))
        case .showDesktop:
            Desktop.toggle()
        case .quit:
            NSApp.terminate(nil) // applicationWillTerminate restores the Hyper key
        case .setQuery, .recordHotkey, .confirm, .enterScope, .arrangeWindow, .reloadConfig:
            assertionFailure("launcher effects are handled by LauncherController")
        }
    }

    /// Opens a URL or path; with `app` (bundle id or path), in that app.
    private func open(_ target: String, with app: String?) {
        let url = URL(string: target).flatMap { $0.scheme == nil ? nil : $0 } ?? URL(filePath: target)
        guard let app else {
            NSWorkspace.shared.open(url)
            return
        }
        let appURL = app.hasPrefix("/") ? URL(filePath: app) : NSWorkspace.shared.urlForApplication(withBundleIdentifier: app)
        guard let appURL else {
            log.error("no application \(app, privacy: .public)")
            NSWorkspace.shared.open(url)
            return
        }
        NSWorkspace.shared.open([url], withApplicationAt: appURL, configuration: NSWorkspace.OpenConfiguration())
    }

    /// Launches or focuses the app. With `toggle`, an app that is already
    /// frontmost is hidden instead (hotkey behaviour, as in gbammc/Thor).
    ///
    /// A running app with windows is activated directly (about a millisecond);
    /// only an app that isn't running or has no windows goes through
    /// `openApplication` (a LaunchServices round-trip, tens of milliseconds),
    /// which also sends the reopen event that makes it show a window.
    private func launchApp(at url: URL, toggle: Bool) {
        let workspace = NSWorkspace.shared
        let target = url.standardizedFileURL
        let running = workspace.runningApplications.first { $0.bundleURL?.standardizedFileURL == target }
        if let running {
            if toggle, running.isActive {
                running.hide()
                return
            }
            if Self.hasWindows(running) {
                if running.isHidden { running.unhide() }
                running.activate()
                return
            }
        }
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = true
        workspace.openApplication(at: url, configuration: configuration) { _, error in
            if let error { log.error("launch failed: \(error.localizedDescription, privacy: .public)") }
        }
    }

    /// Whether the app has a window on any space (minimised ones included).
    private static func hasWindows(_ app: NSRunningApplication) -> Bool {
        let windows = CGWindowListCopyWindowInfo([.optionAll, .excludeDesktopElements], kCGNullWindowID) as? [[CFString: Any]] ?? []
        return windows.contains { ($0[kCGWindowOwnerPID] as? pid_t) == app.processIdentifier && ($0[kCGWindowLayer] as? Int) == 0 }
    }
}

/// macOS's own Show Desktop.
private enum Desktop {
    private typealias Send = @convention(c) (CFString, Int32) -> Void

    /// Private API, looked up by name so that a macOS without it still runs
    /// Blazer. (-2 is RTLD_DEFAULT, which Swift doesn't import.)
    private static let send = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CoreDockSendNotification").map { unsafeBitCast($0, to: Send.self) }

    /// Moves every window aside, or back. One message to the Dock (about
    /// 20 µs, however many windows there are), where minimising each window
    /// would cost a round trip and an animation apiece.
    static func toggle() {
        if let send {
            send("com.apple.showdesktop.awake" as CFString, 0)
            return
        }
        // Slower (it starts a process), but public: Mission Control with "1".
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.arguments = ["1"]
        NSWorkspace.shared.openApplication(at: URL(filePath: "/System/Applications/Mission Control.app"), configuration: configuration) { _, error in
            if let error { log.error("show desktop failed: \(error.localizedDescription, privacy: .public)") }
        }
    }
}

/// Writes engine content to the general pasteboard.
enum Pasteboard {
    /// Marks Blazer's own writes, so clipboard history can tell them apart.
    static let marker = NSPasteboard.PasteboardType((Bundle.main.bundleIdentifier ?? "blazer") + ".source")

    /// Every representation goes on one pasteboard item, except file URLs:
    /// each file is its own item, which is how Finder and other apps read a
    /// multi-file copy (and writing formatted text twice would paste twice).
    static func write(_ content: [Representation]) {
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        let main = NSPasteboardItem()
        var files: [NSPasteboardItem] = []
        for representation in content {
            let type = NSPasteboard.PasteboardType(representation.uti)
            switch representation.data {
            case let .text(text) where type == .fileURL:
                let item = NSPasteboardItem()
                item.setString(text, forType: .fileURL)
                files.append(item)
            case let .text(text):
                main.setString(text, forType: type)
            case let .file(path):
                if let data = FileManager.default.contents(atPath: path) {
                    main.setData(data, forType: type)
                }
            }
        }
        if files.isEmpty, let image = imageFile(content) {
            main.setString(image.absoluteString, forType: .fileURL)
        }
        main.setString("", forType: marker)
        pasteboard.writeObjects([main] + files)
    }

    /// Terminals paste only text, or a file's path (Ghostty, Terminal,
    /// iTerm2), so a bare image pastes nothing there; as a path, Claude Code
    /// and other terminal apps attach it. Finder and screenshots offer an
    /// image the same way: its data and a file holding it.
    private static func imageFile(_ content: [Representation]) -> URL? {
        let image = content.lazy.compactMap { representation -> (URL, UTType)? in
            guard case let .file(path) = representation.data,
                  let type = UTType(representation.uti), type.conforms(to: .image) else { return nil }
            return (URL(filePath: path), type)
        }.first
        guard let (blob, type) = image else { return nil }
        let manager = FileManager.default
        let folder = manager.temporaryDirectory.appending(path: Bundle.main.bundleIdentifier ?? "blazer").appending(path: "pasted-images")
        // Blob names are content hashes: the name is stable per image.
        let file = folder.appending(path: "image-\(blob.lastPathComponent.prefix(8)).\(type.preferredFilenameExtension ?? "png")")
        do {
            // ponytail: one image at a time; the app reads it on paste.
            try? manager.removeItem(at: folder)
            try manager.createDirectory(at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            try manager.copyItem(at: blob, to: file) // An APFS clone: instant, and the blob stays private.
            return file
        } catch {
            log.error("image file not written: \(error.localizedDescription, privacy: .public)")
            return nil
        }
    }
}

/// Synthesised keystrokes (needs Accessibility).
private enum Keystroke {
    /// ⌘V delivered to `app` directly: the launcher never activates Blazer,
    /// so that is the app the user came from, and posting to its process
    /// doesn't wait for keyboard focus to move back from the closing panel.
    static func paste(into app: NSRunningApplication?) {
        let source = CGEventSource(stateID: .combinedSessionState)
        let vKey = CGKeyCode(9) // kVK_ANSI_V: ⌘V is position-based on every layout.
        for down in [true, false] {
            let event = CGEvent(keyboardEventSource: source, virtualKey: vKey, keyDown: down)
            event?.flags = .maskCommand
            if let pid = app?.processIdentifier, app != .current {
                event?.postToPid(pid)
            } else {
                event?.post(tap: .cgAnnotatedSessionEventTap)
            }
        }
    }
}
