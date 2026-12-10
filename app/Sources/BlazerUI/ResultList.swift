import AppKit

/// The result list: a stock inset table. AppKit draws the rounded selection;
/// the search field keeps first responder, so it is the quiet, unemphasized
/// selection Spotlight uses. One flat ranked list, as in Spotlight; rows are
/// built only when the table displays them.
public final class ResultList: NSObject, ResultCollection {
    public let scrollView: NSScrollView = OverlayScrollView()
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
    }

    public var selectedIndex: Int? { table.selectedRow >= 0 ? table.selectedRow : nil }
    public var isEmpty: Bool { count == 0 }
    /// One-line rows with smaller icons and no ⌘-number chips, for the
    /// narrow list beside a preview. Takes effect at the next `show`.
    public var isCompact = false
    public var rowStep: Int { 1 }
    public var movesHorizontally: Bool { false }

    /// Replaces the content and selects the first row.
    ///
    /// Every keystroke lands here, so the table keeps its row views: only
    /// the rows past the shorter of the old and new lists are inserted or
    /// removed, and the cells on screen are filled again in place.
    /// `reloadData` would take every visible row out of the window and put
    /// it back, recomputing the key view loop with a layout pass per row.
    public func show(_ source: ResultListSource) {
        let previous = count
        self.source = source
        count = source.count
        // A scroller only when there is more to see. A list beside a preview
        // always has the full height, so it may scroll whatever it holds.
        scrollView.hasVerticalScroller = isCompact || count > style.maxVisibleRows
        if previous == 0 || count == 0 {
            table.reloadData()
        } else {
            replaceRows(from: previous)
        }
        select(count == 0 ? nil : 0)
    }

    private func replaceRows(from previous: Int) {
        // Row changes and new heights take effect at once, never animated.
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0
            context.allowsImplicitAnimation = false
            table.beginUpdates()
            if count < previous {
                table.removeRows(at: IndexSet(integersIn: count..<previous), withAnimation: [])
            } else if count > previous {
                table.insertRows(at: IndexSet(integersIn: previous..<count), withAnimation: [])
            }
            table.endUpdates()
            table.noteHeightOfRows(withIndexesChanged: IndexSet(integersIn: 0..<count))
        }
        refillVisibleRows()
    }

    /// Fills the cells on screen from the source again. A row whose kind
    /// changed (an answer where a result was) gets a new cell.
    private func refillVisibleRows() {
        var rebuild = IndexSet()
        table.enumerateAvailableRowViews { rowView, row in
            guard let model = source?.row(at: row) else { return }
            let isAnswer = source?.layout(at: row) == .answer
            (rowView as? ResultRowView)?.drawsSelection = !isAnswer
            switch rowView.view(atColumn: 0) {
            case let cell as ResultCell where !isAnswer:
                configure(cell, model, row: row)
            case let cell as AnswerCell where isAnswer:
                cell.configure(model)
            default:
                rebuild.insert(row)
            }
        }
        if !rebuild.isEmpty { table.reloadData(forRowIndexes: rebuild, columnIndexes: [0]) }
    }

    private func configure(_ cell: ResultCell, _ model: ResultRow, row: Int) {
        cell.configure(model, number: !isCompact && row < Self.numberedRows ? row + 1 : nil, compact: isCompact)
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
        guard count > 0 else { return 0 }
        let last = table.rect(ofRow: min(count, limit) - 1)
        return last.maxY + table.rect(ofRow: 0).minY
    }

    public func redrawRows() {
        refillVisibleRows()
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

    public func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? {
        let id = NSUserInterfaceItemIdentifier("row")
        let rowView = tableView.makeView(withIdentifier: id, owner: nil) as? ResultRowView ?? ResultRowView()
        rowView.identifier = id
        // Answer rows stay selectable (↩ copies) but draw no highlight.
        rowView.drawsSelection = source?.layout(at: row) != .answer
        return rowView
    }

    public func tableViewSelectionDidChange(_ notification: Notification) {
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
        configure(cell, model, row: row)
        // Set before the cell joins the row, so its first layout includes
        // the selection symbol; the row view tells it of later changes.
        cell.isSelected = tableView.isRowSelected(row)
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

/// The stock row (AppKit draws the inset selection) that tells its cell
/// when the selection moves to or from it.
private final class ResultRowView: NSTableRowView {
    var drawsSelection = true {
        didSet { if drawsSelection != oldValue { needsDisplay = true } }
    }

    override var isSelected: Bool {
        didSet { showSelection() }
    }

    override func drawSelection(in dirtyRect: NSRect) {
        if drawsSelection { super.drawSelection(in: dirtyRect) }
    }

    /// Through `subviews`: `view(atColumn:)` throws while the table is
    /// still preparing the row, which is when it first sets `isSelected`.
    private func showSelection() {
        for case let cell as ResultCell in subviews { cell.isSelected = isSelected }
    }
}

// Cells lay out their subviews with frames, not constraints: a reload
// moves every visible cell out of the window and back, and with constraints
// each move re-registers them all with the window's layout engine, which
// was most of a keystroke's cost. The geometry is the stack layout these
// cells used: items centered on the row, 8 pt apart, edges on pixels.

/// Places `view` so its alignment rect (the box layout measures, without
/// a label's padding) is `rect`, on whole pixels.
private func place(_ view: NSView, alignmentRect rect: NSRect, in container: NSView) {
    view.frame = container.backingAlignedRect(view.frame(forAlignmentRect: rect), options: .alignAllEdgesNearest)
}

/// An answer, centered: the expression small above the figure.
private final class AnswerCell: NSTableCellView {
    private let expression = NSTextField(labelWithString: "")
    private let answer = NSTextField(labelWithString: "")
    private let spacing: CGFloat = 2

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
            addSubview(label)
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    func configure(_ model: ResultRow) {
        let expressionText = model.subtitle.map { "\($0) =" } ?? ""
        if expression.stringValue != expressionText { expression.stringValue = expressionText }
        expression.isHidden = model.subtitle == nil
        if answer.stringValue != model.title { answer.stringValue = model.title }
        setAccessibilityLabel([model.subtitle, model.title].compactMap(\.self).joined(separator: " = "))
        needsLayout = true
    }

    override func layout() {
        super.layout()
        let lines = [expression, answer].filter { !$0.isHidden }
        let sizes = lines.map { label in
            let size = label.intrinsicContentSize
            return NSSize(width: min(size.width, bounds.width), height: size.height)
        }
        let height = sizes.map(\.height).reduce(0, +) + spacing * CGFloat(max(lines.count - 1, 0))
        var top = (bounds.height - height) / 2 // from the top edge
        for (label, size) in zip(lines, sizes) {
            let y = isFlipped ? top : bounds.height - top - size.height
            place(label, alignmentRect: NSRect(x: (bounds.width - size.width) / 2, y: y, width: size.width, height: size.height), in: self)
            top += size.height + spacing
        }
    }
}

/// icon · title / subtitle ········ accessories · ⌘-number · selection symbol
private final class ResultCell: NSTableCellView {
    private let icon = NSImageView()
    private let title = NSTextField(labelWithString: "")
    private let subtitle = NSTextField(labelWithString: "")
    private var accessories: [NSView] = []
    private let shortcut: Keycap
    private let selectedIndicator = NSImageView()
    private let style: LauncherStyle
    private let spacing: CGFloat = 8
    private var shownAccessories: [RowAccessory] = []
    private var iconSide: CGFloat

    /// Shows the selection symbol, if any; the trailing items move to make
    /// room for it.
    var isSelected = false {
        didSet {
            let hidden = !isSelected || selectedIndicator.image == nil
            guard hidden != selectedIndicator.isHidden else { return }
            selectedIndicator.isHidden = hidden
            needsLayout = true
        }
    }

    init(style: LauncherStyle) {
        self.style = style
        iconSide = style.iconSize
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
        }
        selectedIndicator.image = style.selectionSymbol.flatMap { NSImage(systemSymbolName: $0, accessibilityDescription: nil) }
        selectedIndicator.contentTintColor = .secondaryLabelColor
        selectedIndicator.isHidden = true
        // Every number chip as wide as the widest, so they line up in a column.
        let widest = ("⌘8" as NSString).size(withAttributes: [.font: style.accessoryFont]).width
        shortcut.minimumWidth = ceil(widest) + style.accessoryFont.pointSize
        for view in [icon, title, subtitle, shortcut, selectedIndicator] { addSubview(view) }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    /// `number`: the row's ⌘-number shortcut, shown at the trailing edge.
    ///
    /// Only what differs is set: typing mostly narrows the same results, and
    /// setting even an equal image or string redraws it (an app icon is
    /// looked up in the icon store again).
    func configure(_ model: ResultRow, number: Int?, compact: Bool) {
        let side = compact ? (style.iconSize * 0.75).rounded() : style.iconSize
        let subtitleText = model.subtitle ?? ""
        let subtitleHidden = compact || model.subtitle == nil
        let changesLayout = side != iconSide || model.title != title.stringValue || subtitleText != subtitle.stringValue
            || subtitleHidden != subtitle.isHidden || (number == nil) != shortcut.isHidden || model.accessories != shownAccessories
        iconSide = side
        if icon.image !== model.icon {
            // App and file icons fill the box; symbols keep their natural size.
            icon.imageScaling = model.icon?.isTemplate == true ? .scaleNone : .scaleProportionallyUpOrDown
            icon.image = model.icon
        }
        shortcut.text = number.map { "⌘\($0)" } ?? ""
        shortcut.isHidden = number == nil
        if title.stringValue != model.title { title.stringValue = model.title }
        if subtitle.stringValue != subtitleText { subtitle.stringValue = subtitleText }
        subtitle.isHidden = subtitleHidden
        if model.accessories != shownAccessories { // reused cells keep their chips when unchanged
            shownAccessories = model.accessories
            accessories.forEach { $0.removeFromSuperview() }
            accessories = model.accessories.map(makeAccessory)
            accessories.forEach(addSubview)
        }
        setAccessibilityLabel([model.title, model.subtitle, model.kind].compactMap(\.self).joined(separator: ", "))
        if changesLayout { needsLayout = true }
    }

    /// Leading: the icon, then the text. Trailing, from the edge: the
    /// selection symbol, the ⌘-number and the accessories. The text takes
    /// what is left, less a gap of two spacings, and truncates past it.
    override func layout() {
        super.layout()
        let midY = bounds.midY
        func centered(_ view: NSView, x: CGFloat, size: NSSize) {
            place(view, alignmentRect: NSRect(x: x, y: midY - size.height / 2, width: size.width, height: size.height), in: self)
        }

        var trailing = bounds.maxX
        for view in [selectedIndicator, shortcut] where !view.isHidden {
            let size = view.intrinsicContentSize
            trailing -= size.width
            centered(view, x: trailing, size: size)
            trailing -= spacing
        }
        // The accessories sit as one group, 8 pt apart, even when empty.
        for view in accessories.reversed() {
            let size = view.intrinsicContentSize
            trailing -= size.width
            centered(view, x: trailing, size: size)
            trailing -= spacing
        }
        if accessories.isEmpty { trailing -= spacing }

        centered(icon, x: bounds.minX, size: NSSize(width: iconSide, height: iconSide))

        let textX = bounds.minX + iconSide + spacing
        let available = max(trailing - spacing - textX, 0)
        let lines = [title, subtitle].filter { !$0.isHidden }
        let sizes = lines.map { label in
            let size = label.intrinsicContentSize
            return NSSize(width: min(size.width, available), height: size.height)
        }
        let height = sizes.map(\.height).reduce(0, +)
        var top = (bounds.height - height) / 2 // from the top edge
        for (label, size) in zip(lines, sizes) {
            let y = isFlipped ? top : bounds.height - top - size.height
            place(label, alignmentRect: NSRect(x: textX, y: y, width: size.width, height: size.height), in: self)
            top += size.height
        }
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
