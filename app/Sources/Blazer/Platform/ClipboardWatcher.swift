import AppKit
import BlazerCore

/// Feeds clipboard history. macOS posts no pasteboard-change notification,
/// so the change count is read only after events that can follow a copy:
/// switching apps, waking, opening the launcher or its clipboard view (and,
/// with the shared event tap, ⌘C/⌘X and mouse-ups). A trigger checks now and
/// then at the engine's delays until the count changes; triggers arriving
/// meanwhile join it. Nothing runs while idle.
final class ClipboardWatcher {
    private let engine: Engine
    private let settings: ClipboardSettings
    private var seenChangeCount = NSPasteboard.general.changeCount
    private var pending: Task<Void, Never>?
    /// Spooling large data and the engine's capture stay off the main thread.
    private let queue = DispatchQueue(label: "blazer.clipboard.capture", qos: .utility)
    private var observers: [NSObjectProtocol] = []

    init(engine: Engine) {
        self.engine = engine
        settings = engine.clipboardSettings()
        let center = NSWorkspace.shared.notificationCenter
        for name in [NSWorkspace.didActivateApplicationNotification, NSWorkspace.didWakeNotification] {
            observers.append(center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.trigger() }
            })
        }
    }

    isolated deinit {
        observers.forEach(NSWorkspace.shared.notificationCenter.removeObserver)
        pending?.cancel()
    }

    /// Something may have been copied: look at the pasteboard now and at the
    /// engine's check delays, until it changes.
    func trigger() {
        guard settings.enabled, pending == nil else { return }
        if captureIfChanged() { return }
        pending = Task { [weak self, delays = settings.checkDelaysMs] in
            var waited: UInt64 = 0
            for delay in delays where delay > waited {
                try? await Task.sleep(for: .milliseconds(delay - waited))
                waited = delay
                guard let self, !Task.isCancelled else { return }
                if self.captureIfChanged() { break }
            }
            self?.pending = nil
        }
    }

    /// Offers a new pasteboard to the engine and captures the types it asks
    /// for. Returns whether the pasteboard had changed.
    private func captureIfChanged() -> Bool {
        let pasteboard = NSPasteboard.general
        let changeCount = pasteboard.changeCount
        guard changeCount != seenChangeCount else { return false }
        seenChangeCount = changeCount
        let app = NSWorkspace.shared.frontmostApplication
        let items = pasteboard.pasteboardItems ?? []
        let offer = ClipboardOffer(changeCount: Int64(changeCount), sourceApp: app?.bundleIdentifier, items: items.map { $0.types.map(\.rawValue) })
        guard let plan = engine.clipboardPlan(offer: offer) else { return true } // concealed, transient, ignored app...
        // Read only the planned types, on the main thread where the
        // pasteboard was offered; everything after happens on the queue.
        let raw: [[(String, Data)]] = zip(items, plan).map { item, types in
            types.compactMap { type in item.data(forType: .init(type)).map { (type, $0) } }
        }
        let (engine, settings) = (engine, settings)
        let (sourceApp, sourceName) = (app?.bundleIdentifier, app?.localizedName)
        queue.async {
            let items = raw.map { $0.map { PasteboardData(uti: $0.0, content: Self.content($0.1, settings: settings)) } }
            _ = engine.captureClipboard(capture: ClipboardCapture(changeCount: Int64(changeCount), sourceApp: sourceApp, sourceName: sourceName, items: items))
        }
        return true
    }

    /// Small data inline; larger data as a 0600 file in the engine's spool
    /// directory (the engine takes the file over).
    private nonisolated static func content(_ data: Data, settings: ClipboardSettings) -> PasteboardContent {
        guard UInt64(data.count) > settings.inlineMaxBytes, let spool = settings.spoolDir else { return .bytes(bytes: data) }
        let path = URL(filePath: spool).appending(path: UUID().uuidString).path
        let written = FileManager.default.createFile(atPath: path, contents: data, attributes: [.posixPermissions: 0o600])
        return written ? .file(path: path) : .bytes(bytes: data)
    }
}
