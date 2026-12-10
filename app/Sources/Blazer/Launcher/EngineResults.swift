import AppKit
import BlazerCore
import BlazerUI

/// An engine `ResultSet` as the kit's list source. Rows cross the FFI only
/// when the list displays them, and once per result set.
final class EngineResults: ResultListSource {
    let count: Int
    let generation: UInt64
    let sections: [ResultSection]
    /// Rows of answer sections (calculator, work hours). Found once per set by lifting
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
        let ranges = set.sections()
        sections = ranges.map { ResultSection(title: $0.title, rows: Int($0.start)..<Int($0.start + $0.count)) }
        answers = ranges.reduce(into: IndexSet()) { rows, section in
            let range = Int(section.start)..<Int(section.start + section.count)
            if !range.isEmpty, let key = set.item(index: section.start)?.key, Self.answerProviders.contains(where: key.hasPrefix) {
                rows.insert(integersIn: range)
            }
        }
    }

    /// Providers whose results are answers: the figure large, centered.
    private static let answerProviders = ["calculator:", "workhours:"]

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
    /// The preview beside a view's list: the engine's preview of the item
    /// (full text, image, Information rows), or, without one, its icon and
    /// title.
    func preview(at index: Int, from preview: BlazerCore.Preview?) -> PreviewContent? {
        guard let item = item(at: index) else { return nil }
        let details = preview?.details.map(Self.detail) ?? []
        if let path = preview?.imagePath, let image = NSImage(contentsOfFile: path) {
            return PreviewContent(media: .picture(image), title: nil, details: details)
        }
        if let text = preview?.text {
            return PreviewContent(media: .text(text), title: nil, details: details)
        }
        return PreviewContent(media: icons.image(for: item.icon).map(PreviewContent.Media.icon), title: item.title, details: details)
    }

    private static func detail(_ detail: Detail) -> PreviewDetail {
        switch detail.value {
        case let .text(text):
            PreviewDetail(label: detail.label, value: text)
        case let .number(value):
            PreviewDetail(label: detail.label, value: value.formatted())
        case let .bytes(count):
            PreviewDetail(label: detail.label, value: ByteCountFormatter.string(fromByteCount: Int64(clamping: count), countStyle: .file))
        case let .date(unixMs):
            PreviewDetail(label: detail.label, value: dateFormatter.string(from: Date(timeIntervalSince1970: Double(unixMs) / 1000)))
        case let .app(name, bundleId):
            PreviewDetail(label: detail.label, value: name, icon: bundleId
                .flatMap(NSWorkspace.shared.urlForApplication(withBundleIdentifier:))
                .map { NSWorkspace.shared.icon(forFile: $0.path) })
        }
    }

    /// "Today at 4:03 AM", "Yesterday at…", then dates.
    private static let dateFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.dateStyle = .medium
        formatter.timeStyle = .short
        formatter.doesRelativeDateFormatting = true
        return formatter
    }()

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
