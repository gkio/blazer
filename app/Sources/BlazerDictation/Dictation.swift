// Dictation: hold Right ⌘, speak, release, text is pasted into the focused app. Right ⌘ + Shift edits the selection.
// Transcribes via OpenAI realtime using the ChatGPT login Codex CLI stores in ~/.codex/auth.json.
import AppKit
import AVFoundation
import ApplicationServices

// MARK: - Paste into frontmost app

func paste(_ text: String) {
    let pb = NSPasteboard.general
    let saved = pb.string(forType: .string)  // ponytail: restores plain text only; images/files on the clipboard are lost
    pb.clearContents()
    pb.setString(text, forType: .string)
    let src = CGEventSource(stateID: .combinedSessionState)
    for keyDown in [true, false] {
        let e = CGEvent(keyboardEventSource: src, virtualKey: 9, keyDown: keyDown)  // 9 = V
        e?.flags = .maskCommand
        e?.post(tap: .cghidEventTap)
    }
    // Slow (Electron) apps read the pasteboard late; restoring too early would paste the old clipboard.
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) {
        guard let saved else { return }
        pb.clearContents()
        pb.setString(saved, forType: .string)
    }
}

// MARK: - App

/// Created once the app has launched; runs until Blazer quits. Independent of the engine and the launcher.
public final class Dictation: NSObject, NSMenuDelegate {
    private let indicator = Indicator()
    private let statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private let menu = NSMenu()
    private var napGuard: NSObjectProtocol?     // App Nap off: it delayed timers/callbacks 100+ ms (measured)
    private let errorLine = NSMenuItem(title: "", action: nil, keyEquivalent: "")   // shown only after an error
    private let errorSeparator = NSMenuItem.separator()
    private let cleanItem = NSMenuItem(title: "Clean up", action: nil, keyEquivalent: "")
    private let speakMenu = NSMenu(), writeMenu = NSMenu()
    private let recorder = Recorder()
    private var current: Transcription?
    private var spare: Transcription?       // pre-connected socket: press starts with zero handshake
    private var recording = false
    private var busy = false                // key-down until text pasted (or failed)
    private var dictation = 0               // id of the current dictation; late results from an older one are dropped
    private var focus: FocusInfo?           // selection (Edit mode), read at key-down
    private var focusReady: DispatchGroup?
    private let learner = SpellingLearner()
    private let history = History()
    private let historyMenu = NSMenu()
    private var said: String?               // this dictation's raw transcript, recorded in History at the end
    private var mode = "dictation"
    private var frontAppName = ""
    var benchNext: (() -> Void)?

    /// ISO code of the spoken language, nil = auto-detect.
    private var inLang: String? { UserDefaults.standard.string(forKey: "dictation.inLang") }
    /// Language name to translate into, nil = keep spoken language.
    private var outLang: String? { UserDefaults.standard.string(forKey: "dictation.outLang") }
    private var cleanUp: Bool { UserDefaults.standard.bool(forKey: "dictation.cleanUp") }

