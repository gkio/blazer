import AppKit

/// The result list: a stock inset table. AppKit draws the rounded selection;
/// the search field keeps first responder, so it is the quiet, unemphasized
/// selection Spotlight uses. One flat ranked list, as in Spotlight; rows are
/// built only when the table displays them.
public final class ResultList: NSObject, ResultCollection {
    public let scrollView = NSScrollView()
    /// Selection moved to this row (nil: nothing selected).
    public var onSelectionChanged: ((Int?) -> Void)?
    /// A row was clicked.
    public var onActivate: ((Int) -> Void)?
    /// A row was right-clicked; return the menu to show for it.
    public var menuForRow: ((Int) -> NSMenu?)?

    private let table = PointerTable()
    private let style: LauncherStyle
    private var source: ResultListSource?
    private var count = 0

    public init(style: LauncherStyle) {
        self.style = style
        super.init()

        table.addTableColumn(NSTableColumn(identifier: .init("main")))
        table.headerView = nil
        table.style = .inset
        table.rowSizeStyle = .custom
        table.backgroundColor = .clear
        table.columnAutoresizingStyle = .uniformColumnAutoresizingStyle
        table.refusesFirstResponder = true
        table.dataSource = self
        table.delegate = self
        table.target = self
        table.action = #selector(clicked) // one click opens, as in Spotlight
        table.menuProvider = { [weak self] row in self?.menuForRow?(row) }
        table.setAccessibilityLabel(String(localized: "Results"))

        scrollView.documentView = table
        scrollView.drawsBackground = false
        scrollView.autohidesScrollers = true
        useOverlayScroller()
        // AppKit resets scroll views to the user's preferred style when it changes.
        NotificationCenter.default.addObserver(self, selector: #selector(useOverlayScroller), name: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil)
    }

    public var selectedIndex: Int? { table.selectedRow >= 0 ? table.selectedRow : nil }
    public var isEmpty: Bool { count == 0 }
    /// One-line rows with smaller icons and no ⌘-number chips, for the
    /// narrow list beside a preview.
    public var isCompact = false {
        didSet { if isCompact != oldValue { table.reloadData() } }
    }
    public var rowStep: Int { 1 }
    public var movesHorizontally: Bool { false }

    /// Replaces the content and selects the first row.
    public func show(_ source: ResultListSource) {
        self.source = source
        count = source.count
        table.reloadData()
        select(count == 0 ? nil : 0)
    }

    /// Rows that show "⌘1"…"⌘9" and open with that shortcut.
    public static let numberedRows = 9

    /// Selects `row` if it exists (⌘-number shortcuts).
    public func select(row: Int) -> Bool {
        guard row >= 0, row < count else { return false }
        select(row)
        return true
    }

    /// Moves the selection by `delta`, clamped at the ends.
    public func moveSelection(by delta: Int) {
        guard count > 0 else { return }
        select(min(max(table.selectedRow + delta, 0), count - 1))
    }

    /// Height that shows every row, up to `limit` rows. Row rects already
    /// include the inset style's padding; mirror the top padding below.
    public func contentHeight(limit: Int) -> CGFloat {
        let scrolls = count > limit // a scroller only when there is more to see
        if scrollView.hasVerticalScroller != scrolls { scrollView.hasVerticalScroller = scrolls }
        guard count > 0 else { return 0 }
        let last = table.rect(ofRow: min(count, limit) - 1)
        return last.maxY + table.rect(ofRow: 0).minY
    }

    public func redrawRows() {
        let visible = table.rows(in: table.visibleRect)
        guard visible.length > 0 else { return }
        table.reloadData(forRowIndexes: IndexSet(integersIn: visible.location..<NSMaxRange(visible)), columnIndexes: [0])
    }

    /// Frame of the selected row in `view`'s coordinates (anchors menus).
    public func selectedRowRect(in view: NSView) -> NSRect? {
        guard table.selectedRow >= 0 else { return nil }
        return table.convert(table.rect(ofRow: table.selectedRow), to: view)
    }

    private func select(_ row: Int?) {
        guard let row else {
            table.deselectAll(nil)
            return
        }
        table.selectRowIndexes([row], byExtendingSelection: false)
        table.scrollRowToVisible(row)
    }

    /// Overlay scrollers: hidden until the list scrolls, then they fade out,
    /// as in Spotlight, whatever the "Show scroll bars" setting.
    @objc private func useOverlayScroller() {
        scrollView.scrollerStyle = .overlay
    }

    @objc private func clicked() {
        if table.clickedRow >= 0 { onActivate?(table.clickedRow) }
    }
}

extension ResultList: NSTableViewDataSource, NSTableViewDelegate {
    public func numberOfRows(in tableView: NSTableView) -> Int { count }

