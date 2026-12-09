import AppKit

/// One argument in the search bar: a stock control on a rounded system fill,
/// as wide as its text (or placeholder). Text and secure inputs are text
/// fields; choices are a pop-up button.
final class ArgumentPill: NSView {
    let input: ArgumentInput
    /// The control that takes focus: a text field or the pop-up button.
    let control: NSControl
    private let font: NSFont
    private lazy var width = control.widthAnchor.constraint(equalToConstant: 0)

    init(_ input: ArgumentInput, font: NSFont) {
        self.input = input
        self.font = font
        switch input.kind {
        case .text, .secure:
            let field = input.kind == .secure ? NSSecureTextField() : NSTextField()
            field.isBordered = false
            field.drawsBackground = false
            field.focusRingType = .none
            field.usesSingleLineMode = true
            field.cell?.isScrollable = true
            field.placeholderString = input.placeholder
            control = field
        case let .choice(choices):
            let popUp = NSPopUpButton(frame: .zero, pullsDown: false)
            popUp.isBordered = false
            popUp.addItems(withTitles: choices.map(\.title))
            control = popUp
        }
        super.init(frame: .zero)
        control.font = font
        control.setAccessibilityLabel(input.placeholder)
        control.translatesAutoresizingMaskIntoConstraints = false
        addSubview(control)
        let padding = font.pointSize / 2
        NSLayoutConstraint.activate([
            control.leadingAnchor.constraint(equalTo: leadingAnchor, constant: padding),
            control.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -padding),
            control.topAnchor.constraint(equalTo: topAnchor, constant: padding / 2),
            control.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -padding / 2),
        ])
        if control is NSTextField {
            width.isActive = true
            fit()
        }
        wantsLayer = true
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    var value: String {
        switch input.kind {
        case .text, .secure:
            return control.stringValue
        case let .choice(choices):
            let index = (control as? NSPopUpButton)?.indexOfSelectedItem ?? -1
            return choices.indices.contains(index) ? choices[index].value : ""
        }
    }

    var isMissing: Bool { input.isRequired && value.isEmpty }

    /// Width of the text, or of the placeholder while empty.
    func fit() {
        let text = control.stringValue.isEmpty ? input.placeholder : control.stringValue
        let constant = ceil((text as NSString).size(withAttributes: [.font: font]).width) + font.pointSize / 2
        if width.constant != constant { width.constant = constant }
    }

    override var wantsUpdateLayer: Bool { true }

    override func updateLayer() {
        layer?.cornerRadius = bounds.height / 4
        layer?.cornerCurve = .continuous
        layer?.backgroundColor = NSColor.quaternarySystemFill.cgColor
    }

    override func setFrameSize(_ newSize: NSSize) {
        let resized = newSize.height != frame.height
        super.setFrameSize(newSize)
        if resized { needsDisplay = true }
    }
}
