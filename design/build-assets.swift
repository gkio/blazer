// Renders the real SF Symbols and app icons the mockup uses into
// design/assets.js (data URIs, so the page works from file://).
// Run: swift design/build-assets.swift
// ponytail: generated file is gitignored; it contains Apple artwork from this Mac.
import AppKit
import UniformTypeIdentifiers

let symbols = """
magnifyingglass folder square.2.layers.3d doc.on.doc ellipsis.circle ellipsis plus xmark.circle.fill
chevron.left chevron.right chevron.down return command square.on.square rectangle.lefthalf.filled
rectangle.righthalf.filled rectangle.tophalf.filled rectangle.bottomhalf.filled macwindow lock moon
power trash sun.max globe link text.cursor face.smiling calendar clock timer bolt terminal sparkles
plus.forwardslash.minus pin pin.fill eye keyboard eyedropper note.text music.note play.fill pause.fill
forward.fill backward.fill speaker.wave.2 speaker.slash display arrow.up.left.and.arrow.down.right
rectangle.split.2x1 rectangle.center.inset.filled list.bullet square.grid.2x2 square.grid.3x3 checkmark
arrow.clockwise doc.text photo person.crop.circle translate character.book.closed xmark.octagon
menubar.rectangle rectangle.3.group bell tag star hammer puzzlepiece.extension gearshape eject
record.circle camera.viewfinder arrow.uturn.backward rectangle.inset.filled dollarsign.circle
arrow.left.arrow.right thermometer.medium ruler number textformat.abc doc.plaintext
rectangle.portrait.and.arrow.right moon.zzz restart lock.fill wifi battery.100 cursorarrow
arrow.up.forward.app list.clipboard quote.bubble paperplane envelope message phone video
checklist alarm stopwatch hourglass mappin.and.ellipse paintpalette circle.lefthalf.filled
square.and.arrow.up info.circle keyboard.badge.ellipsis arrow.turn.down.left delete.left
rectangle.and.text.magnifyingglass app.badge flag desktopcomputer externaldrive
rectangle.lefthalf.inset.filled rectangle.righthalf.inset.filled rectangle.tophalf.inset.filled
rectangle.bottomhalf.inset.filled rectangle.inset.filled rectangle.center.inset.filled
rectangle.leadingthird.inset.filled rectangle.trailingthird.inset.filled rectangle.inset.topleft.filled
rectangle.inset.topright.filled rectangle.inset.bottomleft.filled rectangle.inset.bottomright.filled
rectangle.split.3x1 arrow.down.right.and.arrow.up.left display.2 rectangle.righthalf.inset.filled.arrow.right
face.smiling.inverse
""".split(whereSeparator: \.isWhitespace).map(String.init)

