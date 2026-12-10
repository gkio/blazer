//! Emoji & Symbols: a scoped picker over a static table generated from
//! Unicode and CLDR data (see `crates/glyph-gen`). The table costs nothing
//! to load; the search index over it is built once, off the query path.

mod table;

use std::sync::{Arc, OnceLock};

use crate::config::GlyphsConfig;
use crate::model::{Action, Effect, Icon, Item, Outcome};
use crate::provider::{Placement, Provider, ProviderError, ProviderInfo, Scope, Sink, Snapshot};
use crate::query::{Haystack, Query};

pub const ID: &str = "glyphs";
const PASTE: &str = "paste";
const COPY: &str = "copy";
const PASTE_TITLE: &str = "Paste";
const COPY_TITLE: &str = "Copy";
/// Two rows of the grid.
const RECENTS: usize = 18;

/// One emoji or symbol, as generated into `table.rs`.
pub struct Glyph {
    pub text: &'static str,
    /// Unicode/CLDR name, lowercase ("waving hand").
    pub name: &'static str,
    /// Space-separated search words beyond the name.
    pub keywords: &'static str,
    /// Index into [`table::GROUPS`].
    pub group: u8,
    /// The five Fitzpatrick variants, light to dark, when the emoji has them.
    pub tones: Option<[&'static str; 5]>,
}

impl Glyph {
    /// The text to insert for a skin-tone preference (0 = none, 1..=5).
    fn with_tone(&self, tone: u8) -> &'static str {
        match (self.tones, usize::from(tone).checked_sub(1)) {
            (Some(tones), Some(index)) if index < tones.len() => tones[index],
            _ => self.text,
        }
    }
}

/// Every searchable glyph: emoji first, then symbols (also the browse order).
fn glyphs() -> impl Iterator<Item = (&'static Glyph, bool)> {
    let emoji = table::EMOJI.iter().map(|g| (g, true));
    emoji.chain(table::SYMBOLS.iter().map(|g| (g, false)))
}

struct Entry {
    glyph: &'static Glyph,
    is_emoji: bool,
    key: Box<str>,
    fields: [(Haystack, f32); 2],
}

struct Index {
    entries: Vec<Entry>,
    emoji_kind: String,
    symbol_kind: String,
}

impl Index {
    fn build(settings: &Settings) -> Self {
        let entries = glyphs()
            .filter(|&(_, is_emoji)| is_emoji || settings.include_symbols)
            .map(|(glyph, is_emoji)| Entry {
                glyph,
                is_emoji,
                key: format!("{ID}:{}", glyph.text).into_boxed_str(),
                fields: [
                    (Haystack::new(glyph.name), 1.0),
                    (Haystack::keywords(glyph.keywords), settings.keyword_weight),
                ],
            })
            .collect();
        Self {
            entries,
            emoji_kind: settings.emoji_kind.clone(),
            symbol_kind: settings.symbol_kind.clone(),
        }
    }
}

impl Snapshot for Index {
    fn search(&self, query: &Query, sink: &mut Sink<'_>) {
        for (local, entry) in (0u32..).zip(&self.entries) {
            if let Some(matched) = sink.score(query, &entry.fields) {
                sink.push(local, matched, Placement::Ranked);
            }
        }
    }

    fn browse(&self, sink: &mut Sink<'_>) {
        for local in 0..u32::try_from(self.entries.len()).unwrap_or(u32::MAX) {
            sink.list(local);
        }
    }

    fn key(&self, local: u32) -> &str {
        &self.entries[local as usize].key
    }

    fn has_subtitle(&self, _: u32) -> bool {
        true // the glyph's group
    }

    fn resolve(&self, local: u32) -> Option<Item> {
        let entry = self.entries.get(local as usize)?;
        let glyph = entry.glyph;
        Some(Item {
            key: entry.key.to_string(),
            title: title_case(glyph.name),
            subtitle: table::GROUPS
                .get(usize::from(glyph.group))
                .map(|g| (*g).to_owned()),
            icon: Icon::Emoji {
                text: glyph.text.to_owned(),
            },
            kind: if entry.is_emoji {
                self.emoji_kind.clone()
            } else {
                self.symbol_kind.clone()
            },
            accessories: Vec::new(),
            primary_action: PASTE_TITLE.to_owned(),
            arguments: Vec::new(),
        })
    }
}

/// Settings resolved from `[providers.glyphs]`.
#[derive(Debug, Clone)]
pub struct Settings {
    pub include_symbols: bool,
    pub skin_tone: u8,
    pub keyword_weight: f32,
    pub emoji_kind: String,
    pub symbol_kind: String,
}

