// Config, Codex auth, realtime transcription session.
import Foundation

// MARK: - Config

let realtimeURL = URL(string: "wss://api.openai.com/v1/realtime?intent=transcription")!
let transcribeModel = "gpt-transcribe"            // best OpenAI STT; full 11.6 min verified with chunking. (gpt-live-transcribe streams
                                                   // words but returns final text ~0.2 s later and drops audio sent faster than real time)
let translateURL = URL(string: "https://chatgpt.com/backend-api/codex/responses")!  // Codex endpoint: billed to ChatGPT plan
let textModel = "gpt-6-astra"                      // edit, clean-up, translate: best model on the plan. With rules only
                                                   // (no word lists) it was the one that judged fillers right (~2 s)
let languages: [(name: String, code: String)] = [("English", "en"), ("Greek", "el"), ("Russian", "ru")]
let hotkeyCode: UInt16 = 54                        // Right Command (hold = dictate; + Shift = Edit selection)
let doubleTapWindow: TimeInterval = 0.35           // press shorter than this is a tap; 2nd tap must follow within it
let hotkeyMask: UInt = 0x10                        // NX_DEVICERCMDKEYMASK: right ⌘ specifically, not left
let bytesPerSecond = 24_000 * 2                    // 24 kHz mono Int16
let minBytes = bytesPerSecond * 3 / 10             // 0.3 s; shorter = accidental tap
let tailDelay: TimeInterval = 0.15                 // keep recording after release so the last word isn't cut
let maxHold: TimeInterval = 45 * 60                // realtime sessions end at 60 min; spare socket may be minutes old
// One transcription item truncates past ~2.5 min of audio (measured), so long dictation is committed in
// chunks: at the first pause after 45 s, forced at 90 s. Transcripts are joined in order.
let chunkMinSeconds = 45.0, chunkMaxSeconds = 90.0, chunkQuietSeconds = 0.3, quietLevel: Float = 0.2  // 0.2 ≈ -48 dBFS
let spareMaxAge: TimeInterval = 4 * 60             // pre-connected socket is replaced after this
// Speech gate: audio stays local until there is real speech, so accidental presses and silence send
// nothing (no audio, no commit, no transcription). Calibration knob: room noise measured up to 0.39,
// close speech ~0.6–1.0 on the built-in mic. A key click spans 1–2 ~85 ms chunks, below the 0.25 s minimum.
let speechLevel: Float = 0.42                      // ≈ -40 dBFS
let speechMinSeconds = 0.25                        // voiced audio needed to open the gate (a click spans ≤2 chunks ≈ 170 ms)
let preRollSeconds = 1.0                           // buffered audio sent when the gate opens, so the first word is kept

enum DictationError: LocalizedError {
    case notLoggedIn, expired, server(String), timeout, mic(String), dropped
    var errorDescription: String? {
        switch self {
        case .notLoggedIn: "No Codex login. Run `codex login` (ChatGPT)."
        case .expired: "Codex login expired. Run `codex` once to refresh."
        case .server(let m): m
        case .timeout: "Transcription timed out."
        case .mic(let m): "Microphone: \(m)"
        case .dropped: "Connection dropped. Try again."
        }
    }
}

// MARK: - Bench tracing (`--bench`): ms since key-down

let bench = CommandLine.arguments.contains("--bench")
var benchT0 = DispatchTime.now().uptimeNanoseconds
func mark(_ s: @autoclosure () -> String) {
    guard bench else { return }
    let t0 = benchT0  // read first: globals outside main.swift initialize lazily, unsigned underflow would trap
    let ms = Double(Int64(bitPattern: DispatchTime.now().uptimeNanoseconds &- t0)) / 1e6
    print(String(format: "%8.1f ms  %@ [%@]", ms, s(), Thread.isMainThread ? "main" : "bg"))
    fflush(stdout)
}

// MARK: - Auth (read-only: Codex owns refresh, we never rotate its tokens)