let apps: [String: String] = [
    "Safari": "/System/Cryptexes/App/System/Applications/Safari.app", "Messages": "/System/Applications/Messages.app",
    "Mail": "/System/Applications/Mail.app", "Calendar": "/System/Applications/Calendar.app",
    "Notes": "/System/Applications/Notes.app", "Reminders": "/System/Applications/Reminders.app",
    "Music": "/System/Applications/Music.app", "Photos": "/System/Applications/Photos.app",
    "Maps": "/System/Applications/Maps.app", "Settings": "/System/Applications/System Settings.app",
    "Finder": "/System/Library/CoreServices/Finder.app", "Terminal": "/System/Applications/Utilities/Terminal.app",
    "Xcode": "/Applications/Xcode.app", "Slack": "/Applications/Slack.app", "Spotify": "/Applications/Spotify.app",
    "Arc": "/Applications/Arc.app", "Chrome": "/Applications/Google Chrome.app", "Notion": "/Applications/Notion.app",
    "VSCode": "/Applications/Visual Studio Code.app", "Zed": "/Applications/Zed.app", "Ghostty": "/Applications/Ghostty.app",
    "Discord": "/Applications/Discord.app", "Telegram": "/Applications/Telegram.app", "Claude": "/Applications/Claude.app",
    "ChatGPT": "/Applications/ChatGPT.app", "1Password": "/Applications/1Password.app", "Figma": "/Applications/Figma.app",
    "Preview": "/System/Applications/Preview.app", "TextEdit": "/System/Applications/TextEdit.app",
    "AppStore": "/System/Applications/App Store.app", "Calculator": "/System/Applications/Calculator.app",
    "Contacts": "/System/Applications/Contacts.app", "FaceTime": "/System/Applications/FaceTime.app",
    "Shortcuts": "/System/Applications/Shortcuts.app", "Weather": "/System/Applications/Weather.app",
    "Clock": "/System/Applications/Clock.app", "Dictionary": "/System/Applications/Dictionary.app",
    "Podcasts": "/System/Applications/Podcasts.app", "ActivityMonitor": "/System/Applications/Utilities/Activity Monitor.app",
    "DiskUtility": "/System/Applications/Utilities/Disk Utility.app", "Screenshot": "/System/Applications/Utilities/Screenshot.app",
    "ColorMeter": "/System/Applications/Utilities/Digital Color Meter.app", "Freeform": "/System/Applications/Freeform.app",
    "Passwords": "/System/Applications/Passwords.app", "Stocks": "/System/Applications/Stocks.app",
    "TV": "/System/Applications/TV.app", "Books": "/System/Applications/Books.app", "News": "/System/Applications/News.app",
    "TablePlus": "/Applications/TablePlus.app",
    "OrbStack": "/Applications/OrbStack.app", "Granola": "/Applications/Granola.app", "Zoom": "/Applications/zoom.us.app",
    "Trash": "/System/Library/CoreServices/Dock.app/Contents/Resources/trashempty.png",
    "FolderIcon": "/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/GenericFolderIcon.icns",
    "PDF": "uti:com.adobe.pdf",
    "Doc": "/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/GenericDocumentIcon.icns",
    "Txt": "/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/ClippingText.icns",
    "Image": "uti:public.jpeg", "Sheet": "uti:public.comma-separated-values-text", "Zip": "uti:public.zip-archive",
    "Script": "uti:public.shell-script", "Swift": "uti:public.swift-source", "Markdown": "uti:net.daringfireball.markdown",
    "Downloads": "/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/DownloadsFolder.icns",
    "Desktop": "/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/DesktopFolderIcon.icns",
    "Raycast": "/Applications/Raycast.app", "Mirroring": "/System/Applications/iPhone Mirroring.app",
]

func png(_ image: NSImage, _ size: CGFloat, template: Bool) -> String? {
    let px = Int(size * 2)
    guard let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8,
                                     samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
                                     bytesPerRow: 0, bitsPerPixel: 0) else { return nil }
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    var rect = NSRect(x: 0, y: 0, width: px, height: px)
    if template { // keep the symbol's aspect, centred
        let s = image.size, k = CGFloat(px) / max(s.width, s.height)
        rect = NSRect(x: (CGFloat(px) - s.width * k) / 2, y: (CGFloat(px) - s.height * k) / 2, width: s.width * k, height: s.height * k)
    }
    image.draw(in: rect)
    NSGraphicsContext.restoreGraphicsState()
    return rep.representation(using: .png, properties: [:]).map { "data:image/png;base64," + $0.base64EncodedString() }
}

var out = "// Generated by build-assets.swift. Do not edit.\nwindow.SF={"
var missing: [String] = []
for name in symbols {
    let config = NSImage.SymbolConfiguration(pointSize: 64, weight: .regular)
    guard let image = NSImage(systemSymbolName: name, accessibilityDescription: nil)?.withSymbolConfiguration(config),
          let uri = png(image, 48, template: true) else { missing.append(name); continue }
    out += "\"\(name)\":\"\(uri)\","
}
out += "};\nwindow.APPS={"
for (name, path) in apps.sorted(by: { $0.key < $1.key }) {
    if path.hasPrefix("uti:"), let type = UTType(String(path.dropFirst(4))) {
        if let uri = png(NSWorkspace.shared.icon(for: type), 64, template: false) { out += "\"\(name)\":\"\(uri)\"," }
        continue
    }
    guard FileManager.default.fileExists(atPath: path) else { missing.append(name); continue }
    let image = path.hasSuffix(".app") ? NSWorkspace.shared.icon(forFile: path) : (NSImage(contentsOfFile: path) ?? NSWorkspace.shared.icon(forFile: path))
    guard let uri = png(image, 64, template: false) else { continue }
    out += "\"\(name)\":\"\(uri)\","
}
out += "};\n"
let url = URL(fileURLWithPath: CommandLine.arguments[0]).deletingLastPathComponent().appendingPathComponent("assets.js")
try! out.write(to: url, atomically: true, encoding: .utf8)
print("wrote \(url.path); missing: \(missing)")
