import AppKit

// Values the kit renders. They carry no engine types: containers map their
// domain (BlazerCore) into these, so the views stay pure presentation.

/// Geometry and type the views are drawn with. Built once by the container
/// from the user's configuration.
public struct LauncherStyle {
    /// The window's fixed width.
    public var width: CGFloat
    public var cornerRadius: CGFloat
    public var glass: NSGlassEffectView.Style
    public var searchBarHeight: CGFloat
    public var paddingX: CGFloat
    public var rowHeight: CGFloat
    public var subtitleRowHeight: CGFloat
    public var iconSize: CGFloat
    public var maxVisibleRows: Int
    public var animationSeconds: Double
    public var searchSymbol: String
    public var placeholder: String
    /// Symbol shown on the selected row, if any.
    public var selectionSymbol: String?
    public var searchFont: NSFont
    public var titleFont: NSFont
    public var subtitleFont: NSFont
    public var accessoryFont: NSFont
    /// The large, light figure of an answer row.
    public var answerFont: NSFont

    public init(
        width: CGFloat, cornerRadius: CGFloat, glass: NSGlassEffectView.Style,
        searchBarHeight: CGFloat, paddingX: CGFloat, rowHeight: CGFloat, subtitleRowHeight: CGFloat,
        iconSize: CGFloat, maxVisibleRows: Int, animationSeconds: Double, searchSymbol: String,
        placeholder: String, selectionSymbol: String?, searchFont: NSFont, titleFont: NSFont,
        subtitleFont: NSFont, accessoryFont: NSFont, answerFont: NSFont
    ) {
        self.width = width
        self.cornerRadius = cornerRadius
        self.glass = glass
        self.searchBarHeight = searchBarHeight
        self.paddingX = paddingX
        self.rowHeight = rowHeight
        self.subtitleRowHeight = subtitleRowHeight
        self.iconSize = iconSize
        self.maxVisibleRows = maxVisibleRows
        self.animationSeconds = animationSeconds
        self.searchSymbol = searchSymbol
        self.placeholder = placeholder
        self.selectionSymbol = selectionSymbol
        self.searchFont = searchFont
        self.titleFont = titleFont
        self.subtitleFont = subtitleFont
        self.accessoryFont = accessoryFont
        self.answerFont = answerFont
    }

    /// Rows beside a preview: one line, smaller icon (as in Raycast).
    var compactRowHeight: CGFloat { (rowHeight * 0.72).rounded() }

    /// An answer row: room for the expression and the large figure.
    var answerRowHeight: CGFloat { rowHeight * 2.5 }
}

/// How a row is drawn.
public enum RowLayout {
    /// Icon, title and subtitle, accessories.
    case standard
    /// A computed answer: the subtitle (expression) small above the title
    /// (answer) large and centered, with no selection highlight.
    case answer
}

/// One result row.
public struct ResultRow {
    public var title: String
    public var subtitle: String?
    public var icon: NSImage?
    public var accessories: [RowAccessory]
    /// Spoken after the title by VoiceOver ("Application").
    public var kind: String?

    public init(title: String, subtitle: String?, icon: NSImage?, accessories: [RowAccessory], kind: String?) {
        self.title = title
        self.subtitle = subtitle
        self.icon = icon
        self.accessories = accessories
        self.kind = kind
    }
}

public enum RowAccessory: Equatable {
    case text(String)
    /// A chip on a system fill: quick keys or a hotkey ("sm", "⌥S").
    case keycap(String)
}

/// Consecutive rows under one title.
public struct ResultSection {
    public var title: String
    public var rows: Range<Int>

    public init(title: String, rows: Range<Int>) {
        self.title = title
        self.rows = rows
    }
}

/// Rows on demand: the list asks only for the rows it displays, so a source
/// can keep thousands of results without converting them.
public protocol ResultListSource: AnyObject {
    var count: Int { get }
    /// Every row in order, grouped; shown as headers by the grid.
    var sections: [ResultSection] { get }
    func row(at index: Int) -> ResultRow?
    /// Row height without building the row.
    func hasSubtitle(at index: Int) -> Bool
    /// Row layout without building the row.
    func layout(at index: Int) -> RowLayout
}

/// A way of presenting results (list, grid) behind one contract, so the
/// container drives either the same way.
public protocol ResultCollection: AnyObject {
    var scrollView: NSScrollView { get }
    /// Selection moved to this row (nil: nothing selected).
    var onSelectionChanged: ((Int?) -> Void)? { get set }
    /// A row was clicked.
    var onActivate: ((Int) -> Void)? { get set }
    /// A row was right-clicked; return the menu to show for it.
    var menuForRow: ((Int) -> NSMenu?)? { get set }
    var selectedIndex: Int? { get }
    var isEmpty: Bool { get }
    /// Rows ↑/↓ moves by: 1 in a list, a row of cells in a grid.
    var rowStep: Int { get }
    /// Whether ←/→ move the selection (a grid) or stay with the text caret.
    var movesHorizontally: Bool { get }
    /// Replaces the content and selects the first row.
    func show(_ source: ResultListSource)
    /// Moves the selection by `delta`, clamped at the ends.
    func moveSelection(by delta: Int)
    /// Selects `row` if it exists.
    func select(row: Int) -> Bool
    /// Height showing every row, up to `limit` rows (or rows of cells).
    func contentHeight(limit: Int) -> CGFloat
    /// Frame of the selected row in `view`'s coordinates (anchors menus).
    func selectedRowRect(in view: NSView) -> NSRect?
    /// Re-renders the visible rows from the source (an icon arrived),
    /// keeping selection and scroll position.
    func redrawRows()
}

/// What the preview beside a list shows for the selected row.
public struct PreviewContent {
    public enum Media {
        /// A picture (a copied image): fills the pane's width.
        case picture(NSImage)
        /// The item's icon, with its title under it.
        case icon(NSImage)
        /// The item's text (a copied text, a snippet's body).
        case text(String)
    }

    public var media: Media?
    public var title: String?
    /// Rows under "Information" ("Source" · Ghostty).
    public var details: [PreviewDetail]

    public init(media: Media?, title: String?, details: [PreviewDetail]) {
        self.media = media
        self.title = title
        self.details = details
    }
}

/// One "Information" row: label · optional icon · value.
public struct PreviewDetail {
    public var label: String
    public var value: String
    public var icon: NSImage?

    public init(label: String, value: String, icon: NSImage? = nil) {
        self.label = label
        self.value = value
        self.icon = icon
    }
}

/// An input the selected row needs before it runs (a script's `Port`),
/// shown as a pill after the query.
public struct ArgumentInput: Equatable {
    public enum Kind: Equatable {
        case text
        /// Typed characters are hidden.
        case secure
        /// One of fixed choices; the value is the choice's `value`.
        case choice([ArgumentChoice])
    }

    public var placeholder: String
    public var kind: Kind
    public var isRequired: Bool

    public init(placeholder: String, kind: Kind, isRequired: Bool) {
        self.placeholder = placeholder
        self.kind = kind
        self.isRequired = isRequired
    }
}

public struct ArgumentChoice: Equatable {
    public var title: String
    public var value: String

    public init(title: String, value: String) {
        self.title = title
        self.value = value
    }
}