func codexAuth() throws -> (token: String, account: String) {
    let url = FileManager.default.homeDirectoryForCurrentUser.appending(path: ".codex/auth.json")
    guard let data = try? Data(contentsOf: url),
          let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
          let tokens = json["tokens"] as? [String: Any],
          let token = tokens["access_token"] as? String,
          let account = tokens["account_id"] as? String
    else { throw DictationError.notLoggedIn }
    return (token, account)
}

// MARK: - One utterance = one realtime transcription session

/// Connects on init so a spare can be kept ready; `begin` claims it for an utterance.
/// URLSessionWebSocketTask queues sends until the handshake is done, so audio can stream immediately.
final class Transcription {
    let language: String?
    private let created = Date()
    private let ws: URLSessionWebSocketTask
    private let lock = NSLock()
    // All below guarded by `lock` (touched from audio queue, socket queue and main).
    private var completion: ((Result<String, Error>) -> Void)?
    private var claimed = false, dead = false, finalCommit = false
    private var total = 0, uncommitted = 0, quiet = 0.0, commitsSent = 0
    private var gateOpen = false, voiced = 0.0
    private var preRoll: [Data] = []                 // audio held back until speech is detected
    private var items: [String] = []                 // committed item ids, in commit order
    private var texts: [String: String] = [:]

    var bytesSent: Int { lock.withLock { total } }
    /// True once real speech was heard; before that nothing has been sent.
    var hasSpeech: Bool { lock.withLock { gateOpen } }
    var isDead: Bool { lock.withLock { dead } }
    var isAgedOut: Bool { Date().timeIntervalSince(created) >= spareMaxAge }
    /// Ready to be claimed as the next utterance's socket.
    var isFreshSpare: Bool {
        lock.withLock { !dead && !claimed } && Date().timeIntervalSince(created) < spareMaxAge
    }

    let hint: String?

    /// `language`: ISO-639-1 hint (e.g. "ru"); nil = auto-detect. `hint`: words to spell right (snippet names).
    init(language: String?, hint: String? = nil) throws {
        self.language = language
        self.hint = hint
        let auth = try codexAuth()
        var req = URLRequest(url: realtimeURL)
        req.setValue("Bearer \(auth.token)", forHTTPHeaderField: "Authorization")
        req.setValue(auth.account, forHTTPHeaderField: "ChatGPT-Account-ID")
        ws = URLSession.shared.webSocketTask(with: req)
        ws.resume()
        var transcription: [String: Any] = ["model": transcribeModel]
        if let language { transcription["language"] = language }
        if let hint { transcription["prompt"] = "Vocabulary: \(hint)" }
        let update: [String: Any] = ["type": "session.update", "session": ["type": "transcription", "audio": ["input": [
            "format": ["type": "audio/pcm", "rate": 24000], "transcription": transcription, "turn_detection": NSNull()]]]]
        send(String(decoding: try JSONSerialization.data(withJSONObject: update), as: UTF8.self))
        receive()
    }

    func begin(_ completion: @escaping (Result<String, Error>) -> Void) {
        let alreadyDead: Bool = lock.withLock {
            claimed = true
            self.completion = completion
            return dead
        }
        if alreadyDead { complete(.failure(DictationError.dropped), force: true) }
    }

