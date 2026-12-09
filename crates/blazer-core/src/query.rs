//! Queries, prepared haystacks, and the shared matcher.
//!
//! Every provider scores through the same [`Matcher`], so scores from
//! different providers are comparable. A match has a coarse [`Tier`] and a
//! normalised score; the tier always wins, so usage history can never lift a
//! fuzzy match above a prefix match.

use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use std::cell::RefCell;
use std::ops::Range;

use nucleo_matcher::{Config, Utf32Str, Utf32String, chars};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

/// Upper bound of nucleo's score per needle character: `SCORE_MATCH` (16)
/// plus the boundary bonus (8) doubled for the first character. Used only to
/// map raw scores into `0..=1`.
const MAX_SCORE_PER_CHAR: f32 = 32.0;

/// Case-folded, NFC-normalised text: the form tiers are compared in.
/// One bit per ASCII letter or digit in `text`, after the matcher's own case
/// folding and normalisation ('É' sets the bit for 'e'). Every query char
/// must match some haystack char, so a haystack whose mask lacks a query bit
/// cannot match: that check costs a nanosecond, a fuzzy match far more.
/// Other characters set no bit, so they never cause a rejection.
fn char_mask(text: &str) -> u64 {
    text.chars().fold(0, |mask, c| {
        let c = chars::normalize(chars::to_lower_case(c));
        match c {
            'a'..='z' => mask | 1 << (u32::from(c) - u32::from('a')),
            '0'..='9' => mask | 1 << (26 + u32::from(c) - u32::from('0')),
            _ => mask,
        }
    })
}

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
    mask: u64,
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
            mask: char_mask(&raw),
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
    /// ("ar" → Activity Monitor). Ranked above mid-word substrings.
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
    /// Byte offsets of word starts in `folded`, computed once.
    starts: Box<[u32]>,
    /// For keyword lists: byte ranges of each whitespace-separated name.
    /// Empty for ordinary text.
    names: Box<[(u32, u32)]>,
    mask: u64,
}

impl Haystack {
    pub fn new(text: &str) -> Self {
        let folded = fold(text);
        let starts: Box<[u32]> = word_starts(&folded)
            .filter_map(|i| u32::try_from(i).ok())
            .collect();
        let initials = starts
            .iter()
            .filter_map(|&i| folded[i as usize..].chars().next())
            .collect();
        let length = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
        Self {
            chars: Utf32String::from(text),
            folded,
            length,
            initials,
            starts,
            names: Box::default(),
            mask: char_mask(text),
        }
    }

    /// Space-separated alternative names ("wave hello bye"): a query equal
    /// to one name is an exact match, a prefix of one a prefix match.
    pub fn keywords(text: &str) -> Self {
        let haystack = Self::new(text);
        let base = haystack.folded.as_ptr() as usize;
        let names = haystack
            .folded
            .split_whitespace()
            .filter_map(|word| {
                let start = u32::try_from(word.as_ptr() as usize - base).ok()?;
                Some((start, start + u32::try_from(word.len()).ok()?))
            })
            .collect();
        Self { names, ..haystack }
    }

    pub fn folded(&self) -> &str {
        &self.folded
    }

