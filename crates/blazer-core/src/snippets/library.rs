//! Snippet definitions: TOML files in the configured folders.
//!
//! ```toml
//! [[snippets]]
//! name = "Signature"           # shown in search; unique per file
//! keyword = ";sig"             # optional: expands as you type it
//! text = "Best,\n{cursor}"     # a placeholders template
//! word = true                  # optional: only as a whole word
//! propagate_case = true        # optional: "Sig" / "SIG" adapt the text
//! apps = ["com.apple.mail"]    # optional: only in these apps
//! exclude_apps = []            # optional: never in these apps
//! ```
//! Each file is parsed once into [`Template`]s and the keyword trie.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::expander::{AppFilter, Trigger, Triggers};
use super::trie::Symbol;
use crate::placeholders::Template;
use crate::query::Haystack;

/// Defaults and limits for definitions, resolved from the config.
#[derive(Debug, Clone, PartialEq)]
pub struct Defaults {
    pub word: bool,
    pub propagate_case: bool,
    pub keyword_weight: f32,
}

#[derive(Debug)]
pub struct Snippet {
    /// `snippets:<file relative to its folder>#<name>`.
    pub key: String,
    pub name: String,
    pub keyword: Option<String>,
    /// The template source (for `{snippet name="..."}`).
    pub text: String,
    pub template: Template,
    pub path: PathBuf,
    /// Name, then keyword, for search.
    pub fields: Box<[(Haystack, f32)]>,
}

/// Every loaded snippet, plus the keyword trie that points into it.
#[derive(Debug, Default)]
pub struct Library {
    pub snippets: Vec<Snippet>,
    /// Indexed like `snippets`.
    pub triggers: Triggers,
    by_key: HashMap<String, u32>,
    by_name: HashMap<String, u32>,
}

impl Library {
    pub fn get(&self, key: &str) -> Option<(u32, &Snippet)> {
        let index = *self.by_key.get(key)?;
        Some((index, &self.snippets[index as usize]))
    }

