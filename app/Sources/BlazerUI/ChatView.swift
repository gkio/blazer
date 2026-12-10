import AppKit

/// One message in a conversation with the assistant.
public struct ChatMessage: Equatable {
    public enum Role: Equatable {
        case user
        case assistant
    }

    public var role: Role
    public var text: String

    public init(role: Role, text: String) {
        self.role = role
        self.text = text
    }
}

/// A conversation with the assistant, below the search bar:
///
///                                   ( question )
///     answer, in plain text with `code`
///     Thinking…
///     ─────────────────────────────────────────────
///                                  ↩ Send  ⌘N New Chat  esc Back
///
/// Quick AI shows only the answers; Chat shows both sides. An AI Command
/// adds the quoted selection above its answer. The footer lists the keys
/// that apply, and hides when there are none.
/// Pure presentation: the container sets the messages as they stream.
public final class ChatView: NSView {
    public let scrollView: NSScrollView = OverlayScrollView()
    private let stack = NSStackView()
    private let footer = NSStackView()
    private let footerLine = NSBox()
    private let thinking = ThinkingLabel()
    private let style: LauncherStyle
    private var bubbles: [MessageView] = []
    private var quote: QuoteView?
    private lazy var footerHeight = footer.heightAnchor.constraint(equalToConstant: 0)

    /// Both sides of the conversation (Chat), or the answers only.
    public var showsConversation = true

    /// Keys for the footer, in order ("↩", "Send"); none hides it.
    public func setHints(_ hints: [(key: String, action: String)]) {
        // Actions on the leading side, the way out (esc) alone at the trailing edge.
        let views = hints.map { hint($0.key, $0.action) }
        footer.setViews(Array(views.dropLast()), in: .leading)
        footer.setViews(Array(views.suffix(1)), in: .trailing)
        footer.isHidden = hints.isEmpty
        footerLine.isHidden = hints.isEmpty
        footerHeight.constant = hints.isEmpty ? 0 : 40
    }

    /// The text an AI Command runs on, quoted above its answer; `nil`
    /// removes it.
    public func setQuote(source: String?, text: String?) {
        quote?.removeFromSuperview()
        quote = nil
        guard let text else { return }
        let view = QuoteView(source: source, text: text, style: style)
        stack.insertArrangedSubview(view, at: 0)
        view.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -style.paddingX * 2).isActive = true
        quote = view
    }

    public init(style: LauncherStyle) {
        self.style = style
        super.init(frame: .zero)

        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = style.paddingX * 0.75
        stack.edgeInsets = NSEdgeInsets(top: style.paddingX * 0.75, left: style.paddingX, bottom: style.paddingX * 0.75, right: style.paddingX)
        stack.translatesAutoresizingMaskIntoConstraints = false
        let document = FlippedView()
        document.translatesAutoresizingMaskIntoConstraints = false
        document.addSubview(stack)
        scrollView.documentView = document
        scrollView.hasVerticalScroller = true
        scrollView.translatesAutoresizingMaskIntoConstraints = false

        footerLine.boxType = .separator
        footer.orientation = .horizontal
        footer.edgeInsets = NSEdgeInsets(top: 0, left: style.paddingX, bottom: 0, right: style.paddingX)
        for view in [scrollView, footerLine, footer] as [NSView] {
            view.translatesAutoresizingMaskIntoConstraints = false
            addSubview(view)
        }
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: document.topAnchor),
            stack.leadingAnchor.constraint(equalTo: document.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: document.trailingAnchor),
            stack.bottomAnchor.constraint(equalTo: document.bottomAnchor),
            document.widthAnchor.constraint(equalTo: scrollView.contentView.widthAnchor),
            scrollView.topAnchor.constraint(equalTo: topAnchor),
            scrollView.leadingAnchor.constraint(equalTo: leadingAnchor),
            scrollView.trailingAnchor.constraint(equalTo: trailingAnchor),
            footerLine.topAnchor.constraint(equalTo: scrollView.bottomAnchor),
            footerLine.leadingAnchor.constraint(equalTo: leadingAnchor),
            footerLine.trailingAnchor.constraint(equalTo: trailingAnchor),
            footer.topAnchor.constraint(equalTo: footerLine.bottomAnchor),
            footer.leadingAnchor.constraint(equalTo: leadingAnchor),
            footer.trailingAnchor.constraint(equalTo: trailingAnchor),
            footer.bottomAnchor.constraint(equalTo: bottomAnchor),
            footerHeight,
        ])
        setHints([])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    /// Shows `messages`; `thinking` adds the indicator after them. Only the
    /// views that changed are touched: while an answer streams, that is the
    /// last message's text.
    public func show(_ messages: [ChatMessage], thinking isThinking: Bool) {
        // A reply that hasn't started yet is the "Thinking" line, not a gap.
        let shown = messages.filter { message in
            message.role == .assistant ? !message.text.isEmpty : showsConversation
        }
        let wasAtBottom = isScrolledToBottom
        while bubbles.count > shown.count { bubbles.removeLast().removeFromSuperview() }
        for (index, message) in shown.enumerated() {
            if index < bubbles.count, bubbles[index].role == message.role {
                bubbles[index].text = message.text
            } else {
                while bubbles.count > index { bubbles.removeLast().removeFromSuperview() }
                let view = MessageView(message, style: style)
                bubbles.append(view)
                stack.insertArrangedSubview(view, at: index + (quote == nil ? 0 : 1))
                view.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -style.paddingX * 2).isActive = true
            }
        }
        if isThinking != (thinking.superview != nil) {
            if isThinking { stack.addArrangedSubview(thinking) } else { stack.removeArrangedSubview(thinking); thinking.removeFromSuperview() }
            thinking.animating = isThinking
        }
        layoutSubtreeIfNeeded()
        // A scroller only when the conversation is taller than the panel;
        // otherwise every streamed word would flash it.
        let overflows = (scrollView.documentView?.frame.height ?? 0) > scrollView.contentView.bounds.height + 1
        if scrollView.hasVerticalScroller != overflows { scrollView.hasVerticalScroller = overflows }
        if wasAtBottom, overflows { scrollToBottom() }
    }

    /// Height that shows the whole conversation, footer included.
    public var contentHeight: CGFloat {
        stack.layoutSubtreeIfNeeded()
        return stack.fittingSize.height + footerHeight.constant + (footerLine.isHidden ? 0 : 1)
    }

    private var isScrolledToBottom: Bool {
        guard let document = scrollView.documentView else { return true }
        return scrollView.contentView.bounds.maxY >= document.frame.height - 4
    }

    private func scrollToBottom() {
        guard let document = scrollView.documentView else { return }
        document.scroll(NSPoint(x: 0, y: max(document.frame.height - scrollView.contentView.bounds.height, 0)))
    }

    private func hint(_ key: String, _ action: String) -> NSView {
        let keycap = Keycap(key, font: style.subtitleFont)
        let label = NSTextField(labelWithString: action)
        label.font = style.subtitleFont
        label.textColor = .secondaryLabelColor
        let group = NSStackView(views: [keycap, label])
        group.setHuggingPriority(.required, for: .horizontal) // grouped, not spread across the footer
        return group
    }
}

