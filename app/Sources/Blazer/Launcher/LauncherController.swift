import AppKit
import BlazerCore
import BlazerUI
import Carbon.HIToolbox

/// The launcher's container: owns engine state and turns input into engine
/// calls; `LauncherView` (BlazerUI) only draws what it is given.
///
/// Flow: keystroke → `Engine.query` (synchronous, microseconds) → list →
/// selection → `Engine.activate` → `Outcome` → effects. The controller only
/// handles effects that concern the launcher itself (query, scope,
/// recording); the rest go to the `EffectPerformer`.
final class LauncherController: NSObject {
    var onHotkeysChanged: (() -> Void)?
    var onRecordingChanged: ((Bool) -> Void)?
    /// "Reload Blazer": the app reloads the configuration.
    var onReloadConfig: (() -> Void)?
    /// The launcher opened or entered a view: moments when the clipboard may
    /// hold something new.
    var onWillShowContent: (() -> Void)?

    private let engine: Engine
    private let settings: Settings
    private let performer: EffectPerformer
    private let style: LauncherStyle
    private let view: LauncherView
    private let window: LauncherWindow
    private let icons = IconCache()
    private lazy var windows = WindowArranger(engine: engine)
    private var results: EngineResults
    private var recorder: HotkeyRecorder?
    /// Set while the list shows one provider's items (Clipboard History...).
    private var scope: (id: String, placeholder: String, layout: LauncherView.Layout)?
    /// The list was opened with ↓ on an empty field (compact mode).
    private var expandedByArrow = false
    /// Hides on a click anywhere else; installed only while visible.
    private var outsideClicks: Any?
    /// The item whose arguments the search field shows.
    private var argumentsKey: String?
    private var previewTask: Task<Void, Never>?
    /// What the shown results answer.
    private var shownQuery: QueryIdentity?

    private var theme: Appearance { settings.appearance }

    init(engine: Engine, settings: Settings, performer: EffectPerformer) {
        self.engine = engine
        self.settings = settings
        self.performer = performer
        style = LauncherStyle(settings.appearance)
        view = LauncherView(style: style)
        window = LauncherWindow(content: view)
        results = EngineResults(engine.query(text: ""), icons: icons, hyperGlyph: settings.appearance.hyperGlyph)
        super.init()

        window.delegate = self
        icons.onRemoteIconLoaded = { [weak self] in self?.view.results.redrawRows() }
        window.keyEquivalentHandler = { [weak self] in self?.handleKeyEquivalent($0) ?? false }
        view.searchField.field.delegate = self
        for results in [view.list, view.grid] as [ResultCollection] {
            results.onActivate = { [weak self] _ in self?.activateSelection() }
            results.onSelectionChanged = { [weak self] index in self?.selectionChanged(index) }
            results.menuForRow = { [weak self] index in self?.actionsMenu(index: index) }
        }
        view.searchField.onSubmit = { [weak self] in self?.activateSelection() }
        view.searchField.onBack = { [weak self] in self?.leaveScope() }
        display(results)
    }

    // MARK: - Window

    var isVisible: Bool { window.isVisible }

    func toggle() {
        isVisible ? hide() : show()
    }

    /// The window and its views stay alive between shows, already reset when
    /// they were hidden: showing is a query, a frame and orderFront.
    func show() {
        onWillShowContent?()
        FrameTiming.measure("Show") {
            refresh() // the index may have changed while hidden
            position()
            window.makeKeyAndOrderFront(nil)
            window.makeFirstResponder(view.searchField.field)
            view.searchField.field.currentEditor()?.selectAll(nil)
        }
        watchOutsideClicks()
    }

    func hide() {
        guard window.isVisible else { return }
        cancelRecording()
        window.orderOut(nil)
        if let outsideClicks { NSEvent.removeMonitor(outsideClicks) }
        outsideClicks = nil
        reset()
    }

    /// Every close starts the next open fresh, as in Spotlight: root search,
    /// empty query, no arguments. Done while hidden, so it is never seen.
    private func reset() {
        expandedByArrow = false
        showArguments(of: nil)
        if scope != nil { leaveScope() } else { setQuery("") }
    }

    /// Clicks that don't take key status from the panel (menu bar, Dock, the
    /// app it floats over) still close it, as in Spotlight. A global monitor
    /// sees only events for other apps, so clicks in the launcher pass.
    private func watchOutsideClicks() {
        guard settings.behavior.hideOnBlur, outsideClicks == nil else { return }
        outsideClicks = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { [weak self] _ in
            MainActor.assumeIsolated { self?.hide() }
        }
    }

    /// Opens the launcher with `text` as the query.
    func search(_ text: String) {
        show()
        setQuery(text)
        view.searchField.field.currentEditor()?.moveToEndOfDocument(nil)
    }

    func close() {
        hide()
        window.close()
    }

