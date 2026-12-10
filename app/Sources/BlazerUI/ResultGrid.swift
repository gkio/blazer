import AppKit

/// Results as a grid of large icons (emoji, symbols): a stock collection view
/// of square tiles, eight across the launcher. The title shows as a
/// tooltip and is read by VoiceOver. Same contract as `ResultList`.
public final class ResultGrid: NSObject, ResultCollection {
    public let scrollView: NSScrollView = OverlayScrollView()
    public var onSelectionChanged: ((Int?) -> Void)?
    public var onActivate: ((Int) -> Void)?
    public var menuForRow: ((Int) -> NSMenu?)?

    private let collection = PointerCollectionView()
    private let layout = NSCollectionViewFlowLayout()
    private let style: LauncherStyle
    private var source: ResultListSource?
    private var count = 0
    private var sections: [ResultSection] = []
    /// One section needs no title.
    private var showsHeaders: Bool { sections.count > 1 }

    public init(style: LauncherStyle) {
        self.style = style
        super.init()
        layout.minimumInteritemSpacing = gap
        layout.minimumLineSpacing = gap
        layout.sectionInset = NSEdgeInsets(top: inset, left: inset, bottom: inset, right: inset)
        collection.collectionViewLayout = layout
        collection.backgroundColors = [.clear]
        collection.isSelectable = true
        collection.register(GridCell.self, forItemWithIdentifier: GridCell.id)
        collection.register(GridHeader.self, forSupplementaryViewOfKind: NSCollectionView.elementKindSectionHeader, withIdentifier: GridHeader.id)
        collection.dataSource = self
        collection.delegate = self
        collection.onHover = { [weak self] path in self.map { $0.select($0.row(at: path)) } }
        collection.onClick = { [weak self] path in self.map { $0.onActivate?($0.row(at: path)) } }
        collection.menuProvider = { [weak self] path in
            guard let self else { return nil }
            let index = row(at: path)
            select(index)
            return menuForRow?(index)
        }
        collection.setAccessibilityLabel(String(localized: "Results"))

        scrollView.documentView = collection
        scrollView.hasVerticalScroller = true
    }

    private var inset: CGFloat { style.paddingX / 2 }
    private var gap: CGFloat { style.paddingX / 2 }
    /// The collection's laid-out width, less insets. Tiles are sized from
    /// it during layout, so they fill each row exactly.
    private var available: CGFloat {
        let width = collection.bounds.width
        return (width > 0 ? width : style.width) - 2 * inset
    }

    /// As many tiles of about 1.3 list rows as fit: eight across the launcher.
    public var columns: Int {
        max(Int((available + gap) / (style.rowHeight * 1.3 + gap)), 1)
    }

    /// Tiles fill the width exactly.
    private var side: CGFloat {
        ((available - gap * CGFloat(columns - 1)) / CGFloat(columns)).rounded(.down)
    }

    public var selectedIndex: Int? { collection.selectionIndexPaths.first.map(row(at:)) }
    public var isEmpty: Bool { count == 0 }
    public var rowStep: Int { columns }
    public var movesHorizontally: Bool { true }

    public func show(_ source: ResultListSource) {
        self.source = source
        count = source.count
        sections = source.sections.filter { !$0.rows.isEmpty }
        collection.reloadData()
        select(count == 0 ? nil : 0)
    }

    public func moveSelection(by delta: Int) {
        guard count > 0 else { return }
        let index = selectedIndex ?? 0
        let target = abs(delta) == columns ? Self.vertical(from: index, down: delta > 0, columns: columns, sections: sections) : nil
        select(target ?? min(max(index + delta, 0), count - 1))
    }

