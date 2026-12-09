//! Generates Blazer's emoji and symbol table from pinned Unicode data.
//!
//! ```sh
//! scripts/fetch-unicode-data.sh build/unicode-data
//! cargo run -p glyph-gen -- build/unicode-data data/symbols.toml \
//!     crates/blazer-core/src/providers/glyphs/table.rs
//! ```
//!
//! Inputs: `emoji-test.txt` (order, groups, names, skin-tone variants), CLDR
//! annotations (keywords), gemoji (shortcodes), `UnicodeData.txt` (symbol
//! names) and `data/symbols.toml` (symbol blocks and aliases). The output is
//! a static Rust table, so the app pays nothing at startup to load it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;

const SKIN_TONES: [u32; 5] = [0x1F3FB, 0x1F3FC, 0x1F3FD, 0x1F3FE, 0x1F3FF];
const VARIATION_SELECTOR: char = '\u{FE0F}';
/// emoji-test.txt group holding only modifiers and hair components.
const COMPONENT_GROUP: &str = "Component";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> Result<()> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [data, symbols, out] = args.as_slice() else {
        return Err("usage: glyph-gen <data-dir> <symbols.toml> <out.rs>".into());
    };
    let keywords = Keywords::load(data)?;
    let mut groups = Groups::default();
    let emoji = parse_emoji(&read(&data.join("emoji-test.txt"))?, &keywords, &mut groups);
    let emoji_texts: HashSet<String> = emoji.iter().map(|g| strip_vs(&g.text)).collect();
    let spec: SymbolSpec = toml::from_str(&read(symbols)?)?;
    let symbols = parse_symbols(
        &read(&data.join("UnicodeData.txt"))?,
        &spec,
        &keywords,
        &emoji_texts,
        &mut groups,
    )?;
    std::fs::write(out, render(&groups, &emoji, &symbols))?;
    eprintln!(
        "wrote {} emoji and {} symbols to {}",
        emoji.len(),
        symbols.len(),
        out.display()
    );
    Ok(())
}

struct Glyph {
    text: String,
    name: String,
    keywords: String,
    group: usize,
    tones: Option<[String; 5]>,
}

#[derive(Default)]
struct Groups(Vec<String>);

impl Groups {
    fn index(&mut self, name: &str) -> usize {
        self.0.iter().position(|g| g == name).unwrap_or_else(|| {
            self.0.push(name.to_owned());
            self.0.len() - 1
        })
    }
}

/// Search words per character: CLDR keywords and spoken names, plus gemoji
/// shortcodes, keyed by the text with variation selectors removed.
struct Keywords(HashMap<String, Vec<String>>);

impl Keywords {
    fn load(dir: &Path) -> Result<Self> {
        let mut map: HashMap<String, Vec<String>> = HashMap::new();
        for file in ["annotations.json", "annotations-derived.json"] {
            let json: serde_json::Value = serde_json::from_str(&read(&dir.join(file))?)?;
            let entries = json
                .pointer("/annotations/annotations")
                .or_else(|| json.pointer("/annotationsDerived/annotations"))
                .and_then(serde_json::Value::as_object)
                .ok_or_else(|| format!("{file}: unexpected shape"))?;
            for (text, entry) in entries {
                let words = map.entry(strip_vs(text)).or_default();
                for field in ["tts", "default"] {
                    for word in entry[field].as_array().into_iter().flatten() {
                        if let Some(word) = word.as_str() {
                            words.push(word.to_lowercase());
                        }
                    }
                }
            }
        }
        let gemoji: Vec<Gemoji> = serde_json::from_str(&read(&dir.join("gemoji.json"))?)?;
        for entry in gemoji {
            let words = map.entry(strip_vs(&entry.emoji)).or_default();
            words.extend(entry.aliases.into_iter().map(|a| a.replace('_', " ")));
            words.extend(entry.tags);
        }
        Ok(Self(map))
    }