    public func start() {
        napGuard = ProcessInfo.processInfo.beginActivity(
            options: [.userInitiatedAllowingIdleSystemSleep, .latencyCritical], reason: "Push-to-talk dictation")
        buildMenu()
        statusItem.menu = menu
        setStatusIcon("mic")

        AVCaptureDevice.requestAccess(for: .audio) { _ in }
        // Accessibility: needed for the global key monitor and for posting Cmd+V.
        _ = AXIsProcessTrustedWithOptions([kAXTrustedCheckOptionPrompt.takeUnretainedValue(): true] as CFDictionary)
        NSEvent.addGlobalMonitorForEvents(matching: .flagsChanged) { [weak self] in self?.flagsChanged($0) }
        NSEvent.addLocalMonitorForEvents(matching: .flagsChanged) { [weak self] in self?.flagsChanged($0); return $0 }
        NSEvent.addGlobalMonitorForEvents(matching: .keyDown) { [weak self] in self?.otherKeyDown($0) }
        // Global monitors skip events for Blazer itself: Esc must also cancel while dictating into the launcher.
        NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] in self?.otherKeyDown($0); return $0 }

        recorder.prewarm()
        refreshSpare(force: true)
        // Keep the spare fresh: replace when stale, after sleep (sockets die silently on wake).
        Timer.scheduledTimer(withTimeInterval: 30, repeats: true) { [weak self] _ in self?.refreshSpare() }
        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didWakeNotification, object: nil, queue: .main) { [weak self] _ in
            self?.refreshSpare(force: true)
        }
    }

    // MARK: Menu bar icon: static, options only (live state is shown by the floating pill)

    private func buildMenu() {
        menu.addItem(errorLine)
        menu.addItem(errorSeparator)
        showError(nil)
        for (title, sub, first, action) in [
            ("I speak", speakMenu, "Auto-detect", #selector(pickSpeak(_:))),
            ("Write in", writeMenu, "Same as spoken", #selector(pickWrite(_:))),
        ] {
            sub.addItem(withTitle: first, action: action, keyEquivalent: "").target = self
            sub.addItem(.separator())
            for l in languages {
                let it = sub.addItem(withTitle: l.name, action: action, keyEquivalent: "")
                it.target = self
                it.representedObject = sub === speakMenu ? l.code : l.name
            }
            menu.addItem(withTitle: title, action: nil, keyEquivalent: "").submenu = sub
        }
        cleanItem.target = self
        cleanItem.action = #selector(toggleClean)
        menu.addItem(cleanItem)
        menu.addItem(withTitle: "Snippets…", action: #selector(openSnippets), keyEquivalent: "").target = self
        historyMenu.delegate = self          // rebuilt each time it opens
        menu.addItem(withTitle: "History", action: nil, keyEquivalent: "").submenu = historyMenu
        refreshChecks()
    }

    @objc private func pickSpeak(_ it: NSMenuItem) {
        UserDefaults.standard.set(it.representedObject as? String, forKey: "dictation.inLang")
        refreshChecks()
        refreshSpare(force: true)   // spare socket carries the language hint
    }

    @objc private func pickWrite(_ it: NSMenuItem) {
        UserDefaults.standard.set(it.representedObject as? String, forKey: "dictation.outLang")
        refreshChecks()
    }

    public func menuNeedsUpdate(_ m: NSMenu) {
        guard m === historyMenu else { return }
        m.removeAllItems()
        let f = DateFormatter()
        f.dateFormat = "HH:mm"
        for e in history.entries {
            let text = e.pasted ?? e.said
            let line = text.replacingOccurrences(of: "\n", with: " ")
            let title = (e.error == nil ? "" : "⚠︎ ") + f.string(from: e.date) + "  " + (line.count > 60 ? line.prefix(60) + "…" : line)
            let it = m.addItem(withTitle: title, action: #selector(copyHistory(_:)), keyEquivalent: "")
            it.target = self
            it.representedObject = text
            it.toolTip = "Said: \(e.said)" + (e.pasted.map { $0 == e.said ? "" : "\n\nPasted: \($0)" } ?? "") + "\n\n(click to copy)"
        }
        if history.entries.isEmpty { m.addItem(withTitle: "No dictations yet", action: nil, keyEquivalent: "") }
        m.addItem(.separator())
        m.addItem(withTitle: "Open history file…", action: #selector(openHistory), keyEquivalent: "").target = self
    }

    @objc private func copyHistory(_ it: NSMenuItem) {
        guard let text = it.representedObject as? String else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    @objc private func openHistory() {
        if !FileManager.default.fileExists(atPath: historyMarkdown.path) {
            try? FileManager.default.createDirectory(at: historyMarkdown.deletingLastPathComponent(), withIntermediateDirectories: true)
            try? renderMarkdown(history.entries).write(to: historyMarkdown, atomically: true, encoding: .utf8)
        }
        NSWorkspace.shared.open(historyMarkdown)
    }

    @objc private func openSnippets() {
        _ = loadSnippets()   // creates the file with an example on first use
        NSWorkspace.shared.open(snippetsURL)
    }

    @objc private func toggleClean() {
        UserDefaults.standard.set(!cleanUp, forKey: "dictation.cleanUp")
        refreshChecks()
    }

    /// The menu has no tips; its first line appears only to explain the last error.
    private func showError(_ message: String?) {
        errorLine.title = message ?? ""
        errorLine.isHidden = message == nil
        errorSeparator.isHidden = message == nil
    }

    private func refreshChecks() {
        cleanItem.state = cleanUp ? .on : .off
        for (sub, value) in [(speakMenu, inLang), (writeMenu, outLang)] {
            for it in sub.items where !it.isSeparatorItem {
                it.state = (it.representedObject as? String) == value ? .on : .off
            }
        }
    }

    private func setStatusIcon(_ symbol: String) {
        let img = NSImage(systemSymbolName: symbol, accessibilityDescription: "Dictation")
        img?.isTemplate = true
        statusItem.button?.image = img
    }

    // MARK: Spare socket

    /// force: wake / language change / after use. Timer passes force=false: replaces only an aged-out live
    /// spare, never retries a dead one (e.g. expired login), so it can't reconnect around the clock.
    private func refreshSpare(force: Bool = false) {
        if !force, spare == nil || spare!.isDead || !spare!.isAgedOut { return }
        spare?.cancel()
        spare = try? Transcription(language: inLang, hint: vocabularyHint())
    }

    private func takeSocket() throws -> Transcription {
        defer { spare = nil }
        let hint = vocabularyHint()
        if let s = spare, s.isFreshSpare, s.language == inLang, s.hint == hint {
            mark("using pre-connected socket")
            return s
        }
        spare?.cancel()
        return try Transcription(language: inLang, hint: hint)
    }

    // MARK: Hotkey
    // Hold Right ⌘ = push-to-talk. Double-tap = hands-free (keeps recording, tap once more to stop).
    // Shift held at any point during the hold = Edit mode (only with real selected text).
    // Esc cancels. Another key pressed while holding cancels too: that was an ⌥ shortcut, not dictation.

    private var handsFree = false
    private var tapPending = false          // a short tap that may become a double-tap
    private var ignoreNextUp = false
    private var pressStart = Date.distantPast

    private var editRequested = false       // Shift was held with the hotkey: rewrite the selection
    private var hotkeyHeld = false          // Right ⌘ physically down (Shift only counts then, not while typing hands-free)

    private func flagsChanged(_ e: NSEvent) {
        if hotkeyHeld, recording, e.modifierFlags.contains(.shift), !editRequested {   // Shift pressed during the hold
            editRequested = true
            mark("edit requested (Shift)")
        }
        guard e.keyCode == hotkeyCode else { return }
        hotkeyHeld = e.modifierFlags.rawValue & hotkeyMask != 0
        hotkeyHeld ? hotkeyDown(shift: e.modifierFlags.contains(.shift)) : hotkeyUp()
    }

    func hotkeyDown(shift: Bool = false) {
        if handsFree {                       // tap while hands-free: stop and transcribe
            handsFree = false
            ignoreNextUp = true
            return keyUp()
        }
        if tapPending, recording {           // second tap: lock recording on
            tapPending = false
            handsFree = true
            ignoreNextUp = true
            indicator.set(.handsFree)
            return mark("hands-free on")
        }
        pressStart = Date()
        keyDown()
        editRequested = shift
        if shift { mark("edit requested (Shift)") }
    }

    func hotkeyUp() {
        if ignoreNextUp { ignoreNextUp = false; return }
        guard recording, !handsFree else { return }
        guard Date().timeIntervalSince(pressStart) < doubleTapWindow else { return keyUp() }
        // Short tap: keep listening a moment in case a second tap follows.
        tapPending = true
        DispatchQueue.main.asyncAfter(deadline: .now() + doubleTapWindow) { [weak self] in
            guard let self, tapPending else { return }
            tapPending = false
            keyUp()                          // single tap: ends like a release; the speech gate drops it
        }
    }

    private func otherKeyDown(_ e: NSEvent) {
        guard recording || tapPending else { return }
        if e.keyCode == 53 || !handsFree { cancelDictation() }   // 53 = Esc
    }

    /// Drop the current dictation: nothing more is sent, nothing is pasted.
    func cancelDictation() {
        mark("cancelled")
        handsFree = false
        tapPending = false
        current?.cancel()
        current = nil
        if recording { recording = false; recorder.stop {} }
        finish()
    }

    func keyDown() {
        guard !busy else { return }
        benchT0 = DispatchTime.now().uptimeNanoseconds
        mark("KEY DOWN")
        busy = true
        recording = true
        indicator.followMouseScreen()
        indicator.set(.talking)
        mark("indicator shown")
        dictation += 1
        frontAppName = NSWorkspace.shared.frontmostApplication?.localizedName ?? "?"
        learner.checkSoon()     // did you fix a word in the last paste? (queued before the new focus read)
        readFocusAsync()
        let tr: Transcription
        do { tr = try takeSocket() } catch { return fail(error) }
        current = tr
        tr.begin { [weak self] r in DispatchQueue.main.async { self?.transcribed(r, from: tr) } }
        let indicator = indicator
        recorder.start(onPCM: { pcm, lvl in
                           tr.append(pcm, level: lvl)
                           DispatchQueue.main.async { indicator.push(level: lvl) }
                       },
                       onError: { [weak self] e in DispatchQueue.main.async { self?.fail(e) } })
        if outLang != nil || cleanUp { warmRewrite() }
        DispatchQueue.main.asyncAfter(deadline: .now() + maxHold) { [weak self, weak tr] in
            if let tr, self?.current === tr { self?.keyUp() }   // safety: secure fields can swallow key-up
        }
        mark("keyDown returns (main thread free)")
    }

    func keyUp() {
        guard recording, let tr = current else { return }
        mark("KEY UP")
        recording = false
        indicator.set(.generating)
        DispatchQueue.main.asyncAfter(deadline: .now() + tailDelay) { [self] in
            recorder.stop { [self] in
                guard current === tr else { return }  // already failed
                if editRequested, focusReady != nil, focus != nil, focus?.selection == nil {
                    // Edit asked for but nothing is selected: send nothing.
                    tr.cancel()
                    return finish(warning: "Edit: select some text first (Right ⌘ + Shift edits the selection).")
                }
                if !tr.hasSpeech || tr.bytesSent < minBytes {
                    // Accidental press or silence: no audio was sent; no commit, no translation, no paste.
                    mark("no speech: nothing sent")
                    tr.cancel()
                    finish()
                } else {
                    tr.commit()
                    mark("commit sent")
                }
            }
        }
    }

    private func transcribed(_ r: Result<String, Error>, from tr: Transcription) {
        guard current === tr else { return }
        current = nil
        if recording { recording = false; recorder.stop {} }   // socket died mid-hold: free the mic
        switch r {
        case .failure(let e):
            fail(e)
        case .success(let raw):
            let text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !text.isEmpty else { return finish() }
            said = text
            let id = dictation
            // The focus read (selection?) finishes within ~50 ms of key-down, long before the transcript.
            (focusReady ?? DispatchGroup()).notify(queue: .main) { [weak self] in
                guard let self, dictation == id, busy else { return }
                deliver(text, id: id)
            }
        }
    }

    private func deliver(_ text: String, id: Int) {
        let stillCurrent = { [weak self] in self?.dictation == id && self?.busy == true }
        if editRequested {
            guard let selection = focus?.selection else {
                return finish(warning: "Edit: select some text first (Right ⌘ + Shift edits the selection).")
            }
            // Edit mode: what was said is an instruction for the selected text. The model either rewrites the
            // selection (pasted over it) or, if you asked to save it as a snippet, names the snippet (nothing pasted).
            mode = "edit"
            mark("edit: \"\(text)\" on \(selection.count) chars")
            editSelection(selection, instruction: text) { [weak self] r in
                DispatchQueue.main.async {
                    guard stillCurrent() else { return }
                    switch r {
                    case .success(.replace(let t)): self?.finish(paste: t)
                    case .success(.saveSnippet(let name)):
                        do {
                            try saveSnippet(name: name, text: selection)
                            self?.mode = "snippet saved: \(name)"
                            mark("snippet saved: \(name)")
                            self?.finish()
                        } catch {
                            self?.finish(warning: "Couldn't save snippet: \(error.localizedDescription)")
                        }
                    case .failure(let e): self?.finish(warning: "Edit failed, selection unchanged. \(e.localizedDescription)")
                    }
                }
            }
            return
        }
        // Snippets are pasted verbatim: never cleaned up or translated.
        let expanded = expandSnippets(text, loadSnippets())
        if expanded.matched { mark("snippet expanded"); return finish(paste: expanded.text) }
        let p = plan(for: text, cleanUp: cleanUp, target: outLang)
        guard p.needed else { return finish(paste: text, learn: true) }     // decided on-device: no model call
        mark("rewrite: clean=\(p.clean) translate=\(p.target ?? "no")")
        rewrite(text, p) { [weak self] r in
            DispatchQueue.main.async {
                guard stillCurrent() else { return }
                switch r {
                case .success(let t): self?.finish(paste: t, learn: true)
                // Never lose the dictation: paste what was said, then flag the failure.
                case .failure(let e): self?.finish(paste: text, warning: "Clean-up/translation failed, pasted original. \(e.localizedDescription)")
                }
            }
        }
    }

    /// Adds this dictation to History if it produced a transcript (not for silence, taps or Esc).
    private func record(pasted: String?, error: String?) {
        defer { said = nil; mode = "dictation" }
        guard let said, !bench else { return }
        history.add(HistoryEntry(date: Date(), app: frontAppName, mode: mode, said: said, pasted: pasted, error: error))
    }

    // MARK: Focus

    /// Selection for Edit mode (used only when Shift was held with the hotkey). Accessibility is IPC into the other app, so it runs off the
    /// main thread; the key press never waits for it, only delivery does (~50 ms vs ≥0.6 s transcription).
    private func readFocusAsync() {
        let ready = DispatchGroup()
        ready.enter()
        focusReady = ready
        focus = nil
        let id = dictation
        // Dictating into Blazer's own launcher: Accessibility calls into this process would run AppKit code on
        // `axQueue`, so read the field directly.
        if let own = NSApp.keyWindow {
            focus = ownFocus(in: own)
            return ready.leave()
        }
        let front = NSWorkspace.shared.frontmostApplication?.processIdentifier
        axQueue.async { [weak self] in
            let info = readFocus(frontPID: front)
            DispatchQueue.main.async { [weak self] in
                defer { ready.leave() }
                guard let self, dictation == id, busy else { return }
                focus = info
                if let sel = info.selection { mark("edit mode: \(sel.count) chars selected") }
            }
        }
    }



    /// `learn`: watch the field for spelling fixes (dictations only: not edits or snippets).
    private func finish(paste text: String? = nil, warning: String? = nil, learn: Bool = false) {
        busy = false
        editRequested = false
        focusReady = nil
        indicator.set(warning == nil ? .idle : .error)
        showError(warning)
        if let warning { NSLog("blazer dictation: %@", warning) }
        let t = text?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        record(pasted: t.isEmpty ? nil : t, error: warning)
        if bench {
            mark("DONE: \(t)")
        } else if !t.isEmpty {
            paste(t)
            if learn { learner.pasted(t, into: focus?.element) }
        }
        refreshSpare(force: true)
        benchNext?()
    }

    private func fail(_ e: Error) {
        record(pasted: nil, error: e.localizedDescription)
        editRequested = false
        focusReady = nil
        current?.cancel()
        current = nil
        if recording { recording = false; recorder.stop {} }
        busy = false
        indicator.set(.error)
        showError(e.localizedDescription)
        NSLog("blazer dictation: %@", e.localizedDescription)
        mark("FAILED: \(e.localizedDescription)")
        refreshSpare(force: true)
        benchNext?()
    }
}
