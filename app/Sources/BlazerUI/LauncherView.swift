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
        /// A conversation with the assistant, at full height.
        case chat
        /// The assistant's answers only, as tall as they are (Quick AI).
        case answer
    }

    public let searchField: SearchField
    public let list: ResultList
    public let grid: ResultGrid
    public let preview: PreviewPane
    public let chat: ChatView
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
    /// Active only while the conversation shows: hidden views still take
    /// part in layout, and the chat's footer would hold the window open
    /// below the collapsed bar.
    private lazy var chatPins = [
        chat.topAnchor.constraint(equalTo: split.topAnchor),
        chat.leadingAnchor.constraint(equalTo: split.leadingAnchor),
        chat.trailingAnchor.constraint(equalTo: split.trailingAnchor),
        chat.bottomAnchor.constraint(equalTo: split.bottomAnchor),
    ]
    private lazy var previewWidth = preview.widthAnchor.constraint(equalTo: split.widthAnchor, multiplier: 0.6)

    public init(style: LauncherStyle) {
        self.style = style
        searchField = SearchField(style: style)
        list = ResultList(style: style)
        grid = ResultGrid(style: style)
        preview = PreviewPane(style: style)
        chat = ChatView(style: style)
        super.init(frame: NSRect(x: 0, y: 0, width: style.width, height: style.searchBarHeight))

        separator.boxType = .separator
        split.isVertical = true
        split.dividerStyle = .thin
        split.addArrangedSubview(list.scrollView)
        split.addArrangedSubview(preview)
        preview.isHidden = true

        let content = NSView()
        for view in [searchField, separator, split, grid.scrollView, chat] {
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
        // it renders inside the glass. Clipped with a continuous curve that
        // matches the glass's own.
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

    public private(set) var isExpanded = false

    /// Collapsed, only the field shows and the glass is a capsule; expanded,
    /// the list (and the preview, for plugin views) appears below it.
    public func setExpanded(_ expanded: Bool) {
        isExpanded = expanded
        let radius = expanded ? style.cornerRadius : style.searchBarHeight / 2
        if glass.cornerRadius != radius {
            // The clip follows the glass, or its square corners show past
            // the glass's rounded ones (lwouis/alt-tab-macos#5757).
            glass.cornerRadius = radius
            glass.layer?.cornerRadius = radius
        }
        separator.isHidden = !expanded
        showLayout()
    }

    private func showLayout() {
        let isChat = layout == .chat || layout == .answer
        split.isHidden = !isExpanded || layout == .grid || isChat
        grid.scrollView.isHidden = !isExpanded || layout != .grid
        let showsChat = isExpanded && isChat
        if chat.isHidden == showsChat {
            if showsChat { NSLayoutConstraint.activate(chatPins) } else { NSLayoutConstraint.deactivate(chatPins) }
            chat.isHidden = !showsChat
        }
        chat.showsConversation = layout == .chat
        let showsPreview = layout == .listWithPreview
        list.isCompact = showsPreview
        if preview.isHidden == showsPreview {
            preview.isHidden = !showsPreview
            previewWidth.isActive = showsPreview
        }
    }

    /// Height for the current rows, capped at `maxVisibleRows`.
    /// The root list fits its rows; a view (grid, list with preview) keeps
    /// the full height whatever it holds, so it never jumps while loading.
    public var preferredHeight: CGFloat {
        guard isExpanded else { return style.searchBarHeight }
        let fullHeight = style.searchBarHeight + CGFloat(style.maxVisibleRows) * style.rowHeight + style.paddingX
        if layout == .answer { return min(style.searchBarHeight + 1 + chat.contentHeight, fullHeight) }
        guard layout == .list else { return style.searchBarHeight + CGFloat(style.maxVisibleRows) * style.rowHeight + style.paddingX }
        return style.searchBarHeight + results.contentHeight(limit: style.maxVisibleRows)
    }
}
