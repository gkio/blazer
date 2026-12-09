import AppKit

/// The selected row in detail, beside the list in views (Clipboard History,
/// Snippets...). The content fills the top: a picture at the pane's width,
/// text in a monospaced face, or the item's icon. "Information" rows sit at
/// the bottom, as in Raycast. Stock controls throughout.
public final class PreviewPane: NSView {
    private let picture = NSImageView()
    private let icon = NSImageView()
    private let title = NSTextField(labelWithString: "")
    private let text = NSTextField(wrappingLabelWithString: "")
    private let information = NSStackView()
    private let details = NSStackView()
    private let style: LauncherStyle
    private lazy var pictureHeight = picture.heightAnchor.constraint(equalToConstant: 0)
    /// height ÷ width of the shown picture.
    private var pictureAspect: CGFloat = 0

    init(style: LauncherStyle) {
        self.style = style
        super.init(frame: .zero)
        let padding = style.paddingX

        picture.imageScaling = .scaleProportionallyUpOrDown
        picture.imageAlignment = .alignTop
        // A picture's natural size is its pixel size: it must yield to the
        // pane (and the window's fixed width), never push them.
        for axis in [NSLayoutConstraint.Orientation.horizontal, .vertical] {
            picture.setContentCompressionResistancePriority(.defaultLow, for: axis)
            picture.setContentHuggingPriority(.defaultLow, for: axis)
        }
        icon.imageScaling = .scaleProportionallyUpOrDown
        title.font = style.titleFont
        title.alignment = .center
        title.lineBreakMode = .byTruncatingMiddle
        text.font = .monospacedSystemFont(ofSize: style.subtitleFont.pointSize, weight: .regular)
        text.isSelectable = true
        text.setContentCompressionResistancePriority(.defaultLow, for: .vertical)

        // Content, top-aligned.
        let content = NSStackView(views: [picture, icon, title, text])
        content.orientation = .vertical
        content.alignment = .centerX
        content.spacing = padding / 2

        // Information, bottom-aligned.
        let heading = NSTextField(labelWithString: String(localized: "Information"))
        heading.font = style.subtitleFont
        heading.textColor = .secondaryLabelColor
        details.orientation = .vertical
        details.spacing = 2
        information.setViews([heading, details], in: .top)
        information.orientation = .vertical
        information.alignment = .leading
        information.spacing = padding / 2

        for view in [content, information] {
            view.translatesAutoresizingMaskIntoConstraints = false
            addSubview(view)
        }
        NSLayoutConstraint.activate([
            content.topAnchor.constraint(equalTo: topAnchor, constant: padding),
            content.leadingAnchor.constraint(equalTo: leadingAnchor, constant: padding),
            content.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -padding),
            content.bottomAnchor.constraint(lessThanOrEqualTo: information.topAnchor, constant: -padding),
            information.leadingAnchor.constraint(equalTo: leadingAnchor, constant: padding),
            information.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -padding),
            information.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -padding),
            details.widthAnchor.constraint(equalTo: information.widthAnchor),
            picture.widthAnchor.constraint(equalTo: content.widthAnchor),
            pictureHeight,
            text.widthAnchor.constraint(equalTo: content.widthAnchor),
            title.widthAnchor.constraint(equalTo: content.widthAnchor),
            icon.widthAnchor.constraint(equalToConstant: style.iconSize * 2),
            icon.heightAnchor.constraint(equalToConstant: style.iconSize * 2),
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
        for (index, detail) in (content?.details ?? []).enumerated() {
            details.addArrangedSubview(DetailRow(detail, striped: index.isMultiple(of: 2), style: style))
        }
        information.isHidden = details.arrangedSubviews.isEmpty
    }
}

/// label ········ [icon] value, every other row on a quiet rounded fill.
private final class DetailRow: NSView {
    private let striped: Bool

    init(_ detail: PreviewDetail, striped: Bool, style: LauncherStyle) {
        self.striped = striped
        super.init(frame: .zero)
        let name = NSTextField(labelWithString: detail.label)
        name.font = style.subtitleFont
        name.textColor = .secondaryLabelColor
        let value = NSTextField(labelWithString: detail.value)
        value.font = style.subtitleFont
        value.alignment = .right
        value.lineBreakMode = .byTruncatingMiddle
        value.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        var views: [NSView] = [name, NSView()]
        if let image = detail.icon {
            let icon = NSImageView(image: image)
            icon.imageScaling = .scaleProportionallyUpOrDown
            let side = style.subtitleFont.pointSize * 1.4
            icon.widthAnchor.constraint(equalToConstant: side).isActive = true
            icon.heightAnchor.constraint(equalToConstant: side).isActive = true
            views.append(icon)
        }
        views.append(value)
        let row = NSStackView(views: views)
        row.spacing = 6
        row.edgeInsets = NSEdgeInsets(top: 7, left: style.paddingX / 2, bottom: 7, right: style.paddingX / 2)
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
        setAccessibilityLabel("\(detail.label): \(detail.value)")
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
