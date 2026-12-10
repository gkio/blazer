import AppKit
import ApplicationServices

/// The text selected in the app the user is working in, for AI Commands.
/// The launcher never activates Blazer, so that app stays frontmost.
enum Selection {
    struct Text {
        let text: String
        /// Where it came from: the app's name, or "Clipboard".
        let source: String
    }

    /// The selection, read through Accessibility when the app exposes it
    /// (no side effects), else copied with ⌘C and the clipboard put back.
    /// With nothing selected, the clipboard's text stands in.
    static func read() async -> Text? {
        let app = NSWorkspace.shared.frontmostApplication.flatMap { $0 == .current ? nil : $0 }
        if let app, AXIsProcessTrusted() {
            let name = app.localizedName ?? String(localized: "Selection")
            if let text = accessibilityText(of: app), !text.isBlank { return Text(text: text, source: name) }
            if let text = await copied(from: app), !text.isBlank { return Text(text: text, source: name) }
        }
        guard let text = NSPasteboard.general.string(forType: .string), !text.isBlank else { return nil }
        return Text(text: text, source: String(localized: "Clipboard"))
    }

    private static func accessibilityText(of app: NSRunningApplication) -> String? {
        let element = AXUIElementCreateApplication(app.processIdentifier)
        // An app that hangs mustn't hang the launcher.
        AXUIElementSetMessagingTimeout(element, 0.25)
        var focused: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, kAXFocusedUIElementAttribute as CFString, &focused) == .success,
              let focused, CFGetTypeID(focused) == AXUIElementGetTypeID() else { return nil }
        var selected: CFTypeRef?
        guard AXUIElementCopyAttributeValue(focused as! AXUIElement, kAXSelectedTextAttribute as CFString, &selected) == .success else { return nil }
        return selected as? String
    }

    /// ⌘C into `app`, waiting up to 250 ms for the copy; the clipboard's
    /// previous items are restored either way.
    private static func copied(from app: NSRunningApplication) async -> String? {
        let pasteboard = NSPasteboard.general
        let saved = (pasteboard.pasteboardItems ?? []).map { item in
            let copy = NSPasteboardItem()
            for type in item.types { if let data = item.data(forType: type) { copy.setData(data, forType: type) } }
            return copy
        }
        let before = pasteboard.changeCount
        let source = CGEventSource(stateID: .combinedSessionState)
        for down in [true, false] {
            let event = CGEvent(keyboardEventSource: source, virtualKey: 8, keyDown: down) // kVK_ANSI_C, by position
            event?.flags = .maskCommand
            event?.postToPid(app.processIdentifier)
        }
        for _ in 0..<25 where pasteboard.changeCount == before {
            try? await Task.sleep(for: .milliseconds(10))
        }
        guard pasteboard.changeCount != before else { return nil }
        let text = pasteboard.string(forType: .string)
        pasteboard.clearContents()
        if !saved.isEmpty { pasteboard.writeObjects(saved) }
        return text
    }
}

private extension String {
    var isBlank: Bool { allSatisfy(\.isWhitespace) }
}
