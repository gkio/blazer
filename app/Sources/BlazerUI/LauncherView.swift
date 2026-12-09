import AppKit

/// Everything inside the launcher window, on one Liquid Glass surface:
///
///     ( 🔍 query — Top Hit                      ◻︎ )   ← capsule while collapsed
///     ───────────────────────────────────────────
///     Section                     │ preview       ← preview only in plugin views
///     ◻︎ Row                      │
///
/// Pure presentation: the container feeds it values and listens to the field
/// and the list.
public final class LauncherView: NSView {
    /// How results are presented: a list (optionally with a preview beside
    /// it) or a grid of icons.
    public enum Layout {
        case list
        case listWithPreview
        case grid
    }

    public let searchField: SearchField
    public let list: ResultList
    public let grid: ResultGrid
    public let preview: PreviewPane
    /// The presentation currently shown.
    public var results: ResultCollection { layout == .grid ? grid : list }
    public var layout = Layout.list {
        didSet { if layout != oldValue { showLayout() } }
    }

    private let style: LauncherStyle
    private let glass = NSGlassEffectView()
    private let separator = NSBox()
    private let split = NSSplitView()
    /// Active only while the preview shows: a collapsed pane is 0 wide, and a
    /// required ratio would then squeeze the whole window.
    private lazy var previewWidth = preview.widthAnchor.constraint(equalTo: split.widthAnchor, multiplier: 0.6)

    public init(style: LauncherStyle) {
        self.style = style
        searchField = SearchField(style: style)
        list = ResultList(style: style)
        grid = ResultGrid(style: style)
        preview = PreviewPane(style: style)
        super.init(frame: NSRect(x: 0, y: 0, width: style.width, height: style.searchBarHeight))

        separator.boxType = .separator
        split.isVertical = true
        split.dividerStyle = .thin
        split.addArrangedSubview(list.scrollView)
        split.addArrangedSubview(preview)
        preview.isHidden = true

        let content = NSView()
        for view in [searchField, separator, split, grid.scrollView] {
            view.translatesAutoresizingMaskIntoConstraints = false
            content.addSubview(view)
        }
        let inset = style.paddingX
        NSLayoutConstraint.activate([
            searchField.topAnchor.constraint(equalTo: content.topAnchor),
            searchField.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            searchField.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            searchField.heightAnchor.constraint(equalToConstant: style.searchBarHeight),
            separator.topAnchor.constraint(equalTo: searchField.bottomAnchor),
            separator.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: inset),
            separator.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -inset),
            split.topAnchor.constraint(equalTo: separator.bottomAnchor),
            split.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            split.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            split.bottomAnchor.constraint(equalTo: content.bottomAnchor),
            grid.scrollView.topAnchor.constraint(equalTo: split.topAnchor),
            grid.scrollView.leadingAnchor.constraint(equalTo: split.leadingAnchor),
            grid.scrollView.trailingAnchor.constraint(equalTo: split.trailingAnchor),
            grid.scrollView.bottomAnchor.constraint(equalTo: split.bottomAnchor),
        ])

        // Content must live in `contentView`, the only place AppKit guarantees
        // it renders inside the glass. Clipping the layer with a continuous
        // curve avoids stray shadows at the corners (lwouis/alt-tab-macos).
        glass.style = style.glass
        glass.contentView = content
        glass.wantsLayer = true
        glass.layer?.masksToBounds = true
        glass.layer?.cornerCurve = .continuous
        glass.autoresizingMask = [.width, .height]
        glass.frame = bounds
        addSubview(glass)
        setExpanded(false)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    /// Collapsed, only the field shows and the glass is a capsule; expanded,
    /// the list (and the preview, for plugin views) appears below it.
    public func setExpanded(_ expanded: Bool) {
        let radius = expanded ? style.cornerRadius : style.searchBarHeight / 2
        if glass.cornerRadius != radius {
            glass.cornerRadius = radius
            glass.layer?.cornerRadius = radius
        }
        separator.isHidden = !expanded
        showLayout()
    }

    private func showLayout() {
        split.isHidden = !isExpanded || layout == .grid
        grid.scrollView.isHidden = !isExpanded || layout != .grid
        let showsPreview = layout == .listWithPreview
        list.isCompact = showsPreview
        if preview.isHidden == showsPreview {
            preview.isHidden = !showsPreview
            previewWidth.isActive = showsPreview
        }
    }

    public var isExpanded: Bool { !separator.isHidden }

    /// Height for the current rows, capped at `maxVisibleRows`.
    /// The root list fits its rows; a view (grid, list with preview) keeps
    /// the full height whatever it holds, so it never jumps while loading.
    public var preferredHeight: CGFloat {
        guard isExpanded else { return style.searchBarHeight }
        guard layout == .list else { return style.searchBarHeight + CGFloat(style.maxVisibleRows) * style.rowHeight + style.paddingX }
        return style.searchBarHeight + results.contentHeight(limit: style.maxVisibleRows)
    }
}