impl Settings {
    pub fn from_config(config: &GlyphsConfig, keyword_weight: f32) -> Self {
        Self {
            include_symbols: config.include_symbols,
            skin_tone: config.skin_tone,
            keyword_weight,
            emoji_kind: config.emoji_kind.clone(),
            symbol_kind: config.symbol_kind.clone(),
        }
    }
}

pub struct GlyphsProvider {
    info: ProviderInfo,
    settings: Arc<Settings>,
    index: Arc<OnceLock<Arc<Index>>>,
}

impl GlyphsProvider {
    pub fn new(config: &GlyphsConfig, settings: Settings) -> Self {
        let settings = Arc::new(settings);
        let index = Arc::new(OnceLock::new());
        // Build off the query path; a query arriving first waits for it.
        {
            let (index, settings) = (Arc::clone(&index), Arc::clone(&settings));
            let spawned = std::thread::Builder::new()
                .name("blazer-glyphs".into())
                .spawn(move || {
                    index.get_or_init(|| Arc::new(Index::build(&settings)));
                });
            if let Err(e) = spawned {
                log::warn!("glyph index will be built on first use: {e}");
            }
        }
        Self {
            info: ProviderInfo {
                id: ID,
                weight: config.weight,
                section_title: config.section_title.clone(),
                ephemeral: false,
                hotkey_action: None,
                scope: Some(Scope {
                    title: config.title.clone(),
                    placeholder: config.placeholder.clone(),
                    icon: Icon::from_spec(&config.icon),
                    in_root: config.in_root,
                    layout: config.layout,
                    recents: RECENTS,
                    keep_open: config.keep_open,
                }),
            },
            settings,
            index,
        }
    }

    fn index(&self) -> &Arc<Index> {
        self.index
            .get_or_init(|| Arc::new(Index::build(&self.settings)))
    }

    fn glyph(&self, id: &str) -> Option<&'static Glyph> {
        let key_len = ID.len() + 1;
        self.index()
            .entries
            .iter()
            .find(|e| &e.key[key_len..] == id)
            .map(|e| e.glyph)
    }
}

impl Provider for GlyphsProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn snapshot(&self) -> Arc<dyn Snapshot> {
        Arc::clone(self.index()) as Arc<dyn Snapshot>
    }

    fn actions(&self, id: &str) -> Option<Vec<Action>> {
        self.glyph(id)?;
        Some(vec![
            Action::new(PASTE, PASTE_TITLE, "doc.on.clipboard"),
            Action::new(COPY, COPY_TITLE, "doc.on.doc"),
        ])
    }

    fn activate(&self, id: &str, action: &str, _: &[String]) -> Result<Outcome, ProviderError> {
        let glyph = self
            .glyph(id)
            .ok_or_else(|| ProviderError::UnknownItem(format!("{ID}:{id}")))?;
        let text = glyph.with_tone(self.settings.skin_tone);
        match action {
            PASTE => Ok(Outcome::dismiss(vec![Effect::paste_text(text)])),
            COPY => Ok(Outcome::dismiss(vec![Effect::copy_text(text)])),
            other => Err(ProviderError::UnknownAction(other.to_owned())),
        }
    }
}

/// "waving hand" → "Waving Hand".
fn title_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut start = true;
    for c in name.chars() {
        if start {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
        start = c == ' ' || c == '-';
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waving_hand() -> &'static Glyph {
        table::EMOJI.iter().find(|g| g.text == "👋").unwrap()
    }

    #[test]
    fn table_has_emoji_and_symbols() {
        assert!(table::EMOJI.len() > 1_800 && table::SYMBOLS.len() > 1_000);
    }

    #[test]
    fn keys_are_unique() {
        let mut texts: Vec<&str> = glyphs().map(|(g, _)| g.text).collect();
        let total = texts.len();
        texts.sort_unstable();
        texts.dedup();
        assert_eq!(texts.len(), total);
    }

    #[test]
    fn skin_tone_zero_keeps_the_default() {
        assert_eq!(waving_hand().with_tone(0), "👋");
    }

    #[test]
    fn skin_tone_picks_the_variant() {
        assert_eq!(waving_hand().with_tone(5), "👋🏿");
    }

    #[test]
    fn out_of_range_tone_keeps_the_default() {
        assert_eq!(waving_hand().with_tone(9), "👋");
    }

    #[test]
    fn titles_are_title_cased() {
        assert_eq!(
            title_case("face with tears-of joy"),
            "Face With Tears-Of Joy"
        );
    }
}