/// The document of the transcript: top-down, so it grows downward.
private final class FlippedView: NSView {
    override var isFlipped: Bool { true }
}

/// A question on a quiet bubble at the trailing edge, or an answer as plain
/// selectable text.
private final class MessageView: NSView {
    let role: ChatMessage.Role
    private let label = NSTextField(wrappingLabelWithString: "")
    private let style: LauncherStyle

    var text: String {
        didSet { if text != oldValue { render() } }
    }

    init(_ message: ChatMessage, style: LauncherStyle) {
        role = message.role
        text = message.text
        self.style = style
        super.init(frame: .zero)
        label.isSelectable = true
        label.translatesAutoresizingMaskIntoConstraints = false
        if role == .assistant { label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal) }
        let padding = style.paddingX / 2
        switch role {
        case .assistant:
            addSubview(label)
            NSLayoutConstraint.activate([
                label.topAnchor.constraint(equalTo: topAnchor),
                label.leadingAnchor.constraint(equalTo: leadingAnchor),
                label.trailingAnchor.constraint(lessThanOrEqualTo: trailingAnchor),
                label.bottomAnchor.constraint(equalTo: bottomAnchor),
            ])
        case .user:
            let bubble = RoundedFill(corners: .fixed(14))
            bubble.fill = .tertiarySystemFill
            bubble.translatesAutoresizingMaskIntoConstraints = false
            bubble.addSubview(label)
            addSubview(bubble)
            NSLayoutConstraint.activate([
                label.topAnchor.constraint(equalTo: bubble.topAnchor, constant: padding * 0.8),
                label.bottomAnchor.constraint(equalTo: bubble.bottomAnchor, constant: -padding * 0.8),
                label.leadingAnchor.constraint(equalTo: bubble.leadingAnchor, constant: padding * 1.3),
                label.trailingAnchor.constraint(equalTo: bubble.trailingAnchor, constant: -padding * 1.3),
                bubble.topAnchor.constraint(equalTo: topAnchor),
                bubble.bottomAnchor.constraint(equalTo: bottomAnchor),
                bubble.trailingAnchor.constraint(equalTo: trailingAnchor),
                bubble.widthAnchor.constraint(lessThanOrEqualTo: widthAnchor, multiplier: 0.75),
            ])
        }
        render() // didSet doesn't run for the value set in init
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    /// A question wraps at three quarters of the panel; until a wrapping
    /// label knows that width it has no size of its own, and the bubble
    /// would shrink to nothing.
    override func layout() {
        if role == .user {
            let width = (bounds.width * 0.75 - style.paddingX * 1.3).rounded(.down)
            if width > 0, label.preferredMaxLayoutWidth != width { label.preferredMaxLayoutWidth = width }
        }
        super.layout()
    }

    private func render() {
        label.attributedStringValue = Self.render(text, role: role, style: style)
    }

