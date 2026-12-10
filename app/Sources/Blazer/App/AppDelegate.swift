import AppKit
import BlazerCore
import BlazerDictation
import OSLog

nonisolated let log = Logger(subsystem: Bundle.main.bundleIdentifier ?? "blazer", category: "app")

/// Composition root: builds the engine and wires it to the platform services.
final class AppDelegate: NSObject, NSApplicationDelegate {
    private let paths = Paths.resolve()
    /// The assistant's Codex process; outlives launcher rebuilds (reload).
    private lazy var codex = Codex(workingDirectory: paths.dataDirectory.appending(path: "Assistant"))
    private var engine: Engine?
    private var launcher: LauncherController?
    private var statusItem: StatusItemController?
    private let hotkeys = HotkeyCenter()
    private var hyperKey: HyperKey?
    private var clipboard: ClipboardWatcher?
    /// Push-to-talk dictation: independent of the engine and of config reloads.
    private var dictation: Dictation?

    /// Deep links received before the engine is ready.
    private var pendingURLs: [URL] = []

    func applicationDidFinishLaunching(_ notification: Notification) {
        Task { await start() }
        dictation = Dictation()
        dictation?.start()
    }

    /// Deep links: `blazer://show` and `blazer://search?q=text`.
    func application(_ application: NSApplication, open urls: [URL]) {
        guard launcher != nil else {
            pendingURLs += urls
            return
        }
        for url in urls where url.scheme == "blazer" {
            if launcher?.open(deepLink: url) != true {
                log.error("unknown deep link \(url.absoluteString, privacy: .public)")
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

    /// Connects the engine once; everything derived from settings is built
    /// by `applySettings`, which runs again whenever the config changes.
    private func wire(_ engine: Engine) throws {
        self.engine = engine
        clipboard = ClipboardWatcher(engine: engine)
        engine.setListener(listener: EngineEvents(
            invalidated: { [weak self] in self?.launcher?.refresh() },
            outcome: { [weak self] outcome in self?.launcher?.handle(outcome) },
            configChanged: { [weak self] in self?.applySettings() },
            fetched: { [weak engine] url, body in _ = engine?.fetched(url: url, body: body) }
        ))
        try applySettings(from: engine)
        application(NSApp, open: pendingURLs)
        pendingURLs = []
    }

    /// The menu bar icon follows `show_menu_bar_icon`, live. Without it,
    /// opening Blazer.app again shows the launcher (see below).
    private func showMenuBarIcon(_ show: Bool) {
        guard show != (statusItem != nil) else { return }
        statusItem = show ? StatusItemController(
            configFile: paths.configFile,
            onOpen: { [weak self] in self?.launcher?.show() },
            onReload: { [weak self] in self?.reload() }
        ) : nil
    }

    /// Opening Blazer.app while it runs (Finder, Spotlight, `open`) shows the
    /// launcher, so the app stays reachable without a menu bar icon.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        launcher?.show()
        return false
    }

    private func applySettings() {
        guard let engine else { return }
        do {
            try applySettings(from: engine)
        } catch {
            log.error("settings not applied: \(error.localizedDescription, privacy: .public)")
        }
    }

    /// Rebuilds the launcher, hotkeys and Hyper Key from the current settings.
    private func applySettings(from engine: Engine) throws {
        let settings = try engine.settings()
        showMenuBarIcon(settings.behavior.showMenuBarIcon)
        launcher?.close()
        let launcher = LauncherController(
            engine: engine,
            settings: settings,
            performer: EffectPerformer(theme: settings.appearance),
            codex: codex
        )
        launcher.onHotkeysChanged = { [weak self] in self?.registerHotkeys() }
        launcher.onRecordingChanged = { [weak self] recording in self?.hotkeys.isEnabled = !recording }
        launcher.onWillShowContent = { [weak self] in self?.clipboard?.trigger() }
        launcher.onReloadConfig = { [weak self] in self?.reload() }
        self.launcher = launcher
        registerHotkeys()
        hyperKey?.stop()
        hyperKey = nil
        startHyperKey(settings.hyperKey)
    }

    /// "Reload Configuration": same in-place path as saving the file. A file
    /// that fails to load leaves the current configuration in effect.
    private func reload() {
        guard let engine else { return }
        do {
            _ = try engine.reload()
            applySettings()
        } catch {
            launcher?.handle(Outcome(
                effects: [.toast(style: .failure, title: String(localized: "Configuration not applied"), message: error.localizedDescription)],
                dismiss: false
            ))
        }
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
    private let onConfigChanged: @MainActor @Sendable () -> Void
    /// Hands a download back to the engine; runs off the main thread.
    private let onFetched: @Sendable (String, Data) -> Void

    init(
        invalidated: @escaping @MainActor @Sendable () -> Void,
        outcome: @escaping @MainActor @Sendable (Outcome) -> Void,
        configChanged: @escaping @MainActor @Sendable () -> Void,
        fetched: @escaping @Sendable (String, Data) -> Void
    ) {
        onInvalidated = invalidated
        onOutcome = outcome
        onConfigChanged = configChanged
        onFetched = fetched
    }

    /// The engine's downloads (exchange rates): a plain GET through the
    /// system's networking (proxies, VPNs, App Transport Security). Only a
    /// 200 response reaches the engine, which checks the body itself.
    nonisolated func fetch(url: String) {
        guard let address = URL(string: url), address.scheme == "https" else { return }
        Task.detached(priority: .utility) { [onFetched] in
            do {
                let (body, response) = try await URLSession.shared.data(from: address)
                guard (response as? HTTPURLResponse)?.statusCode == 200 else { return }
                onFetched(url, body)
            } catch {
                log.info("download failed: \(url, privacy: .public): \(error.localizedDescription, privacy: .public)")
            }
        }
    }

    nonisolated func invalidated() {
        Task { @MainActor in onInvalidated() }
    }

    nonisolated func outcome(outcome: Outcome) {
        Task { @MainActor in onOutcome(outcome) }
    }

    nonisolated func configChanged() {
        Task { @MainActor in onConfigChanged() }
    }
}
