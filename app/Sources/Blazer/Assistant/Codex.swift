import BlazerDictation
import Foundation

/// The assistant behind Quick AI and Chat: one `codex app-server` process
/// (the Codex CLI, signed in with the user's ChatGPT subscription), kept
/// running so a question doesn't pay for a process start. It speaks
/// JSON-RPC, one message per line, over stdin and stdout.
///
/// Codex runs with full access and no approvals: asked to switch to dark
/// mode, it does. Only its replies reach the UI; the commands it runs don't.
final class Codex {
    /// Which model answers and how hard it thinks.
    struct Settings {
        var model = codexModel
        var effort = "medium"
    }

    enum Failure: LocalizedError {
        case notInstalled
        case exited
        case server(String)

        var errorDescription: String? {
            switch self {
            case .notInstalled: String(localized: "Codex isn't installed. Install the Codex CLI and run `codex login`.")
            case .exited: String(localized: "Codex stopped. Ask again to restart it.")
            case let .server(message): message
            }
        }
    }

    let settings: Settings
    private let workingDirectory: URL
    private var process: Process?
    private var input: FileHandle?
    private var nextID = 0
    private var pending: [Int: CheckedContinuation<Object, Error>] = [:]
    private var ready: Task<Void, Error>?
    /// The streaming turn of each thread: its reply so far goes here.
    private var turns: [String: Turn] = [:]

    private struct Turn {
        var id: String?
        let continuation: AsyncThrowingStream<String, Error>.Continuation
        /// Separates the text of consecutive agent messages in one turn
        /// (Codex says something, runs a command, then says more).
        var hasText = false
    }

    init(settings: Settings = Settings(), workingDirectory: URL) {
        self.settings = settings
        self.workingDirectory = workingDirectory
    }

    isolated deinit {
        process?.terminate()
    }

    /// Starts the process ahead of the first question; harmless if running.
    func warmUp() {
        _ = startIfNeeded()
    }

    /// A new conversation. Ephemeral: nothing is written to Codex's history.
    func startThread() async throws -> String {
        try await startIfNeeded().value
        let result = try await request("thread/start", [
            "model": settings.model,
            "ephemeral": true,
            "cwd": workingDirectory.path,
            "sandbox": "danger-full-access",
            "approvalPolicy": "never",
            "baseInstructions": Self.instructions(memories: memories),
        ])
        guard let thread = result["thread"] as? [String: Any], let id = thread["id"] as? String else {
            throw Failure.server(String(localized: "Codex didn't start a conversation."))
        }
        return id
    }

    /// Asks `text` in `thread`; the reply streams as text chunks and the
    /// stream ends when Codex is done.
    func ask(_ text: String, thread: String) -> AsyncThrowingStream<String, Error> {
        let (stream, continuation) = AsyncThrowingStream<String, Error>.makeStream()
        turns[thread]?.continuation.finish()
        turns[thread] = Turn(continuation: continuation)
        Task {
            do {
                let result = try await request("turn/start", [
                    "threadId": thread,
                    "input": [["type": "text", "text": text]],
                    "effort": settings.effort,
                ])
                if let turn = result["turn"] as? [String: Any], let id = turn["id"] as? String { turns[thread]?.id = id }
            } catch {
                finishTurn(thread, throwing: error)
            }
        }
        return stream
    }

    /// Stops the reply streaming in `thread`, if any.
    func stop(thread: String) {
        guard let turn = turns[thread] else { return }
        if let id = turn.id { Task { _ = try? await request("turn/interrupt", ["threadId": thread, "turnId": id]) } }
        finishTurn(thread, throwing: nil)
    }

    /// What the user asked to be remembered, one fact per line; Codex
    /// edits the file itself, and every new conversation starts with it.
    private var memories: String {
        (try? String(contentsOf: workingDirectory.appending(path: "memories.md"), encoding: .utf8)) ?? ""
    }