    /// Lookup for `{snippet name="..."}`: the first snippet with that name.
    pub fn by_name(&self, name: &str) -> Option<&Snippet> {
        Some(&self.snippets[*self.by_name.get(name)? as usize])
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    snippets: Vec<Definition>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Definition {
    name: String,
    #[serde(default)]
    keyword: Option<String>,
    text: String,
    word: Option<bool>,
    propagate_case: Option<bool>,
    #[serde(default)]
    apps: Vec<String>,
    #[serde(default)]
    exclude_apps: Vec<String>,
}

/// Load every `*.toml` under `directories` (in sorted order, so earlier
/// files win keyword ties deterministically). Unreadable or invalid files are
/// skipped with a warning.
pub fn load(directories: &[PathBuf], max_depth: usize, defaults: &Defaults) -> Library {
    let mut library = Library::default();
    for root in directories {
        let mut files = Vec::new();
        collect_files(root, max_depth, &mut files);
        files.sort();
        for path in files {
            let relative = path.strip_prefix(root).unwrap_or(&path).to_owned();
            match read(&path) {
                Ok(file) => add_file(&mut library, &path, &relative, file, defaults),
                Err(e) => log::warn!("snippets in {} not loaded: {e}", path.display()),
            }
        }
    }
    library
}

fn read(path: &Path) -> Result<File, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    toml::from_str(&text).map_err(|e| e.to_string())
}

fn add_file(library: &mut Library, path: &Path, relative: &Path, file: File, defaults: &Defaults) {
    for definition in file.snippets {
        let key = format!("{}:{}#{}", super::ID, relative.display(), definition.name);
        if library.by_key.contains_key(&key) {
            log::warn!(
                "duplicate snippet `{}` in {}",
                definition.name,
                path.display()
            );
            continue;
        }
        let index = u32::try_from(library.snippets.len()).unwrap_or(u32::MAX);
        let keyword = definition.keyword.filter(|k| !k.is_empty());
        let propagate_case = definition.propagate_case.unwrap_or(defaults.propagate_case);
        if let Some(keyword) = &keyword {
            let word = definition.word.unwrap_or(defaults.word);
            library
                .triggers
                .trie
                .insert(&symbols(keyword, word, propagate_case), index);
        }
        library.triggers.snippets.push(Trigger {
            propagate_case,
            apps: AppFilter {
                only: definition.apps.into(),
                except: definition.exclude_apps.into(),
            },
        });
        let mut fields = vec![(Haystack::new(&definition.name), 1.0)];
        if let Some(keyword) = &keyword {
            fields.push((Haystack::new(keyword), defaults.keyword_weight));
        }
        library.by_key.insert(key.clone(), index);
        library
            .by_name
            .entry(definition.name.clone())
            .or_insert(index);
        library.snippets.push(Snippet {
            key,
            name: definition.name,
            keyword,
            template: Template::parse(&definition.text),
            text: definition.text,
            path: path.to_owned(),
            fields: fields.into(),
        });
    }
}

fn symbols(keyword: &str, word: bool, propagate_case: bool) -> Vec<Symbol> {
    let mut symbols = Vec::with_capacity(keyword.chars().count() + 2);
    if word {
        symbols.push(Symbol::Separator);
    }
    symbols.extend(keyword.chars().map(|c| {
        if propagate_case {
            Symbol::FoldedChar(c)
        } else {
            Symbol::Char(c)
        }
    }));
    if word {
        symbols.push(Symbol::Separator);
    }
    symbols
}

fn collect_files(dir: &Path, depth_left: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let hidden = path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'));
        if hidden {
            continue;
        }
        if path.is_dir() {
            if depth_left > 0 {
                collect_files(&path, depth_left - 1, out);
            }
        } else if path.extension().is_some_and(|e| e == "toml") {
            out.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> Defaults {
        Defaults {
            word: false,
            propagate_case: false,
            keyword_weight: 0.8,
        }
    }

    fn library(files: &[(&str, &str)]) -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let library = load(&[dir.path().to_owned()], 2, &defaults());
        (dir, library)
    }

    #[test]
    fn keys_name_the_file_and_snippet() {
        let (_dir, lib) = library(&[(
            "work/mail.toml",
            "[[snippets]]\nname = \"Sig\"\nkeyword = \";s\"\ntext = \"x\"\n",
        )]);
        assert_eq!(lib.snippets[0].key, "snippets:work/mail.toml#Sig");
    }

    #[test]
    fn invalid_files_are_skipped() {
        let (_dir, lib) = library(&[
            ("bad.toml", "[[snippets]]\nnope = 1\n"),
            ("good.toml", "[[snippets]]\nname = \"A\"\ntext = \"a\"\n"),
        ]);
        assert_eq!(lib.snippets.len(), 1);
    }

    #[test]
    fn snippets_without_keyword_are_searchable_only() {
        let (_dir, lib) = library(&[("a.toml", "[[snippets]]\nname = \"A\"\ntext = \"a\"\n")]);
        assert_eq!(
            (lib.snippets[0].fields.len(), lib.triggers.trie.depth()),
            (1, 0)
        );
    }

    #[test]
    fn duplicate_names_in_a_file_keep_the_first() {
        let (_dir, lib) = library(&[(
            "a.toml",
            "[[snippets]]\nname = \"A\"\ntext = \"1\"\n[[snippets]]\nname = \"A\"\ntext = \"2\"\n",
        )]);
        assert_eq!(lib.snippets.len(), 1);
    }

    #[test]
    fn whole_word_keywords_add_separator_edges() {
        let (_dir, lib) = library(&[(
            "a.toml",
            "[[snippets]]\nname = \"A\"\nkeyword = \"ab\"\nword = true\ntext = \"a\"\n",
        )]);
        assert_eq!(lib.triggers.trie.depth(), 4);
    }
}
