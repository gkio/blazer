import AppKit
import BlazerCore
import Carbon.HIToolbox

/// Owns the launcher window and turns input into engine calls.
///
/// Flow: keystroke → `Engine.query` (synchronous, microseconds) → list →
/// selection → `Engine.activate` → `Outcome` → effects. The controller only
/// handles effects that concern the launcher itself (query, recording); the
/// rest go to the `EffectPerformer`.
final class LauncherController: NSObject {
    var onHotkeysChanged: (() -> Void)?
    var onRecordingChanged: ((Bool) -> Void)?

    private let engine: Engine
    private let settings: Settings
    private let performer: EffectPerformer
    private let panel: LauncherPanel
    private let searchBar: SearchBar
    private let list: ResultsList
    private let separator = NSBox()
    private var generation: UInt64 = 0
    private var hiddenAt: ContinuousClock.Instant?
    private var recorder: HotkeyRecorder?
    /// Set while the list shows one provider's items (Clipboard History...).
    private var scope: (id: String, placeholder: String)?

    private var theme: Appearance { settings.appearance }

    init(engine: Engine, settings: Settings, performer: EffectPerformer) {
        self.engine = engine
        self.settings = settings
        self.performer = performer
        let theme = settings.appearance
        searchBar = SearchBar(theme: theme)
        list = ResultsList(theme: theme, icons: IconCache())
        separator.boxType = .separator
        let root = NSView()
        panel = LauncherPanel(theme: theme, content: root)
        super.init()

        root.addSubview(searchBar)
        root.addSubview(separator)
        root.addSubview(list.scrollView)
        layout(in: root)

        panel.delegate = self
        panel.keyEquivalentHandler = { [weak self] in self?.handleKeyEquivalent($0) ?? false }
        searchBar.field.delegate = self
        list.onDoubleClick = { [weak self] item in self?.activate(key: item.key, actionId: nil) }
        apply(engine.query(text: ""))
    }

    // MARK: - Window

    var isVisible: Bool { panel.isVisible }

    func toggle() {
        isVisible ? hide() : show()
    }

    func show() {
        if let hiddenAt, ContinuousClock.now - hiddenAt > .seconds(Int(settings.behavior.resetAfterSeconds)) {
            leaveScope()
            setQuery("")
        } else {
            refresh()
        }
        position()
        panel.makeKeyAndOrderFront(nil)
        panel.makeFirstResponder(searchBar.field)
        searchBar.field.currentEditor()?.selectAll(nil)
    }

    func hide() {
        guard panel.isVisible else { return }
        cancelRecording()
        panel.orderOut(nil)
        hiddenAt = .now
    }

    /// Opens the launcher with `text` as the query.
    func search(_ text: String) {
        show()
        setQuery(text)
        searchBar.field.currentEditor()?.moveToEndOfDocument(nil)
    }

    func close() {
        hide()
        panel.close()
    }

    /// Re-runs the current query (index changed, hotkey assigned, ...).
    func refresh() {
        let text = searchBar.field.stringValue
        apply(scope.map { engine.queryScope(scope: $0.id, text: text) } ?? engine.query(text: text))
    }

    private func enterScope(_ id: String, placeholder: String) {
        scope = (id, placeholder)
        searchBar.setPlaceholder(placeholder)
        setQuery("")
    }

    private func leaveScope() {
        guard scope != nil else { return }
        scope = nil
        searchBar.setPlaceholder(nil)
        setQuery("")
    }

    /// Top-anchored on the screen under the mouse.
    private func position() {
        guard let screen = NSScreen.withMouse ?? NSScreen.main else { return }
        let visible = screen.visibleFrame
        let height = targetHeight
        let top = visible.maxY - visible.height * theme.windowTopRatio
        panel.setFrame(
            NSRect(x: visible.midX - theme.windowWidth / 2, y: top - height, width: theme.windowWidth, height: height),
            display: false
        )
    }

    /// Compact mode shows only the search bar until there is something to
    /// list; then the window grows to fit the rows, up to `maxVisibleRows`.
    private var targetHeight: CGFloat {
        let collapsed = list.isEmpty
            || (settings.behavior.compact && scope == nil && searchBar.field.stringValue.isEmpty)
        guard !collapsed else { return theme.searchBarHeight }
        return theme.searchBarHeight + list.contentHeight(limit: Int(theme.maxVisibleRows))
    }

