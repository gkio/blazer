import AppKit

/// The selected row in detail, beside the list in plugin views (Clipboard
/// History, Snippets, Files...): image, title, text and label · value
/// details, all stock controls.
public final class PreviewPane: NSView {
    private let image = NSImageView()
    private let title = NSTextField(labelWithString: "")
    private let subtitle = NSTextField(labelWithString: "")
    private let text = NSTextField(wrappingLabelWithString: "")
    private let details = NSGridView()

    init(style: LauncherStyle) {
        super.init(frame: .zero)
        image.imageScaling = .scaleProportionallyUpOrDown
        title.font = style.titleFont
        title.alignment = .center
        title.lineBreakMode = .byTruncatingMiddle
        subtitle.font = style.subtitleFont
        subtitle.textColor = .secondaryLabelColor
        subtitle.alignment = .center
        text.font = style.subtitleFont
        text.isSelectable = true
        details.columnSpacing = 8
        details.rowSpacing = 4

        let stack = NSStackView(views: [image, title, subtitle, text, details])
        stack.orientation = .vertical
        stack.alignment = .centerX
        stack.edgeInsets = NSEdgeInsets(top: style.paddingX, left: style.paddingX, bottom: style.paddingX, right: style.paddingX)
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            image.widthAnchor.constraint(equalToConstant: style.iconSize * 3),
            image.heightAnchor.constraint(equalToConstant: style.iconSize * 3),
            stack.topAnchor.constraint(equalTo: topAnchor),
            stack.leadingAnchor.constraint(equalTo: leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor),
            stack.bottomAnchor.constraint(lessThanOrEqualTo: bottomAnchor),
            text.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -2 * style.paddingX),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    /// Shows `preview`; `nil` clears the pane.
    public func show(_ preview: PreviewContent?) {
        image.image = preview?.image
        image.isHidden = preview?.image == nil
        title.stringValue = preview?.title ?? ""
        subtitle.stringValue = preview?.subtitle ?? ""
        subtitle.isHidden = preview?.subtitle == nil
        text.stringValue = preview?.text ?? ""
        text.isHidden = preview?.text == nil
        while details.numberOfRows > 0 { details.removeRow(at: 0) }
        for (label, value) in preview?.details ?? [] {
            let name = NSTextField(labelWithString: label)
            name.textColor = .secondaryLabelColor
            name.alignment = .right
            details.addRow(with: [name, NSTextField(labelWithString: value)])
        }
        details.isHidden = details.numberOfRows == 0
    }
}