    /// The tile above or below `index`. Every section starts a new row and
    /// may end in a short one, so the tile isn't always `columns` away: the
    /// column is kept, or the row's last tile taken. Nil at either end.
    static func vertical(from index: Int, down: Bool, columns: Int, sections: [ResultSection]) -> Int? {
        guard let at = sections.firstIndex(where: { $0.rows.contains(index) }) else { return nil }
        let rows = sections[at].rows
        let (line, column) = (index - rows.lowerBound).quotientAndRemainder(dividingBy: columns)
        let lastLine = (rows.count - 1) / columns
        if down ? line < lastLine : line > 0 {
            return min(index + (down ? columns : -columns), rows.upperBound - 1)
        }
        let next = down ? at + 1 : at - 1
        guard sections.indices.contains(next) else { return nil }
        let target = sections[next].rows
        let start = down ? 0 : (target.count - 1) / columns * columns
        return min(target.lowerBound + start + column, target.upperBound - 1)
    }

    public func select(row: Int) -> Bool {
        guard row >= 0, row < count else { return false }
        select(row)
        return true
    }

    public func contentHeight(limit: Int) -> CGFloat {
        // `limit` counts list rows: show as many tile rows as fit that height.
        let rows = min((count + columns - 1) / columns, max(Int(CGFloat(limit) * style.rowHeight / (side + gap)), 1))
        return CGFloat(rows) * side + CGFloat(max(rows - 1, 0)) * gap + 2 * inset
    }

    public func redrawRows() {
        collection.reloadItems(at: collection.indexPathsForVisibleItems())
    }

    public func selectedRowRect(in view: NSView) -> NSRect? {
        guard let index = selectedIndex, let path = path(of: index), let item = collection.item(at: path) else { return nil }
        return item.view.convert(item.view.bounds, to: view)
    }

    private func select(_ index: Int?) {
        let path = index.flatMap(path(of:))
        let paths = Set([path].compactMap(\.self))
        guard paths != collection.selectionIndexPaths else { return }
        collection.selectionIndexPaths = paths
        if !paths.isEmpty { collection.scrollToItems(at: paths, scrollPosition: .nearestHorizontalEdge) }
        // A section's first row brings its title into view.
        if showsHeaders, let path, path.item < columns,
           let header = layout.layoutAttributesForSupplementaryView(ofKind: NSCollectionView.elementKindSectionHeader, at: IndexPath(item: 0, section: path.section)) {
            collection.scrollToVisible(header.frame)
        }
        onSelectionChanged?(index)
    }

    // Rows are numbered through all sections; the collection counts per section.

    private func path(of row: Int) -> IndexPath? {
        sections.firstIndex { $0.rows.contains(row) }.map { IndexPath(item: row - sections[$0].rows.lowerBound, section: $0) }
    }

    private func row(at path: IndexPath) -> Int { sections[path.section].rows.lowerBound + path.item }
}

extension ResultGrid: NSCollectionViewDataSource, NSCollectionViewDelegateFlowLayout {
    public func collectionView(_ collectionView: NSCollectionView, layout: NSCollectionViewLayout, sizeForItemAt indexPath: IndexPath) -> NSSize {
        NSSize(width: side, height: side)
    }

    public func collectionView(_ collectionView: NSCollectionView, numberOfItemsInSection section: Int) -> Int { sections[section].rows.count }

    public func numberOfSections(in collectionView: NSCollectionView) -> Int { sections.count }

    public func collectionView(_ collectionView: NSCollectionView, layout: NSCollectionViewLayout, referenceSizeForHeaderInSection section: Int) -> NSSize {
        // The title's line and the space above it; the section's inset is below.
        NSSize(width: 0, height: showsHeaders ? style.subtitleFont.boundingRectForFont.height.rounded(.up) + inset : 0)
    }

    public func collectionView(_ collectionView: NSCollectionView, viewForSupplementaryElementOfKind kind: NSCollectionView.SupplementaryElementKind, at indexPath: IndexPath) -> NSView {
        let view = collectionView.makeSupplementaryView(ofKind: kind, withIdentifier: GridHeader.id, for: indexPath)
        (view as? GridHeader)?.configure(sections[indexPath.section].title, font: style.subtitleFont, inset: inset)
        return view
    }

