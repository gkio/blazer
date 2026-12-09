import ApplicationServices
import BlazerCore
import Foundation

/// Raycast-style Hyper Key: while the source key (Caps Lock by default) is
/// held, every key event carries ⌃⌥⇧⌘, so `hyper+a` works anywhere.
///
/// Mechanism (as in ospfranco/sol): `hidutil` remaps the source key to an
/// otherwise unused proxy key (F18), and a session event tap tracks the proxy
/// and rewrites modifier flags. The tap runs on its own thread because it sits
/// in the path of every keystroke system-wide: a busy main thread must never
/// add typing latency. The user's own `hidutil` mappings are preserved and
/// restored on stop.
final class HyperKey {
    private let config: BlazerCore.HyperKey
    private var tap: EventTapThread?
    private var previousMappings: [[String: UInt64]] = []

    init(config: BlazerCore.HyperKey) {
        self.config = config
    }

    /// Returns false when Accessibility permission is missing.
    func start() -> Bool {
        guard AXIsProcessTrusted() else { return false }
        let tap = EventTapThread(proxyKeyCode: Int64(config.proxyKeyCode), flags: hyperFlags)
        guard tap.start() else { return false }
        self.tap = tap
        previousMappings = KeyMapping.current().filter { $0[KeyMapping.source] != config.sourceUsage }
        KeyMapping.apply(previousMappings + [[KeyMapping.source: config.sourceUsage, KeyMapping.destination: config.proxyUsage]])
        return true
    }

    func stop() {
        guard let tap else { return }
        tap.stop()
        self.tap = nil
        KeyMapping.apply(previousMappings)
    }

    private var hyperFlags: CGEventFlags {
        var flags: CGEventFlags = [.maskCommand, .maskControl, .maskAlternate]
        if config.includeShift { flags.insert(.maskShift) }
        return flags
    }
}

/// `hidutil property UserKeyMapping`, the public interface to IOHID key remapping.
private enum KeyMapping {
    static let source = "HIDKeyboardModifierMappingSrc"
    static let destination = "HIDKeyboardModifierMappingDst"
    private static let tool = URL(filePath: "/usr/bin/hidutil")

    static func current() -> [[String: UInt64]] {
        guard
            let output = run(["property", "--get", "UserKeyMapping"]),
            let plist = try? PropertyListSerialization.propertyList(from: output, format: nil),
            let entries = plist as? [[String: Any]]
        else { return [] }
        return entries.compactMap { entry in
            guard let src = (entry[source] as? NSNumber)?.uint64Value,
                  let dst = (entry[destination] as? NSNumber)?.uint64Value else { return nil }
            return [source: src, destination: dst]
        }
    }

    static func apply(_ mappings: [[String: UInt64]]) {
        guard let json = try? JSONSerialization.data(withJSONObject: ["UserKeyMapping": mappings]),
              let text = String(data: json, encoding: .utf8) else { return }
        _ = run(["property", "--set", text])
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
