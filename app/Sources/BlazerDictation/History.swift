// History: the last 50 dictations, kept only on this Mac next to the snippets file.
// history.json is what the app reads; history.md is the same, readable (menu: History > Open history file).
// Every dictation that produced a transcript is recorded, including failed edits/translations, so what you
// said is never lost.
import Foundation

struct HistoryEntry: Codable {
    var date: Date
    var app: String          // app you dictated into
    var mode: String         // "dictation", "edit", "snippet saved"
    var said: String         // raw transcript
    var pasted: String?      // what was typed (nil: nothing pasted)
    var error: String?
}

let historyLimit = 50
var historyJSON: URL { snippetsURL.deletingLastPathComponent().appending(path: "history.json") }
var historyMarkdown: URL { snippetsURL.deletingLastPathComponent().appending(path: "history.md") }

final class History {
    private(set) var entries: [HistoryEntry] = []        // newest first; main thread
    private let io = DispatchQueue(label: "blazer.dictation.history", qos: .utility)

    init() {
        if let data = try? Data(contentsOf: historyJSON),
           let saved = try? JSONDecoder.iso.decode([HistoryEntry].self, from: data) {
            entries = saved
        }
    }

    /// Main thread. File writes happen in the background.
    func add(_ e: HistoryEntry) {
        entries.insert(e, at: 0)
        if entries.count > historyLimit { entries.removeLast(entries.count - historyLimit) }
        let snapshot = entries
        io.async {
            try? FileManager.default.createDirectory(at: historyJSON.deletingLastPathComponent(), withIntermediateDirectories: true)
            try? JSONEncoder.iso.encode(snapshot).write(to: historyJSON, options: .atomic)
            try? renderMarkdown(snapshot).write(to: historyMarkdown, atomically: true, encoding: .utf8)
        }
    }

    /// Waits for pending writes (CLI tests).
    func flush() { io.sync {} }
}

func renderMarkdown(_ entries: [HistoryEntry]) -> String {
    let f = DateFormatter()
    f.dateFormat = "yyyy-MM-dd HH:mm:ss"
    var out = "# Dictation history (last \(historyLimit), newest first)\n"
    for e in entries {
        out += "\n## \(f.string(from: e.date)) · \(e.mode) · \(e.app)\n\n**Said:**\n\n\(quote(e.said))\n"
        if let p = e.pasted, p != e.said { out += "\n**Pasted:**\n\n\(quote(p))\n" }
        if let err = e.error { out += "\n**Error:** \(err)\n" }
    }
    return out
}

private func quote(_ s: String) -> String { s.split(separator: "\n", omittingEmptySubsequences: false).map { "> " + $0 }.joined(separator: "\n") }

extension JSONEncoder {
    static var iso: JSONEncoder { let e = JSONEncoder(); e.dateEncodingStrategy = .iso8601; e.outputFormatting = [.prettyPrinted]; return e }
}
extension JSONDecoder {
    static var iso: JSONDecoder { let d = JSONDecoder(); d.dateDecodingStrategy = .iso8601; return d }
}