    /// Plain text with inline Markdown: `code` in a monospaced face, **bold**
    /// and *italic*; anything else stays as typed.
    private static func render(_ text: String, role: ChatMessage.Role, style: LauncherStyle) -> NSAttributedString {
        let font = role == .user ? style.subtitleFont : style.titleFont
        let base: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: NSColor.labelColor]
        let options = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace, failurePolicy: .returnPartiallyParsedIfPossible)
        guard let parsed = try? AttributedString(markdown: text, options: options) else {
            return NSAttributedString(string: text, attributes: base)
        }
        let result = NSMutableAttributedString()
        for run in parsed.runs {
            var attributes = base
            let intent = run.inlinePresentationIntent ?? []
            if intent.contains(.code) {
                attributes[.font] = NSFont.monospacedSystemFont(ofSize: font.pointSize * 0.9, weight: .regular)
                attributes[.backgroundColor] = NSColor.quaternarySystemFill
            } else if intent.contains(.stronglyEmphasized) {
                attributes[.font] = NSFontManager.shared.convert(font, toHaveTrait: .boldFontMask)
            } else if intent.contains(.emphasized) {
                attributes[.font] = NSFontManager.shared.convert(font, toHaveTrait: .italicFontMask)
            }
            if let link = run.link { attributes[.link] = link }
            result.append(NSAttributedString(string: String(parsed[run.range].characters), attributes: attributes))
        }
        return result
    }
}

/// ▎Safari
///  ▎the selected text, in full, wrapped
private final class QuoteView: RoundedFill {
    private let body: NSTextField

    init(source: String?, text: String, style: LauncherStyle) {
        body = NSTextField(wrappingLabelWithString: text.trimmingCharacters(in: .whitespacesAndNewlines))
        super.init(corners: .fixed(10))
        let accent = RoundedFill(corners: .fixed(1.5))
        accent.fill = .systemPurple
        let origin = NSTextField(labelWithString: source ?? "")
        origin.font = .preferredFont(forTextStyle: .caption1)
        origin.textColor = .tertiaryLabelColor
        origin.isHidden = source == nil
        body.font = style.subtitleFont
        body.textColor = .secondaryLabelColor
        body.isSelectable = true
        body.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let lines = NSStackView(views: [origin, body])
        lines.orientation = .vertical
        lines.alignment = .leading
        lines.spacing = 2
        for view in [accent, lines] as [NSView] {
            view.translatesAutoresizingMaskIntoConstraints = false
            addSubview(view)
        }
        NSLayoutConstraint.activate([
            accent.leadingAnchor.constraint(equalTo: leadingAnchor),
            accent.topAnchor.constraint(equalTo: topAnchor),
            accent.bottomAnchor.constraint(equalTo: bottomAnchor),
            accent.widthAnchor.constraint(equalToConstant: 3),
            lines.leadingAnchor.constraint(equalTo: accent.trailingAnchor, constant: 10),
            lines.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
            lines.topAnchor.constraint(equalTo: topAnchor, constant: 7),
            lines.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -7),
            body.widthAnchor.constraint(equalTo: lines.widthAnchor),
        ])
        setAccessibilityElement(true)
        setAccessibilityLabel([source, text].compactMap(\.self).joined(separator: ": "))
    }

    /// A wrapping label has no height of its own until it knows its width.
    override func layout() {
        super.layout()
        let width = body.frame.width
        if width > 0, body.preferredMaxLayoutWidth != width {
            body.preferredMaxLayoutWidth = width
            needsLayout = true
        }
    }
}

/// ● ● ● Thinking: three dots pulsing in turn, as the assistant works.
private final class ThinkingLabel: NSStackView {
    private let dots = (0..<3).map { _ in RoundedFill(corners: .ratio(1 / 2)) }

    var animating = false {
        didSet {
            guard animating != oldValue else { return }
            for (index, dot) in dots.enumerated() {
                guard animating else { dot.layer?.removeAnimation(forKey: "pulse"); continue }
                let pulse = CABasicAnimation(keyPath: "opacity")
                pulse.fromValue = 1
                pulse.toValue = 0.25
                pulse.duration = 0.6
                pulse.autoreverses = true
                pulse.repeatCount = .infinity
                pulse.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
                // Each dot a beat after the one before it.
                pulse.beginTime = CACurrentMediaTime() + Double(index) * 0.2
                dot.layer?.add(pulse, forKey: "pulse")
            }
        }
    }

    init() {
        super.init(frame: .zero)
        for dot in dots {
            dot.fill = .systemPurple
            dot.widthAnchor.constraint(equalToConstant: 6).isActive = true
            dot.heightAnchor.constraint(equalToConstant: 6).isActive = true
        }
        let label = NSTextField(labelWithString: String(localized: "Thinking"))
        label.textColor = .secondaryLabelColor
        label.font = .preferredFont(forTextStyle: .body)
        setViews(dots + [label], in: .leading)
        setCustomSpacing(8, after: dots[2])
        spacing = 4
        alignment = .centerY
        setAccessibilityElement(true)
        setAccessibilityLabel(String(localized: "Thinking"))
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }
}
