import AppKit

/// A scroll view whose scrollers are always the thin overlay kind: hidden
/// until the content scrolls, then fading out, as in Spotlight and Finder.
///
/// With "Show scroll bars: Automatic" and a mouse attached, AppKit switches
/// every scroll view to legacy scrollers (always drawn, with a track) and
/// switches them back on `preferredScrollerStyleDidChangeNotification`.
/// Pinning the style here covers both, so no caller needs to observe it.
/// Keep scrollers stock: an `NSScroller` subclass, accessory views or
/// placards make AppKit fall back to legacy scrollers.
public final class OverlayScrollView: NSScrollView {
    public override init(frame: NSRect) {
        super.init(frame: frame)
        drawsBackground = false
        autohidesScrollers = true
        hasHorizontalScroller = false
        scrollerStyle = .overlay
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    public override var scrollerStyle: NSScroller.Style {
        get { .overlay }
        set { super.scrollerStyle = .overlay }
    }
}
