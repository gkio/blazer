import BlazerCore
import Carbon.HIToolbox

/// System-wide hotkeys through Carbon's `RegisterEventHotKey`: the only
/// public API that receives key combos while another app is frontmost without
/// Accessibility permission. Adapted from sindresorhus/KeyboardShortcuts (MIT).
final class HotkeyCenter {
    /// Disabling unregisters every hotkey (e.g. while recording a new one)
    /// and re-enabling registers them again.
    var isEnabled = true {
        didSet {
            guard isEnabled != oldValue else { return }
            for id in entries.keys { isEnabled ? attach(id) : detach(id) }
        }
    }

    private struct Entry {
        let shortcut: Shortcut
        let action: () -> Void
        var ref: EventHotKeyRef?
    }

    private static let signature = OSType(0x424C_5A52) // "BLZR"
    private var entries: [UInt32: Entry] = [:]
    private var nextId: UInt32 = 0
    private var handler: EventHandlerRef?

    @discardableResult
    func register(_ shortcut: Shortcut, action: @escaping () -> Void) -> Bool {
        installHandlerIfNeeded()
        nextId += 1
        entries[nextId] = Entry(shortcut: shortcut, action: action)
        guard isEnabled else { return true }
        attach(nextId)
        return entries[nextId]?.ref != nil
    }

    func removeAll() {
        for id in entries.keys { detach(id) }
        entries.removeAll()
    }

    private func attach(_ id: UInt32) {
        guard let entry = entries[id], entry.ref == nil else { return }
        var ref: EventHotKeyRef?
        let status = RegisterEventHotKey(
            UInt32(entry.shortcut.keyCode),
            entry.shortcut.modifiers.carbonFlags,
            EventHotKeyID(signature: Self.signature, id: id),
            GetEventDispatcherTarget(),
            0,
            &ref
        )
        if status == noErr {
            entries[id]?.ref = ref
        } else {
            log.error("hotkey registration failed (\(status)) for key code \(entry.shortcut.keyCode)")
        }
    }

    private func detach(_ id: UInt32) {
        guard let ref = entries[id]?.ref else { return }
        UnregisterEventHotKey(ref)
        entries[id]?.ref = nil
    }

    fileprivate func fire(_ id: UInt32) {
        entries[id]?.action()
    }

    private func installHandlerIfNeeded() {
        guard handler == nil else { return }
        var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        InstallEventHandler(
            GetEventDispatcherTarget(),
            hotKeyHandler,
            1,
            &spec,
            Unmanaged.passUnretained(self).toOpaque(),
            &handler
        )
    }
}

/// Carbon delivers hotkey events on the main thread's event dispatcher.
nonisolated private func hotKeyHandler(_: EventHandlerCallRef?, event: EventRef?, userData: UnsafeMutableRawPointer?) -> OSStatus {
    guard let event, let userData else { return OSStatus(eventNotHandledErr) }
    var hotKeyID = EventHotKeyID()
    let status = GetEventParameter(
        event,
        EventParamName(kEventParamDirectObject),
        EventParamType(typeEventHotKeyID),
        nil,
        MemoryLayout<EventHotKeyID>.size,
        nil,
        &hotKeyID
    )
    guard status == noErr else { return status }
    let address = UInt(bitPattern: userData) // Sendable stand-in for the context pointer.
    let id = hotKeyID.id
    MainActor.assumeIsolated {
        guard let pointer = UnsafeMutableRawPointer(bitPattern: address) else { return }
        Unmanaged<HotkeyCenter>.fromOpaque(pointer).takeUnretainedValue().fire(id)
    }
    return noErr
}

extension Modifiers {
    var carbonFlags: UInt32 {
        var flags = 0
        if command { flags |= cmdKey }
        if option { flags |= optionKey }
        if control { flags |= controlKey }
        if shift { flags |= shiftKey }
        return UInt32(flags)
    }
}