    /// Re-runs the current query (index changed, hotkey assigned, ...).
    func refresh() {
        let text = view.searchField.text
        apply(scope.map { engine.queryScope(scope: $0.id, text: text) } ?? engine.query(text: text))
    }

    private func enterScope(_ id: String, placeholder: String, layout: ScopeLayout) {
        onWillShowContent?()
        scope = (id, placeholder, LauncherView.Layout(layout))
        view.searchField.setScoped(true)
        view.searchField.setPlaceholder(placeholder)
        setQuery("")
    }

    private func leaveScope() {
        guard scope != nil else { return }
        scope = nil
        view.searchField.setScoped(false)
        view.searchField.setPlaceholder(nil)
        setQuery("")
    }

    /// Top-anchored on the screen under the mouse.
    private func position() {
        guard let screen = NSScreen.withMouse ?? NSScreen.main else { return }
        let visible = screen.visibleFrame
        let (width, height) = (style.width, view.preferredHeight)
        let top = visible.maxY - visible.height * theme.windowTopRatio
        window.setFrame(NSRect(x: visible.midX - width / 2, y: top - height, width: width, height: height), display: false)
    }

    /// Compact mode shows only the search bar until there is something to
    /// list; then the window grows to fit the rows, up to `maxVisibleRows`.
    /// Only the root collapses; a view (Clipboard History...) stays open
    /// and shows its items or "No Results", so it never jumps while loading.
    private var isCollapsed: Bool {
        guard scope == nil else { return false }
        return results.count == 0 || (settings.behavior.compact && view.searchField.text.isEmpty && !expandedByArrow)
    }

    /// The window takes its new height in the same frame as the new rows.
    private func resize() {
        view.setExpanded(!isCollapsed)
        window.setHeight(view.preferredHeight)
    }

    // MARK: - Query

    private func setQuery(_ text: String) {
        view.searchField.text = text
        refresh()
    }

    private func apply(_ set: ResultSet) {
        guard set.generation() > results.generation else { return } // same or newer set already shown
        display(EngineResults(set, icons: icons, hyperGlyph: theme.hyperGlyph))
    }

    private func display(_ results: EngineResults) {
        // The same query answered again (the index or clipboard changed in
        // the background) keeps the selected item, so the list doesn't jump.
        let query = QueryIdentity(scope: scope?.id, text: view.searchField.text)
        let keep = query == shownQuery ? selectedItem?.key : nil
        shownQuery = query
        self.results = results
        if view.searchField.text.isEmpty { expandedByArrow = expandedByArrow && results.count > 0 }
        view.layout = layout
        view.results.show(results)
        if let keep, let index = results.index(ofKey: keep), index > 0 { _ = view.results.select(row: index) }
        // The table doesn't report a selection that stays on row 0, but the
        // item there may be a new one.
        selectionChanged(view.results.selectedIndex)
        resize()
    }

    /// The engine decides how a scope presents its items; the root is a list.
    private var layout: LauncherView.Layout { scope?.layout ?? .list }

    private func selectionChanged(_ index: Int?) {
        showArguments(of: index)
        if view.layout == .listWithPreview { showPreview(of: index) }
    }

    /// The engine's preview can take milliseconds (a large clip is read from
    /// disk), so it is fetched off the main thread. The pane keeps showing
    /// the previous item until the new one is ready, and a result arriving
    /// after the selection moved on is dropped.
    private func showPreview(of index: Int?) {
        previewTask?.cancel()
        guard let index, let key = results.item(at: index)?.key else {
            view.preview.show(nil)
            return
        }
        let results = self.results
        previewTask = Task { [weak self, engine] in
            let preview = await withCheckedContinuation { continuation in
                DispatchQueue.global(qos: .userInitiated).async { continuation.resume(returning: engine.preview(key: key)) }
            }
            guard let self, !Task.isCancelled, selectedItem?.key == key else { return }
            view.preview.show(results.preview(at: index, from: preview))
        }
    }

    /// The selected item's arguments as pills; a different item starts empty.
    private func showArguments(of index: Int?) {
        let item = index.flatMap(results.item(at:))
        guard item?.key != argumentsKey || item == nil else { return }
        argumentsKey = item?.key
        view.searchField.showArguments([], icon: nil)
        guard let item, let index, !item.arguments.isEmpty else { return }
        view.searchField.showArguments(item.arguments.map(ArgumentInput.init), icon: results.icon(at: index))
    }

    // MARK: - Activation

    /// Runs the selected item with its arguments, or focuses the first
    /// required argument that is still empty.
    private func activateSelection() {
        guard let item = selectedItem, !view.searchField.focusMissingArgument() else { return }
        activate(key: item.key, actionId: nil, arguments: view.searchField.argumentValues)
    }

    private var selectedItem: Item? { view.results.selectedIndex.flatMap(results.item(at:)) }