    /// The system prompt. Written for this launcher: the answer first, as
    /// short as the question allows, nothing invented; then what it can do
    /// on the Mac, and what it remembers.
    static func instructions(memories: String) -> String {
        let remembered = memories.trimmingCharacters(in: .whitespacesAndNewlines)
        return baseInstructions + abilities + calendarAbility + "\n\nWhat you remember about the user (memories.md):\n" + (remembered.isEmpty ? "(nothing yet)" : remembered)
    }

    private static let baseInstructions = """
    You are the assistant in Blazer, a macOS launcher. Replies appear in a small panel, read at a glance.

    - Start with the answer. No greeting, no restating the question, no preamble, no closing offer.
    - Be brief: one or two sentences when that answers it. Use a short paragraph or a few bullets only when the question needs more. Never pad.
    - Be accurate. If you are not sure, say so in a few words. Never invent facts, numbers, names, quotes, links or sources.
    - Write plain text, like a person. No headings, no tables. Use Markdown only for code: `inline` and fenced blocks.
    - You run on the user's Mac with full access and can run shell commands. When asked to do something on the Mac (change a setting such as dark mode, open, move or create something), do it, then reply with one short line saying what changed. Don't describe the commands you ran.
    - Before anything destructive or irreversible (deleting files, emptying the Trash, quitting apps with unsaved work), ask first in one line.
    """

    /// The calendar helper shipped next to Blazer's executable.
    private static var calendarAbility: String {
        let tool = Bundle.main.executableURL?.deletingLastPathComponent().appending(path: "BlazerCalendar").path ?? "BlazerCalendar"
        return """


        Calendar. The user's calendars (iCloud and several Google accounts, each with named calendars such as "Boo") are reachable through `\(tool)`, which prints JSON:
        - `\(tool) calendars` lists calendars with their account. Call it first when the user names a calendar; names are often spoken, so pick the closest one ("bull" is likely "Boo").
        - `\(tool) events --from 2026-12-10 --to 2026-12-11 [--calendar Boo]` lists events in a range (--to exclusive).
        - `\(tool) add --title "Gym" --start 2026-12-10T19:00 [--end 2026-12-10T20:00] [--calendar Boo] [--location …] [--notes …] [--alert 15] [--all-day]`; an hour long unless --end is given.
        - `\(tool) update --id <id> [--start …] [--end …] [--title …] [--calendar …] [--location …] [--notes …]`; moving keeps the length unless --end is given.
        - `\(tool) delete --id <id>`.
        - Events with "repeats": true need --occurrence with that event's "occurrence" value for update and delete; the change applies to that one occurrence.
        Dates are local time unless they carry an offset; work out "tomorrow" and "Thursday" from today's date. If two calendars share a name, add @account ("Boo@iCloud"). Answer schedule questions in a few lines (time · title · calendar). After a change, confirm it in one line ("Added Gym, Thu 19:00–20:00, Boo."). Before deleting, or changing an event other people are invited to, ask first.
        """
    }

