//! Queries, prepared haystacks, and the shared matcher.
//!
//! Every provider scores through the same [`Matcher`], so scores from
//! different providers are comparable. A match has a coarse [`Tier`] and a
//! normalised score; the tier always wins, so usage history can never lift a
//! fuzzy match above a prefix match.

use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Utf32String};
use unicode_normalization::UnicodeNormalization;

/// Upper bound of nucleo's score per needle character: `SCORE_MATCH` (16)
/// plus the boundary bonus (8) doubled for the first character. Used only to
/// map raw scores into `0..=1`.
const MAX_SCORE_PER_CHAR: f32 = 32.0;

/// Case-folded, NFC-normalised text: the form tiers are compared in.
pub fn fold(text: &str) -> String {
    text.nfc().flat_map(char::to_lowercase).collect()
}

#[derive(Debug)]
pub struct Query {
    /// The text as typed, trimmed.
    pub raw: String,
    pub folded: String,
    pattern: Pattern,
    needle_chars: usize,
}

impl Query {
    pub fn new(text: &str) -> Self {
        let raw = text.trim().to_owned();
        let folded = fold(&raw);
        let pattern = Pattern::new(
            &raw,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );
        let needle_chars = folded.chars().filter(|c| !c.is_whitespace()).count();
        Self {
            raw,
            folded,
            pattern,
            needle_chars,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.raw.is_empty()
    }
}

/// How a haystack matched, best last so tiers compare naturally.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Fuzzy,
    /// The query appears contiguously inside a word ("ar" → Safari).
    Substring,
    /// The query's first letter starts a word and the rest follow in order
    /// ("ar" → Activity Monitor). Raycast and Spotlight both rank these above
    /// mid-word substrings.
    Anchored,
    /// The query is a prefix of the initials ("vsc" → Visual Studio Code).
    Acronym,
    /// The query is a prefix of a word after the first.
    WordPrefix,
    Prefix,
    Exact,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Match {
    pub tier: Tier,
    /// Normalised to `0..=1`, already multiplied by the field weight.
    pub score: f32,
    /// Characters in the matched text; shorter is a more complete match.
    pub length: u32,
}

impl Match {
    /// Placeholder for browsed (unsearched) items; never compared.
    pub const LISTED: Self = Self {
        tier: Tier::Fuzzy,
        score: 0.0,
        length: 0,
    };
}

/// A searchable text, prepared once at index time so a keystroke does no
/// allocation or Unicode work per item.
#[derive(Debug, Clone)]
pub struct Haystack {
    folded: String,
    length: u32,
    initials: String,
    chars: Utf32String,
}

impl Haystack {
    pub fn new(text: &str) -> Self {
        let folded = fold(text);
        let initials = word_starts(&folded)
            .filter_map(|i| folded[i..].chars().next())
            .collect();
        let length = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
        Self {
            chars: Utf32String::from(text),
            folded,
            length,
            initials,
        }
    }

    pub fn folded(&self) -> &str {
        &self.folded
    }

    fn tier(&self, query: &str) -> Tier {
        if self.folded == query {
            Tier::Exact
        } else if self.folded.starts_with(query) {
            Tier::Prefix
        } else if word_starts(&self.folded)
            .skip(1)
            .any(|i| self.folded[i..].starts_with(query))
        {
            Tier::WordPrefix
        } else if self.initials.starts_with(query) {
            Tier::Acronym
        } else if self.is_anchored(query) {
            Tier::Anchored
        } else if self.folded.contains(query) {
            Tier::Substring
        } else {
            Tier::Fuzzy
        }
    }
}

impl Haystack {
    fn is_anchored(&self, query: &str) -> bool {
        let Some(first) = query.chars().next() else {
            return false;
        };
        let rest = &query[first.len_utf8()..];
        word_starts(&self.folded).any(|start| {
            self.folded[start..].starts_with(first)
                && is_subsequence(rest, &self.folded[start + first.len_utf8()..])
        })
    }
}

/// Whether every character of `needle` appears in `haystack`, in order.
fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut remaining = haystack.chars();
    needle.chars().all(|c| remaining.any(|h| h == c))
}

/// Byte offsets where words start: the beginning, and any alphanumeric
/// character after a non-alphanumeric one.
fn word_starts(text: &str) -> impl Iterator<Item = usize> + '_ {
    let mut previous_alnum = false;
    text.char_indices().filter_map(move |(i, c)| {
        let start = c.is_alphanumeric() && !previous_alnum;
        previous_alnum = c.is_alphanumeric();
        start.then_some(i)
    })
}

/// The fuzzy matcher shared by all providers. Holds nucleo's scratch memory,
/// so keep one per thread and reuse it.
pub struct Matcher(nucleo_matcher::Matcher);

impl Default for Matcher {
    fn default() -> Self {
        let mut config = Config::DEFAULT;
        config.prefer_prefix = true;
        Self(nucleo_matcher::Matcher::new(config))
    }
}

impl Matcher {
    /// Best match of `query` over `(haystack, weight)` fields, or `None` if
    /// no field matches.
    #[expect(
        clippy::cast_precision_loss,
        reason = "needle lengths and nucleo scores are small"
    )]
    pub fn score(&mut self, query: &Query, fields: &[(Haystack, f32)]) -> Option<Match> {
        let max = MAX_SCORE_PER_CHAR * query.needle_chars.max(1) as f32;
        fields
            .iter()
            .filter_map(|(haystack, weight)| {
                let raw = query.pattern.score(haystack.chars.slice(..), &mut self.0)?;
                let score = (raw as f32 / max).min(1.0) * weight;
                Some(Match {
                    tier: haystack.tier(&query.folded),
                    score,
                    length: haystack.length,
                })
            })
            .max_by(|a, b| a.tier.cmp(&b.tier).then(a.score.total_cmp(&b.score)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tier(haystack: &str, query: &str) -> Option<Tier> {
        Matcher::default()
            .score(&Query::new(query), &[(Haystack::new(haystack), 1.0)])
            .map(|m| m.tier)
    }

    #[test]
    fn exact_match_is_case_insensitive() {
        assert_eq!(tier("Safari", "safari"), Some(Tier::Exact));
    }

    #[test]
    fn prefix_beats_word_prefix() {
        assert_eq!(
            (tier("Arc", "ar"), tier("Ask Raycast", "ra")),
            (Some(Tier::Prefix), Some(Tier::WordPrefix))
        );
    }

    #[test]
    fn initials_match_as_acronym() {
        assert_eq!(tier("Visual Studio Code", "vsc"), Some(Tier::Acronym));
    }

    #[test]
    fn letters_following_a_word_start_match_anchored() {
        assert_eq!(tier("Activity Monitor", "ar"), Some(Tier::Anchored));
    }

    #[test]
    fn contiguous_letters_inside_a_word_match_substring() {
        assert_eq!(tier("Safari", "ar"), Some(Tier::Substring));
    }

    #[test]
    fn scattered_letters_match_fuzzy() {
        assert_eq!(tier("Safari", "fr"), Some(Tier::Fuzzy));
    }

    #[test]
    fn non_matching_is_none() {
        assert_eq!(tier("Safari", "xyz"), None);
    }

    #[test]
    fn multi_word_query_matches_exactly() {
        assert_eq!(
            tier("System Settings", "system settings"),
            Some(Tier::Exact)
        );
    }

    #[test]
    fn score_is_normalised() {
        let m = Matcher::default()
            .score(&Query::new("arc"), &[(Haystack::new("Arc"), 1.0)])
            .unwrap();
        assert!(m.score > 0.0 && m.score <= 1.0, "{}", m.score);
    }
}
