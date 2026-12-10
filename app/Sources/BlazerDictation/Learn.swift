// Auto-learning dictionary: after Blazer pastes text, it remembers the field's text. On the next press
// (or after 60 s) it reads the field again; if you replaced one of the pasted words with a similar one
// ("Sentrix" -> "Zentrix"), that's a spelling fix and the word is saved under "## Words" in snippets.md.
// Rewrites (several words changed, phrases deleted) are edits, not spelling: nothing is learned.
// Everything runs on `axQueue`; only the field Blazer pasted into is read, and only on this Mac.
import AppKit
import ApplicationServices

final class SpellingLearner {
    private var watch: (element: AXUIElement, baseline: String, pasted: Set<String>)?   // axQueue only
    private var generation = 0                                                           // axQueue only

    /// Main thread, right after a paste.
    func pasted(_ text: String, into element: AXUIElement?) {
        guard let element else { return }
        let pasted = Set(tokens(text).map { $0.lowercased() })
        axQueue.asyncAfter(deadline: .now() + 0.5) { [self] in      // let the app apply the paste first
            guard let baseline = fieldValue(element) else { return }
            generation += 1
            let gen = generation
            watch = (element, baseline, pasted)
            axQueue.asyncAfter(deadline: .now() + 60) { [self] in if generation == gen { check() } }
        }
    }

    /// Compare now (called at the next key press, before the next dictation) and stop watching.
    func checkSoon() { axQueue.async { [self] in check() } }

    private func check() {
        guard let w = watch else { return }
        watch = nil
        guard let now = fieldValue(w.element), now != w.baseline else { return }
        for word in spellingFixes(before: w.baseline, after: now, pasted: w.pasted) {
            if (try? learnWord(word)) == true { mark("learned word: \(word)") }
        }
    }
}

/// The field's whole text (nil for secure fields, unsupported apps or huge documents).
func fieldValue(_ el: AXUIElement) -> String? {
    var v: CFTypeRef?
    guard AXUIElementCopyAttributeValue(el, kAXValueAttribute as CFString, &v) == .success,
          let s = v as? String, s.utf16.count < 200_000 else { return nil }
    return s
}

func tokens(_ s: String) -> [String] {
    var out: [String] = []
    s.enumerateSubstrings(in: s.startIndex..., options: .byWords) { w, _, _, _ in if let w { out.append(w) } }
    return out
}

/// Single-word replacements of pasted words by similar words. Pure function (tested in make check-dictation).
func spellingFixes(before: String, after: String, pasted: Set<String>) -> [String] {
    var a = tokens(before), b = tokens(after)
    // Only the changed middle matters: drop the shared start and end (cheap even for long documents).
    while let x = a.first, let y = b.first, x == y { a.removeFirst(); b.removeFirst() }
    while let x = a.last, let y = b.last, x == y { a.removeLast(); b.removeLast() }
    guard !a.isEmpty, !b.isEmpty, a.count <= 300, b.count <= 300 else { return [] }
    // LCS alignment of the middle; a lone deleted word right next to a lone inserted word is a substitution.
    let n = a.count, m = b.count
    var dp = Array(repeating: Array(repeating: 0, count: m + 1), count: n + 1)
    for i in stride(from: n - 1, through: 0, by: -1) {
        for j in stride(from: m - 1, through: 0, by: -1) {
            dp[i][j] = a[i] == b[j] ? dp[i + 1][j + 1] + 1 : max(dp[i + 1][j], dp[i][j + 1])
        }
    }
    var ops: [(del: [String], ins: [String])] = [([], [])]
    var i = 0, j = 0
    while i < n || j < m {
        if i < n, j < m, a[i] == b[j] { ops.append(([], [])); i += 1; j += 1 }
        else if j < m, i == n || dp[i][j + 1] >= dp[i + 1][j] { ops[ops.count - 1].ins.append(b[j]); j += 1 }
        else { ops[ops.count - 1].del.append(a[i]); i += 1 }
    }
    let subs = ops.filter { $0.del.count == 1 && $0.ins.count == 1 }.map { ($0.del[0], $0.ins[0]) }
    let changedPasted = ops.flatMap(\.del).filter { pasted.contains($0.lowercased()) }.count
    guard !subs.isEmpty, subs.count <= 3, changedPasted <= 3 else { return [] }   // more = a rewrite, not spelling
    return subs.compactMap { old, new in
        guard pasted.contains(old.lowercased()), old != new, new.count >= 3,
              new.contains(where: \.isLetter), similar(old, new) else { return nil }
        return new
    }
}

/// Close spellings: edit distance at most half the longer word ("Sentrix"/"Zentrix" yes, "cat"/"dog" no).
func similar(_ x: String, _ y: String) -> Bool {
    let a = Array(x.lowercased()), b = Array(y.lowercased())
    if a == b { return true }                                   // case-only fix ("github" -> "GitHub")
    var prev = Array(0...b.count)
    for i in 1...a.count {
        var cur = [i] + Array(repeating: 0, count: b.count)
        for j in 1...b.count { cur[j] = min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] == b[j - 1] ? 0 : 1)) }
        prev = cur
    }
    return Double(prev[b.count]) <= Double(max(a.count, b.count)) / 2
}
