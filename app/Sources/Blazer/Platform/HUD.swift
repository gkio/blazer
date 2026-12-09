import AppKit
import BlazerCore

/// A transient glass bubble for short confirmations ("Copied").
final class HUD {
    private let theme: Appearance
    private var panel: NSPanel?
    private var dismissal: Task<Void, Never>?

    init(theme: Appearance) {
        self.theme = theme
    }

    func show(_ text: String) {
        let label = NSTextField(labelWithString: text)
        label.font = Typography.font(theme.titleTextStyle)
        label.translatesAutoresizingMaskIntoConstraints = false

        let glass = NSGlassEffectView()
        glass.cornerRadius = theme.rowHeight / 2
        let content = NSView()
        content.addSubview(label)
        glass.contentView = content
        let padding = theme.searchPaddingX
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: padding),
            label.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -padding),
            label.centerYAnchor.constraint(equalTo: content.centerYAnchor),
        ])

        let size = NSSize(width: label.intrinsicContentSize.width + padding * 2, height: theme.rowHeight)
        let panel = self.panel ?? Self.makePanel()
        panel.contentView = glass
        guard let screen = NSScreen.withMouse ?? NSScreen.main else { return }
        let frame = screen.visibleFrame
        panel.setFrame(NSRect(x: frame.midX - size.width / 2, y: frame.minY + frame.height * theme.hudBottomRatio, width: size.width, height: size.height), display: true)
        panel.alphaValue = 1
        panel.orderFrontRegardless()
        self.panel = panel

        dismissal?.cancel()
        dismissal = Task { [weak self, theme] in
            try? await Task.sleep(for: .seconds(theme.hudSeconds))
            guard !Task.isCancelled else { return }
            await NSAnimationContext.runAnimationGroup { context in
                context.duration = theme.animationSeconds
                self?.panel?.animator().alphaValue = 0
            }
            self?.panel?.orderOut(nil)
        }
    }

    private static func makePanel() -> NSPanel {
        let panel = NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.level = .statusBar
        panel.ignoresMouseEvents = true
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        return panel
    }
}

extension NSScreen {
    /// The screen under the mouse pointer: where the user is looking.
    static var withMouse: NSScreen? {
        let point = NSEvent.mouseLocation
        return screens.first { NSMouseInRect(point, $0.frame, false) }
    }
}