    /// Distinct words for `text`, excluding words already in `name`.
    fn for_text(&self, text: &str, name: &str, extra: &[String]) -> String {
        let name_words: HashSet<&str> = name.split_whitespace().collect();
        let mut seen = HashSet::new();
        self.0
            .get(&strip_vs(text))
            .into_iter()
            .flatten()
            .chain(extra)
            .filter(|w| !name_words.contains(w.as_str()) && w.as_str() != name)
            .filter(|w| seen.insert(w.as_str()))
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[derive(Deserialize)]
struct Gemoji {
    emoji: String,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Deserialize)]
struct SymbolSpec {
    blocks: Vec<Block>,
    #[serde(default)]
    aliases: BTreeMap<String, Vec<String>>,
    /// Group for aliased characters outside every block (e.g. U+F8FF).
    #[serde(default = "default_extra_group")]
    extra_group: String,
}

fn default_extra_group() -> String {
    "Keyboard".to_owned()
}

#[derive(Deserialize)]
struct Block {
    group: String,
    ranges: Vec<[String; 2]>,
}

fn parse_emoji(source: &str, keywords: &Keywords, groups: &mut Groups) -> Vec<Glyph> {
    let mut glyphs: Vec<Glyph> = Vec::new();
    let mut by_base: HashMap<String, usize> = HashMap::new();
    let mut group = String::new();
    for line in source.lines() {
        if let Some(name) = line.strip_prefix("# group: ") {
            name.trim().clone_into(&mut group);
            continue;
        }
        if group == COMPONENT_GROUP || line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let Some((codes, rest)) = line.split_once(';') else {
            continue;
        };
        let Some((status, comment)) = rest.split_once('#') else {
            continue;
        };
        if status.trim() != "fully-qualified" {
            continue;
        }
        let points: Vec<u32> = codes
            .split_whitespace()
            .filter_map(|c| u32::from_str_radix(c, 16).ok())
            .collect();
        let text: String = points.iter().filter_map(|&p| char::from_u32(p)).collect();
        // Comment: "<emoji> E<version> <name>".
        let name = comment
            .split_whitespace()
            .skip(2)
            .collect::<Vec<_>>()
            .join(" ");
        let tones: Vec<usize> = points
            .iter()
            .filter_map(|p| SKIN_TONES.iter().position(|t| t == p))
            .collect();
        if tones.is_empty() {
            by_base.insert(strip_vs(&text), glyphs.len());
            glyphs.push(Glyph {
                keywords: keywords.for_text(&text, &name, &[]),
                text,
                name,
                group: groups.index(&group),
                tones: None,
            });
            continue;
        }
        // Same-tone variants become the base's tones; mixed ones are skipped.
        if tones.iter().any(|&t| t != tones[0]) {
            continue;
        }
        let base: String = points
            .iter()
            .filter(|p| !SKIN_TONES.contains(p))
            .filter_map(|&p| char::from_u32(p))
            .collect();
        if let Some(&index) = by_base.get(&strip_vs(&base)) {
            let slots = glyphs[index].tones.get_or_insert_with(Default::default);
            slots[tones[0]] = text;
        }
    }
    // A base with only some tones listed keeps none: never a partial set.
    for glyph in &mut glyphs {
        if glyph
            .tones
            .as_ref()
            .is_some_and(|t| t.iter().any(String::is_empty))
        {
            glyph.tones = None;
        }
    }
    glyphs
}

fn parse_symbols(
    source: &str,
    spec: &SymbolSpec,
    keywords: &Keywords,
    emoji: &HashSet<String>,
    groups: &mut Groups,
) -> Result<Vec<Glyph>> {
    let names: HashMap<u32, &str> = source
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(';');
            let code = u32::from_str_radix(fields.next()?, 16).ok()?;
            let name = fields.next()?;
            (!name.starts_with('<')).then_some((code, name))
        })
        .collect();
    let mut glyphs = Vec::new();
    let mut covered = HashSet::new();
    for block in &spec.blocks {
        for [from, to] in &block.ranges {
            for code in u32::from_str_radix(from, 16)?..=u32::from_str_radix(to, 16)? {
                let (Some(name), Some(c)) = (names.get(&code), char::from_u32(code)) else {
                    continue;
                };
                let text = c.to_string();
                if emoji.contains(&text) || !covered.insert(text.clone()) {
                    continue;
                }
                let name = name.to_lowercase();
                let extra = spec.aliases.get(&text).cloned().unwrap_or_default();
                glyphs.push(Glyph {
                    keywords: keywords.for_text(&text, &name, &extra),
                    text,
                    name,
                    group: groups.index(&block.group),
                    tones: None,
                });
            }
        }
    }
    for (text, words) in &spec.aliases {
        if covered.contains(text) {
            continue;
        }
        let name = words.first().cloned().unwrap_or_default();
        glyphs.push(Glyph {
            keywords: keywords.for_text(text, &name, words),
            text: text.clone(),
            name,
            group: groups.index(&spec.extra_group),
            tones: None,
        });
    }
    Ok(glyphs)
}

fn render(groups: &Groups, emoji: &[Glyph], symbols: &[Glyph]) -> String {
    let mut out = String::from(
        "// @generated by crates/glyph-gen from pinned Unicode/CLDR data. Do not edit.\n\
         // Regenerate: scripts/fetch-unicode-data.sh, then `cargo run -p glyph-gen`.\n\n\
         use super::Glyph;\n\n",
    );
    let _ = writeln!(out, "pub static GROUPS: &[&str] = &{:?};\n", groups.0);
    for (name, glyphs) in [("EMOJI", emoji), ("SYMBOLS", symbols)] {
        let _ = writeln!(out, "pub static {name}: &[Glyph] = &[");
        for g in glyphs {
            let tones = g.tones.as_ref().map_or_else(
                || "None".to_owned(),
                |t| {
                    format!(
                        "Some([{}])",
                        t.iter().map(|v| escaped(v)).collect::<Vec<_>>().join(", ")
                    )
                },
            );
            let _ = writeln!(
                out,
                "    Glyph {{ text: {}, name: {:?}, keywords: {:?}, group: {}, tones: {tones} }},",
                escaped(&g.text),
                g.name,
                g.keywords,
                g.group
            );
        }
        out.push_str("];\n\n");
    }
    out
}

/// A string literal with every non-ASCII char as `\u{..}`: glyphs must keep
/// their exact code points (some, like U+2329, are not in NFC form).
fn escaped(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        if c.is_ascii() && c != '"' && c != '\\' {
            out.push(c);
        } else {
            let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
        }
    }
    out.push('"');
    out
}

fn strip_vs(text: &str) -> String {
    text.chars().filter(|&c| c != VARIATION_SELECTOR).collect()
}

fn read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()).into())
}
