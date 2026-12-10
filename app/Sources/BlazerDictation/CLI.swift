// Command-line modes for testing and diagnostics (make check-dictation, benchmarks, self-tests).
// Blazer's main.swift calls `runDictationCommand` first; every command here prints a result and exits.
import AppKit
import AVFoundation
import ApplicationServices

func arg(_ flag: String) -> String? {
    CommandLine.arguments.firstIndex(of: flag).flatMap { $0 + 1 < CommandLine.arguments.count ? CommandLine.arguments[$0 + 1] : nil }
}

/// `--file x.wav [--lang ru] [--to English]`: same convert + transcribe (+ translate) path, prints text.
func transcribeFile(_ path: String) -> Int32 {
    do {
        let file = try AVAudioFile(forReading: URL(fileURLWithPath: path))
        let conv = try makeConverter(from: file.processingFormat)
        let sem = DispatchSemaphore(value: 0)
        var result: Result<String, Error> = .failure(DictationError.timeout)
        let t0 = Date()
        let tr = try Transcription(language: arg("--lang"), hint: vocabularyHint())   // same hint the app sends
        tr.begin { result = $0; sem.signal() }
        let buf = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(file.processingFormat.sampleRate * 0.085))!  // same ~85 ms chunks as the live mic
        while (try? file.read(into: buf)) != nil, buf.frameLength > 0 {
            if let d = convert(buf, conv) { tr.append(d, level: rmsLevel(buf)) }
        }
        guard tr.hasSpeech else {
            fputs("no speech detected: nothing sent\n", stderr)
            tr.cancel()
            return 2
        }
        tr.commit()
        sem.wait()
        var text = try result.get()
        let p = plan(for: text, cleanUp: CommandLine.arguments.contains("--clean"), target: arg("--to"))
        fputs("heard: \(text)\n", stderr)
        if p.needed {
            rewrite(text, p) { result = $0; sem.signal() }
            sem.wait()
            text = try result.get()
        } else if arg("--to") != nil || CommandLine.arguments.contains("--clean") {
            fputs("(nothing to clean/translate: no model call)\n", stderr)
        }
        print(text)
        fputs(String(format: "%.2fs total (incl. connect)\n", Date().timeIntervalSince(t0)), stderr)
        return text.isEmpty ? 1 : 0
    } catch {
        fputs("error: \(error.localizedDescription)\n", stderr)
        return 1
    }
}

/// Drives the real keyDown/keyUp path with the real mic; reports per-step timings and worst main-thread stall.
func runBench(_ d: Dictation, runs: Int = Int(arg("--runs") ?? "") ?? 3, hold: TimeInterval = 3) {
    var lastTick = DispatchTime.now().uptimeNanoseconds, maxStall = 0.0
    let timer = Timer(timeInterval: 0.005, repeats: true) { _ in
        let now = DispatchTime.now().uptimeNanoseconds
        let lag = Double(now - lastTick) / 1e6 - 5
        if lag > 40 { mark(String(format: "STALL %.0f ms ended", lag)) }
        maxStall = max(maxStall, lag)
        lastTick = now
    }
    RunLoop.main.add(timer, forMode: .common)
    var i = 0
    func next() {
        if i > 0 { print(String(format: "  worst main-thread stall this run: %.1f ms\n", maxStall)) }
        guard i < runs else { exit(0) }
        i += 1
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
            print("=== run \(i) ===")
            lastTick = DispatchTime.now().uptimeNanoseconds
            maxStall = 0
            d.keyDown()
            DispatchQueue.main.asyncAfter(deadline: .now() + hold) { d.keyUp() }
        }
    }
    d.benchNext = next
    DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { next() }   // let the spare connect, like real use
}

/// `--bench --modes`: hotkey state machine with the real mic: double-tap hands-free, single tap, Esc.
func runModesBench(_ d: Dictation) {
    let steps: [(TimeInterval, String, () -> Void)] = [
        (1.5, "double-tap -> hands-free", { d.hotkeyDown() }), (0.1, "", { d.hotkeyUp() }),
        (0.1, "", { d.hotkeyDown() }), (0.1, "", { d.hotkeyUp() }),
        (3.0, "tap to stop hands-free", { d.hotkeyDown() }), (0.1, "", { d.hotkeyUp() }),
        (3.0, "single quick tap", { d.hotkeyDown() }), (0.1, "", { d.hotkeyUp() }),
        (2.0, "hold, then Esc", { d.hotkeyDown() }), (1.5, "", { d.cancelDictation() }), (0.2, "", { d.hotkeyUp() }),
        (2.0, "", { exit(0) }),
    ]
    var at = 0.0
    for (delay, label, action) in steps {
        at += delay
        DispatchQueue.main.asyncAfter(deadline: .now() + at) {
            if !label.isEmpty { print("=== \(label) ===") }
            action()
        }
    }
}

