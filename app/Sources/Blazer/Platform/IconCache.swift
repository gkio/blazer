import AppKit
import BlazerCore

/// Icons by source, cached. `NSWorkspace.icon(forFile:)` returns a lazy,
/// multi-representation image, so lookups are cheap and drawing picks the
/// representation for the size actually shown.
final class IconCache {
    /// A remote icon arrived: visible rows can be redrawn.
    var onRemoteIconLoaded: (() -> Void)?

    private let cache = NSCache<NSString, NSImage>()
    /// Remote icons being fetched or that failed, so each is asked for once.
    private var requested: Set<String> = []
    /// Favicons keep in the system's URL cache on disk across launches.
    private let session: URLSession = {
        let configuration = URLSessionConfiguration.default
        configuration.requestCachePolicy = .returnCacheDataElseLoad
        configuration.urlCache = URLCache(memoryCapacity: 2 << 20, diskCapacity: 20 << 20,
                                          directory: URL.cachesDirectory.appending(path: "favicons"))
        return URLSession(configuration: configuration)
    }()

    init(capacity: Int = 512) {
        cache.countLimit = capacity
    }

    func image(for icon: Icon) -> NSImage? {
        let key = icon.cacheKey as NSString
        if let hit = cache.object(forKey: key) { return hit }
        if case let .url(url) = icon { return remote(url, key: key) }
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
        case let .bundled(name):
            Self.bundled(name) ?? NSImage(systemSymbolName: "app.dashed", accessibilityDescription: nil)
        case let .layout(x, y, width, height):
            Self.render(layout: CGRect(x: x, y: y, width: width, height: height))
        case let .color(red, green, blue, alpha):
            Self.render(swatch: NSColor(srgbRed: CGFloat(red) / 255, green: CGFloat(green) / 255,
                                        blue: CGFloat(blue) / 255, alpha: CGFloat(alpha) / 255))
        case .url:
            nil // fetched asynchronously by `remote`
        }
    }

    /// A site's favicon, through Google's favicon service (any domain, one
    /// request, a 64 px PNG). A globe stands in until it arrives.
    private func remote(_ url: String, key: NSString) -> NSImage? {
        let globe = NSImage(systemSymbolName: "globe", accessibilityDescription: nil)
        guard let domain = Self.domain(of: url), requested.insert(key as String).inserted else { return globe }
        var service = URLComponents(string: "https://www.google.com/s2/favicons")!
        service.queryItems = [URLQueryItem(name: "domain", value: domain), URLQueryItem(name: "sz", value: "64")]
        Task { [weak self, session] in
            guard let (data, _) = try? await session.data(from: service.url!), let image = NSImage(data: data) else { return }
            self?.cache.setObject(image, forKey: key)
            self?.onRemoteIconLoaded?()
        }
        return globe
    }

    /// The host of `url`; quicklink templates ("…?q={argument}") aren't
    /// valid URLs, so their host is read between "://" and the next "/".
    static func domain(of url: String) -> String? {
        if let host = URLComponents(string: url)?.host, !host.isEmpty { return host }
        guard let scheme = url.range(of: "://") else { return nil }
        let host = url[scheme.upperBound...].prefix { !"/?:#".contains($0) }
        return host.isEmpty ? nil : String(host)
    }

    /// The app's own resources (SwiftPM's resource bundle), looked up
    /// without SwiftPM's accessor, which crashes when the bundle is missing.
    private static let resources: Bundle? = {
        let name = "Blazer_Blazer.bundle"
        let places = [Bundle.main.resourceURL, Bundle.main.executableURL?.deletingLastPathComponent()]
        return places.lazy.compactMap { $0.flatMap { Bundle(url: $0.appending(path: name)) } }.first
    }()

    private static func bundled(_ name: String) -> NSImage? {
        resources?.url(forResource: name, withExtension: "png", subdirectory: "Icons").flatMap(NSImage.init(contentsOf:))
    }

    /// A screen with `area` (unit rect, origin top-left) filled, in white on
    /// an accent tile. Drawn when displayed, so it follows the accent color
    /// and appearance.
    private static func render(layout area: CGRect) -> NSImage {
        NSImage(size: NSSize(width: 64, height: 64), flipped: true) { rect in
            let tile = rect.insetBy(dx: 2, dy: 2)
            NSColor.controlAccentColor.setFill()
            NSBezierPath(roundedRect: tile, xRadius: tile.width * 0.225, yRadius: tile.width * 0.225).fill()
            let screen = NSRect(x: tile.minX + tile.width * 0.17, y: tile.minY + tile.height * 0.25, width: tile.width * 0.66, height: tile.height * 0.5)
            let outline = NSBezierPath(roundedRect: screen, xRadius: 4, yRadius: 4)
            outline.lineWidth = 3
            NSColor.white.setStroke()
            outline.stroke()
            let inner = screen.insetBy(dx: 4.5, dy: 4.5)
            let fill = NSRect(x: inner.minX + area.minX * inner.width, y: inner.minY + area.minY * inner.height,
                              width: area.width * inner.width, height: area.height * inner.height)
            NSColor.white.setFill()
            NSBezierPath(roundedRect: fill, xRadius: 2, yRadius: 2).fill()
            return true
        }
    }

    /// A rounded tile of `color` with a hairline edge, so white and
    /// transparent colours still read; a translucent colour shows a
    /// checkerboard through it, as colour pickers do.
    private static func render(swatch color: NSColor) -> NSImage {
        NSImage(size: NSSize(width: 64, height: 64), flipped: false) { rect in
            let tile = NSBezierPath(roundedRect: rect.insetBy(dx: 6, dy: 6), xRadius: 12, yRadius: 12)
            if color.alphaComponent < 1 {
                NSGraphicsContext.saveGraphicsState()
                tile.addClip()
                NSColor.white.setFill()
                rect.fill()
                NSColor.lightGray.setFill()
                let cell: CGFloat = 8
                for row in 0..<Int(rect.height / cell) {
                    for column in 0..<Int(rect.width / cell) where (row + column).isMultiple(of: 2) {
                        NSRect(x: CGFloat(column) * cell, y: CGFloat(row) * cell, width: cell, height: cell).fill()
                    }
                }
                NSGraphicsContext.restoreGraphicsState()
            }
            color.setFill()
            tile.fill()
            NSColor.separatorColor.setStroke()
            tile.lineWidth = 1
            tile.stroke()
            return true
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
        case let .bundled(name): "bundled:\(name)"
        case let .layout(x, y, width, height): "layout:\(x),\(y),\(width),\(height)"
        case let .color(red, green, blue, alpha): "color:\(red),\(green),\(blue),\(alpha)"
        }
    }
}
