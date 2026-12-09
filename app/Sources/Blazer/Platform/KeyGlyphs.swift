import BlazerCore
import Carbon.HIToolbox

/// Renders shortcuts the way macOS menus do: modifier symbols plus the key as
/// printed by the *active* keyboard layout (so AZERTY shows "Q" for ANSI A).
enum KeyGlyphs {
    /// One glyph per keycap: hyper collapses to its own glyph.
    static func keycaps(for shortcut: Shortcut, hyperGlyph: String) -> [String] {
        modifierGlyphs(shortcut.modifiers, hyperGlyph: hyperGlyph) + [key(shortcut.keyCode)]
    }

    static func modifierGlyphs(_ m: Modifiers, hyperGlyph: String) -> [String] {
        if m.command, m.option, m.control, m.shift { return [hyperGlyph] }
        return [(m.control, "⌃"), (m.option, "⌥"), (m.shift, "⇧"), (m.command, "⌘")].compactMap { $0 ? $1 : nil }
    }

    static func key(_ keyCode: UInt16) -> String {
        if let special = special[Int(keyCode)] { return special }
        return translated(keyCode)?.uppercased() ?? "?"
    }

    private static let special: [Int: String] = [
        kVK_Return: "↩", kVK_Tab: "⇥", kVK_Space: "Space", kVK_Delete: "⌫", kVK_Escape: "⎋",
        kVK_ForwardDelete: "⌦", kVK_Home: "↖", kVK_End: "↘", kVK_PageUp: "⇞", kVK_PageDown: "⇟",
        kVK_LeftArrow: "←", kVK_RightArrow: "→", kVK_UpArrow: "↑", kVK_DownArrow: "↓",
        kVK_F1: "F1", kVK_F2: "F2", kVK_F3: "F3", kVK_F4: "F4", kVK_F5: "F5", kVK_F6: "F6",
        kVK_F7: "F7", kVK_F8: "F8", kVK_F9: "F9", kVK_F10: "F10", kVK_F11: "F11", kVK_F12: "F12",
        kVK_F13: "F13", kVK_F14: "F14", kVK_F15: "F15", kVK_F16: "F16", kVK_F17: "F17",
        kVK_F18: "F18", kVK_F19: "F19", kVK_F20: "F20",
    ]

    private static func translated(_ keyCode: UInt16) -> String? {
        guard
            let source = TISCopyCurrentASCIICapableKeyboardLayoutInputSource()?.takeRetainedValue(),
            let pointer = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData)
        else { return nil }
        let data = Unmanaged<CFData>.fromOpaque(pointer).takeUnretainedValue() as Data
        var deadKeys: UInt32 = 0
        var length = 0
        var chars = [UniChar](repeating: 0, count: 4)
        let status = data.withUnsafeBytes { raw in
            UCKeyTranslate(
                raw.baseAddress!.assumingMemoryBound(to: UCKeyboardLayout.self),
                keyCode, UInt16(kUCKeyActionDisplay), 0, UInt32(LMGetKbdType()),
                OptionBits(kUCKeyTranslateNoDeadKeysBit), &deadKeys, chars.count, &length, &chars
            )
        }
        return status == noErr && length > 0 ? String(utf16CodeUnits: chars, count: length) : nil
    }
}
