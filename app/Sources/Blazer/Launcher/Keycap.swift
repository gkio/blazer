import AppKit

/// A quick-key chip ("⌥ S", "✦A"), as Spotlight shows them on result rows:
/// a label on a rounded system fill.
final class Keycap: NSView {
    private let label: NSTextField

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

    override func layout() {
        super.layout()
        needsDisplay = true
    }
}