    public func collectionView(_ collectionView: NSCollectionView, itemForRepresentedObjectAt indexPath: IndexPath) -> NSCollectionViewItem {
        let cell = collectionView.makeItem(withIdentifier: GridCell.id, for: indexPath)
        if let cell = cell as? GridCell, let model = source?.row(at: row(at: indexPath)) {
            cell.configure(model, iconSize: (side * 0.55).rounded())
        }
        return cell
    }
}

/// Hover selects and a click activates, as in the list.
private final class PointerCollectionView: NSCollectionView {
    var onHover: ((IndexPath) -> Void)?
    var onClick: ((IndexPath) -> Void)?
    var menuProvider: ((IndexPath) -> NSMenu?)?

    override init(frame: NSRect) {
        super.init(frame: frame)
        // `.activeAlways`: the launcher never makes Blazer the active app.
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseMoved, .activeAlways, .inVisibleRect], owner: self))
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    // The query field keeps focus; keys reach the grid through the container.
    override var acceptsFirstResponder: Bool { false }

    // Tiles are sized from the width: lay out again when it changes.
    override func setFrameSize(_ newSize: NSSize) {
        let resized = newSize.width != frame.width
        super.setFrameSize(newSize)
        if resized { collectionViewLayout?.invalidateLayout() }
    }

    override func mouseMoved(with event: NSEvent) {
        if let path = path(at: event) { onHover?(path) }
    }

    override func mouseDown(with event: NSEvent) {
        if let path = path(at: event) { onClick?(path) }
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        path(at: event).flatMap { menuProvider?($0) }
    }

    private func path(at event: NSEvent) -> IndexPath? {
        indexPathForItem(at: convert(event.locationInWindow, from: nil))
    }
}

/// A section's title, resting on its first row of tiles.
private final class GridHeader: NSView, NSCollectionViewElement {
    static let id = NSUserInterfaceItemIdentifier("gridHeader")
    private let label = NSTextField(labelWithString: "")
    private lazy var leading = label.leadingAnchor.constraint(equalTo: leadingAnchor)

    override init(frame: NSRect) {
        super.init(frame: frame)
        label.textColor = .secondaryLabelColor
        label.translatesAutoresizingMaskIntoConstraints = false
        addSubview(label)
        NSLayoutConstraint.activate([leading, label.bottomAnchor.constraint(equalTo: bottomAnchor)])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    func configure(_ title: String, font: NSFont, inset: CGFloat) {
        label.stringValue = title
        label.font = font
        leading.constant = inset
    }
}

/// One icon, centered, on a rounded tile of the quiet system fill; selected,
/// an accent border over a light accent tint, as Finder and Photos mark a
/// selected item. Colors resolve per appearance and accent color.
private final class GridCell: NSCollectionViewItem {
    static let id = NSUserInterfaceItemIdentifier("gridCell")
    private let icon = NSImageView()
    private let tile = RoundedFill(corners: .ratio(1 / 5))
    private lazy var iconWidth = icon.widthAnchor.constraint(equalToConstant: 0)

    override func loadView() {
        view = tile
        icon.imageScaling = .scaleProportionallyUpOrDown
        icon.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(icon)
        NSLayoutConstraint.activate([
            icon.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            icon.centerYAnchor.constraint(equalTo: view.centerYAnchor),
            icon.heightAnchor.constraint(equalTo: icon.widthAnchor),
            iconWidth,
        ])
        view.setAccessibilityRole(.cell)
    }

    func configure(_ model: ResultRow, iconSize: CGFloat) {
        icon.image = model.icon
        iconWidth.constant = iconSize
        view.toolTip = model.title
        view.setAccessibilityLabel(model.title)
    }

    override var isSelected: Bool {
        didSet {
            guard isSelected != oldValue else { return }
            tile.fill = isSelected ? NSColor.controlAccentColor.withAlphaComponent(0.25) : .quaternarySystemFill
            tile.border = isSelected ? (NSColor.controlAccentColor, 2) : nil
        }
    }
}