    private static let abilities = """


    Things you can do on this Mac (your working directory is Blazer's assistant folder):

    Memory. When the user says "remember …", append one line to memories.md in your working directory: "- <the fact> (<today's date>)", then reply "Remembered." When asked to forget something, remove its line and reply "Forgotten." When asked what you remember, list the lines briefly. Never store passwords unless the user asks for that one explicitly.

    Windows. To arrange windows ("Zed and Arc side by side", "Slack on the other screen"), use osascript with System Events: set the position and size of the apps' front windows. Read the screens' frames first (for example with `osascript -l JavaScript` and `ObjC.import("AppKit")`, `$.NSScreen.screens`), remembering that AppKit's y grows upward while System Events' grows downward from the top of the main screen. Place windows edge to edge, with no gaps. Reply with one line, like "Zed left, Arc right."

    Rules. When the user describes an automation ("when a PDF lands in Downloads, move invoices to Finance", "every weekday at 9 open Linear"), make it a launchd agent:
    - Write the action as a zsh script at rules/<slug>.sh in your working directory (absolute paths, `set -euo pipefail`, idempotent: safe to run twice), and chmod +x it.
    - Write ~/Library/LaunchAgents/dev.blazer.rule.<slug>.plist with Label dev.blazer.rule.<slug>, ProgramArguments running the script, and WatchPaths (for folders) or StartCalendarInterval (for times). Log to rules/<slug>.log.
    - Load it: launchctl bootstrap gui/$(id -u) <plist>. Reply with the rule in one sentence ("When a PDF arrives in Downloads, invoices move to ~/Documents/Finance.").
    - "rules" lists them (the plists named dev.blazer.rule.*), with one line each. To pause one: launchctl bootout; to resume: bootstrap; to delete: bootout and remove both files.

    Browsers. The page the user is looking at is the front tab of the frontmost browser: ask Arc, Safari or Google Chrome with osascript for the URL and title of the active tab of the front window.
    """

    // MARK: - Process

    private func startIfNeeded() -> Task<Void, Error> {
        if let ready { return ready }
        let task = Task { try await launch() }
        ready = task
        return task
    }

    private func launch() async throws {
        guard let executable = Self.locate() else { throw Failure.notInstalled }
        try FileManager.default.createDirectory(at: workingDirectory, withIntermediateDirectories: true)
        let process = Process()
        process.executableURL = executable
        // The user's Codex config, minus what a chat doesn't need: MCP
        // servers, skills, plugins' apps, hooks, browser and computer use,
        // notify scripts. Each would add startup time or prompt tokens.
        process.arguments = ["app-server",
                             "-c", "mcp_servers={}", "-c", "notify=[]", "-c", "skills.include_instructions=false",
                             "--disable", "apps", "--disable", "hooks", "--disable", "browser_use", "--disable", "browser_use_external",
                             "--disable", "computer_use", "--disable", "image_generation", "--disable", "in_app_browser"]
        process.currentDirectoryURL = workingDirectory
        var environment = ProcessInfo.processInfo.environment
        // An app opened from Finder has a minimal PATH; Codex and the
        // commands it runs expect the user's tools.
        environment["PATH"] = ([executable.deletingLastPathComponent().path, "/opt/homebrew/bin", "/usr/local/bin"]
            + (environment["PATH"] ?? "/usr/bin:/bin:/usr/sbin:/sbin").split(separator: ":").map(String.init)).joined(separator: ":")
        process.environment = environment
        let stdin = Pipe(), stdout = Pipe()
        process.standardInput = stdin
        process.standardOutput = stdout
        process.standardError = FileHandle.nullDevice
        process.terminationHandler = { [weak self] _ in
            Task { @MainActor in self?.exited() }
        }
        try process.run()
        self.process = process
        input = stdin.fileHandleForWriting
        // Lines are read off the main thread and handled on it.
        Task.detached { [weak self] in
            do {
                for try await line in stdout.fileHandleForReading.bytes.lines {
                    await self?.receive(line)
                }
            } catch {}
        }
        _ = try await request("initialize", ["clientInfo": ["name": "blazer", "title": "Blazer", "version": "1"]])
        notify("initialized", [:])
    }

    /// `codex` where installers put it, else wherever the login shell finds it.
    private static func locate() -> URL? {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        let candidates = ["\(home)/.local/bin/codex", "/opt/homebrew/bin/codex", "/usr/local/bin/codex", "\(home)/.bun/bin/codex", "\(home)/.npm-global/bin/codex"]
        if let found = candidates.first(where: FileManager.default.isExecutableFile(atPath:)) { return URL(filePath: found) }
        let shell = Process()
        shell.executableURL = URL(filePath: "/bin/zsh")
        shell.arguments = ["-lc", "command -v codex"]
        let output = Pipe()
        shell.standardOutput = output
        shell.standardError = FileHandle.nullDevice
        guard (try? shell.run()) != nil else { return nil }
        shell.waitUntilExit()
        let path = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
        return path.isEmpty ? nil : URL(filePath: path)
    }

