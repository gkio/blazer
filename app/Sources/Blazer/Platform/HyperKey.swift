import ApplicationServices
import BlazerCore
import Foundation
import IOKit.hid

/// Hyper Key: while the source key (Caps Lock by default) is
/// held, every key event carries ⌃⌥⇧⌘, so `hyper+a` works anywhere.
///
/// Mechanism (as in ospfranco/sol, royxue/hyperlayer, HyprMac): each
/// keyboard's `UserKeyMapping` remaps the source key to an otherwise unused
/// proxy key (F18), and a session event tap tracks the proxy and rewrites
/// modifier flags. The tap runs on its own thread because it sits in the path
/// of every keystroke system-wide: a busy main thread must never add typing
/// latency.
///
/// The mapping is not durable: keyboards rebuilt on wake, reconnected over
/// Bluetooth or plugged in later come without it, and the system can empty a
/// keyboard's list. So it is re-checked per keyboard when one arrives and on
/// a slow timer, and rewritten when any keyboard lacks it.
final class HyperKey {
    private let config: BlazerCore.HyperKey
    private var tap: EventTapThread?
    private var arrivals: KeyboardArrivals?
    private var recheck: Timer?

    init(config: BlazerCore.HyperKey) {
        self.config = config
    }

    /// Returns false when Accessibility permission is missing.
    func start() -> Bool {
        guard AXIsProcessTrusted() else { return false }
        let tap = EventTapThread(proxyKeyCode: Int64(config.proxyKeyCode), flags: hyperFlags)
        guard tap.start() else {
            log.error("hyper key: event tap not created")
            return false
        }
        self.tap = tap
        ensureMapping()
        // A keyboard's event service shows up a beat after its registry entry.
        arrivals = KeyboardArrivals { [weak self] in
            for delay in [1.0, 4.0] {
                DispatchQueue.main.asyncAfter(deadline: .now() + delay) { self?.ensureMapping() }
            }
        }
        // ponytail: safety net for resets nothing announces (seen 2026-12-09:
        // both keyboards emptied, no wake since boot); drop it once the
        // trigger is known and observable.
        recheck = Timer.scheduledTimer(withTimeInterval: 30, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.ensureMapping() }
        }
        return true
    }

    func stop() {
        guard let tap else { return }
        tap.stop()
        self.tap = nil
        arrivals = nil
        recheck?.invalidate()
        recheck = nil
        KeyMapping.remove(entry)
    }

    private func ensureMapping() {
        KeyMapping.install(entry)
    }

    private var entry: KeyMapping.Entry {
        [KeyMapping.source: config.sourceUsage, KeyMapping.destination: config.proxyUsage]
    }

    private var hyperFlags: CGEventFlags {
        var flags: CGEventFlags = [.maskCommand, .maskControl, .maskAlternate]
        if config.includeShift { flags.insert(.maskShift) }
        return flags
    }
}

