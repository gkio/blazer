import AppKit
import BlazerCore

/// Icons by source, cached. `NSWorkspace.icon(forFile:)` returns a lazy,
/// multi-representation image, so lookups are cheap and drawing picks the
/// representation for the size actually shown.
final class IconCache {
    private let cache = NSCache<NSString, NSImage>()

    init(capacity: Int = 512) {
        cache.countLimit = capacity
    }

    func image(for icon: Icon) -> NSImage? {
        let key = icon.cacheKey as NSString
        if let hit = cache.object(forKey: key) { return hit }
        guard let image = load(icon) else { return nil }
        cache.setObject(image, forKey: key)
        return image
    }

    private func load(_ icon: Icon) -> NSImage? {
        switch icon {
        case let .file(path):
            // Resolved, so a symlinked app (/Applications/Safari.app) has no alias badge.
            NSWorkspace.shared.icon(forFile: URL(filePath: path).resolvingSymlinksInPath().path)
        case let .image(path):
            NSImage(contentsOfFile: path)
        case let .symbol(name):
            NSImage(systemSymbolName: name, accessibilityDescription: nil)
        case let .emoji(text):
            Self.render(emoji: text)
        case .url:
            nil // ponytail: remote icons not fetched yet; add an async loader when a plugin needs it.
        }
    }

    private static func render(emoji: String) -> NSImage {
        let size = NSSize(width: 64, height: 64)
        return NSImage(size: size, flipped: false) { rect in
            let font = NSFont.systemFont(ofSize: rect.height * 0.8)
            let text = emoji as NSString
            // Drawn when displayed, so monochrome symbols (☰ ☽) follow light/dark.
            let attributes: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: NSColor.labelColor]
            let bounds = text.size(withAttributes: attributes)
            text.draw(at: NSPoint(x: rect.midX - bounds.width / 2, y: rect.midY - bounds.height / 2), withAttributes: attributes)
            return true
        }
    }
}

private extension Icon {
    var cacheKey: String {
        switch self {
        case let .file(path): "file:\(path)"
        case let .image(path): "image:\(path)"
        case let .symbol(name): "symbol:\(name)"
        case let .emoji(text): "emoji:\(text)"
        case let .url(url): "url:\(url)"
        }
    }
}
