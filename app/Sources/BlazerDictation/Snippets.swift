// Snippets: say a trigger, get its text. Stored in one Markdown file you can open from the menu.
//
//   ## compound engineering | компаунд инжиниринг     <- triggers (aliases separated by |)
//   Text pasted instead of the trigger...
//
// Add one by voice: select text, hold Right ⌘ + Shift, say "save as snippet <name>" (any wording or language: the model decides).
// The file is re-read on every dictation (it's tiny), so hand edits apply immediately.
import Foundation

let snippetsURL = ProcessInfo.processInfo.environment["DICTATION_SNIPPETS"].map { URL(fileURLWithPath: $0) }   // tests use a temp file
    // Not in ~/Documents: macOS guards it, and its prompt would hold up Blazer's launch until answered.
    ?? URL.applicationSupportDirectory.appending(path: "\(Bundle.main.bundleIdentifier ?? "blazer")/Dictation/snippets.md")

struct Snippet {
    var triggers: [String]
    var text: String
}

private let template = """
# Dictation snippets
#
# Say a trigger and Blazer pastes the text under it instead.
# One "## trigger" per snippet. Several triggers for the same text: separate with |
# Add one by voice: select any text, hold Right ⌘ + Shift, say "save as snippet <name>".
# "## Words" is not a snippet: words there are only spelled right (Blazer also adds your spelling fixes there).

## Words

## my signature | моя подпись
Best regards,
[Your name]

"""

func loadSnippets() -> [Snippet] {
    if !FileManager.default.fileExists(atPath: snippetsURL.path) {
        try? FileManager.default.createDirectory(at: snippetsURL.deletingLastPathComponent(), withIntermediateDirectories: true)
        try? template.write(to: snippetsURL, atomically: true, encoding: .utf8)
    }
    guard let raw = try? String(contentsOf: snippetsURL, encoding: .utf8) else { return [] }
    var out: [Snippet] = []
    var current: Snippet?
    for line in raw.components(separatedBy: "\n") {
        if line.hasPrefix("## ") {
            if let c = current { out.append(c) }
            let triggers = line.dropFirst(3).split(separator: "|").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
            current = Snippet(triggers: triggers, text: "")
        } else if current != nil, !(current!.text.isEmpty && line.hasPrefix("#")) {
            current!.text += (current!.text.isEmpty ? "" : "\n") + line
        }
    }
    if let c = current { out.append(c) }
    return out.filter { !isWordsSection($0.triggers) }.compactMap { s in
        let t = s.text.trimmingCharacters(in: .whitespacesAndNewlines)
        return s.triggers.isEmpty || t.isEmpty ? nil : Snippet(triggers: s.triggers, text: t)
    }
}

/// Regex for a trigger: case-insensitive, any spacing/hyphen/comma between its words, whole words only.
private func pattern(_ trigger: String) -> NSRegularExpression? {
    let parts = words(trigger).map(NSRegularExpression.escapedPattern(for:))
    guard !parts.isEmpty else { return nil }
    return try? NSRegularExpression(pattern: "(?<![\\p{L}\\p{N}])" + parts.joined(separator: "[\\s\\-–—,.]+") + "(?![\\p{L}\\p{N}])",
                                    options: [.caseInsensitive])
}

/// Replaces spoken triggers with their snippet text. A dictation that is only a trigger ("Zentrix.")
/// becomes exactly the snippet, without the period the transcriber adds.
func expandSnippets(_ text: String, _ snippets: [Snippet]) -> (text: String, matched: Bool) {
    let spoken = words(text)
    for s in snippets where s.triggers.contains(where: { words($0) == spoken }) { return (s.text, true) }
    var out = text, matched = false
    // Longest triggers first, so "compound engineering plugin" wins over "compound engineering".
    for (trigger, s) in snippets.flatMap({ s in s.triggers.map { ($0, s) } }).sorted(by: { $0.0.count > $1.0.count }) {
        guard let re = pattern(trigger) else { continue }
        let range = NSRange(out.startIndex..., in: out)
        if re.firstMatch(in: out, range: range) != nil {
            out = re.stringByReplacingMatches(in: out, range: range, withTemplate: NSRegularExpression.escapedTemplate(for: s.text))
            matched = true
        }
    }
    return (out, matched)
}

/// Adds or replaces the snippet with this trigger.
func saveSnippet(name: String, text: String) throws {
    _ = loadSnippets()   // creates the file on first use
    var raw = try String(contentsOf: snippetsURL, encoding: .utf8)
    let block = "## \(name)\n\(text.trimmingCharacters(in: .whitespacesAndNewlines))\n"
    // Replace an existing "## name" section (up to the next "## " or end of file).
    if let re = try? NSRegularExpression(pattern: "(?m)^## \(NSRegularExpression.escapedPattern(for: name))\\s*$[\\s\\S]*?(?=^## |\\z)", options: [.caseInsensitive]),
       let m = re.firstMatch(in: raw, range: NSRange(raw.startIndex..., in: raw)), let r = Range(m.range, in: raw) {
        raw.replaceSubrange(r, with: block + "\n")
    } else {
        raw += (raw.hasSuffix("\n\n") ? "" : raw.hasSuffix("\n") ? "\n" : "\n\n") + block
    }
    try raw.write(to: snippetsURL, atomically: true, encoding: .utf8)
}

private func isWordsSection(_ triggers: [String]) -> Bool { triggers.count == 1 && triggers[0].lowercased() == "words" }

/// "## Words": comma- or line-separated terms that should be spelled right (manual or learned).
func loadWords() -> [String] {
    guard let raw = try? String(contentsOf: snippetsURL, encoding: .utf8),
          let r = raw.range(of: "(?mi)^## words[ \\t]*$", options: .regularExpression) else { return [] }
    let body = raw[r.upperBound...].components(separatedBy: "\n## ").first ?? ""
    return body.components(separatedBy: CharacterSet(charactersIn: ",\n"))
        .map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty && !$0.hasPrefix("#") }
}

/// Adds a word to "## Words" (creating the section if needed). Returns false if it was already there.
func learnWord(_ word: String) throws -> Bool {
    _ = loadSnippets()   // creates the file on first use
    if loadWords().contains(where: { $0 == word }) { return false }
    var raw = try String(contentsOf: snippetsURL, encoding: .utf8)
    if let r = raw.range(of: "(?mi)^## words[ \\t]*$", options: .regularExpression) {
        let end = raw[r.upperBound...].range(of: "\n## ")?.lowerBound ?? raw.endIndex
        let body = raw[r.upperBound..<end].trimmingCharacters(in: .whitespacesAndNewlines)
        raw.replaceSubrange(r.upperBound..<end, with: "\n" + (body.isEmpty ? word : body + ", " + word) + "\n")
    } else {
        raw += (raw.hasSuffix("\n") ? "\n" : "\n\n") + "## Words\n\(word)\n"
    }
    try raw.write(to: snippetsURL, atomically: true, encoding: .utf8)
    return true
}

/// Snippet triggers + dictionary words, sent to the transcriber as spelling hints.
func vocabularyHint() -> String? {
    let t = loadSnippets().flatMap(\.triggers) + loadWords()
    return t.isEmpty ? nil : t.joined(separator: ", ")
}