/// `UserKeyMapping` on the keyboards' HID event services, through `hidutil`:
/// it holds the private `com.apple.private.hid.client.service-protected`
/// entitlement. In-process, `IOHIDServiceClientSetProperty` on a keyboard is
/// refused for Blazer even with Input Monitoring granted.
nonisolated private enum KeyMapping {
    typealias Entry = [String: UInt64]
    static let source = "HIDKeyboardModifierMappingSrc"
    static let destination = "HIDKeyboardModifierMappingDst"
    private static let keyboards = #"{"PrimaryUsagePage":1,"PrimaryUsage":6}"#
    private static let tool = URL(filePath: "/usr/bin/hidutil")

    /// Writes `entry` when a keyboard lacks it, keeping the other entries
    /// and replacing any other mapping of the same source key.
    static func install(_ entry: Entry) {
        guard let lists = perKeyboard() else { return }
        let missing = lists.filter { !$0.contains(entry) }.count
        guard missing > 0 else { return }
        // ponytail: one list for every keyboard (hidutil can't match a
        // RegistryID), so a remap set on one keyboard alone spreads to all;
        // match VendorID+ProductID+LocationID per keyboard if that matters.
        set(unique(lists.joined().filter { $0[source] != entry[source] }) + [entry], matching: keyboards)
        let still = (perKeyboard() ?? []).filter { !$0.contains(entry) }.count
        log.notice("hyper key: mapped \(missing) of \(lists.count) keyboard(s), \(still) still unmapped")
    }

    /// Takes `entry` off every service, the system-wide default included,
    /// where earlier builds put it.
    static func remove(_ entry: Entry) {
        set(unique((perKeyboard() ?? []).joined().filter { $0 != entry }), matching: nil)
    }

    /// Each keyboard's list. `hidutil --get` prints a table: one row per
    /// service, its value an OpenStep plist.
    private static func perKeyboard() -> [[Entry]]? {
        guard let output = run(["property", "--matching", keyboards, "--get", "UserKeyMapping"]) else { return nil }
        let lists = parse(String(decoding: output, as: UTF8.self))
        if lists.isEmpty { log.error("hyper key: hidutil lists no keyboards") }
        return lists
    }

    static func parse(_ table: String) -> [[Entry]] {
        table.split(separator: /\n(?=[0-9a-fA-F]+\s+UserKeyMapping\s)/).dropFirst().map { row in
            let value = row.split(separator: "UserKeyMapping", maxSplits: 1).last ?? ""
            let plist = try? PropertyListSerialization.propertyList(from: Data(value.utf8), format: nil)
            return (plist as? [[String: Any]] ?? []).compactMap { entry in
                guard let src = (entry[source] as? String).flatMap(UInt64.init),
                      let dst = (entry[destination] as? String).flatMap(UInt64.init) else { return nil }
                return [source: src, destination: dst]
            }
        }
    }

    private static func set(_ mappings: [Entry], matching: String?) {
        guard let json = try? JSONSerialization.data(withJSONObject: ["UserKeyMapping": mappings]) else { return }
        let target = matching.map { ["--matching", $0] } ?? []
        _ = run(["property"] + target + ["--set", String(decoding: json, as: UTF8.self)])
    }

    private static func unique(_ entries: [Entry]) -> [Entry] {
        entries.reduce(into: []) { if !$0.contains($1) { $0.append($1) } }
    }

    private static func run(_ arguments: [String]) -> Data? {
        let process = Process()
        let pipe = Pipe()
        process.executableURL = tool
        process.arguments = arguments
        process.standardOutput = pipe
        process.standardError = FileHandle.nullDevice
        do {
            try process.run()
        } catch {
            log.error("hidutil failed: \(error.localizedDescription, privacy: .public)")
            return nil
        }
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        return process.terminationStatus == 0 ? data : nil
    }
}

/// Calls back when a keyboard's HID event service appears in the registry:
/// a wake, a Bluetooth reconnect, a plug-in. A registry notification, so
/// nothing polls and no permission is needed.
private final class KeyboardArrivals {
    private let onArrival: () -> Void
    private var port: IONotificationPortRef?
    private var iterator: io_iterator_t = 0

    init(onArrival: @escaping () -> Void) {
        self.onArrival = onArrival
        guard let port = IONotificationPortCreate(kIOMainPortDefault) else { return }
        IONotificationPortSetDispatchQueue(port, .main)
        let matching = IOServiceMatching("IOHIDEventService") as NSMutableDictionary
        matching[kIOPropertyMatchKey] = [
            kIOHIDPrimaryUsagePageKey: kHIDPage_GenericDesktop,
            kIOHIDPrimaryUsageKey: kHIDUsage_GD_Keyboard,
        ]
        let status = IOServiceAddMatchingNotification(
            port, kIOFirstMatchNotification, matching, keyboardArrived,
            Unmanaged.passUnretained(self).toOpaque(), &iterator
        )
        guard status == KERN_SUCCESS else {
            log.error("hyper key: cannot watch keyboards (\(status))")
            IONotificationPortDestroy(port)
            return
        }
        self.port = port
        _ = Self.drain(iterator) // Keyboards already here; draining arms the notification.
    }

    isolated deinit {
        if iterator != 0 { IOObjectRelease(iterator) }
        if let port { IONotificationPortDestroy(port) }
    }

    fileprivate func arrived() {
        if Self.drain(iterator) > 0 { onArrival() }
    }