    fn tier(&self, query: &str) -> Tier {
        if !self.names.is_empty() {
            let names = self
                .names
                .iter()
                .map(|&(start, end)| &self.folded[start as usize..end as usize]);
            if names.clone().any(|name| name == query) {
                return Tier::Exact;
            }
            if names.into_iter().any(|name| name.starts_with(query)) {
                return Tier::Prefix;
            }
        }
        if self.folded == query {
            Tier::Exact
        } else if self.folded.starts_with(query) {
            Tier::Prefix
        } else if self
            .starts
            .iter()
            .skip(1)
            .any(|&i| self.folded[i as usize..].starts_with(query))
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
        self.starts.iter().any(|&start| {
            let start = start as usize;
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
            .filter(|(haystack, _)| haystack.mask & query.mask == query.mask)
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

/// The parts of `text` that `query` matches, as merged UTF-16 ranges in
/// order (for drawing matched letters in bold); empty when it doesn't match.
pub fn highlights(query: &str, text: &str) -> Vec<Range<u32>> {
    thread_local! {
        static MATCHER: RefCell<Matcher> = RefCell::default();
    }
    let query = Query::new(query);
    let mut chars = Vec::new();
    let mut indices = Vec::new();
    let matched = MATCHER.with_borrow_mut(|matcher| {
        query.pattern.indices(
            Utf32Str::new(text, &mut chars),
            &mut matcher.0,
            &mut indices,
        )
    });
    if query.is_empty() || matched.is_none() {
        return Vec::new();
    }
    indices.sort_unstable();
    indices.dedup();
    // nucleo indexes grapheme clusters; text views index UTF-16 units.
    let mut wanted = indices.into_iter().peekable();
    let mut ranges: Vec<Range<u32>> = Vec::new();
    let mut offset = 0;
    for (index, grapheme) in (0u32..).zip(text.graphemes(true)) {
        let length = u32::try_from(grapheme.encode_utf16().count()).unwrap_or(u32::MAX);
        if wanted.next_if_eq(&index).is_some() {
            match ranges.last_mut() {
                Some(last) if last.end == offset => last.end += length,
                _ => ranges.push(offset..offset + length),
            }
        }
        offset += length;
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_merge_adjacent_letters() {
        assert_eq!(highlights("saf", "Safari"), vec![0..3]);
    }

    #[test]
    fn highlights_are_in_utf16_units() {
        // The emoji is one grapheme but two units: "R" is grapheme 7, unit 8.
        assert_eq!(highlights("cr", "Café 🚀 Rust"), [0..1, 8..9]);
    }

    #[test]
    fn highlights_of_a_non_match_are_empty() {
        assert_eq!(highlights("xyz", "Safari"), Vec::<Range<u32>>::new());
    }

    fn tier(haystack: &str, query: &str) -> Option<Tier> {
        Matcher::default()
            .score(&Query::new(query), &[(Haystack::new(haystack), 1.0)])
            .map(|m| m.tier)
    }

    #[test]
    fn accented_haystacks_match_plain_queries() {
        assert!(tier("Café Résumé", "cafe resume").is_some());
    }

    #[test]
    fn a_haystack_missing_a_query_letter_is_rejected() {
        assert_eq!(tier("Safari", "safz"), None);
    }

    /// The prefilter only skips work: results equal unfiltered matching.
    #[test]
    fn prefilter_never_changes_a_result() {
        let haystacks = [
            "Safari",
            "Café Résumé",
            "System Settings",
            "1Password 7",
            "Ünïcödé Tëxt",
            "waving hand",
            "place of interest sign",
            "C++ & Rust!",
            "über straße",
        ];
        let queries = [
            "s", "sa", "cafe", "résumé", "1p", "7", "uni", "wave", "c++", "strasse", "xyz", "ü",
        ];
        let mut matcher = Matcher::default();
        for text in haystacks {
            let haystack = Haystack::new(text);
            for q in queries {
                let query = Query::new(q);
                let unfiltered = query
                    .pattern
                    .score(haystack.chars.slice(..), &mut matcher.0)
                    .is_some();
                let filtered = matcher.score(&query, &[(haystack.clone(), 1.0)]).is_some();
                assert_eq!(filtered, unfiltered, "{text:?} / {q:?}");
            }
        }
    }

    #[test]
    fn exact_match_is_case_insensitive() {
        assert_eq!(tier("Safari", "safari"), Some(Tier::Exact));
    }

    #[test]
    fn prefix_beats_word_prefix() {
        assert_eq!(
            (tier("Arc", "ar"), tier("Disk Utility", "ut")),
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

    fn keyword_tier(keywords: &str, query: &str) -> Option<Tier> {
        Matcher::default()
            .score(&Query::new(query), &[(Haystack::keywords(keywords), 1.0)])
            .map(|m| m.tier)
    }

    #[test]
    fn a_whole_keyword_matches_exactly() {
        assert_eq!(keyword_tier("bye hello wave yo", "wave"), Some(Tier::Exact));
    }

    #[test]
    fn the_start_of_a_keyword_matches_as_prefix() {
        assert_eq!(keyword_tier("bye hello wave yo", "wav"), Some(Tier::Prefix));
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
