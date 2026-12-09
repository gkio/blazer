import AppKit
import BlazerCore

/// Performs the side effects the engine asks for that only AppKit can do.
final class EffectPerformer {
    private let hud: HUD

    init(theme: Appearance) {
        hud = HUD(theme: theme)
    }

    func perform(_ effect: Effect) {
        switch effect {
        case let .open(target, app):
            open(target, with: app)
        case let .launchApp(path, toggle):
            launchApp(at: URL(filePath: path), toggle: toggle)
        case let .reveal(path):
            NSWorkspace.shared.activateFileViewerSelecting([URL(filePath: path)])
        case let .copy(content):
            Pasteboard.write(content)
        case let .paste(content):
            Pasteboard.write(content)
            Keystroke.paste()
        case let .hud(text):
            hud.show(text)
        case let .toast(_, title, message):
            hud.show([title, message].compactMap(\.self).joined(separator: " — "))
        case .setQuery, .recordHotkey, .confirm, .enterScope:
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
    private func launchApp(at url: URL, toggle: Bool) {
        let workspace = NSWorkspace.shared
        if toggle, let front = workspace.frontmostApplication,
           front.bundleURL?.standardizedFileURL == url.standardizedFileURL {
            front.hide()
            return
        }
        // `openApplication` (not `NSRunningApplication.activate`) so an app
        // with no open windows receives a reopen event and shows one.
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = true
        workspace.openApplication(at: url, configuration: configuration) { _, error in
            if let error { log.error("launch failed: \(error.localizedDescription, privacy: .public)") }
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
        main.setString("", forType: marker)
        pasteboard.writeObjects([main] + files)
    }
}

/// Synthesised keystrokes into the frontmost app (needs Accessibility).
private enum Keystroke {
    static func paste() {
        let source = CGEventSource(stateID: .combinedSessionState)
        let vKey = CGKeyCode(9) // kVK_ANSI_V: ⌘V is position-based on every layout.
        for down in [true, false] {
            let event = CGEvent(keyboardEventSource: source, virtualKey: vKey, keyDown: down)
            event?.flags = .maskCommand
            event?.post(tap: .cgAnnotatedSessionEventTap)
        }
    }
}
