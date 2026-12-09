import AppKit

/// A chip as Spotlight shows quick keys on result rows ("sm", "⌥S", "⌘1"):
/// a label on a rounded system fill.
final class Keycap: NSView {
    private let label: NSTextField

    var text: String {
        get { label.stringValue }
        set {
            label.stringValue = newValue
            setAccessibilityLabel(newValue)
        }
    }

    init(_ text: String, font: NSFont) {
        label = NSTextField(labelWithString: text)
        super.init(frame: .zero)
        label.font = font
        label.textColor = .secondaryLabelColor
        label.translatesAutoresizingMaskIntoConstraints = false
        addSubview(label)
        let padding = font.pointSize / 2
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: leadingAnchor, constant: padding),
            label.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -padding),
            label.topAnchor.constraint(equalTo: topAnchor, constant: padding / 2),
            label.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -padding / 2),
        ])
        wantsLayer = true
        setAccessibilityLabel(text)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override var wantsUpdateLayer: Bool { true }

    // Corners follow the chip's own height; colors resolve per appearance.
    override func updateLayer() {
        layer?.cornerRadius = bounds.height / 4
        layer?.cornerCurve = .continuous
        layer?.backgroundColor = NSColor.quaternarySystemFill.cgColor
    }

    // The radius depends on the height: redraw only when that changes.
    override func setFrameSize(_ newSize: NSSize) {
        let resized = newSize.height != frame.height
        super.setFrameSize(newSize)
        if resized { needsDisplay = true }
    }
}
