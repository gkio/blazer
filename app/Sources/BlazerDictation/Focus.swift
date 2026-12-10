// Selected text in the frontmost app (Edit mode).
// Accessibility calls are synchronous IPC into another app, so they run on `axQueue` with a short
// timeout: a slow or hung app can never stall Blazer's main thread or the key press.
import AppKit
import ApplicationServices

let axQueue = DispatchQueue(label: "blazer.dictation.ax", qos: .userInteractive)

struct FocusInfo {
    var selection: String?      // non-empty only when text is selected
    var element: AXUIElement?   // the focused field (the dictionary watches it after a paste)
}

private var manualAXEnabled = Set<pid_t>()   // axQueue only

/// Call on `axQueue`. `frontPID`: the front app, captured on the main thread (NSWorkspace is stale off-main).
func readFocus(frontPID: pid_t?) -> FocusInfo {
    guard let el = focusedElement(frontPID: frontPID) else { return FocusInfo() }
    var info = FocusInfo(element: el)
    var v: CFTypeRef?
    if AXUIElementCopyAttributeValue(el, kAXSelectedTextAttribute as CFString, &v) == .success,
       let s = v as? String, !s.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
        info.selection = s
    }
    return info
}

/// Main thread. What's selected in one of Blazer's own fields; no element, so the dictionary doesn't watch it.
func ownFocus(in window: NSWindow) -> FocusInfo {
    guard let field = window.firstResponder as? NSTextView else { return FocusInfo() }
    let selected = (field.string as NSString).substring(with: field.selectedRange())
    return FocusInfo(selection: selected.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : selected)
}

private func focusedElement(frontPID: pid_t?) -> AXUIElement? {
    // The system-wide focused element is whatever actually has keyboard focus right now.
    let system = AXUIElementCreateSystemWide()
    AXUIElementSetMessagingTimeout(system, 1.0)   // first query into an app can be slow; nothing waits on it but delivery
    var v: CFTypeRef?
    if AXUIElementCopyAttributeValue(system, kAXFocusedUIElementAttribute as CFString, &v) == .success, let v {
        return (v as! AXUIElement)
    }
    guard let pid = frontPID else { return nil }
    let appEl = AXUIElementCreateApplication(pid)
    AXUIElementSetMessagingTimeout(appEl, 1.0)
    if AXUIElementCopyAttributeValue(appEl, kAXFocusedUIElementAttribute as CFString, &v) == .success, let v {
        return (v as! AXUIElement)
    }
    // Electron apps (Slack, VS Code, Discord…) build their accessibility tree only after this is set.
    // Harmless for other apps; done once per process.
    guard !manualAXEnabled.contains(pid) else { return nil }
    manualAXEnabled.insert(pid)
    AXUIElementSetAttributeValue(appEl, "AXManualAccessibility" as CFString, kCFBooleanTrue)
    if AXUIElementCopyAttributeValue(appEl, kAXFocusedUIElementAttribute as CFString, &v) == .success, let v {
        return (v as! AXUIElement)
    }
    return nil
}
