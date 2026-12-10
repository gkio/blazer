import AppKit

/// A text field for typing a query or an argument: plain input, as in
/// Spotlight. The system's text services are off: spelling and grammar
/// marks, autocorrection, completion, inline predictions, text replacement,
/// smart punctuation, detectors and Writing Tools each change what was typed
/// or open UI over the results. AutoFill is kept out by the content type.
final class PlainTextField: NSTextField {
    override class var cellClass: AnyClass? {
        get { PlainTextFieldCell.self }
        set { super.cellClass = newValue }
    }

    override init(frame: NSRect) {
        super.init(frame: frame)
        contentType = .launcherInput
        isAutomaticTextCompletionEnabled = false
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }
}

/// Turns the services off each time the field editor is set up for the
/// field: AppKit applies the field's defaults to the shared editor first.
private final class PlainTextFieldCell: NSTextFieldCell {
    override func setUpFieldEditorAttributes(_ textObj: NSText) -> NSText {
        let text = super.setUpFieldEditorAttributes(textObj)
        guard let editor = text as? NSTextView else { return text }
        editor.isContinuousSpellCheckingEnabled = false
        editor.isGrammarCheckingEnabled = false
        editor.isAutomaticSpellingCorrectionEnabled = false
        editor.isAutomaticTextCompletionEnabled = false
        editor.isAutomaticTextReplacementEnabled = false
        editor.isAutomaticQuoteSubstitutionEnabled = false
        editor.isAutomaticDashSubstitutionEnabled = false
        editor.isAutomaticDataDetectionEnabled = false
        editor.isAutomaticLinkDetectionEnabled = false
        editor.smartInsertDeleteEnabled = false
        editor.inlinePredictionType = .no
        editor.mathExpressionCompletionType = .no
        editor.writingToolsBehavior = .none
        return text
    }
}

extension NSTextContentType {
    /// What the launcher's fields hold: queries and arguments, never logins.
    /// Without a content type AutoFill guesses from the field and may open
    /// its Passwords list (an empty glass panel) under the caret. AppKit has
    /// no "none"; a type it doesn't know turns the guessing off.
    static let launcherInput = NSTextContentType(rawValue: "launcher-input")
}
