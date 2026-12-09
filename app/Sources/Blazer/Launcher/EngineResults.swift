import AppKit
import BlazerCore
import BlazerUI

/// An engine `ResultSet` as the kit's list source. Rows cross the FFI only
/// when the list displays them, and once per result set.
final class EngineResults: ResultListSource {
    let count: Int
    let generation: UInt64
    /// Rows of calculator sections: answers. Found once per set by lifting
    /// each section's first item, a handful of rows, never every row.
    private let answers: IndexSet
    private let set: ResultSet
    private let icons: IconCache
    private let hyperGlyph: String
    private var lifted: [Int: Item] = [:]

    init(_ set: ResultSet, icons: IconCache, hyperGlyph: String) {
        self.set = set
        self.icons = icons
        self.hyperGlyph = hyperGlyph
        generation = set.generation()
        count = Int(set.count())
        answers = set.sections().reduce(into: IndexSet()) { rows, section in
            let range = Int(section.start)..<Int(section.start + section.count)
            if !range.isEmpty, set.item(index: section.start)?.key.hasPrefix("calculator:") == true { rows.insert(integersIn: range) }
        }
    }

    func item(at index: Int) -> Item? {
        guard index >= 0, index < count else { return nil }
        if let item = lifted[index] { return item }
        let item = set.item(index: UInt32(index))
        lifted[index] = item
        return item
    }

    /// Row of the item with `key`, if it is among the first rows (the ones a
    /// selection can be on without scrolling far).
    func index(ofKey key: String, within limit: Int = 200) -> Int? {
        (0..<min(count, limit)).first { item(at: $0)?.key == key }
    }

    func icon(at index: Int) -> NSImage? {
        item(at: index).flatMap { icons.image(for: $0.icon) }
    }

    func row(at index: Int) -> ResultRow? {
        guard let item = item(at: index) else { return nil }
        return ResultRow(
            title: item.title,
            // Every row names its source when it has nothing else to say, as in Spotlight.
            subtitle: item.subtitle ?? (item.kind.isEmpty ? nil : item.kind),
            icon: icons.image(for: item.icon),
            accessories: item.accessories.map(accessory),
            kind: item.kind
        )
    }

    func layout(at index: Int) -> RowLayout {
        answers.contains(index) ? .answer : .standard
    }

    /// Every engine item has a kind (its provider's), and rows without a
    /// subtitle show it: every row has a second line. Asked for every row on
    /// reload, so it must not lift anything.
    func hasSubtitle(at index: Int) -> Bool { true }

    /// What the preview beside a plugin view shows for a row.
    /// The preview beside a view's list, Raycast-style: a copied image as a
    /// picture, a text as its text, anything else as its icon; then source,
    /// type, and size, dimensions or character and word counts.
    func preview(at index: Int) -> PreviewContent? {
        guard let item = item(at: index) else { return nil }
        let image = icons.image(for: item.icon)
        let isPicture: Bool = if case .image = item.icon { true } else { false }
        // ponytail: the row's title stands in for the full text until the
        // engine offers a preview of its own (full text, copy count, dates).
        let isText = !isPicture && item.kind == "Text"
        var details: [PreviewDetail] = []
        if let source = item.subtitle {
            details.append(PreviewDetail(label: String(localized: "Source"), value: source, icon: Self.appIcon(named: source)))
        }
        if !item.kind.isEmpty { details.append(PreviewDetail(label: String(localized: "Type"), value: item.kind)) }
        if isPicture, let pixels = image?.representations.first, pixels.pixelsWide > 0 {
            details.append(PreviewDetail(label: String(localized: "Dimensions"), value: "\(pixels.pixelsWide)×\(pixels.pixelsHigh)"))
        }
        if isText {
            details.append(PreviewDetail(label: String(localized: "Characters"), value: "\(item.title.count)"))
            details.append(PreviewDetail(label: String(localized: "Words"), value: "\(item.title.split(whereSeparator: \.isWhitespace).count)"))
        }
        for case let .text(size) in item.accessories { details.append(PreviewDetail(label: String(localized: "Size"), value: size)) }
        let media: PreviewContent.Media? = isText ? .text(item.title) : image.map { isPicture ? .picture($0) : .icon($0) }
        return PreviewContent(media: media, title: isPicture || isText ? nil : item.title, details: details)
    }

    /// The icon of the running app called `name` (the clip's source).
    private static func appIcon(named name: String) -> NSImage? {
        NSWorkspace.shared.runningApplications.first { $0.localizedName == name }?.icon
    }

    private func accessory(_ accessory: Accessory) -> RowAccessory {
        switch accessory {
        case let .text(text): .text(text)
        case let .tag(text): .keycap(text)
        case let .hotkey(shortcut): .keycap(KeyGlyphs.keycaps(for: shortcut, hyperGlyph: hyperGlyph).joined())
        }
    }
}

extension ArgumentInput {
    init(_ argument: Argument) {
        let kind: Kind = switch argument.kind {
        case .text: .text
        case .password: .secure
        case let .dropdown(choices): .choice(choices.map { ArgumentChoice(title: $0.title, value: $0.value) })
        }
        self.init(placeholder: argument.placeholder, kind: kind, isRequired: argument.required)
    }
}

extension LauncherStyle {
    /// The kit's style from the user's appearance settings.
    init(_ theme: Appearance) {
        self.init(
            width: theme.windowWidth,
            cornerRadius: theme.cornerRadius,
            glass: theme.glassStyle == "clear" ? .clear : .regular,
            searchBarHeight: theme.searchBarHeight,
            paddingX: theme.searchPaddingX,
            rowHeight: theme.rowHeight,
            subtitleRowHeight: theme.subtitleRowHeight,
            iconSize: theme.rowIconSize,
            maxVisibleRows: Int(theme.maxVisibleRows),
            animationSeconds: theme.animationSeconds,
            searchSymbol: theme.searchIconSymbol,
            placeholder: theme.placeholder,
            selectionSymbol: theme.selectedSymbol.isEmpty ? nil : theme.selectedSymbol,
            searchFont: Typography.font(theme.searchTextStyle),
            titleFont: Typography.font(theme.titleTextStyle),
            subtitleFont: Typography.font(theme.subtitleTextStyle),
            accessoryFont: Typography.font(theme.accessoryTextStyle),
            answerFont: .systemFont(ofSize: Typography.font(theme.searchTextStyle).pointSize * 1.5, weight: .light)
        )
    }
}