    /// Runs `actionId` (or the primary action) on `key`; also used by hotkeys
    /// while the window is hidden.
    func activate(key: String, actionId: String?, arguments: [String] = []) {
        guard let actionId = actionId ?? engine.actions(key: key).first?.id else { return }
        do {
            handle(try engine.activate(key: key, actionId: actionId, arguments: arguments))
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
                if !window.isVisible { show() }
                setQuery(text)
            case let .recordHotkey(key):
                startRecording(for: key)
            case let .enterScope(id, _, placeholder, layout):
                if !window.isVisible { show() }
                enterScope(id, placeholder: placeholder, layout: layout)
            case .reloadConfig:
                onReloadConfig?()
            case let .arrangeWindow(action):
                windows.arrange(action)
            case let .confirm(key, actionId, itemTitle, actionTitle):
                confirm(key: key, actionId: actionId, itemTitle: itemTitle, actionTitle: actionTitle)
            default:
                performer.perform(effect)
            }
        }
    }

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

    /// The item's actions as a native menu: ⌘K at the selected row, or a right-click.
    private func actionsMenu(index: Int) -> NSMenu? {
        guard let item = results.item(at: index) else { return nil }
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
        return menu
    }

    private func showActions() {
        guard let index = view.results.selectedIndex, let menu = actionsMenu(index: index),
              let row = view.results.selectedRowRect(in: view) else { return }
        menu.popUp(positioning: nil, at: NSPoint(x: row.maxX - style.paddingX, y: row.minY), in: view)
    }

    @objc private func menuAction(_ sender: NSMenuItem) {
        guard let ref = sender.representedObject as? ActionRef else { return }
        activate(key: ref.key, actionId: ref.actionId)
    }

    /// ⌘K opens the actions; ⌘1…⌘9 open that row; other key equivalents
    /// run matching actions.
    private func handleKeyEquivalent(_ event: NSEvent) -> Bool {
        let modifiers = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        if modifiers == .command, event.keyCode == kVK_ANSI_K {
            showActions()
            return true
        }
        if modifiers == .command, let number = Self.digitKeys.firstIndex(of: Int(event.keyCode)) {
            // Selecting first shows the row's arguments, so a missing one gets focus.
            if view.results.select(row: number) { activateSelection() }
            return true
        }
        guard let item = selectedItem else { return false }
        let pressed = Shortcut(keyCode: event.keyCode, modifiers: Modifiers(flags: modifiers))
        guard let action = engine.actions(key: item.key).first(where: { $0.shortcut == pressed }) else { return false }
        activate(key: item.key, actionId: action.id)
        return true
    }

    /// Digit keys 1…9 by position, so ⌘-numbers work on every layout.
    private static let digitKeys = [kVK_ANSI_1, kVK_ANSI_2, kVK_ANSI_3, kVK_ANSI_4, kVK_ANSI_5, kVK_ANSI_6, kVK_ANSI_7, kVK_ANSI_8, kVK_ANSI_9]
        .prefix(ResultList.numberedRows)

    // MARK: - Hotkey recording

    private func startRecording(for key: String) {
        show()
        view.searchField.setPlaceholder(String(localized: "Press a shortcut, or Esc to cancel"))
        view.searchField.text = ""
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
        view.searchField.setPlaceholder(scope?.placeholder)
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
        FrameTiming.measure("Keystroke") { refresh() }
    }

    /// Navigation keys arrive as text-system commands, which also covers the
    /// Emacs bindings (⌃N/⌃P) for free.
    func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
        switch selector {
        case #selector(NSResponder.moveDown(_:)):
            if isCollapsed, results.count > 0 {
                expandedByArrow = true // ↓ on an empty field opens the list
                resize()
            } else {
                view.results.moveSelection(by: view.results.rowStep)
            }
        case #selector(NSResponder.moveUp(_:)):
            view.results.moveSelection(by: -view.results.rowStep)
        case #selector(NSResponder.moveLeft(_:)) where view.results.movesHorizontally:
            view.results.moveSelection(by: -1)
        case #selector(NSResponder.moveRight(_:)) where view.results.movesHorizontally:
            view.results.moveSelection(by: 1)
        case #selector(NSResponder.insertNewline(_:)):
            activateSelection()
        case #selector(NSResponder.deleteBackward(_:)) where view.searchField.text.isEmpty && scope != nil:
            leaveScope() // ⌫ on an empty field goes back, as in Raycast
        case #selector(NSResponder.insertTab(_:)):
            view.searchField.focusArguments() // ⇥ goes to the selected item's arguments
        case #selector(NSResponder.cancelOperation(_:)):
            if recorder != nil {
                cancelRecording()
            } else if !view.searchField.text.isEmpty {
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

private extension LauncherView.Layout {
    init(_ layout: ScopeLayout) {
        self = switch layout {
        case .list: .list
        case .grid: .grid
        case .preview: .listWithPreview
        }
    }
}

private struct QueryIdentity: Equatable {
    let scope: String?
    let text: String
}
