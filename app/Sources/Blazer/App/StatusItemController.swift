import AppKit

/// The menu bar item: Blazer has no Dock icon, so this is how it is opened,
/// configured and quit.
final class StatusItemController: NSObject {
    private let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private let configFile: URL
    private let onOpen: () -> Void
    private let onReload: () -> Void

    init(configFile: URL, onOpen: @escaping () -> Void, onReload: @escaping () -> Void) {
        self.configFile = configFile
        self.onOpen = onOpen
        self.onReload = onReload
        super.init()
        item.button?.image = NSImage(systemSymbolName: "bolt.fill", accessibilityDescription: "Blazer")
        let menu = NSMenu()
        menu.addItem(entry(String(localized: "Open Blazer"), #selector(open)))
        menu.addItem(.separator())
        menu.addItem(entry(String(localized: "Edit Configuration…"), #selector(editConfig), key: ","))
        menu.addItem(entry(String(localized: "Reload Configuration"), #selector(reload), key: "r"))
        menu.addItem(.separator())
        menu.addItem(entry(String(localized: "Quit Blazer"), #selector(NSApplication.terminate(_:)), key: "q", target: NSApp))
        item.menu = menu
    }

    isolated deinit {
        NSStatusBar.system.removeStatusItem(item)
    }

    private func entry(_ title: String, _ action: Selector, key: String = "", target: AnyObject? = nil) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: key)
        item.target = target ?? self
        return item
    }

    @objc private func open() { onOpen() }

    @objc private func reload() { onReload() }

    /// Opens the user's config, creating a commented stub on first use.
    @objc private func editConfig() {
        let manager = FileManager.default
        if !manager.fileExists(atPath: configFile.path) {
            try? manager.createDirectory(at: configFile.deletingLastPathComponent(), withIntermediateDirectories: true)
            let stub = "# Blazer configuration. Only keys you set here override the built-in defaults.\n"
            try? stub.write(to: configFile, atomically: true, encoding: .utf8)
        }
        NSWorkspace.shared.open(configFile)
    }
}
