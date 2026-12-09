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
        animationBehavior = .none // appears and goes instantly, like Spotlight
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient, .ignoresCycle]
        contentView = content
    }

    // Borderless windows refuse key status by default; the search field needs it.
    override public var canBecomeKey: Bool { true }
    override public var canBecomeMain: Bool { false }

    override public func performKeyEquivalent(with event: NSEvent) -> Bool {
        keyEquivalentHandler?(event) == true || super.performKeyEquivalent(with: event)
    }

    /// Changes the height keeping the top edge fixed; the width never
    /// changes. Never animated: the new height lands in the same frame as
    /// the new rows, as in Spotlight (an animated window frame makes the
    /// content slide and the glass flicker).
    public func setHeight(_ height: CGFloat) {
        var frame = self.frame
        guard frame.height != height else { return }
        frame.origin.y += frame.height - height
        frame.size.height = height
        setFrame(frame, display: true)
    }
}
