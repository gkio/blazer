import AppKit
import BlazerCore
import OSLog

nonisolated let log = Logger(subsystem: Bundle.main.bundleIdentifier ?? "blazer", category: "app")

/// Composition root: builds the engine and wires it to the platform services.
final class AppDelegate: NSObject, NSApplicationDelegate {
    private let paths = Paths.resolve()
    private var engine: Engine?
    private var launcher: LauncherController?
    private var statusItem: StatusItemController?
    private let hotkeys = HotkeyCenter()
    private var hyperKey: HyperKey?

    /// Deep links received before the engine is ready.
    private var pendingURLs: [URL] = []

    func applicationDidFinishLaunching(_ notification: Notification) {
        Task { await start() }
    }

    /// Deep links: `blazer://show` and `blazer://search?q=text`.
    func application(_ application: NSApplication, open urls: [URL]) {
        guard launcher != nil else {
            pendingURLs += urls
            return
        }
        for url in urls where url.scheme == "blazer" {
            switch url.host() {
            case "show": launcher?.show()
            case "search":
                let query = URLComponents(url: url, resolvingAgainstBaseURL: false)?
                    .queryItems?.first { $0.name == "q" }?.value
                launcher?.search(query ?? "")
            default: log.error("unknown deep link \(url.absoluteString, privacy: .public)")
            }
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        hyperKey?.stop()
    }

    /// Builds the engine off the main actor (the first app scan takes tens of
    /// milliseconds), then wires it to the UI on the main actor.
    private func start() async {
        do {
            try wire(await Self.makeEngine(paths))
        } catch {
            log.error("startup failed: \(error.localizedDescription, privacy: .public)")
            presentFatal(error)
        }
    }

    @concurrent
    private static func makeEngine(_ paths: Paths) async throws -> Engine {
        try FileManager.default.createDirectory(at: paths.dataDirectory, withIntermediateDirectories: true)
        return try Engine(configPath: paths.configFile.path, dataDir: paths.dataDirectory.path)
    }

    private func wire(_ engine: Engine) throws {
        let settings = try engine.settings()
        let performer = EffectPerformer(theme: settings.appearance)
        let launcher = LauncherController(engine: engine, settings: settings, performer: performer)
        launcher.onHotkeysChanged = { [weak self] in self?.registerHotkeys() }
        launcher.onRecordingChanged = { [weak self] recording in self?.hotkeys.isEnabled = !recording }

        engine.setListener(listener: EngineEvents(
            invalidated: { [weak launcher] in launcher?.refresh() },
            outcome: { [weak launcher] outcome in launcher?.handle(outcome) }
        ))

        self.engine = engine
        self.launcher = launcher
        statusItem = StatusItemController(
            configFile: paths.configFile,
            onOpen: { [weak launcher] in launcher?.show() },
            onReload: { [weak self] in self?.reload() }
        )
        registerHotkeys()
        startHyperKey(settings.hyperKey)
        application(NSApp, open: pendingURLs)
        pendingURLs = []
    }

    private func reload() {
        hyperKey?.stop()
        hyperKey = nil
        launcher?.close()
        launcher = nil
        Task { await start() }
    }

    private func registerHotkeys() {
        guard let engine, let launcher else { return }
        hotkeys.removeAll()
        if let shortcut = (try? engine.settings())?.launcherShortcut {
            hotkeys.register(shortcut) { [weak launcher] in launcher?.toggle() }
        }
        for binding in engine.hotkeys() {
            hotkeys.register(binding.shortcut) { [weak launcher] in
                launcher?.activate(key: binding.key, actionId: binding.actionId)
            }
        }
    }

    private func startHyperKey(_ config: BlazerCore.HyperKey) {
        guard config.enabled else { return }
        let hyperKey = HyperKey(config: config)
        if hyperKey.start() {
            self.hyperKey = hyperKey
        } else {
            AccessibilityPermission.request()
        }
    }

    private func presentFatal(_ error: Error) {
        let alert = NSAlert()
        alert.messageText = String(localized: "Blazer could not start")
        alert.informativeText = String(describing: error)
        alert.runModal()
    }
}

/// Bridges engine callbacks (background thread) onto the main actor.
private final class EngineEvents: EngineListener {
    private let onInvalidated: @MainActor @Sendable () -> Void
    private let onOutcome: @MainActor @Sendable (Outcome) -> Void

    init(
        invalidated: @escaping @MainActor @Sendable () -> Void,
        outcome: @escaping @MainActor @Sendable (Outcome) -> Void
    ) {
        onInvalidated = invalidated
        onOutcome = outcome
    }

    nonisolated func invalidated() {
        Task { @MainActor in onInvalidated() }
    }

    nonisolated func outcome(outcome: Outcome) {
        Task { @MainActor in onOutcome(outcome) }
    }
}
