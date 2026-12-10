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
    private let codex: Codex
    /// Set while the launcher talks to the assistant (Quick AI or Chat)
    /// instead of searching.
    private var assistant: Assistant?
    private let style: LauncherStyle
    private let view: LauncherView
    private let window: LauncherWindow
    private let icons = IconCache()
    private lazy var windows = WindowArranger(engine: engine)
    private var results: EngineResults
    private var recorder: HotkeyRecorder?
    /// Set while the list shows one provider's items (Clipboard History...).
    private var scope: (id: String, placeholder: String, layout: LauncherView.Layout, keepOpen: Bool)?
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

    init(engine: Engine, settings: Settings, performer: EffectPerformer, codex: Codex) {
        self.engine = engine
        self.settings = settings
        self.performer = performer
        self.codex = codex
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
        view.searchField.onBack = { [weak self] in self?.goBack() }
        display(results)
        watchOutsideClicks() // installed here, not on the first show
    }

    // MARK: - Window

    var isVisible: Bool { window.isVisible }

    func toggle() {
        isVisible ? hide() : show()
    }

    /// The window and its views stay alive between shows, already reset when
    /// they were hidden: showing is a frame, orderFront and a query.
    ///
    /// Key focus is asked for first: keys typed right after the hotkey go to
    /// whichever window the WindowServer has as key, so every millisecond
    /// before `makeKey` is a keystroke landing in the app underneath or
    /// queueing behind the show. The query still runs in this turn, so the
    /// first frame shows its result. Work the first frame and keystroke
    /// don't need runs after them.
    func show() {
        FrameTiming.measure("Show") {
            position()
            window.makeKeyAndOrderFront(nil)
            window.makeFirstResponder(view.searchField.field)
            view.searchField.field.currentEditor()?.selectAll(nil)
            refresh() // the index may have changed while hidden
        }
        watchOutsideClicks()
        DispatchQueue.main.async { [weak self] in
            self?.onWillShowContent?() // a new clip refreshes the list when captured
            self?.codex.warmUp() // the assistant's process is ready before a question
        }
    }

    func hide() {
        guard window.isVisible else { return }
        log.error("DBG hide\n\(Thread.callStackSymbols.prefix(12).joined(separator: "\n"), privacy: .public)")
        cancelRecording()
        window.orderOut(nil)
        reset()
    }

    /// Every close starts the next open fresh, as in Spotlight: root search,
    /// empty query, no arguments. Done while hidden, so it is never seen.
    private func reset() {
        leaveAssistant()
        expandedByArrow = false
        showArguments(of: nil)
        if scope != nil { leaveScope() } else { setQuery("") }
    }

    /// Clicks that don't take key status from the panel (menu bar, Dock, the
    /// app it floats over) still close it, as in Spotlight. A global monitor
    /// sees only events for other apps, so clicks in the launcher pass.
    ///
    /// Installed once and kept: adding a global monitor is a synchronous
    /// WindowServer round trip (measured 5–90 ms) that sat on every show,
    /// in front of the first keystroke. While hidden a click only reaches
    /// `hide()`, which returns at once.
    private func watchOutsideClicks() {
        guard settings.behavior.hideOnBlur, outsideClicks == nil else { return }
        outsideClicks = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { [weak self] _ in
            MainActor.assumeIsolated { self?.hide() }
        }
    }

    /// Opens the launcher with `text` as the query, in search (not in a
    /// conversation with the assistant).
    func search(_ text: String) {
        show()
        leaveAssistant()
        setQuery(text)
        view.searchField.field.currentEditor()?.moveToEndOfDocument(nil)
    }

    func close() {
        hide()
        if let outsideClicks { NSEvent.removeMonitor(outsideClicks) }
        outsideClicks = nil
        window.close()
    }

    /// Re-runs the current query (index changed, hotkey assigned, ...).
    func refresh() {
        guard assistant == nil else { return } // the field holds a question, not a query
        let text = view.searchField.text
        apply(scope.map { engine.queryScope(scope: $0.id, text: text) } ?? engine.query(text: text))
    }

    private func enterScope(_ id: String, placeholder: String, layout: ScopeLayout, keepOpen: Bool) {
        onWillShowContent?()
        scope = (id, placeholder, LauncherView.Layout(layout), keepOpen)
        view.searchField.setLeading(.back)
        view.searchField.setPlaceholder(placeholder)
        setQuery("")
    }

    private func leaveScope() {
        guard scope != nil else { return }
        scope = nil
        view.searchField.setLeading(.search)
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
        // Quick AI is just the bar until there's something to show; a command
        // shows its quote even while it waits for input.
        if let assistant { return assistant.mode == .quick && assistant.messages.isEmpty && assistant.command?.selection == nil }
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
    private var layout: LauncherView.Layout {
        if let assistant { return assistant.mode == .quick ? .answer : .chat }
        return scope?.layout ?? .list
    }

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
        // Blazer's own deep links (a quicklink to blazer://chat) stay in the
        // launcher: no hiding and showing again.
        if let link = outcome.effects.lazy.compactMap(\.blazerLink).first, open(deepLink: link) { return }
        if outcome.dismiss, scope?.keepOpen != true { hide() }
        for effect in outcome.effects {
            switch effect {
            case let .setQuery(text):
                if !window.isVisible { show() }
                setQuery(text)
            case let .recordHotkey(key):
                startRecording(for: key)
            case let .enterScope(id, _, placeholder, layout, keepOpen):
                if !window.isVisible { show() }
                enterScope(id, placeholder: placeholder, layout: layout, keepOpen: keepOpen)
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
        if let assistant { return handleAssistantKey(event, modifiers: modifiers, assistant) }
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

    // MARK: - Assistant

    /// `blazer://show`, `blazer://search?q=…`, `blazer://ai?q=…` (Quick AI)
    /// and `blazer://chat?q=…`; `q` is optional. False for other links.
    func open(deepLink url: URL) -> Bool {
        let query = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == "q" }?.value
        switch url.host() {
        case "show": show()
        case "search": search(query ?? "")
        case "ai": enterAssistant(.quick, asking: query)
        case "chat": enterAssistant(.chat, asking: query)
        case "command": runCommand(url)
        default: return false
        }
        return true
    }

    /// An AI Command (`blazer://command?title=…&prompt=…&icon=…`): reads
    /// the selection in the app the user is in, then opens the answer card
    /// already asking.
    private func runCommand(_ url: URL) {
        let fields = Dictionary(URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.map { ($0.name, $0.value ?? "") } ?? [],
                                uniquingKeysWith: { first, _ in first })
        guard let title = fields["title"], let prompt = fields["prompt"] else { return }
        Task {
            var selection: Selection.Text?
            if Assistant.Command.usesSelection(prompt) {
                selection = await Selection.read()
                guard selection != nil else {
                    performer.perform(.hud(text: String(localized: "Select some text first")))
                    return
                }
            }
            let command = Assistant.Command(title: title, icon: fields["icon"] ?? "sparkles", prompt: prompt,
                                            selection: selection, replaces: fields["replace"] == "1")
            enterAssistant(.quick, asking: nil)
            guard let assistant else { return }
            assistant.command = command
            // A command that needs input waits for it; the others ask now.
            if !command.needsInput { assistant.ask(command.message(), showing: command.title) }
            renderAssistant()
        }
    }

    /// Switches the launcher to the assistant, asking `question` if given.
    private func enterAssistant(_ mode: Assistant.Mode, asking question: String?) {
        if !window.isVisible { show() }
        if scope != nil { leaveScope() }
        showArguments(of: nil)
        assistant?.end()
        let assistant = Assistant(codex: codex, mode: mode)
        assistant.onChange = { [weak self] in self?.renderAssistant() }
        self.assistant = assistant
        view.searchField.setLeading(mode == .quick ? .assistant : .back)
        view.searchField.setPlaceholder(String(localized: "Ask anything"))
        view.searchField.text = ""
        if let question, !question.isEmpty {
            assistant.ask(question)
            if mode == .quick { view.searchField.text = question }
        }
        renderAssistant()
        view.searchField.focusQuery()
    }

    /// Back to searching; the conversation ends.
    private func leaveAssistant() {
        guard let assistant else { return }
        assistant.end()
        self.assistant = nil
        view.searchField.setLeading(.search)
        view.searchField.setToken(nil, icon: nil)
        view.searchField.setPlaceholder(nil)
        view.chat.setQuote(source: nil, text: nil)
        setQuery("")
    }

    /// The ‹ button: out of the assistant, or out of a view.
    private func goBack() {
        if assistant != nil { leaveAssistant() } else { leaveScope() }
    }

    private func renderAssistant() {
        guard let assistant else { return }
        let command = assistant.mode == .quick ? assistant.command : nil
        view.searchField.setToken(command?.title, icon: command.flatMap { icons.image(for: Icon(spec: $0.icon)) })
        if let command {
            let waiting = command.needsInput && assistant.messages.isEmpty
            view.searchField.setPlaceholder(waiting ? String(localized: "What should it say?") : String(localized: "Ask a follow-up"))
        }
        view.chat.setQuote(source: command?.selection?.source, text: command?.selection?.text)
        view.chat.setHints(hints(for: assistant))
        view.layout = layout
        view.chat.show(assistant.messages, thinking: assistant.isThinking)
        resize()
    }

    /// The footer's keys: Chat's, an AI Command's, none for Quick AI.
    private func hints(for assistant: Assistant) -> [(key: String, action: String)] {
        switch assistant.mode {
        case .chat:
            return [("↩", String(localized: "Send")), ("⌘N", String(localized: "New Chat")), ("esc", String(localized: "Back"))]
        case .quick:
            guard let command = assistant.command else { return [] }
            return [("↩", String(localized: "Copy"))]
                + (command.replaces ? [("⌥↩", String(localized: "Replace"))] : [])
                + [("⌘↩", String(localized: "Continue in Chat")), ("esc", String(localized: "Close"))]
        }
    }

    /// The answer on the clipboard, then close (↩ on an AI Command's card).
    private func copyAnswer(_ assistant: Assistant) {
        guard let answer = assistant.lastAnswer, !assistant.isStreaming else { return }
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(answer, forType: .string)
        hide()
        performer.perform(.hud(text: String(localized: "Copied")))
    }

    /// The answer in place of the selection (⌥↩, for commands that allow it).
    private func replaceSelection(_ assistant: Assistant) {
        guard assistant.command?.replaces == true, let answer = assistant.lastAnswer, !assistant.isStreaming else { return }
        hide()
        performer.perform(.paste(content: [Representation(uti: "public.utf8-plain-text", data: .text(text: answer))]))
    }

    /// ↩ asks; esc stops a reply, then clears the field, then goes back
    /// (Chat) or closes (Quick AI); ⌫ on an empty field leaves Chat. On an
    /// AI Command's card ↩ copies the answer, or asks a typed follow-up in
    /// Chat, and ⌥↩ replaces the selection.
    private func assistantCommand(_ selector: Selector, _ assistant: Assistant) -> Bool {
        let text = view.searchField.text
        switch selector {
        case #selector(NSResponder.insertNewline(_:)) where assistant.command != nil && assistant.mode == .quick:
            if let command = assistant.command, command.needsInput, assistant.messages.isEmpty {
                guard !text.isEmpty else { return true }
                assistant.ask(command.message(input: text), showing: command.title)
                view.searchField.text = ""
            } else if text.isEmpty {
                copyAnswer(assistant)
            } else {
                assistant.mode = .chat
                view.searchField.setLeading(.back)
                assistant.ask(text)
                view.searchField.text = ""
            }
        case #selector(NSResponder.insertNewlineIgnoringFieldEditor(_:)):
            replaceSelection(assistant)
        case #selector(NSResponder.insertNewline(_:)):
            assistant.ask(text)
            if assistant.mode == .chat { view.searchField.text = "" }
        case #selector(NSResponder.cancelOperation(_:)):
            if assistant.stop() {
                return true
            } else if !text.isEmpty {
                view.searchField.text = ""
            } else if assistant.mode == .chat {
                leaveAssistant()
            } else {
                hide()
            }
        case #selector(NSResponder.deleteBackward(_:)) where text.isEmpty && assistant.mode == .chat:
            leaveAssistant()
        case #selector(NSResponder.insertTab(_:)), #selector(NSResponder.insertBacktab(_:)):
            break // nothing to move to
        default:
            return false
        }
        return true
    }

    /// ⌘↩ continues Quick AI as a Chat; ⌘N starts a new conversation.
    private func handleAssistantKey(_ event: NSEvent, modifiers: NSEvent.ModifierFlags, _ assistant: Assistant) -> Bool {
        guard modifiers == .command else { return false }
        switch Int(event.keyCode) {
        case kVK_Return where assistant.mode == .quick:
            assistant.mode = .chat
            view.searchField.setLeading(.back)
            view.searchField.setPlaceholder(String(localized: "Ask anything"))
            view.searchField.text = ""
            renderAssistant()
        case kVK_ANSI_N:
            assistant.startOver()
            view.searchField.text = ""
        default:
            return false
        }
        return true
    }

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
        log.error("DBG resignKey key=\(String(describing: NSApp.keyWindow), privacy: .public) front=\(NSWorkspace.shared.frontmostApplication?.localizedName ?? "-", privacy: .public) event=\(String(describing: NSApp.currentEvent), privacy: .public)")
        if settings.behavior.hideOnBlur { hide() }
    }
}

// MARK: - Search field

extension LauncherController: NSTextFieldDelegate {
    func controlTextDidChange(_ notification: Notification) {
        guard assistant == nil else { return }
        FrameTiming.measure("Keystroke") { refresh() }
    }

    /// Navigation keys arrive as text-system commands, which also covers the
    /// Emacs bindings (⌃N/⌃P) for free.
    func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
        if let assistant { return assistantCommand(selector, assistant) }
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

private extension Effect {
    /// The link, if this opens one of Blazer's own deep links.
    var blazerLink: URL? {
        guard case let .open(target, _) = self, let url = URL(string: target), url.scheme == "blazer" else { return nil }
        return url
    }
}

private extension Icon {
    /// An icon as the config writes it: `bundled:<name>`, `file:<path>`, else
    /// an SF Symbol (the engine's `Icon::from_spec`).
    init(spec: String) {
        if spec.hasPrefix("bundled:") {
            self = .bundled(name: String(spec.dropFirst("bundled:".count)))
        } else if spec.hasPrefix("file:") {
            self = .file(path: String(spec.dropFirst("file:".count)))
        } else {
            self = .symbol(name: spec)
        }
    }
}
