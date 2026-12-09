import AppKit

/// The top bar, laid out by a stack view with system spacing:
///
///     🔍 query  ◻︎ [Argument] [Argument]
///
/// When the selected row takes arguments, its icon and one pill per argument
/// follow the query, which then hugs its text. ⇥ / ⇧⇥ move between the
/// query and the pills, ↩ submits, esc returns to the query, ⌫ in an empty
/// pill steps back. Inside a view the symbol becomes a ‹ back button,
/// followed by a token naming the view (as Spotlight's scope tokens).
public final class SearchField: NSStackView {
    /// The query field; the container is its delegate.
    public let field = NSTextField()
    /// ↩ in an argument pill.
    public var onSubmit: (() -> Void)?
    /// The ‹ button, shown inside a view.
    public var onBack: (() -> Void)?

    private let placeholder: String
    private let searchSymbol: String
    private let leading = NSButton()
    private let token: ScopeToken
    private var isScoped = false
    private let font: NSFont
    private let iconSize: CGFloat
    private let argumentIcon = NSImageView()
    private var pills: [ArgumentPill] = []
    private let spacer = NSView()
    private lazy var queryWidth = field.widthAnchor.constraint(equalToConstant: 0)

    public init(style: LauncherStyle) {
        placeholder = style.placeholder
        searchSymbol = style.searchSymbol
        font = style.searchFont
        token = ScopeToken(font: style.searchFont)
        iconSize = style.iconSize
        super.init(frame: .zero)

        leading.isBordered = false
        leading.imagePosition = .imageOnly
        leading.symbolConfiguration = .init(pointSize: font.pointSize, weight: .regular)
        leading.contentTintColor = .secondaryLabelColor
        leading.refusesFirstResponder = true
        leading.target = self
        leading.action = #selector(backClicked)
        leading.setContentHuggingPriority(.required, for: .horizontal)
        setScope(title: nil, icon: nil)

        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.usesSingleLineMode = true
        field.cell?.isScrollable = true
        field.font = font
        field.setAccessibilityLabel(String(localized: "Search"))
        queryWidth.priority = .defaultHigh // yields to the bar's width before overflowing
        NotificationCenter.default.addObserver(self, selector: #selector(queryChanged), name: NSControl.textDidChangeNotification, object: field)

        argumentIcon.imageScaling = .scaleProportionallyUpOrDown
        argumentIcon.setAccessibilityElement(false)
        argumentIcon.isHidden = true
        NSLayoutConstraint.activate([
            argumentIcon.widthAnchor.constraint(equalToConstant: iconSize * 3 / 4),
            argumentIcon.heightAnchor.constraint(equalToConstant: iconSize * 3 / 4),
        ])
        spacer.setContentHuggingPriority(.init(1), for: .horizontal)
        spacer.isHidden = true

        orientation = .horizontal
        alignment = .centerY
        // Below the window's size priority (500): the bar fills the window
        // instead of pulling it in to fit the text.
        setHuggingPriority(.defaultLow, for: .horizontal)
        edgeInsets = NSEdgeInsets(top: 0, left: style.paddingX, bottom: 0, right: style.paddingX)
        for view in [leading, token, field, argumentIcon, spacer] { addArrangedSubview(view) }
        setPlaceholder(nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    public var text: String {
        get { field.stringValue }
        set {
            field.stringValue = newValue
            fitQuery()
        }
    }

    /// Inside a view (`title` set) the leading symbol is a ‹ back button and a
    /// token shows the view's icon and name; at the root, the search symbol
    /// (inert) and no token.
    public func setScope(title: String?, icon: NSImage?) {
        let scoped = title != nil
        isScoped = scoped
        token.show(title: title ?? "", icon: icon)
        token.isHidden = !scoped
        let name = scoped ? "chevron.backward" : searchSymbol
        leading.image = NSImage(systemSymbolName: name, accessibilityDescription: scoped ? String(localized: "Back") : nil)
        leading.toolTip = scoped ? String(localized: "Back") : nil
        leading.setAccessibilityElement(scoped)
    }

    @objc private func backClicked() {
        if isScoped { onBack?() }
    }

    /// Shows `text` as the placeholder, or the configured one with `nil`.
    public func setPlaceholder(_ text: String?) {
        field.placeholderString = text ?? placeholder
        fitQuery()
    }

    // MARK: - Arguments

    /// The selected row's arguments; empty hides them. Values are kept while
    /// the same inputs are shown again, so re-selecting doesn't clear them.
    public func showArguments(_ inputs: [ArgumentInput], icon: NSImage?) {
        if argumentIcon.image !== icon { argumentIcon.image = icon }
        argumentIcon.isHidden = inputs.isEmpty || icon == nil
        guard inputs != pills.map(\.input) else { return }
        let refocus = pills.contains { window?.firstResponder === $0.control.currentEditorOrSelf }
        pills.forEach { $0.removeFromSuperview() }
        pills = inputs.map { ArgumentPill($0, font: font) }
        for (offset, pill) in pills.enumerated() {
            insertArrangedSubview(pill, at: arrangedSubviews.count - 1) // before the spacer
            (pill.control as? NSTextField)?.delegate = self
            pill.control.tag = offset
        }
        // ⇥ from a pop-up (no field delegate) follows the key view loop.
        for (pill, next) in zip(pills, pills.dropFirst()) { pill.control.nextKeyView = next.control }
        spacer.isHidden = pills.isEmpty
        queryWidth.isActive = !pills.isEmpty
        fitQuery()
        if refocus { focusQuery() }
    }

    /// The pills' values, in order; choices give their `value`.
    public var argumentValues: [String] { pills.map(\.value) }

    public var hasArguments: Bool { !pills.isEmpty }

    /// Moves focus to the first argument (⇥ from the query). False if none.
    @discardableResult
    public func focusArguments() -> Bool {
        guard let first = pills.first else { return false }
        return window?.makeFirstResponder(first.control) ?? false
    }

    /// Focuses the first required argument that is still empty; false if
    /// every required argument has a value.
    public func focusMissingArgument() -> Bool {
        guard let missing = pills.first(where: \.isMissing) else { return false }
        window?.makeFirstResponder(missing.control)
        return true
    }

    public func focusQuery() {
        window?.makeFirstResponder(field)
        field.currentEditor()?.moveToEndOfDocument(nil)
    }

    @objc private func queryChanged() { fitQuery() }

    /// With arguments the query hugs its text so the pills follow it;
    /// without, it fills the bar.
    private func fitQuery() {
        guard queryWidth.isActive else { return }
        let text = field.stringValue.isEmpty ? field.placeholderString ?? "" : field.stringValue
        let constant = ceil((text as NSString).size(withAttributes: [.font: font]).width) + font.pointSize / 2
        if queryWidth.constant != constant { queryWidth.constant = constant }
    }
}

extension SearchField: NSTextFieldDelegate {
    public func controlTextDidChange(_ notification: Notification) {
        (notification.object as? NSControl).flatMap { pill(for: $0) }?.fit()
    }

    /// Keys inside a pill: ⇥ / ⇧⇥ walk the pills (⇧⇥ from the first returns
    /// to the query), ↩ submits, esc returns to the query.
    public func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
        let index = control.tag
        switch selector {
        case #selector(NSResponder.insertTab(_:)):
            if pills.indices.contains(index + 1) { window?.makeFirstResponder(pills[index + 1].control) }
        case #selector(NSResponder.insertBacktab(_:)):
            if index > 0 { window?.makeFirstResponder(pills[index - 1].control) } else { focusQuery() }
        case #selector(NSResponder.insertNewline(_:)):
            onSubmit?()
        case #selector(NSResponder.cancelOperation(_:)):
            focusQuery()
        case #selector(NSResponder.deleteBackward(_:)) where control.stringValue.isEmpty:
            if index > 0 { window?.makeFirstResponder(pills[index - 1].control) } else { focusQuery() }
        default:
            return false
        }
        return true
    }

    private func pill(for control: NSControl) -> ArgumentPill? {
        pills.first { $0.control === control }
    }
}

private extension NSControl {
    /// A focused text field's first responder is its field editor.
    var currentEditorOrSelf: NSResponder { currentEditor() ?? self }
}

/// The current view's icon and name on a rounded system fill, like
/// Spotlight's scope tokens ("iCloud Drive").
private final class ScopeToken: NSView {
    private let icon = NSImageView()
    private let label = NSTextField(labelWithString: "")

    init(font: NSFont) {
        super.init(frame: .zero)
        label.font = font
        icon.imageScaling = .scaleProportionallyUpOrDown
        let side = font.pointSize * 0.85
        let stack = NSStackView(views: [icon, label])
        stack.spacing = font.pointSize / 4
        stack.edgeInsets = NSEdgeInsets(top: font.pointSize / 8, left: font.pointSize / 3, bottom: font.pointSize / 8, right: font.pointSize / 2)
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            icon.widthAnchor.constraint(equalToConstant: side),
            icon.heightAnchor.constraint(equalToConstant: side),
            stack.leadingAnchor.constraint(equalTo: leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor),
            stack.topAnchor.constraint(equalTo: topAnchor),
            stack.bottomAnchor.constraint(equalTo: bottomAnchor),
        ])
        setContentHuggingPriority(.required, for: .horizontal)
        setContentCompressionResistancePriority(.required, for: .horizontal)
        wantsLayer = true
        setAccessibilityRole(.staticText)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    func show(title: String, icon image: NSImage?) {
        label.stringValue = title
        icon.image = image
        icon.isHidden = image == nil
        setAccessibilityLabel(title)
    }

    override var wantsUpdateLayer: Bool { true }

    override func updateLayer() {
        layer?.cornerRadius = bounds.height / 4
        layer?.cornerCurve = .continuous
        layer?.backgroundColor = NSColor.quaternarySystemFill.cgColor
    }

    override func setFrameSize(_ newSize: NSSize) {
        let resized = newSize.height != frame.height
        super.setFrameSize(newSize)
        if resized { needsDisplay = true }
    }
}
