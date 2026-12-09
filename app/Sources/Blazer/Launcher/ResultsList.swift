import AppKit
import BlazerCore

/// The result list: a stock inset table. AppKit draws the rounded selection;
/// the search field keeps first responder, so it is the quiet, unemphasized
/// selection Spotlight uses. Sections are flattened: Spotlight shows no headers.
final class ResultsList: NSObject {
    let scrollView = NSScrollView()
    var onSelectionChanged: ((Item?) -> Void)?
    var onDoubleClick: ((Item) -> Void)?

    private let table = NSTableView()
    private let theme: Appearance
    private let icons: IconCache
    /// The engine's results; rows are lifted into Swift only when displayed.
    private var results: ResultSet?
    private var lifted: [Int: Item] = [:]
    private var count = 0

    init(theme: Appearance, icons: IconCache) {
        self.theme = theme
        self.icons = icons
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
        table.doubleAction = #selector(doubleClicked)
        table.setAccessibilityLabel(String(localized: "Results"))

        scrollView.documentView = table
        scrollView.drawsBackground = false
        scrollView.hasVerticalScroller = true
        scrollView.autohidesScrollers = true
    }

    var selectedItem: Item? { item(at: table.selectedRow) }
    var isEmpty: Bool { count == 0 }

    /// Height that shows every row, up to `limit` rows. Row rects already
    /// include the inset style's padding; mirror the top padding below.
    func contentHeight(limit: Int) -> CGFloat {
        scrollView.hasVerticalScroller = count > limit
        guard count > 0 else { return 0 }
        let last = table.rect(ofRow: min(count, limit) - 1)
        return last.maxY + table.rect(ofRow: 0).minY
    }

    func show(_ results: ResultSet) {
        self.results = results
        lifted.removeAll(keepingCapacity: true)
        count = Int(results.count())
        table.reloadData()
        select(count == 0 ? nil : 0)
    }

    /// Moves the selection by `delta`, clamped at the ends.
    func moveSelection(by delta: Int) {
        guard count > 0 else { return }
        select(min(max(table.selectedRow + delta, 0), count - 1))
    }

    /// Frame of the selected row in `view`'s coordinates (anchors the actions menu).
    func selectedRowRect(in view: NSView) -> NSRect? {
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

    private func item(at row: Int) -> Item? {
        guard row >= 0, row < count else { return nil }
        if let item = lifted[row] { return item }
        let item = results?.item(index: UInt32(row))
        lifted[row] = item
        return item
    }

    private func height(ofRow row: Int) -> CGFloat {
        results?.hasSubtitle(index: UInt32(row)) == true ? theme.subtitleRowHeight : theme.rowHeight
    }

    @objc private func doubleClicked() {
        if let item = item(at: table.clickedRow) { onDoubleClick?(item) }
    }
}

extension ResultsList: NSTableViewDataSource, NSTableViewDelegate {
    func numberOfRows(in tableView: NSTableView) -> Int { count }

    func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
        height(ofRow: row)
    }

    func tableViewSelectionDidChange(_ notification: Notification) {
        for row in 0..<table.numberOfRows {
            (table.view(atColumn: 0, row: row, makeIfNecessary: false) as? ResultCell)?.isSelected = row == table.selectedRow
        }
        onSelectionChanged?(selectedItem)
    }

    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        let id = NSUserInterfaceItemIdentifier("result")
        let cell = tableView.makeView(withIdentifier: id, owner: nil) as? ResultCell ?? ResultCell(theme: theme)
        cell.identifier = id
        guard let item = item(at: row) else { return nil }
        cell.configure(item, icon: icons.image(for: item.icon))
        cell.isSelected = row == tableView.selectedRow
        return cell
    }
}

/// icon · title / subtitle ········ accessories · ▷ (when selected)
private final class ResultCell: NSTableCellView {
    private let icon = NSImageView()
    private let title = NSTextField(labelWithString: "")
    private let subtitle = NSTextField(labelWithString: "")
    private let accessories = NSStackView()
    private let selectedIndicator = NSImageView()
    private let theme: Appearance

    var isSelected = false {
        didSet { selectedIndicator.isHidden = !isSelected }
    }

    init(theme: Appearance) {
        self.theme = theme
        super.init(frame: .zero)
        imageView = icon
        textField = title

        icon.imageScaling = .scaleProportionallyUpOrDown
        title.font = Typography.font(theme.titleTextStyle)
        subtitle.font = Typography.font(theme.subtitleTextStyle)
        subtitle.textColor = .secondaryLabelColor
        for label in [title, subtitle] {
            label.lineBreakMode = .byTruncatingTail
            label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        }
        selectedIndicator.image = NSImage(systemSymbolName: theme.selectedSymbol, accessibilityDescription: nil)
        selectedIndicator.contentTintColor = .secondaryLabelColor
        selectedIndicator.isHidden = true

        let text = NSStackView(views: [title, subtitle])
        text.orientation = .vertical
        text.alignment = .leading
        text.spacing = 0
        let row = NSStackView(views: [icon, text, NSView(), accessories, selectedIndicator])
        row.orientation = .horizontal
        row.alignment = .centerY
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            icon.widthAnchor.constraint(equalToConstant: theme.rowIconSize),
            icon.heightAnchor.constraint(equalToConstant: theme.rowIconSize),
            row.leadingAnchor.constraint(equalTo: leadingAnchor),
            row.trailingAnchor.constraint(equalTo: trailingAnchor),
            row.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    func configure(_ item: Item, icon image: NSImage?) {
        icon.image = image
        title.stringValue = item.title
        subtitle.stringValue = item.subtitle ?? ""
        subtitle.isHidden = item.subtitle == nil
        accessories.setViews(item.accessories.map(makeAccessory), in: .trailing)
        setAccessibilityLabel([item.title, item.subtitle, item.kind].compactMap(\.self).joined(separator: ", "))
    }

    private func makeAccessory(_ accessory: Accessory) -> NSView {
        switch accessory {
        case let .text(text), let .tag(text):
            let label = NSTextField(labelWithString: text)
            label.font = Typography.font(theme.accessoryTextStyle)
            label.textColor = .secondaryLabelColor
            return label
        case let .hotkey(shortcut):
            let glyphs = KeyGlyphs.keycaps(for: shortcut, hyperGlyph: theme.hyperGlyph)
            return Keycap(glyphs.joined(), font: Typography.font(theme.accessoryTextStyle))
        }
    }
}