/// Runs a command if one was given on the command line (and exits); otherwise returns and the app starts.
public func runDictationCommand() {
    // `open -n --stdout /dev/stdout Blazer.app --args --perms`: must run via `open` so TCC checks Blazer, not the terminal.
    if CommandLine.arguments.contains("--perms") {
        let mic = ["notDetermined", "restricted", "denied", "authorized"][AVCaptureDevice.authorizationStatus(for: .audio).rawValue]
        print("microphone: \(mic)\naccessibility: \(AXIsProcessTrusted() ? "granted" : "missing")\ncodex login: \((try? codexAuth()) != nil ? "found" : "missing")")
        exit(0)
    }

    // `--focus-selftest`: opens a text view, selects a word, then reads the selection through the same
    // Accessibility path Edit mode uses. Run via `open` so macOS checks Blazer's own permission.
    if CommandLine.arguments.contains("--focus-selftest") {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let w = NSWindow(contentRect: NSRect(x: 300, y: 400, width: 520, height: 160), styleMask: [.titled], backing: .buffered, defer: false)
        let tv = NSTextView(frame: w.contentView!.bounds)
        tv.string = "Hello world, this is a selection test."
        w.contentView!.addSubview(tv)
        w.makeKeyAndOrderFront(nil)
        app.activate(ignoringOtherApps: true)
        w.makeFirstResponder(tv)
        tv.setSelectedRange(NSRange(location: 6, length: 5))
        DispatchQueue.main.asyncAfter(deadline: .now() + 1) {
            axQueue.async {
                let a = readFocus(frontPID: getpid())
                DispatchQueue.main.async {
                    tv.setSelectedRange(NSRange(location: 12, length: 0))
                    axQueue.async {
                        let b = readFocus(frontPID: getpid())
                        DispatchQueue.main.async {
                            print("with selection -> selection: \(a.selection ?? "nil")")
                            print("no selection   -> selection: \(b.selection ?? "nil")")
                            exit(a.selection == "world" && b.selection == nil ? 0 : 1)
                        }
                    }
                }
            }
        }
        app.run()
    }

    // `--history-test`: 55 entries in -> the newest 50 survive a reload, newest first, readable file written.
    if CommandLine.arguments.contains("--history-test") {
        let h = History()
        for i in 1...55 { h.add(HistoryEntry(date: Date(), app: "Test", mode: "dictation", said: "said \(i)", pasted: "pasted \(i)", error: i == 55 ? "boom" : nil)) }
        h.flush()
        let again = History().entries
        let md = (try? String(contentsOf: historyMarkdown, encoding: .utf8)) ?? ""
        print("count \(again.count), newest \(again.first?.said ?? "-"), oldest \(again.last?.said ?? "-"), md entries \(md.components(separatedBy: "\n## ").count - 1), error kept \(md.contains("boom"))")
        exit(again.count == 50 && again.first?.said == "said 55" && again.last?.said == "said 6" ? 0 : 1)
    }

    // `--focus-probe`: what Edit mode would see in the app you're in (front app, selection length and start).
    if CommandLine.arguments.contains("--focus-probe") {
        let front = NSWorkspace.shared.frontmostApplication
        let info = readFocus(frontPID: front?.processIdentifier)
        var role: CFTypeRef?
        if let el = info.element { AXUIElementCopyAttributeValue(el, kAXRoleAttribute as CFString, &role) }
        let sel = info.selection ?? ""
        print("app: \(front?.localizedName ?? "?")  role: \(role as? String ?? "?")  selection: \(sel.count) chars \(sel.isEmpty ? "" : "\"" + String(sel.prefix(80)).replacingOccurrences(of: "\n", with: "⏎") + "…\"")")
        exit(0)
    }

    // `--learn-selftest`: real text view, real Accessibility reads: "paste", fix a word, check it lands in "## Words".
    if CommandLine.arguments.contains("--learn-selftest") {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let w = NSWindow(contentRect: NSRect(x: 300, y: 400, width: 520, height: 160), styleMask: [.titled], backing: .buffered, defer: false)
        let tv = NSTextView(frame: w.contentView!.bounds)
        tv.string = "Notes: I am working on Sentrix today."
        w.contentView!.addSubview(tv)
        w.makeKeyAndOrderFront(nil)
        app.activate(ignoringOtherApps: true)
        w.makeFirstResponder(tv)
        let learner = SpellingLearner()
        DispatchQueue.main.asyncAfter(deadline: .now() + 1) {
            axQueue.async {
                // Ask this process directly: the system-wide focus may be the app you're working in.
                var v: CFTypeRef?
                let appEl = AXUIElementCreateApplication(getpid())
                let el: AXUIElement? = AXUIElementCopyAttributeValue(appEl, kAXFocusedUIElementAttribute as CFString, &v) == .success ? (v as! AXUIElement) : nil
                DispatchQueue.main.async {
                    learner.pasted("I am working on Sentrix today.", into: el)
                    DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
                        tv.string = "Notes: I am working on Zentrix today."       // the user's spelling fix
                        learner.checkSoon()
                        axQueue.async {
                            DispatchQueue.main.async {
                                let words = loadWords()
                                print("element: \(el == nil ? "nil" : "ok"), words: \(words)")
                                exit(words.contains("Zentrix") ? 0 : 1)
                            }
                        }
                    }
                }
            }
        }
        app.run()
    }

    // `--learn-word word`: add to "## Words" (used by make check-dictation).
    if let w = arg("--learn-word") { print((try? learnWord(w)) == true ? "added" : "already there"); exit(0) }

    // `--learn-test "pasted" "field before" "field after"`: which words the dictionary would learn.
    if let i = CommandLine.arguments.firstIndex(of: "--learn-test"), i + 3 < CommandLine.arguments.count {
        let a = CommandLine.arguments
        print(spellingFixes(before: a[i + 2], after: a[i + 3], pasted: Set(tokens(a[i + 1]).map { $0.lowercased() })).joined(separator: ","))
        exit(0)
    }

    // `--snippet-test "spoken text"`: what would be pasted (uses DICTATION_SNIPPETS or your own file).
    if let text = arg("--snippet-test") {
        print(expandSnippets(text, loadSnippets()).text)
        exit(0)
    }
    // `--edit-text "selection" "instruction"`: the Edit-mode model step, including "save as snippet"
    // (prints "saved as: <name>" and saves it, like the app). Used by make check-dictation.
    if let i = CommandLine.arguments.firstIndex(of: "--edit-text"), i + 2 < CommandLine.arguments.count {
        let sem = DispatchSemaphore(value: 0)
        var out: Result<EditResult, Error> = .failure(DictationError.timeout)
        let selection = CommandLine.arguments[i + 1]
        editSelection(selection, instruction: CommandLine.arguments[i + 2]) { out = $0; sem.signal() }
        sem.wait()
        switch out {
        case .success(.replace(let t)): print(t); exit(0)
        case .success(.saveSnippet(let name)):
            try? saveSnippet(name: name, text: selection)
            print("saved as: \(name)"); exit(0)
        case .failure(let e): fputs("error: \(e.localizedDescription)\n", stderr); exit(1)
        }
    }

    // `--clean-text "..." [--to English]`: run the clean-up/translate step on text (used by make check-dictation).
    if let text = arg("--clean-text") {
        let p = plan(for: text, cleanUp: true, target: arg("--to"))
        guard p.needed else { print(text); fputs("(nothing to clean: no model call)\n", stderr); exit(0) }
        let sem = DispatchSemaphore(value: 0)
        var out: Result<String, Error> = .failure(DictationError.timeout)
        rewrite(text, p) { out = $0; sem.signal() }
        sem.wait()
        switch out {
        case .success(let t): print(t); exit(0)
        case .failure(let e): fputs("error: \(e.localizedDescription)\n", stderr); exit(1)
        }
    }

    if let path = arg("--file") {
        exit(transcribeFile(path))
    }

    // `--bench [--modes]`: only dictation runs (no launcher), driven by the script instead of the hotkey.
    if bench {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        app.finishLaunching()
        let dictation = Dictation()
        dictation.start()
        DispatchQueue.main.async { CommandLine.arguments.contains("--modes") ? runModesBench(dictation) : runBench(dictation) }
        app.run()
    }
}
