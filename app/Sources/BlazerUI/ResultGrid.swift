import AppKit

/// Results as a grid of large icons (emoji, symbols): a stock collection view
/// of square tiles, eight across the launcher. The title shows as a
/// tooltip and is read by VoiceOver. Same contract as `ResultList`.
public final class ResultGrid: NSObject, ResultCollection {
    public let scrollView = NSScrollView()
    public var onSelectionChanged: ((Int?) -> Void)?
    public var onActivate: ((Int) -> Void)?
    public var menuForRow: ((Int) -> NSMenu?)?

    private let collection = PointerCollectionView()
    private let layout = NSCollectionViewFlowLayout()
    private let style: LauncherStyle
    private var source: ResultListSource?
    private var count = 0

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
        collection.dataSource = self
        collection.delegate = self
        collection.onHover = { [weak self] index in self?.select(index) }
        collection.onClick = { [weak self] index in self?.onActivate?(index) }
        collection.menuProvider = { [weak self] index in
            self?.select(index)
            return self?.menuForRow?(index)
        }
        collection.setAccessibilityLabel(String(localized: "Results"))

        scrollView.documentView = collection
        scrollView.drawsBackground = false
        scrollView.hasVerticalScroller = true
        scrollView.autohidesScrollers = true
        scrollView.scrollerStyle = .overlay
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

    public var selectedIndex: Int? { collection.selectionIndexPaths.first?.item }
    public var isEmpty: Bool { count == 0 }
    public var rowStep: Int { columns }
    public var movesHorizontally: Bool { true }

    public func show(_ source: ResultListSource) {
        self.source = source
        count = source.count
        collection.reloadData()
        select(count == 0 ? nil : 0)
    }

    public func moveSelection(by delta: Int) {
        guard count > 0 else { return }
        select(min(max((selectedIndex ?? 0) + delta, 0), count - 1))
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
        guard let index = selectedIndex, let item = collection.item(at: IndexPath(item: index, section: 0)) else { return nil }
        return item.view.convert(item.view.bounds, to: view)
    }

    private func select(_ index: Int?) {
        let paths: Set<IndexPath> = index.map { [IndexPath(item: $0, section: 0)] } ?? []
        guard paths != collection.selectionIndexPaths else { return }
        collection.selectionIndexPaths = paths
        if !paths.isEmpty { collection.scrollToItems(at: paths, scrollPosition: .nearestVerticalEdge) }
        onSelectionChanged?(index)
    }
}

extension ResultGrid: NSCollectionViewDataSource, NSCollectionViewDelegateFlowLayout {
    public func collectionView(_ collectionView: NSCollectionView, layout: NSCollectionViewLayout, sizeForItemAt indexPath: IndexPath) -> NSSize {
        NSSize(width: side, height: side)
    }

    public func collectionView(_ collectionView: NSCollectionView, numberOfItemsInSection section: Int) -> Int { count }

    public func collectionView(_ collectionView: NSCollectionView, itemForRepresentedObjectAt indexPath: IndexPath) -> NSCollectionViewItem {
        let cell = collectionView.makeItem(withIdentifier: GridCell.id, for: indexPath)
        if let cell = cell as? GridCell, let model = source?.row(at: indexPath.item) {
            cell.configure(model, iconSize: (side * 0.55).rounded())
        }
        return cell
    }
}

/// Hover selects and a click activates, as in the list.
private final class PointerCollectionView: NSCollectionView {
    var onHover: ((Int) -> Void)?
    var onClick: ((Int) -> Void)?
    var menuProvider: ((Int) -> NSMenu?)?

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
        if let index = index(at: event) { onHover?(index) }
    }

    override func mouseDown(with event: NSEvent) {
        if let index = index(at: event) { onClick?(index) }
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        index(at: event).flatMap { menuProvider?($0) }
    }

    private func index(at event: NSEvent) -> Int? {
        indexPathForItem(at: convert(event.locationInWindow, from: nil))?.item
    }
}

/// One icon, centered, on the selection fill when selected.
private final class GridCell: NSCollectionViewItem {
    static let id = NSUserInterfaceItemIdentifier("gridCell")
    private let icon = NSImageView()
    private let background = SelectionBackground()
    private lazy var iconWidth = icon.widthAnchor.constraint(equalToConstant: 0)

    override func loadView() {
        view = background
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
        didSet { background.isSelected = isSelected }
    }
}

/// A rounded tile on the quiet system fill; selected, an accent border over
/// a light accent tint, as Finder and Photos mark a selected item. Colors
/// resolve per appearance and accent color.
private final class SelectionBackground: NSView {
    var isSelected = false {
        didSet { if isSelected != oldValue { needsDisplay = true } }
    }

    override var wantsUpdateLayer: Bool { true }

    override func updateLayer() {
        guard let layer else { return }
        layer.cornerCurve = .continuous
        layer.cornerRadius = bounds.height / 5
        layer.backgroundColor = (isSelected ? NSColor.controlAccentColor.withAlphaComponent(0.25) : .quaternarySystemFill).cgColor
        layer.borderWidth = isSelected ? 2 : 0
        layer.borderColor = NSColor.controlAccentColor.cgColor
    }
}