    public func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
        if source?.layout(at: row) == .answer { return style.answerRowHeight }
        if isCompact { return style.compactRowHeight }
        return source?.hasSubtitle(at: row) == true ? style.subtitleRowHeight : style.rowHeight
    }

    /// Answer rows stay selectable (↩ copies) but draw no highlight.
    public func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? {
        guard source?.layout(at: row) == .answer else { return nil } // nil: the stock row view
        let id = NSUserInterfaceItemIdentifier("answerRow")
        let rowView = tableView.makeView(withIdentifier: id, owner: nil) as? UnhighlightedRowView ?? UnhighlightedRowView()
        rowView.identifier = id
        return rowView
    }

    public func tableViewSelectionDidChange(_ notification: Notification) {
        // Visible rows only; a row scrolled in later gets its state in viewFor.
        table.enumerateAvailableRowViews { rowView, row in
            (rowView.view(atColumn: 0) as? ResultCell)?.isSelected = row == table.selectedRow
        }
        onSelectionChanged?(selectedIndex)
    }

    public func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        guard let model = source?.row(at: row) else { return nil }
        if source?.layout(at: row) == .answer {
            let id = NSUserInterfaceItemIdentifier("answer")
            let cell = tableView.makeView(withIdentifier: id, owner: nil) as? AnswerCell ?? AnswerCell(style: style)
            cell.identifier = id
            cell.configure(model)
            return cell
        }
        let id = NSUserInterfaceItemIdentifier("result")
        let cell = tableView.makeView(withIdentifier: id, owner: nil) as? ResultCell ?? ResultCell(style: style)
        cell.identifier = id
        cell.configure(model, number: !isCompact && row < Self.numberedRows ? row + 1 : nil, compact: isCompact)
        cell.isSelected = row == tableView.selectedRow
        return cell
    }
}

/// The pointer drives the selection as in Spotlight: moving over a row
/// selects it, and right-click asks for that row's menu.
private final class PointerTable: NSTableView {
    var menuProvider: ((Int) -> NSMenu?)?

    override init(frame: NSRect) {
        super.init(frame: frame)
        // `.activeAlways`: the launcher never makes Blazer the active app.
        // Only real pointer movement selects, so rows scrolling under a
        // resting pointer leave the keyboard's selection alone.
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseMoved, .activeAlways, .inVisibleRect], owner: self))
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override func mouseMoved(with event: NSEvent) {
        let row = row(at: convert(event.locationInWindow, from: nil))
        if row >= 0, row != selectedRow { selectRowIndexes([row], byExtendingSelection: false) }
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        let row = row(at: convert(event.locationInWindow, from: nil))
        guard row >= 0, let menu = menuProvider?(row) else { return nil }
        selectRowIndexes([row], byExtendingSelection: false)
        return menu
    }
}

/// A row that stays selectable but draws no selection.
private final class UnhighlightedRowView: NSTableRowView {
    override func drawSelection(in dirtyRect: NSRect) {}
}

/// An answer, centered: the expression small above the figure.
private final class AnswerCell: NSTableCellView {
    private let expression = NSTextField(labelWithString: "")
    private let answer = NSTextField(labelWithString: "")

