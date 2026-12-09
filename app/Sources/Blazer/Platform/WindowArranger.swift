import AppKit
import ApplicationServices
import BlazerCore

/// Moves and resizes the frontmost app's focused window through
/// Accessibility. The engine decides the target frame; this reads the
/// window and screens, converts coordinates and writes only what changed.
struct WindowArranger {
    let engine: Engine

    func arrange(_ action: String) {
        guard AXIsProcessTrusted() else {
            AccessibilityPermission.request()
            return
        }
        // ponytail: the focused window is read per press (~1 ms); cache it per
        // pid with an AXObserver if presses ever need to be faster.
        guard let app = NSWorkspace.shared.frontmostApplication,
              let window: AXUIElement = AXUIElementCreateApplication(app.processIdentifier).attribute(kAXFocusedWindowAttribute),
              let frame = window.cocoaFrame else { return }
        let screens = NSScreen.screens
        let mouse = NSEvent.mouseLocation
        let context = WindowContext(
            // Equal AX elements hash equally: a stable id without private API.
            windowId: UInt64(CFHash(window)),
            frame: WindowRect(frame),
            screens: screens.map { WindowScreen(frame: WindowRect($0.frame), visibleFrame: WindowRect($0.visibleFrame)) },
            cursorScreen: screens.firstIndex { NSMouseInRect(mouse, $0.frame, false) }.map(UInt32.init)
        )
        guard let target = engine.arrangeWindow(action: action, context: context) else { return }
        let goal = CGRect(target.frame)
        Self.withoutEnhancedUI(of: app.processIdentifier) {
            if target.settle {
                window.setSize(goal.size)
                window.setCocoaOrigin(goal)
                window.setSize(goal.size)
            } else {
                if target.setPosition { window.setCocoaOrigin(goal) }
                if target.setSize { window.setSize(goal.size) }
            }
        }
        // Apps that snap sizes (terminals) land elsewhere; report where.
        if let landed = window.cocoaFrame, landed != goal {
            engine.windowMoved(windowId: context.windowId, frame: WindowRect(landed))
        }
    }

    /// Apps with AXEnhancedUserInterface on (set by assistive tools) animate
    /// and fight AX writes; it is turned off around them and restored.
    private static func withoutEnhancedUI(of pid: pid_t, _ writes: () -> Void) {
        let app = AXUIElementCreateApplication(pid)
        let attribute = "AXEnhancedUserInterface" as CFString
        var value: CFTypeRef?
        let enhanced = AXUIElementCopyAttributeValue(app, attribute, &value) == .success && (value as? Bool) == true
        if enhanced { AXUIElementSetAttributeValue(app, attribute, kCFBooleanFalse) }
        writes()
        if enhanced { AXUIElementSetAttributeValue(app, attribute, kCFBooleanTrue) }
    }
}

// MARK: - AX helpers

/// AX uses top-left origin on the primary screen; Cocoa uses bottom-left.
private var primaryScreenHeight: CGFloat { NSScreen.screens.first?.frame.maxY ?? 0 }

private extension AXUIElement {
    func attribute<T>(_ name: String) -> T? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(self, name as CFString, &value) == .success else { return nil }
        return value as? T
    }

    var cocoaFrame: CGRect? {
        guard let position: AXValue = attribute(kAXPositionAttribute),
              let extent: AXValue = attribute(kAXSizeAttribute) else { return nil }
        var origin = CGPoint.zero
        var size = CGSize.zero
        guard AXValueGetValue(position, .cgPoint, &origin), AXValueGetValue(extent, .cgSize, &size) else { return nil }
        return CGRect(x: origin.x, y: primaryScreenHeight - origin.y - size.height, width: size.width, height: size.height)
    }

    func setCocoaOrigin(_ frame: CGRect) {
        var origin = CGPoint(x: frame.minX, y: primaryScreenHeight - frame.minY - frame.height)
        if let value = AXValueCreate(.cgPoint, &origin) { AXUIElementSetAttributeValue(self, kAXPositionAttribute as CFString, value) }
    }

    func setSize(_ size: CGSize) {
        var size = size
        if let value = AXValueCreate(.cgSize, &size) { AXUIElementSetAttributeValue(self, kAXSizeAttribute as CFString, value) }
    }
}

private extension WindowRect {
    init(_ rect: CGRect) {
        self.init(x: rect.minX, y: rect.minY, width: rect.width, height: rect.height)
    }
}

private extension CGRect {
    init(_ rect: WindowRect) {
        self.init(x: rect.x, y: rect.y, width: rect.width, height: rect.height)
    }
}
