import AppKit

/// A transient glass bubble for short confirmations ("Copied"). One panel,
/// built on first use and reused: a new message replaces the shown one and
/// restarts its timer.
public final class HUD {
    private let style: LauncherStyle
    private let seconds: Double
    /// Distance of the bubble from the bottom, as a fraction of the screen.
    private let bottomRatio: CGFloat
    private let label = NSTextField(labelWithString: "")
    private lazy var panel = makePanel()
    private var dismissal: Task<Void, Never>?

    public init(style: LauncherStyle, seconds: Double, bottomRatio: CGFloat) {
        self.style = style
        self.seconds = seconds
        self.bottomRatio = bottomRatio
    }

    public func show(_ text: String) {
        guard let screen = NSScreen.withMouse ?? NSScreen.main else { return }
        label.stringValue = text
        let size = NSSize(width: label.intrinsicContentSize.width + style.paddingX * 2, height: style.rowHeight)
        let visible = screen.visibleFrame
        let origin = NSPoint(x: visible.midX - size.width / 2, y: visible.minY + visible.height * bottomRatio)
        panel.setFrame(NSRect(origin: origin, size: size), display: true)
        // A zero-length animation replaces a fade still running; setting
        // the value directly would not stop it.
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0
            panel.animator().alphaValue = 1
        }
        panel.orderFrontRegardless()

        dismissal?.cancel()
        dismissal = Task { [weak self, seconds, fade = style.animationSeconds] in
            try? await Task.sleep(for: .seconds(seconds))
            guard !Task.isCancelled, let panel = self?.panel else { return }
            await NSAnimationContext.runAnimationGroup { context in
                context.duration = fade
                panel.animator().alphaValue = 0
            }
            // A newer message may have arrived during the fade.
            guard !Task.isCancelled else { return }
            panel.orderOut(nil)
        }
    }

    private func makePanel() -> NSPanel {
        label.font = style.titleFont
        label.translatesAutoresizingMaskIntoConstraints = false
        let content = NSView()
        content.addSubview(label)
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: style.paddingX),
            label.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -style.paddingX),
            label.centerYAnchor.constraint(equalTo: content.centerYAnchor),
        ])
        let glass = NSGlassEffectView()
        glass.cornerRadius = style.rowHeight / 2
        glass.contentView = content

        let panel = NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.level = .statusBar
        panel.ignoresMouseEvents = true
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        panel.contentView = glass
        return panel
    }
}

extension NSScreen {
    /// The screen under the mouse pointer: where the user is looking.
    public static var withMouse: NSScreen? {
        let point = NSEvent.mouseLocation
        return screens.first { NSMouseInRect(point, $0.frame, false) }
    }
}