    init(style: LauncherStyle) {
        super.init(frame: .zero)
        textField = answer
        expression.font = style.titleFont
        expression.textColor = .secondaryLabelColor
        answer.font = style.answerFont
        answer.isSelectable = true
        for label in [expression, answer] {
            label.alignment = .center
            label.lineBreakMode = .byTruncatingMiddle
        }
        let stack = NSStackView(views: [expression, answer])
        stack.orientation = .vertical
        stack.spacing = 2
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.centerXAnchor.constraint(equalTo: centerXAnchor),
            stack.centerYAnchor.constraint(equalTo: centerYAnchor),
            stack.widthAnchor.constraint(lessThanOrEqualTo: widthAnchor),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    func configure(_ model: ResultRow) {
        expression.stringValue = model.subtitle.map { "\($0) =" } ?? ""
        expression.isHidden = model.subtitle == nil
        answer.stringValue = model.title
        setAccessibilityLabel([model.subtitle, model.title].compactMap(\.self).joined(separator: " = "))
    }
}

/// icon · title / subtitle ········ accessories · selection symbol
private final class ResultCell: NSTableCellView {
    private let icon = NSImageView()
    private let title = NSTextField(labelWithString: "")
    private let subtitle = NSTextField(labelWithString: "")
    private let accessories = NSStackView()
    private let shortcut: Keycap
    private let selectedIndicator = NSImageView()
    private let style: LauncherStyle
    private var shownAccessories: [RowAccessory] = []
    private lazy var iconSide = icon.widthAnchor.constraint(equalToConstant: style.iconSize)

    var isSelected = false {
        didSet { selectedIndicator.isHidden = !isSelected || selectedIndicator.image == nil }
    }

    init(style: LauncherStyle) {
        self.style = style
        shortcut = Keycap("", font: style.accessoryFont)
        super.init(frame: .zero)
        imageView = icon
        textField = title

        icon.symbolConfiguration = .init(pointSize: style.iconSize * 0.6, weight: .regular)
        icon.contentTintColor = .secondaryLabelColor // applies to symbols (template images) only
        title.font = style.titleFont
        subtitle.font = style.subtitleFont
        subtitle.textColor = .secondaryLabelColor
        for label in [title, subtitle] {
            label.lineBreakMode = .byTruncatingTail
            label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        }
        selectedIndicator.image = style.selectionSymbol.flatMap { NSImage(systemSymbolName: $0, accessibilityDescription: nil) }
        selectedIndicator.contentTintColor = .secondaryLabelColor
        selectedIndicator.isHidden = true
        shortcut.setContentHuggingPriority(.required, for: .horizontal)
        // Every number chip as wide as the widest, so they line up in a column.
        let widest = ("⌘8" as NSString).size(withAttributes: [.font: style.accessoryFont]).width
        shortcut.widthAnchor.constraint(greaterThanOrEqualToConstant: ceil(widest) + style.accessoryFont.pointSize).isActive = true

        let text = NSStackView(views: [title, subtitle])
        text.orientation = .vertical
        text.alignment = .leading
        text.spacing = 0
        let row = NSStackView(views: [icon, text, NSView(), accessories, shortcut, selectedIndicator])
        row.orientation = .horizontal
        row.alignment = .centerY
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            iconSide,
            icon.heightAnchor.constraint(equalTo: icon.widthAnchor),
            row.leadingAnchor.constraint(equalTo: leadingAnchor),
            row.trailingAnchor.constraint(equalTo: trailingAnchor),
            row.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    /// `number`: the row's ⌘-number shortcut, shown at the trailing edge.
    func configure(_ model: ResultRow, number: Int?, compact: Bool) {
        iconSide.constant = compact ? (style.iconSize * 0.75).rounded() : style.iconSize
        // App and file icons fill the box; symbols keep their natural size.
        icon.imageScaling = model.icon?.isTemplate == true ? .scaleNone : .scaleProportionallyUpOrDown
        shortcut.text = number.map { "⌘\($0)" } ?? ""
        shortcut.isHidden = number == nil
        icon.image = model.icon
        title.stringValue = model.title
        subtitle.stringValue = model.subtitle ?? ""
        subtitle.isHidden = compact || model.subtitle == nil
        if model.accessories != shownAccessories { // reused cells keep their chips when unchanged
            shownAccessories = model.accessories
            accessories.setViews(model.accessories.map(makeAccessory), in: .trailing)
        }
        setAccessibilityLabel([model.title, model.subtitle, model.kind].compactMap(\.self).joined(separator: ", "))
    }

    private func makeAccessory(_ accessory: RowAccessory) -> NSView {
        switch accessory {
        case let .text(text):
            let label = NSTextField(labelWithString: text)
            label.font = style.accessoryFont
            label.textColor = .secondaryLabelColor
            return label
        case let .keycap(text):
            return Keycap(text, font: style.accessoryFont)
        }
    }
}
