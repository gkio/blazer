import AppKit

/// Text styles by name, so the config can say "title3" and the UI uses the
/// system's own typography (size, weight, tracking) for that role.
enum Typography {
    static func font(_ style: String) -> NSFont {
        guard let textStyle = styles[style] else {
            log.error("unknown text style \(style, privacy: .public); using body")
            return .preferredFont(forTextStyle: .body)
        }
        return .preferredFont(forTextStyle: textStyle)
    }

    private static let styles: [String: NSFont.TextStyle] = [
        "largeTitle": .largeTitle, "title1": .title1, "title2": .title2, "title3": .title3,
        "headline": .headline, "subheadline": .subheadline, "body": .body, "callout": .callout,
        "footnote": .footnote, "caption1": .caption1, "caption2": .caption2,
    ]
}
