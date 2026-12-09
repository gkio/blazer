import AppKit

/// The launcher window: a borderless, non-activating panel. It takes keyboard
/// focus without activating the app, so the app the user came from stays
/// frontmost and receives launches, pastes and focus when the panel hides.
public final class LauncherWindow: NSPanel {
    /// Gets first pick at key equivalents (⌘K, action shortcuts).
    public var keyEquivalentHandler: ((NSEvent) -> Bool)?

    public init(content: NSView) {
        super.init(
            contentRect: content.frame,
            styleMask: [.borderless, .nonactivatingPanel, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        level = .floating
        isMovable = false
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        animationBehavior = .utilityWindow
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient, .ignoresCycle]
        contentView = content
    }

    // Borderless windows refuse key status by default; the search field needs it.
    override public var canBecomeKey: Bool { true }
    override public var canBecomeMain: Bool { false }

    override public func performKeyEquivalent(with event: NSEvent) -> Bool {
        keyEquivalentHandler?(event) == true || super.performKeyEquivalent(with: event)
    }

    /// Changes the height keeping the top edge fixed; the width never changes.
    public func setHeight(_ height: CGFloat, animated: Bool, duration: Double) {
        var frame = self.frame
        guard frame.height != height else { return }
        frame.origin.y += frame.height - height
        frame.size.height = height
        guard animated, isVisible else {
            setFrame(frame, display: true)
            return
        }
        NSAnimationContext.runAnimationGroup { context in
            context.duration = duration
            context.timingFunction = CAMediaTimingFunction(name: .easeOut)
            animator().setFrame(frame, display: true)
        }
    }
}
