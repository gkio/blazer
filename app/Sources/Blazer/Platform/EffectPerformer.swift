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
        case let .open(target):
            open(target)
        case let .launchApp(path, toggle):
            launchApp(at: URL(filePath: path), toggle: toggle)
        case let .reveal(path):
            NSWorkspace.shared.activateFileViewerSelecting([URL(filePath: path)])
        case let .copy(text):
            copy(text)
        case let .paste(text):
            copy(text)
            Keystroke.paste()
        case let .hud(text):
            hud.show(text)
        case let .toast(_, title, message):
            hud.show([title, message].compactMap(\.self).joined(separator: " — "))
        case .setQuery, .recordHotkey, .confirm:
            assertionFailure("launcher effects are handled by LauncherController")
        }
    }

    private func open(_ target: String) {
        let url = URL(string: target).flatMap { $0.scheme == nil ? nil : $0 } ?? URL(filePath: target)
        NSWorkspace.shared.open(url)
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

    private func copy(_ text: String) {
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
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
