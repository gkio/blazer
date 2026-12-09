//! Detects snippet keywords as the user types anywhere.
//!
//! A set of live paths walks the keyword [`Trie`]: every typed character
//! advances each path and starts a new one at the root, and the first path
//! that reaches a snippet fires it. Paths are offsets into one rolling buffer
//! of typed characters, so a keystroke allocates nothing once warm.
//!
//! Privacy: the buffer holds only the last few characters, lives in memory,
//! is never logged or exposed, and nothing is buffered while secure input
//! (password fields) is on.

use std::collections::VecDeque;

use unicode_segmentation::UnicodeSegmentation;

use super::trie::{NodeId, ROOT, Trie};

/// When a snippet may expand, by frontmost app (bundle identifiers).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppFilter {
    /// Only in these apps (empty: everywhere).
    pub only: Box<[String]>,
    pub except: Box<[String]>,
}

impl AppFilter {
    pub fn allows(&self, app: Option<&str>) -> bool {
        let listed = |list: &[String]| app.is_some_and(|a| list.iter().any(|l| l == a));
        (self.only.is_empty() || listed(&self.only)) && !listed(&self.except)
    }
}

/// What the expander needs to know about each snippet with a keyword.
#[derive(Debug, Clone, Default)]
pub struct Trigger {
    pub propagate_case: bool,
    pub apps: AppFilter,
}

/// The keyword trie and the facts of the snippets it points to.
#[derive(Debug, Default)]
pub struct Triggers {
    pub trie: Trie,
    /// Indexed by the snippet ids stored in the trie.
    pub snippets: Vec<Trigger>,
}

#[derive(Debug, Clone)]
pub struct Settings {
    /// Characters that end a word (sorted).
    pub separators: Box<[char]>,
    /// How many keystrokes Backspace can undo.
    pub history: usize,
    /// Keys that move the caret elsewhere: forget what was typed.
    pub reset_keys: Box<[u16]>,
    pub undo_key: u16,
}

impl Settings {
    fn is_separator(&self, c: char) -> bool {
        self.separators.binary_search(&c).is_ok()
    }
}

/// One input event from the shell's keyboard monitor.
#[derive(Debug, Clone, Copy)]
pub enum Input<'a> {
    /// `chars` is what the key typed with the active layout (`None` for a
    /// dead key). `command`: ⌘ was held, so this is a shortcut, not text.
    /// `secure`: secure input (a password field) is on, read per key event
    /// so nothing has to poll for it.
    Key {
        chars: Option<&'a str>,
        key_code: u16,
        command: bool,
        secure: bool,
    },
    Mouse,
    AppChanged(Option<&'a str>),
}

/// How to adapt the expansion to the case the keyword was typed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Keep,
    /// "Ty" → first letter uppercase.
    Capitalize,
    /// "TY" → all uppercase.
    Upper,
}

impl Case {
    pub fn apply(self, text: &str) -> String {
        match self {
            Self::Keep => text.to_owned(),
            Self::Upper => text.to_uppercase(),
            Self::Capitalize => {
                let mut chars = text.chars();
                chars.next().map_or_else(String::new, |first| {
                    first.to_uppercase().chain(chars).collect()
                })
            }
        }
    }
}

/// A keyword was completed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fired {
    pub snippet: u32,
    /// Graphemes to delete: the typed keyword, without a leading separator.
    pub backspaces: u32,
    pub case: Case,
    /// The separator that completed a whole-word keyword; it was deleted with
    /// the keyword and must follow the expansion.
    pub suffix: Option<char>,
}

#[derive(Debug, Clone, Copy)]
struct Path {
    node: NodeId,
    /// Absolute index of the path's first typed character.
    start: u64,
    /// The first typed character was a separator (a word boundary).
    left_separator: bool,
    /// The last symbol was a separator (a whole-word keyword's end).
    right_separator: bool,
}

#[derive(Debug, Default)]
struct State {
    paths: Vec<Path>,
    /// Nothing typed since a reset: a word boundary is implied.
    fresh: bool,
}

pub struct Expander {
    settings: Settings,
    buffer: VecDeque<char>,
    /// Absolute index of `buffer[0]`.
    base: u64,
    state: State,
    history: VecDeque<State>,
    spare: Vec<Vec<Path>>,
    app: Option<String>,
}

