import AppKit

/// A chip as Spotlight shows quick keys on result rows ("sm", "⌥S", "⌘1"):
/// a label on a rounded system fill. Sized and laid out by frames, like the
/// rows it sits in.
final class Keycap: RoundedFill {
    private let label: NSTextField
    private let padding: CGFloat
    /// Chips narrower than this widen to it (a column of ⌘-numbers).
    var minimumWidth: CGFloat = 0 {
        didSet { invalidateIntrinsicContentSize() }
    }

    var text: String {
        get { label.stringValue }
        set {
            guard newValue != label.stringValue else { return }
            label.stringValue = newValue
            setAccessibilityLabel(newValue)
            invalidateIntrinsicContentSize()
            needsLayout = true
        }
    }

    init(_ text: String, font: NSFont) {
        label = NSTextField(labelWithString: text)
        padding = font.pointSize / 2
        super.init(corners: .ratio(1 / 4))
        label.font = font
        label.textColor = .secondaryLabelColor
        addSubview(label)
        setAccessibilityLabel(text)
    }

    override var intrinsicContentSize: NSSize {
        let text = label.intrinsicContentSize
        return NSSize(width: max(text.width + padding * 2, minimumWidth), height: text.height + padding)
    }

    override func layout() {
        super.layout()
        let inner = bounds.insetBy(dx: padding, dy: padding / 2)
        label.frame = backingAlignedRect(label.frame(forAlignmentRect: inner), options: .alignAllEdgesNearest)
    }
}
