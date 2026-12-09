import AppKit
import BlazerCore

/// The top bar: search symbol and a borderless text field, laid out by a
/// stack view with system spacing.
final class SearchBar: NSStackView {
    let field = NSTextField()
    private let placeholder: String

    init(theme: Appearance) {
        placeholder = theme.placeholder
        super.init(frame: .zero)

        let font = Typography.font(theme.searchTextStyle)
        let icon = NSImageView()
        icon.image = NSImage(systemSymbolName: theme.searchIconSymbol, accessibilityDescription: nil)
        icon.symbolConfiguration = .init(pointSize: font.pointSize, weight: .regular)
        icon.contentTintColor = .secondaryLabelColor
        icon.setAccessibilityElement(false)
        icon.setContentHuggingPriority(.required, for: .horizontal)

        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.usesSingleLineMode = true
        field.cell?.isScrollable = true
        field.font = font
        field.setAccessibilityLabel(String(localized: "Search"))
        setPlaceholder(nil)

        orientation = .horizontal
        alignment = .centerY
        edgeInsets = NSEdgeInsets(top: 0, left: theme.searchPaddingX, bottom: 0, right: theme.searchPaddingX)
        addArrangedSubview(icon)
        addArrangedSubview(field)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    /// Shows `text` as the placeholder, or the configured one with `nil`.
    func setPlaceholder(_ text: String?) {
        field.placeholderString = text ?? placeholder
    }
}