    func append(_ pcm: Data, level: Float) {
        let secs = Double(pcm.count) / Double(bytesPerSecond)
        let (out, opened, commitNow): ([Data], Bool, Bool) = lock.withLock {
            var out = [pcm]
            var opened = false
            if !gateOpen {
                if level >= speechLevel { voiced += secs }
                preRoll.append(pcm)
                guard voiced >= speechMinSeconds else {
                    // Keep only the last `preRollSeconds` while waiting for speech.
                    var held = preRoll.reduce(0) { $0 + $1.count }
                    while held > Int(preRollSeconds * Double(bytesPerSecond)), preRoll.count > 1 { held -= preRoll.removeFirst().count }
                    return ([], false, false)
                }
                gateOpen = true
                opened = true
                out = preRoll
                preRoll = []
            }
            let n = out.reduce(0) { $0 + $1.count }
            total += n
            uncommitted += n
            quiet = level < quietLevel ? quiet + secs : 0
            let pending = Double(uncommitted) / Double(bytesPerSecond)
            return (out, opened, pending >= chunkMaxSeconds || (pending >= chunkMinSeconds && quiet >= chunkQuietSeconds))
        }
        if opened { mark("speech detected: sending \(out.count) buffered chunks") }
        for d in out { send(#"{"type":"input_audio_buffer.append","audio":""# + d.base64EncodedString() + #""}"#) }
        if commitNow { commitChunk() }
    }

    /// Key released: commit the rest; completes once every chunk's transcript is in.
    func commit(timeout: TimeInterval = 20) {
        let (speech, needsCommit) = lock.withLock {
            finalCommit = true
            return (gateOpen, uncommitted >= bytesPerSecond / 10)   // server rejects commits under 100 ms
        }
        guard speech else { return complete(.success("")) }      // no speech: nothing was ever sent
        if needsCommit { commitChunk() } else { checkDone() }
        DispatchQueue.global().asyncAfter(deadline: .now() + timeout) { [weak self] in
            self?.complete(.failure(DictationError.timeout))
        }
    }

    /// Drop silently: no completion call.
    func cancel() {
        lock.withLock { completion = nil; dead = true }
        ws.cancel(with: .normalClosure, reason: nil)
    }

    private func commitChunk() {
        lock.withLock { uncommitted = 0; quiet = 0; commitsSent += 1 }
        send(#"{"type":"input_audio_buffer.commit"}"#)
    }

    private func send(_ s: String) {
        ws.send(.string(s)) { [weak self] e in if let e { self?.complete(.failure(e)) } }
    }

    private func checkDone() {
        let text: String? = lock.withLock {
            guard finalCommit, commitsSent > 0, items.count == commitsSent,
                  items.allSatisfy({ texts[$0] != nil }) else { return nil }
            return items.compactMap { texts[$0] }.joined(separator: " ")
        }
        if let text { complete(.success(text)) }
    }

    private func receive() {
        ws.receive { [weak self] result in
            guard let self else { return }
            switch result {
            case .failure(let e):
                let code = (self.ws.response as? HTTPURLResponse)?.statusCode
                self.complete(.failure(code == 401 ? DictationError.expired : e))
            case .success(.string(let s)):
                guard let ev = try? JSONSerialization.jsonObject(with: Data(s.utf8)) as? [String: Any] else { return self.receive() }
                switch ev["type"] as? String {
                case "session.created":
                    mark("websocket open (handshake done)")
                case "input_audio_buffer.committed":
                    if let id = ev["item_id"] as? String { self.lock.withLock { self.items.append(id) } }
                    self.checkDone()
                case "conversation.item.input_audio_transcription.completed":
                    mark("transcript chunk received")
                    if let id = ev["item_id"] as? String {
                        self.lock.withLock { self.texts[id] = (ev["transcript"] as? String ?? "").trimmingCharacters(in: .whitespaces) }
                    }
                    self.checkDone()
                case "error", "conversation.item.input_audio_transcription.failed":
                    let err = ev["error"] as? [String: Any]
                    let authCodes: Set<String> = ["invalid_api_key", "token_expired", "invalid_token"]  // bad token arrives as an event, not HTTP 401
                    if authCodes.contains(err?["code"] as? String ?? "") { return self.complete(.failure(DictationError.expired)) }
                    return self.complete(.failure(DictationError.server(err?["message"] as? String ?? s)))
                default: break
                }
                self.receive()
            case .success:
                self.receive()
            }
        }
    }

    /// Marks the socket dead; calls the completion once (if claimed).
    private func complete(_ r: Result<String, Error>, force: Bool = false) {
        let done: ((Result<String, Error>) -> Void)? = lock.withLock {
            guard !dead || force else { return nil }
            dead = true
            defer { completion = nil }
            return completion
        }
        ws.cancel(with: .normalClosure, reason: nil)
        done?(r)
    }
}