    private func resize() {
        let height = targetHeight
        var frame = panel.frame
        guard frame.height != height else { return }
        frame.origin.y += frame.height - height // keep the top edge fixed
        frame.size.height = height
        let expanded = height > theme.searchBarHeight
        list.scrollView.isHidden = !expanded
        separator.isHidden = !expanded
        guard panel.isVisible, theme.animationSeconds > 0,
              !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else {
            panel.setFrame(frame, display: true)
            return
        }
        NSAnimationContext.runAnimationGroup { context in
            context.duration = theme.animationSeconds
            context.timingFunction = CAMediaTimingFunction(name: .easeOut)
            panel.animator().setFrame(frame, display: true)
        }
    }

    private func layout(in root: NSView) {
        for view in [searchBar, separator, list.scrollView] {
            view.translatesAutoresizingMaskIntoConstraints = false
        }
        let inset = theme.searchPaddingX
        NSLayoutConstraint.activate([
            searchBar.topAnchor.constraint(equalTo: root.topAnchor),
            searchBar.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            searchBar.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            searchBar.heightAnchor.constraint(equalToConstant: theme.searchBarHeight),
            separator.topAnchor.constraint(equalTo: searchBar.bottomAnchor),
            separator.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: inset),
            separator.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -inset),
            list.scrollView.topAnchor.constraint(equalTo: separator.bottomAnchor),
            list.scrollView.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            list.scrollView.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            list.scrollView.bottomAnchor.constraint(equalTo: root.bottomAnchor),
        ])
    }

    // MARK: - Query

    private func setQuery(_ text: String) {
        searchBar.field.stringValue = text
        refresh()
    }

    private func apply(_ results: ResultSet) {
        guard results.generation() >= generation else { return } // a newer set is already shown
        generation = results.generation()
        list.show(results)
        resize()
    }

    // MARK: - Activation

    private func activateSelection() {
        guard let item = list.selectedItem else { return }
        activate(key: item.key, actionId: nil)
    }

    /// Runs `actionId` (or the primary action) on `key`; also used by hotkeys
    /// while the window is hidden.
    func activate(key: String, actionId: String?) {
        guard let actionId = actionId ?? engine.actions(key: key).first?.id else { return }
        do {
            handle(try engine.activate(key: key, actionId: actionId, arguments: []))
        } catch {
            performer.perform(.toast(style: .failure, title: String(localized: "Failed"), message: error.localizedDescription))
        }
    }

    /// Effects that concern the launcher are handled here; the rest go to
    /// the performer. Also receives outcomes that finish asynchronously.
    func handle(_ outcome: Outcome) {
        if outcome.dismiss { hide() }
        for effect in outcome.effects {
            switch effect {
            case let .setQuery(text):
                show()
                setQuery(text)
            case let .recordHotkey(key):
                startRecording(for: key)
            case let .enterScope(id, _, placeholder):
                show()
                enterScope(id, placeholder: placeholder)
            case let .confirm(key, actionId, itemTitle, actionTitle):
                confirm(key: key, actionId: actionId, itemTitle: itemTitle, actionTitle: actionTitle)
            default:
                performer.perform(effect)
            }
        }
    }

    /// The item's actions as a native menu at the selected row (⌘K).
    /// Asks before running an action the provider marked as needing consent.
    private func confirm(key: String, actionId: String, itemTitle: String, actionTitle: String) {
        let alert = NSAlert()
        alert.messageText = String(localized: "\(actionTitle) “\(itemTitle)”?")
        alert.addButton(withTitle: actionTitle)
        alert.addButton(withTitle: String(localized: "Cancel"))
        NSApp.activate()
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        activate(key: key, actionId: actionId)
    }

    private func showActions() {
        guard let item = list.selectedItem, let content = panel.contentView,
              let row = list.selectedRowRect(in: content) else { return }
        let menu = NSMenu()
        for action in engine.actions(key: item.key) {
            let menuItem = NSMenuItem(title: action.title, action: #selector(menuAction(_:)), keyEquivalent: "")
            menuItem.target = self
            menuItem.representedObject = ActionRef(key: item.key, actionId: action.id)
            menuItem.image = action.icon.flatMap { NSImage(systemSymbolName: $0, accessibilityDescription: nil) }
            if let shortcut = action.shortcut {
                menuItem.keyEquivalent = KeyGlyphs.key(shortcut.keyCode).lowercased()
                menuItem.keyEquivalentModifierMask = shortcut.modifiers.eventFlags
            }
            menu.addItem(menuItem)
        }
        menu.popUp(positioning: nil, at: NSPoint(x: row.maxX - theme.searchPaddingX, y: row.minY), in: content)
    }

    @objc private func menuAction(_ sender: NSMenuItem) {
        guard let ref = sender.representedObject as? ActionRef else { return }
        activate(key: ref.key, actionId: ref.actionId)
    }

    /// ⌘K opens the actions; other key equivalents run matching actions.
    private func handleKeyEquivalent(_ event: NSEvent) -> Bool {
        let modifiers = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        if modifiers == .command, event.keyCode == kVK_ANSI_K {
            showActions()
            return true
        }
        guard let item = list.selectedItem else { return false }
        let pressed = Shortcut(keyCode: event.keyCode, modifiers: Modifiers(flags: modifiers))
        guard let action = engine.actions(key: item.key).first(where: { $0.shortcut == pressed }) else { return false }
        activate(key: item.key, actionId: action.id)
        return true
    }

    // MARK: - Hotkey recording

    private func startRecording(for key: String) {
        show()
        searchBar.setPlaceholder(String(localized: "Press a shortcut, or Esc to cancel"))
        searchBar.field.stringValue = ""
        onRecordingChanged?(true)
        recorder = HotkeyRecorder { [weak self] shortcut in
            self?.finishRecording(key: key, shortcut: shortcut)
        }
    }

    private func finishRecording(key: String, shortcut: Shortcut?) {
        cancelRecording()
        guard let shortcut else { return }
        do {
            try engine.setHotkey(key: key, shortcut: shortcut)
            onHotkeysChanged?()
            refresh()
            let glyphs = KeyGlyphs.keycaps(for: shortcut, hyperGlyph: theme.hyperGlyph).joined(separator: " ")
            performer.perform(.hud(text: String(localized: "Hotkey set to \(glyphs)")))
        } catch {
            performer.perform(.toast(style: .failure, title: String(localized: "Hotkey not set"), message: error.localizedDescription))
        }
    }

    private func cancelRecording() {
        guard recorder != nil else { return }
        recorder = nil
        searchBar.setPlaceholder(nil)
        onRecordingChanged?(false)
    }
}