    private static func drain(_ iterator: io_iterator_t) -> Int {
        var count = 0
        while case let service = IOIteratorNext(iterator), service != 0 {
            IOObjectRelease(service)
            count += 1
        }
        return count
    }
}

/// IOKit calls back on the main queue (see `IONotificationPortSetDispatchQueue`).
nonisolated private func keyboardArrived(_ context: UnsafeMutableRawPointer?, _: io_iterator_t) {
    guard let context else { return }
    let address = UInt(bitPattern: context) // Sendable stand-in for the context pointer.
    MainActor.assumeIsolated {
        guard let pointer = UnsafeMutableRawPointer(bitPattern: address) else { return }
        Unmanaged<KeyboardArrivals>.fromOpaque(pointer).takeUnretainedValue().arrived()
    }
}

/// The event tap and its run loop, confined to one dedicated thread.
///
/// Invariant: `proxyDown`, `port` and `runLoop` are only mutated on the tap
/// thread (callback and `run`), except `stop()`, which only reads `runLoop`
/// after `start()` has published it. Hence `@unchecked Sendable`.
nonisolated private final class EventTapThread: @unchecked Sendable {
    let proxyKeyCode: Int64
    let flags: CGEventFlags
    var proxyDown = false
    var port: CFMachPort?
    private var runLoop: CFRunLoop?
    private let ready = DispatchSemaphore(value: 0)

    init(proxyKeyCode: Int64, flags: CGEventFlags) {
        self.proxyKeyCode = proxyKeyCode
        self.flags = flags
    }

    func start() -> Bool {
        let thread = Thread { [self] in run() }
        thread.name = "blazer.hyper-key"
        thread.qualityOfService = .userInteractive
        thread.start()
        ready.wait()
        return port != nil
    }

    func stop() {
        if let port { CGEvent.tapEnable(tap: port, enable: false) }
        if let runLoop { CFRunLoopStop(runLoop) }
    }

    private func run() {
        let mask = [CGEventType.keyDown, .keyUp, .flagsChanged].reduce(CGEventMask(0)) { $0 | 1 << $1.rawValue }
        port = CGEvent.tapCreate(
            tap: .cgSessionEventTap,
            place: .headInsertEventTap,
            options: .defaultTap,
            eventsOfInterest: mask,
            callback: tapCallback,
            userInfo: Unmanaged.passUnretained(self).toOpaque()
        )
        guard let port, let source = CFMachPortCreateRunLoopSource(nil, port, 0) else {
            ready.signal()
            return
        }
        runLoop = CFRunLoopGetCurrent()
        CFRunLoopAddSource(runLoop, source, .commonModes)
        CGEvent.tapEnable(tap: port, enable: true)
        ready.signal()
        CFRunLoopRun()
    }
}

nonisolated private func tapCallback(
    proxy _: CGEventTapProxy,
    type: CGEventType,
    event: CGEvent,
    userInfo: UnsafeMutableRawPointer?
) -> Unmanaged<CGEvent>? {
    guard let userInfo else { return Unmanaged.passUnretained(event) }
    let tap = Unmanaged<EventTapThread>.fromOpaque(userInfo).takeUnretainedValue()
    switch type {
    case .tapDisabledByTimeout, .tapDisabledByUserInput:
        // macOS disables slow taps; turn it straight back on.
        if let port = tap.port { CGEvent.tapEnable(tap: port, enable: true) }
        return Unmanaged.passUnretained(event)
    case .keyDown, .keyUp, .flagsChanged:
        if type != .flagsChanged, event.getIntegerValueField(.keyboardEventKeycode) == tap.proxyKeyCode {
            tap.proxyDown = type == .keyDown
            return nil // The proxy key itself never reaches apps.
        }
        if tap.proxyDown { event.flags.formUnion(tap.flags) }
        return Unmanaged.passUnretained(event)
    default:
        return Unmanaged.passUnretained(event)
    }
}

enum AccessibilityPermission {
    /// Shows the system prompt that leads to Privacy & Security → Accessibility.
    static func request() {
        let options = ["AXTrustedCheckOptionPrompt": true] as CFDictionary
        _ = AXIsProcessTrustedWithOptions(options)
    }
}
