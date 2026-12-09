import AppKit

/// The selected row in detail, beside the list in plugin views (Clipboard
/// History, Snippets...): the content itself (a picture filling the pane,
/// text, or the item's icon), then an "Information" section of
/// label · value rows. Stock controls throughout.
public final class PreviewPane: NSView {
    private let picture = NSImageView()
    private let icon = NSImageView()
    private let title = NSTextField(labelWithString: "")
    private let text = NSTextField(wrappingLabelWithString: "")
    private let informationTitle = NSTextField(labelWithString: String(localized: "Information"))
    private let details = NSStackView()
    private let style: LauncherStyle
    private lazy var pictureHeight = picture.heightAnchor.constraint(equalToConstant: 0)
    /// height ÷ width of the shown picture.
    private var pictureAspect: CGFloat = 0

    init(style: LauncherStyle) {
        self.style = style
        super.init(frame: .zero)
        picture.imageScaling = .scaleProportionallyUpOrDown
        // A picture's natural size is its pixel size: it must yield to the
        // pane (and the window's fixed width), never push them.
        for axis in [NSLayoutConstraint.Orientation.horizontal, .vertical] {
            picture.setContentCompressionResistancePriority(.defaultLow, for: axis)
            picture.setContentHuggingPriority(.defaultLow, for: axis)
        }
        picture.wantsLayer = true
        picture.layer?.cornerRadius = style.cornerRadius / 3
        picture.layer?.cornerCurve = .continuous
        picture.layer?.masksToBounds = true
        icon.imageScaling = .scaleProportionallyUpOrDown
        title.font = style.titleFont
        title.alignment = .center
        title.lineBreakMode = .byTruncatingMiddle
        text.font = style.subtitleFont
        text.isSelectable = true
        text.maximumNumberOfLines = 12
        informationTitle.font = style.subtitleFont
        informationTitle.textColor = .secondaryLabelColor
        details.orientation = .vertical
        details.spacing = 2

        let padding = style.paddingX
        let stack = NSStackView(views: [picture, icon, title, text, informationTitle, details])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = padding / 2
        stack.setCustomSpacing(padding, after: text)
        stack.setCustomSpacing(padding, after: picture)
        stack.edgeInsets = NSEdgeInsets(top: padding, left: padding, bottom: padding, right: padding)
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        let inner = stack.widthAnchor
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: topAnchor),
            stack.leadingAnchor.constraint(equalTo: leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor),
            stack.bottomAnchor.constraint(lessThanOrEqualTo: bottomAnchor),
            picture.widthAnchor.constraint(equalTo: inner, constant: -2 * padding),
            pictureHeight,
            icon.widthAnchor.constraint(equalToConstant: style.iconSize * 2),
            icon.heightAnchor.constraint(equalToConstant: style.iconSize * 2),
            icon.centerXAnchor.constraint(equalTo: stack.centerXAnchor),
            title.widthAnchor.constraint(equalTo: inner, constant: -2 * padding),
            text.widthAnchor.constraint(equalTo: inner, constant: -2 * padding),
            details.widthAnchor.constraint(equalTo: inner, constant: -2 * padding),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    /// The picture is as tall as its aspect needs at the pane's width, up to
    /// half the pane; known only once the pane is laid out.
    override public func layout() {
        let width = bounds.width - 2 * style.paddingX
        let height = min(width * pictureAspect, bounds.height / 2).rounded()
        if width > 0, pictureHeight.constant != height { pictureHeight.constant = height }
        super.layout()
    }

    /// Shows `content`; `nil` clears the pane.
    public func show(_ content: PreviewContent?) {
        var pictureImage: NSImage?, iconImage: NSImage?, body: String?
        switch content?.media {
        case let .picture(image): pictureImage = image
        case let .icon(image): iconImage = image
        case let .text(string): body = string
        case nil: break
        }
        picture.image = pictureImage
        picture.isHidden = pictureImage == nil
        pictureAspect = pictureImage.map { $0.size.width > 0 ? $0.size.height / $0.size.width : 0 } ?? 0
        needsLayout = true
        icon.image = iconImage
        icon.isHidden = iconImage == nil
        title.stringValue = content?.title ?? ""
        title.isHidden = iconImage == nil || content?.title == nil
        text.stringValue = body ?? ""
        text.isHidden = body == nil

        details.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for (index, (label, value)) in (content?.details ?? []).enumerated() {
            details.addArrangedSubview(DetailRow(label: label, value: value, striped: index.isMultiple(of: 2), style: style))
        }
        informationTitle.isHidden = details.arrangedSubviews.isEmpty
        details.isHidden = details.arrangedSubviews.isEmpty
    }
}

/// label ········ value, every other row on a quiet rounded fill.
private final class DetailRow: NSView {
    private let striped: Bool

    init(label: String, value: String, striped: Bool, style: LauncherStyle) {
        self.striped = striped
        super.init(frame: .zero)
        let name = NSTextField(labelWithString: label)
        name.font = style.subtitleFont
        name.textColor = .secondaryLabelColor
        let content = NSTextField(labelWithString: value)
        content.font = style.subtitleFont
        content.alignment = .right
        content.lineBreakMode = .byTruncatingMiddle
        content.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let row = NSStackView(views: [name, NSView(), content])
        row.edgeInsets = NSEdgeInsets(top: 6, left: style.paddingX / 2, bottom: 6, right: style.paddingX / 2)
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: leadingAnchor),
            row.trailingAnchor.constraint(equalTo: trailingAnchor),
            row.topAnchor.constraint(equalTo: topAnchor),
            row.bottomAnchor.constraint(equalTo: bottomAnchor),
        ])
        wantsLayer = true
        setAccessibilityElement(true)
        setAccessibilityLabel("\(label): \(value)")
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override var wantsUpdateLayer: Bool { true }

    override func updateLayer() {
        layer?.cornerRadius = 8
        layer?.cornerCurve = .continuous
        layer?.backgroundColor = striped ? NSColor.quaternarySystemFill.cgColor : nil
    }
}