impl Expander {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            buffer: VecDeque::new(),
            base: 0,
            state: State {
                paths: Vec::new(),
                fresh: true,
            },
            history: VecDeque::new(),
            spare: Vec::new(),
            app: None,
        }
    }

    /// Forget everything typed (the keyword set changed, the caret moved).
    pub fn reset(&mut self) {
        self.base += self.buffer.len() as u64;
        self.buffer.clear();
        self.state.paths.clear();
        self.state.fresh = true;
        while let Some(mut old) = self.history.pop_front() {
            old.paths.clear();
            self.spare.push(old.paths);
        }
    }

    pub fn handle(&mut self, triggers: &Triggers, input: Input<'_>) -> Option<Fired> {
        match input {
            Input::AppChanged(app) => {
                self.app = app.map(str::to_owned);
                self.reset();
                None
            }
            // A click may move the caret. A key typed into a password field
            // is never buffered, and what came before is forgotten so no
            // keyword can span it.
            Input::Mouse | Input::Key { secure: true, .. } => {
                self.reset();
                None
            }
            Input::Key { command: true, .. } => None,
            Input::Key { key_code, .. } if key_code == self.settings.undo_key => {
                self.undo();
                None
            }
            Input::Key { key_code, .. } if self.settings.reset_keys.contains(&key_code) => {
                self.reset();
                None
            }
            Input::Key { chars, .. } => {
                for c in chars?.chars() {
                    if c.is_control() && !self.settings.is_separator(c) {
                        self.reset();
                    } else if let Some(fired) = self.feed(triggers, c) {
                        return Some(fired);
                    }
                }
                None
            }
        }
    }

    fn undo(&mut self) {
        match self.history.pop_back() {
            Some(previous) => {
                let current = std::mem::replace(&mut self.state, previous);
                self.recycle(current.paths);
                self.buffer.pop_back();
            }
            None => self.reset(),
        }
    }

    fn feed(&mut self, triggers: &Triggers, c: char) -> Option<Fired> {
        let index = self.base + self.buffer.len() as u64;
        self.buffer.push_back(c);
        let capacity = triggers.trie.depth() + self.settings.history + 2;
        while self.buffer.len() > capacity {
            self.buffer.pop_front();
            self.base += 1;
        }

        let trie = &triggers.trie;
        let separator = self.settings.is_separator(c);
        let mut next = self.spare.pop().unwrap_or_default();
        let fresh = self.state.fresh;
        let root = Path {
            node: ROOT,
            start: index,
            left_separator: false,
            right_separator: false,
        };
        // A fresh start implies a word boundary before this character.
        let virtual_boundary = fresh
            .then(|| trie.separator(ROOT))
            .flatten()
            .map(|node| Path { node, ..root });
        for path in self
            .state
            .paths
            .iter()
            .copied()
            .chain([root])
            .chain(virtual_boundary)
        {
            if separator && let Some(node) = trie.separator(path.node) {
                let starts_here = path.node == ROOT;
                next.push(Path {
                    node,
                    left_separator: path.left_separator || starts_here,
                    right_separator: !starts_here,
                    ..path
                });
            }
            trie.step(path.node, c, &mut |node| {
                next.push(Path {
                    node,
                    right_separator: false,
                    ..path
                });
            });
        }

        let fired = next.iter().find_map(|path| {
            let snippet = trie.matches(path.node).iter().copied().find(|&s| {
                triggers.snippets[s as usize]
                    .apps
                    .allows(self.app.as_deref())
            })?;
            Some((snippet, *path))
        });
        if let Some((snippet, path)) = fired {
            self.recycle(next);
            let fired = self.fire(triggers, snippet, path, c);
            self.reset();
            return Some(fired);
        }

        let previous = std::mem::replace(
            &mut self.state,
            State {
                paths: next,
                fresh: false,
            },
        );
        if self.settings.history == 0 {
            self.recycle(previous.paths);
        } else {
            if self.history.len() == self.settings.history
                && let Some(oldest) = self.history.pop_front()
            {
                self.recycle(oldest.paths);
            }
            self.history.push_back(previous);
        }
        None
    }

    fn fire(&self, triggers: &Triggers, snippet: u32, path: Path, last: char) -> Fired {
        let offset = usize::try_from(path.start.saturating_sub(self.base)).unwrap_or(0);
        let typed: String = self.buffer.iter().skip(offset).collect();
        let graphemes = typed.graphemes(true).count();
        let keep = usize::from(path.left_separator);
        let case = if triggers.snippets[snippet as usize].propagate_case {
            case_of(&typed)
        } else {
            Case::Keep
        };
        Fired {
            snippet,
            backspaces: u32::try_from(graphemes.saturating_sub(keep)).unwrap_or(u32::MAX),
            case,
            suffix: path.right_separator.then_some(last),
        }
    }

    fn recycle(&mut self, mut paths: Vec<Path>) {
        paths.clear();
        self.spare.push(paths);
    }
}