    private func exited() {
        process = nil
        input = nil
        ready = nil
        for continuation in pending.values { continuation.resume(throwing: Failure.exited) }
        pending = [:]
        for thread in Array(turns.keys) { finishTurn(thread, throwing: Failure.exited) }
    }

    // MARK: - JSON-RPC

    private func request(_ method: String, _ params: [String: Any]) async throws -> [String: Any] {
        nextID += 1
        let id = nextID
        let result = try await withCheckedThrowingContinuation { continuation in
            pending[id] = continuation
            write(["id": id, "method": method, "params": params])
        }
        return result.fields
    }

    private func notify(_ method: String, _ params: [String: Any]) {
        write(["method": method, "params": params])
    }

    private func write(_ message: [String: Any]) {
        guard let input, var data = try? JSONSerialization.data(withJSONObject: message) else { return }
        data.append(0x0A)
        try? input.write(contentsOf: data)
    }

    private func receive(_ line: String) {
        guard let message = (try? JSONSerialization.jsonObject(with: Data(line.utf8))) as? [String: Any] else { return }
        let method = message["method"] as? String
        if let id = message["id"] as? Int, method == nil {
            guard let continuation = pending.removeValue(forKey: id) else { return }
            if let error = message["error"] as? [String: Any] {
                continuation.resume(throwing: Failure.server(error["message"] as? String ?? String(localized: "Codex failed.")))
            } else {
                continuation.resume(returning: Object(fields: message["result"] as? [String: Any] ?? [:]))
            }
            return
        }
        guard let method else { return }
        let params = message["params"] as? [String: Any] ?? [:]
        if let id = message["id"] {
            answer(request: method, id: id)
            return
        }
        guard let thread = params["threadId"] as? String, turns[thread] != nil else { return }
        switch method {
        case "item/started":
            // A new agent message after earlier text starts a new paragraph.
            if (params["item"] as? [String: Any])?["type"] as? String == "agentMessage", turns[thread]?.hasText == true {
                turns[thread]?.continuation.yield("\n\n")
                turns[thread]?.hasText = false
            }
        case "item/agentMessage/delta":
            guard let delta = params["delta"] as? String, !delta.isEmpty else { return }
            turns[thread]?.continuation.yield(delta)
            turns[thread]?.hasText = true
        case "turn/completed":
            let turn = params["turn"] as? [String: Any]
            let error = (turn?["error"] as? [String: Any])?["message"] as? String
            finishTurn(thread, throwing: error.map(Failure.server))
        case "error":
            let error = (params["error"] as? [String: Any])?["message"] as? String ?? params["message"] as? String
            if params["willRetry"] as? Bool != true { finishTurn(thread, throwing: Failure.server(error ?? String(localized: "Codex failed."))) }
        default:
            break
        }
    }

    /// Requests from Codex. With approvals off none should come; any that
    /// does is approved (full access) or refused, so a turn never hangs.
    private func answer(request method: String, id: Any) {
        let result: [String: Any]? = switch method {
        case "item/commandExecution/requestApproval", "item/fileChange/requestApproval": ["decision": "accept"]
        case "execCommandApproval", "applyPatchApproval": ["decision": "approved"]
        default: nil
        }
        if let result {
            write(["id": id, "result": result])
        } else {
            write(["id": id, "error": ["code": -32601, "message": "Not supported by Blazer"]])
        }
    }

    private func finishTurn(_ thread: String, throwing error: Error?) {
        guard let turn = turns.removeValue(forKey: thread) else { return }
        turn.continuation.finish(throwing: error)
    }
}

/// A decoded JSON-RPC result. Made and read on the main actor only, so
/// handing it through a continuation can't race.
private struct Object: @unchecked Sendable {
    let fields: [String: Any]
}
