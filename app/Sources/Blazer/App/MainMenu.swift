import AppKit

/// The app's main menu. Blazer has no menu bar of its own (LSUIElement), but
/// AppKit still resolves key equivalents through `NSApp.mainMenu`: without
/// an Edit menu, ⌘A ⌘C ⌘V ⌘X ⌘Z never reach the search field and the system
/// beeps (a screen flash with "Flash the screen" on). Actions are nil-targeted,
/// so they go to whatever field has focus.
enum MainMenu {
    static func make() -> NSMenu {
        let main = NSMenu()
        main.addItem(submenu(NSMenu(title: "Blazer"), items: [
            NSMenuItem(title: String(localized: "Quit Blazer"), action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q"),
        ]))
        main.addItem(submenu(NSMenu(title: String(localized: "Edit")), items: [
            NSMenuItem(title: String(localized: "Undo"), action: Selector(("undo:")), keyEquivalent: "z"),
            item(String(localized: "Redo"), Selector(("redo:")), "z", [.command, .shift]),
            .separator(),
            NSMenuItem(title: String(localized: "Cut"), action: #selector(NSText.cut(_:)), keyEquivalent: "x"),
            NSMenuItem(title: String(localized: "Copy"), action: #selector(NSText.copy(_:)), keyEquivalent: "c"),
            NSMenuItem(title: String(localized: "Paste"), action: #selector(NSText.paste(_:)), keyEquivalent: "v"),
            NSMenuItem(title: String(localized: "Select All"), action: #selector(NSText.selectAll(_:)), keyEquivalent: "a"),
        ]))
        return main
    }

    private static func submenu(_ menu: NSMenu, items: [NSMenuItem]) -> NSMenuItem {
        items.forEach(menu.addItem)
        let item = NSMenuItem(title: menu.title, action: nil, keyEquivalent: "")
        item.submenu = menu
        return item
    }

    private static func item(_ title: String, _ action: Selector, _ key: String, _ modifiers: NSEvent.ModifierFlags) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: key)
        item.keyEquivalentModifierMask = modifiers
        return item
    }
}