private struct ActionRef {
    let key: String
    let actionId: String
}

// MARK: - Window delegate

extension LauncherController: NSWindowDelegate {
    func windowDidResignKey(_ notification: Notification) {
        if settings.behavior.hideOnBlur { hide() }
    }
}

// MARK: - Search field

extension LauncherController: NSTextFieldDelegate {
    func controlTextDidChange(_ notification: Notification) {
        refresh()
    }

    /// Navigation keys arrive as text-system commands, which also covers the
    /// Emacs bindings (⌃N/⌃P) for free.
    func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
        switch selector {
        case #selector(NSResponder.moveDown(_:)):
            list.moveSelection(by: 1)
            if targetHeight == theme.searchBarHeight, !list.isEmpty { resize() }
        case #selector(NSResponder.moveUp(_:)):
            list.moveSelection(by: -1)
        case #selector(NSResponder.insertNewline(_:)):
            activateSelection()
        case #selector(NSResponder.cancelOperation(_:)):
            if recorder != nil {
                cancelRecording()
            } else if !searchBar.field.stringValue.isEmpty {
                setQuery("")
            } else if scope != nil {
                leaveScope()
            } else {
                hide()
            }
        default:
            return false
        }
        return true
    }
}

// MARK: - Shortcut ↔ NSEvent

extension Modifiers {
    init(flags: NSEvent.ModifierFlags) {
        self.init(
            command: flags.contains(.command),
            option: flags.contains(.option),
            control: flags.contains(.control),
            shift: flags.contains(.shift)
        )
    }

    var eventFlags: NSEvent.ModifierFlags {
        var flags: NSEvent.ModifierFlags = []
        if command { flags.insert(.command) }
        if option { flags.insert(.option) }
        if control { flags.insert(.control) }
        if shift { flags.insert(.shift) }
        return flags
    }

    var isEmpty: Bool { !(command || option || control || shift) }
}

/// Captures the next key combination pressed in the app.
private final class HotkeyRecorder {
    private var monitor: Any?

    init(completion: @escaping (Shortcut?) -> Void) {
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            let modifiers = Modifiers(flags: event.modifierFlags.intersection(.deviceIndependentFlagsMask))
            if event.keyCode == kVK_Escape, modifiers.isEmpty {
                completion(nil)
                return nil
            }
            guard !modifiers.isEmpty else { return nil } // a global hotkey needs a modifier
            completion(Shortcut(keyCode: event.keyCode, modifiers: modifiers))
            return nil
        }
    }

    isolated deinit {
        if let monitor { NSEvent.removeMonitor(monitor) }
    }
}
