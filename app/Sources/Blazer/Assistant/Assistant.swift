import BlazerUI
import Foundation

/// One conversation with the assistant, for as long as the launcher stays
/// open (every open starts fresh). Quick AI and Chat are two ways of showing
/// the same conversation, so ⌘↩ moves from one to the other without losing it.
final class Assistant {
    enum Mode {
        /// The sparkle in the bar; only the answer shows, and the panel is as
        /// tall as it is.
        case quick
        /// A view: both sides of the conversation, full height, a footer.
        case chat
    }

    /// An AI Command: the card shows its title (and the quoted selection,
    /// if it uses one); its prompt is sent but never shown.
    ///
    /// The prompt decides what it needs: `{selection}` reads the selected
    /// text first, `{input}` waits for the user to type something.
    struct Command {
        let title: String
        let icon: String
        let prompt: String
        /// Set when the prompt uses `{selection}`.
        let selection: Selection.Text?
        /// ⌥↩ may put the answer in place of the selection.
        let replaces: Bool

        static func usesSelection(_ prompt: String) -> Bool { prompt.contains("{selection}") }
        var needsInput: Bool { prompt.contains("{input}") }

        /// The prompt with its placeholders filled in.
        func message(input: String = "") -> String {
            prompt.replacingOccurrences(of: "{selection}", with: selection?.text ?? "")
                .replacingOccurrences(of: "{input}", with: input)
        }
    }

    var mode: Mode
    /// Set while the conversation started from an AI Command.
    var command: Command?
    private(set) var messages: [ChatMessage] = []
    /// Waiting for the first words of a reply.
    private(set) var isThinking = false
    var isStreaming: Bool { reply != nil }
    /// The conversation changed: render it. Called at most once per frame
    /// while a reply streams.
    var onChange: (() -> Void)?

    private let codex: Codex
    private var thread: Task<String, Error>?
    private var reply: Task<Void, Never>?
    private var changeScheduled = false

    init(codex: Codex, mode: Mode) {
        self.codex = codex
        self.mode = mode
        startThread()
    }

    /// The conversation is started as the mode opens, so the first question
    /// doesn't wait for it.
    private func startThread() {
        thread = Task { [codex] in try await codex.startThread() }
    }

    /// The latest answer, once it has words.
    var lastAnswer: String? {
        messages.last { $0.role == .assistant && !$0.text.isEmpty }?.text
    }

    /// Asks `text`, showing `display` in its place if given (an AI
    /// Command shows its title, not its prompt). In Quick AI a new question
    /// replaces the shown answer; the conversation keeps it as context.
    func ask(_ text: String, showing display: String? = nil) {
        let question = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !question.isEmpty else { return }
        stop()
        messages.append(ChatMessage(role: .user, text: display ?? question))
        messages.append(ChatMessage(role: .assistant, text: ""))
        isThinking = true
        changed(now: true)
        let index = messages.count - 1
        reply = Task { [weak self, codex, thread] in
            do {
                guard let id = try await thread?.value else { return }
                for try await chunk in codex.ask(question, thread: id) {
                    guard let self, !Task.isCancelled else { return }
                    isThinking = false
                    messages[index].text += chunk
                    changed()
                }
            } catch {
                guard let self, !Task.isCancelled else { return }
                let note = error.localizedDescription
                messages[index].text += messages[index].text.isEmpty ? note : "\n\n\(note)"
            }
            guard let self, !Task.isCancelled else { return }
            finishReply(at: index)
        }
    }

    /// Stops the reply streaming, if any. True if one was.
    @discardableResult
    func stop() -> Bool {
        guard let reply else { return false }
        reply.cancel()
        self.reply = nil
        if let thread {
            Task { [codex] in if let id = try? await thread.value { codex.stop(thread: id) } }
        }
        if let last = messages.indices.last, messages[last].role == .assistant, messages[last].text.isEmpty {
            messages.removeLast(2) // stopped before a word: as if never asked
        }
        isThinking = false
        changed(now: true)
        return true
    }

    /// ⌘N: a new, empty conversation.
    func startOver() {
        stop()
        messages = []
        startThread()
        changed(now: true)
    }

    /// Ends the conversation: the launcher closed or left the mode.
    func end() {
        stop()
        onChange = nil
    }

    private func finishReply(at index: Int) {
        reply = nil
        isThinking = false
        if messages.indices.contains(index), messages[index].text.isEmpty {
            messages[index].text = String(localized: "No answer.")
        }
        changed(now: true)
    }

    /// Coalesces streamed chunks into one render per frame.
    private func changed(now: Bool = false) {
        if now {
            changeScheduled = false
            onChange?()
            return
        }
        guard !changeScheduled else { return }
        changeScheduled = true
        Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(16))
            guard let self, changeScheduled else { return }
            changeScheduled = false
            onChange?()
        }
    }
}