/// The case style of a typed keyword, from its first two letters.
fn case_of(typed: &str) -> Case {
    let mut letters = typed.chars().filter(|c| c.is_alphabetic());
    match (letters.next(), letters.next()) {
        (Some(a), Some(b)) if a.is_uppercase() && b.is_uppercase() => Case::Upper,
        (Some(a), _) if a.is_uppercase() => Case::Capitalize,
        _ => Case::Keep,
    }
}

#[cfg(test)]
mod tests {
    use super::super::trie::Symbol;
    use super::*;

    const DELETE: u16 = 0x33;
    const LEFT: u16 = 0x7B;
    const LETTER: u16 = 0x00;

    struct Def<'a> {
        keyword: &'a str,
        word: bool,
        propagate_case: bool,
        apps: AppFilter,
    }

    fn def(keyword: &str) -> Def<'_> {
        Def {
            keyword,
            word: false,
            propagate_case: false,
            apps: AppFilter::default(),
        }
    }

    fn triggers(defs: &[Def<'_>]) -> Triggers {
        let mut t = Triggers::default();
        for (i, d) in defs.iter().enumerate() {
            let mut symbols = Vec::new();
            if d.word {
                symbols.push(Symbol::Separator);
            }
            symbols.extend(d.keyword.chars().map(|c| {
                if d.propagate_case {
                    Symbol::FoldedChar(c)
                } else {
                    Symbol::Char(c)
                }
            }));
            if d.word {
                symbols.push(Symbol::Separator);
            }
            t.trie.insert(&symbols, u32::try_from(i).unwrap());
            t.snippets.push(Trigger {
                propagate_case: d.propagate_case,
                apps: d.apps.clone(),
            });
        }
        t
    }

    fn expander() -> Expander {
        let mut separators: Vec<char> = " ,.;:!?\t\r\n".chars().collect();
        separators.sort_unstable();
        Expander::new(Settings {
            separators: separators.into(),
            history: 5,
            reset_keys: [LEFT].into(),
            undo_key: DELETE,
        })
    }

    fn key(chars: &str) -> Input<'_> {
        Input::Key {
            chars: Some(chars),
            key_code: LETTER,
            command: false,
            secure: false,
        }
    }

    /// Types `text` one character at a time; returns the first firing.
    fn type_text(e: &mut Expander, t: &Triggers, text: &str) -> Option<Fired> {
        let mut buf = [0u8; 4];
        text.chars()
            .find_map(|c| e.handle(t, key(c.encode_utf8(&mut buf))))
    }

    #[test]
    fn keyword_fires_with_its_length_in_backspaces() {
        let t = triggers(&[def(";em")]);
        assert_eq!(
            type_text(&mut expander(), &t, "hi ;em"),
            Some(Fired {
                snippet: 0,
                backspaces: 3,
                case: Case::Keep,
                suffix: None
            })
        );
    }

    #[test]
    fn whole_word_keyword_fires_on_the_separator_after_it() {
        let t = triggers(&[Def {
            word: true,
            ..def("btw")
        }]);
        assert_eq!(
            type_text(&mut expander(), &t, "ok btw "),
            Some(Fired {
                snippet: 0,
                backspaces: 4,
                case: Case::Keep,
                suffix: Some(' ')
            })
        );
    }

    #[test]
    fn whole_word_keyword_does_not_fire_inside_a_word() {
        let t = triggers(&[Def {
            word: true,
            ..def("btw")
        }]);
        assert_eq!(type_text(&mut expander(), &t, "xbtw "), None);
    }

    #[test]
    fn whole_word_keyword_fires_at_the_very_start() {
        let t = triggers(&[Def {
            word: true,
            ..def("btw")
        }]);
        assert!(type_text(&mut expander(), &t, "btw.").is_some());
    }

    #[test]
    fn backspace_undoes_one_character() {
        let t = triggers(&[def("abc")]);
        let mut e = expander();
        type_text(&mut e, &t, "abx");
        e.handle(
            &t,
            Input::Key {
                chars: None,
                key_code: DELETE,
                command: false,
                secure: false,
            },
        );
        assert!(type_text(&mut e, &t, "c").is_some());
    }

    #[test]
    fn reset_key_forgets_the_typed_text() {
        let t = triggers(&[def("abc")]);
        let mut e = expander();
        type_text(&mut e, &t, "ab");
        e.handle(
            &t,
            Input::Key {
                chars: None,
                key_code: LEFT,
                command: false,
                secure: false,
            },
        );
        assert_eq!(type_text(&mut e, &t, "c"), None);
    }

    #[test]
    fn mouse_click_resets() {
        let t = triggers(&[def("abc")]);
        let mut e = expander();
        type_text(&mut e, &t, "ab");
        e.handle(&t, Input::Mouse);
        assert_eq!(type_text(&mut e, &t, "c"), None);
    }

    #[test]
    fn app_change_resets() {
        let t = triggers(&[def("abc")]);
        let mut e = expander();
        type_text(&mut e, &t, "ab");
        e.handle(&t, Input::AppChanged(Some("com.example.other")));
        assert_eq!(type_text(&mut e, &t, "c"), None);
    }

    #[test]
    fn control_characters_reset() {
        let t = triggers(&[def("abc")]);
        let mut e = expander();
        type_text(&mut e, &t, "ab\u{1}");
        assert_eq!(type_text(&mut e, &t, "c"), None);
    }

    #[test]
    fn command_shortcuts_are_ignored() {
        let t = triggers(&[def("abc")]);
        let mut e = expander();
        type_text(&mut e, &t, "ab");
        e.handle(
            &t,
            Input::Key {
                chars: Some("v"),
                key_code: 9,
                command: true,
                secure: false,
            },
        );
        assert!(type_text(&mut e, &t, "c").is_some());
    }

    #[test]
    fn dead_keys_change_nothing() {
        let t = triggers(&[def("abc")]);
        let mut e = expander();
        type_text(&mut e, &t, "ab");
        e.handle(
            &t,
            Input::Key {
                chars: None,
                key_code: 0x20,
                command: false,
                secure: false,
            },
        );
        assert!(type_text(&mut e, &t, "c").is_some());
    }

    fn secure_key(chars: &str) -> Input<'_> {
        Input::Key {
            chars: Some(chars),
            key_code: LETTER,
            command: false,
            secure: true,
        }
    }

    #[test]
    fn keys_typed_with_secure_input_are_not_buffered() {
        let t = triggers(&[def("abc")]);
        let mut e = expander();
        let fired: Vec<_> = ["a", "b", "c"]
            .iter()
            .filter_map(|c| e.handle(&t, secure_key(c)))
            .collect();
        assert_eq!(fired, []);
    }

    #[test]
    fn secure_input_forgets_what_was_typed_before() {
        let t = triggers(&[def("abc")]);
        let mut e = expander();
        type_text(&mut e, &t, "ab");
        e.handle(&t, secure_key("x"));
        assert_eq!(type_text(&mut e, &t, "c"), None);
    }

    #[test]
    fn typing_resumes_after_secure_input() {
        let t = triggers(&[def("abc")]);
        let mut e = expander();
        e.handle(&t, secure_key("a"));
        assert!(type_text(&mut e, &t, "abc").is_some());
    }

    #[test]
    fn case_follows_the_typed_keyword() {
        let t = triggers(&[Def {
            propagate_case: true,
            ..def("ty")
        }]);
        let cases: Vec<Case> = ["ty", "Ty", "TY"]
            .iter()
            .map(|k| type_text(&mut expander(), &t, k).unwrap().case)
            .collect();
        assert_eq!(cases, [Case::Keep, Case::Capitalize, Case::Upper]);
    }

    #[test]
    fn longer_keyword_behind_a_whole_word_prefix_still_fires() {
        let t = triggers(&[
            Def {
                word: true,
                ..def(";a")
            },
            def(";ab"),
        ]);
        assert_eq!(
            type_text(&mut expander(), &t, ";ab").map(|f| f.snippet),
            Some(1)
        );
    }

    #[test]
    fn backspaces_count_graphemes_not_scalars() {
        // "é" typed as e + combining acute is one grapheme, two scalars.
        let t = triggers(&[def("cafe\u{301}!")]);
        assert_eq!(
            type_text(&mut expander(), &t, "cafe\u{301}!")
                .unwrap()
                .backspaces,
            5
        );
    }

    #[test]
    fn app_filters_decide_where_a_keyword_works() {
        let only_mail = AppFilter {
            only: ["com.apple.mail".to_owned()].into(),
            except: Box::default(),
        };
        let t = triggers(&[Def {
            apps: only_mail,
            ..def("sig")
        }]);
        let mut e = expander();
        e.handle(&t, Input::AppChanged(Some("com.apple.Notes")));
        assert_eq!(type_text(&mut e, &t, "sig"), None);
    }

    #[test]
    fn capitalize_uppercases_only_the_first_letter() {
        assert_eq!(Case::Capitalize.apply("hello world"), "Hello world");
    }
}
