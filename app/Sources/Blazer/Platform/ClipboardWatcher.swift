import AppKit
import BlazerCore

/// Feeds clipboard history. macOS posts no pasteboard-change notification,
/// so, like Maccy and Hammerspoon, the change count is polled on a timer;
/// only a moved count reads anything more. The frontmost app at that moment
/// is the copy's source. Opening the launcher triggers an immediate check
/// (then retries at the engine's delays) so the history is current.
final class ClipboardWatcher {
    private let engine: Engine
    private let settings: ClipboardSettings
    private var seenChangeCount = NSPasteboard.general.changeCount
    /// Reads of a change count that found nothing yet.
    private var emptyReads = (changeCount: 0, tries: 0)
    private var pending: Task<Void, Never>?
    private var timer: Timer?
    /// Spooling large data and the engine's capture stay off the main thread.
    private let queue = DispatchQueue(label: "blazer.clipboard.capture", qos: .utility)

    init(engine: Engine) {
        self.engine = engine
        settings = engine.clipboardSettings()
        guard settings.enabled, settings.pollIntervalMs > 0 else { return }
        let interval = Double(settings.pollIntervalMs) / 1000
        let timer = Timer(timeInterval: interval, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { _ = self?.captureIfChanged() }
        }
        timer.tolerance = interval / 4 // lets macOS coalesce wakeups
        RunLoop.main.add(timer, forMode: .common) // keeps firing during menus and drags
        self.timer = timer
    }

    isolated deinit {
        timer?.invalidate()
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
        let app = NSWorkspace.shared.frontmostApplication
        let items = pasteboard.pasteboardItems ?? []
        let offer = ClipboardOffer(changeCount: Int64(changeCount), sourceApp: app?.bundleIdentifier, items: items.map { $0.types.map(\.rawValue) })
        let plan = engine.clipboardPlan(offer: offer) // nil: concealed, transient, ignored app...
        // Read only the planned types, on the main thread where the
        // pasteboard was offered; everything after happens on the queue.
        let raw: [[(String, Data)]] = zip(items, plan ?? []).map { item, types in
            types.compactMap { type in item.data(forType: .init(type)).map { (type, $0) } }
        }
        // Apps that clear the pasteboard and then write it don't move the
        // count again: an empty pasteboard or unreadable data is looked at
        // again on the next checks before the change is given up.
        // ponytail: fixed retry budget; per-type promise handling if an app needs longer.
        let empty = items.isEmpty || (plan != nil && raw.allSatisfy(\.isEmpty))
        if empty {
            emptyReads = (changeCount, emptyReads.changeCount == changeCount ? emptyReads.tries + 1 : 1)
            if emptyReads.tries <= 3 { return false }
        }
        seenChangeCount = changeCount
        guard plan != nil, !empty else { return true }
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
