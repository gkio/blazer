import AppKit
import BlazerCore

/// The launcher window: a borderless, non-activating panel. It takes keyboard
/// focus without activating Blazer, so the app the user came from stays
/// frontmost and receives launches, pastes and focus when the panel hides.
final class LauncherPanel: NSPanel {
    /// Gets first pick at key equivalents (⌘K, action shortcuts).
    var keyEquivalentHandler: ((NSEvent) -> Bool)?

    init(theme: Appearance, content: NSView) {
        super.init(
            contentRect: NSRect(x: 0, y: 0, width: theme.windowWidth, height: theme.searchBarHeight),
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
        contentView = Self.glass(theme, content: content)
    }

    // Borderless windows refuse key status by default; the search field needs it.
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        keyEquivalentHandler?(event) == true || super.performKeyEquivalent(with: event)
    }

    /// Liquid Glass background. Content must live in `contentView`, the only
    /// place AppKit guarantees it renders inside the glass; clipping the layer
    /// with a continuous curve avoids stray shadows at the corners (pattern
    /// from lwouis/alt-tab-macos).
    private static func glass(_ theme: Appearance, content: NSView) -> NSView {
        let glass = NSGlassEffectView()
        glass.style = theme.glassStyle == "clear" ? .clear : .regular
        glass.cornerRadius = theme.cornerRadius
        glass.contentView = content
        glass.wantsLayer = true
        glass.layer?.masksToBounds = true
        glass.layer?.cornerCurve = .continuous
        glass.layer?.cornerRadius = theme.cornerRadius
        return glass
    }
}
