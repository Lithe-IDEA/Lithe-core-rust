//! Splits indexed text and search queries into the same terms.
//!
//! SQLite's tokenizers split on spaces, which Chinese, Japanese and Korean
//! text rarely has. Text is therefore split here, before it reaches the index:
//!
//! - a run of letters and digits of other scripts is one lowercase word;
//! - a run of characters of the scripts above becomes every pair of adjacent
//!   characters, plus its last character alone. Every character then starts
//!   a term, so a one-character query, which matches as a prefix, finds the
//!   run wherever the character sits.
//!
//! The terms contain only letters and digits and are joined by spaces, and
//! the index uses the `ascii` tokenizer, which splits on ASCII punctuation and
//! spaces only. A term therefore stays one index token, and a quoted query
//! term can never become a phrase, which an index without positions rejects.
//!
//! A [`snippet`] of a hit finds the query's terms in the hit's text by the
//! same rules, so it marks what the index matched: a word wherever it starts
//! an indexed word, a pair of unspaced characters where both stand next to
//! each other, and a single unspaced character anywhere in a run.

use serde::Serialize;

/// Longest term, in bytes; longer words are cut at a character boundary, the
/// same way in the index and in queries, so a long identifier still matches
/// by its start, and an encoded blob does not bloat the index.
const MAX_TERM_BYTES: usize = 64;

/// Most terms of one query; the rest of a longer query is ignored.
pub(crate) const MAX_QUERY_TERMS: usize = 32;

/// How many characters a [`snippet`] keeps before its first match.
pub const SNIPPET_BEFORE_CHARS: usize = 36;
/// How many characters a [`snippet`] keeps after its first match, or from the
/// start of a text without one.
pub const SNIPPET_AFTER_CHARS: usize = 120;
/// How many characters a [`preview`] keeps.
pub const PREVIEW_CHARS: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TermKind {
    /// Letters and digits of a spaced script; queried as a prefix.
    Word,
    /// Two adjacent characters of an unspaced run; queried exactly.
    Pair,
    /// A run of one unspaced character; queried as a prefix of pairs too.
    Single,
    /// The last character of a longer unspaced run. Only indexed: a query run
    /// of two or more characters is covered by its pairs.
    Tail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Term {
    text: String,
    kind: TermKind,
}

/// The index terms of `text`, joined by spaces.
pub(crate) fn index_terms(text: &str) -> String {
    let mut joined = String::new();
    for term in terms(text) {
        if !joined.is_empty() {
            joined.push(' ');
        }
        joined.push_str(&term.text);
    }
    joined
}

/// An FTS5 query that matches text containing every term of `query`, or
/// `None` when the query has no terms.
pub(crate) fn match_expression(query: &str) -> Option<String> {
    let mut expression = String::new();
    for term in query_terms(query) {
        if !expression.is_empty() {
            expression.push(' ');
        }
        expression.push('"');
        expression.push_str(&term.text);
        expression.push('"');
        if term.kind != TermKind::Pair {
            expression.push('*');
        }
    }
    (!expression.is_empty()).then_some(expression)
}

/// The terms a query searches for: no tails, each text once, at most
/// [`MAX_QUERY_TERMS`].
fn query_terms(query: &str) -> Vec<Term> {
    let mut chosen: Vec<Term> = Vec::new();
    for term in terms(query) {
        if term.kind == TermKind::Tail || chosen.iter().any(|seen| seen.text == term.text) {
            continue;
        }
        if chosen.len() == MAX_QUERY_TERMS {
            break;
        }
        chosen.push(term);
    }
    chosen
}

/// A short piece of a search hit's text, on one line, around the first place
/// the query's terms occur.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snippet {
    /// The text, with `…` where it was cut.
    pub text: String,
    /// Where the query's terms occur in `text`: UTF-8 byte offsets, start
    /// inclusive and end exclusive, in order; overlapping and touching
    /// ranges are merged.
    pub matches: Vec<[usize; 2]>,
}

/// The snippet of a hit whose messages hold `texts`, in order. It comes from
/// the first text in which a term of `query` occurs, from
/// [`SNIPPET_BEFORE_CHARS`] characters before that place to
/// [`SNIPPET_AFTER_CHARS`] after it; without one, from the start of the first
/// text that has any. Line breaks and runs of spaces become one space and
/// control characters are dropped. `None` when every text is empty.
pub fn snippet<'a>(texts: impl IntoIterator<Item = &'a str>, query: &str) -> Option<Snippet> {
    let terms = query_terms(query);
    let mut first: Option<Vec<char>> = None;
    for text in texts {
        let characters = one_line(text);
        if characters.is_empty() {
            continue;
        }
        let ranges = match_ranges(&characters, &terms);
        if let Some(&[at, end]) = ranges.first() {
            let start = at.saturating_sub(SNIPPET_BEFORE_CHARS);
            let end = end
                .saturating_add(SNIPPET_AFTER_CHARS)
                .min(characters.len());
            return Some(cut_snippet(&characters, start, end, &ranges));
        }
        first.get_or_insert(characters);
    }
    let characters = first?;
    let end = SNIPPET_AFTER_CHARS.min(characters.len());
    Some(cut_snippet(&characters, 0, end, &[]))
}

/// The start of `texts` on one line, as a request table shows the prompt of a
/// call: the texts that have any, in order, joined by one space, with line
/// breaks and runs of spaces as one space and control characters dropped, cut
/// after [`PREVIEW_CHARS`] characters with `…`. `None` when every text is
/// empty.
pub fn preview<'a>(texts: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut characters: Vec<char> = Vec::new();
    for text in texts {
        // One more character than kept tells whether the preview is cut.
        if characters.len() > PREVIEW_CHARS {
            break;
        }
        let line = one_line(text);
        if line.is_empty() {
            continue;
        }
        if !characters.is_empty() {
            characters.push(' ');
        }
        characters.extend(line);
    }
    if characters.is_empty() {
        return None;
    }
    let end = PREVIEW_CHARS.min(characters.len());
    Some(cut_snippet(&characters, 0, end, &[]).text)
}

/// `text` as characters on one line: whitespace runs become one space, the
/// ends are trimmed, and control characters and replacement characters left
/// by invalid UTF-8 are dropped.
fn one_line(text: &str) -> Vec<char> {
    let mut characters = Vec::new();
    let mut space = false;
    for character in text.chars() {
        if character.is_whitespace() {
            space = !characters.is_empty();
            continue;
        }
        if character.is_control() || character == char::REPLACEMENT_CHARACTER {
            continue;
        }
        if space {
            characters.push(' ');
            space = false;
        }
        characters.push(character);
    }
    characters
}

/// Where `terms` occur in `characters`, as character ranges, merged.
fn match_ranges(characters: &[char], terms: &[Term]) -> Vec<[usize; 2]> {
    let mut ranges = Vec::new();
    let mut at = 0;
    while at < characters.len() {
        let start = at;
        if is_unspaced(characters[at]) {
            while at < characters.len() && is_unspaced(characters[at]) {
                at += 1;
            }
            let run = &characters[start..at];
            for term in terms {
                let text: Vec<char> = term.text.chars().collect();
                let width = match term.kind {
                    TermKind::Pair | TermKind::Single => text.len(),
                    TermKind::Word | TermKind::Tail => continue,
                };
                for (offset, window) in run.windows(width).enumerate() {
                    if window == text.as_slice() {
                        ranges.push([start + offset, start + offset + width]);
                    }
                }
            }
        } else if characters[at].is_alphanumeric() {
            // The word as the index holds it, and its length after each
            // character, to find how much of the word a prefix covers.
            let mut word = String::new();
            let mut lengths = Vec::new();
            while at < characters.len()
                && characters[at].is_alphanumeric()
                && !is_unspaced(characters[at])
            {
                push_lower(&mut word, characters[at]);
                lengths.push(word.len());
                at += 1;
            }
            for term in terms.iter().filter(|term| term.kind == TermKind::Word) {
                if word.starts_with(&term.text) {
                    let covered = lengths
                        .iter()
                        .position(|length| *length >= term.text.len())
                        .map_or(lengths.len(), |index| index + 1);
                    ranges.push([start, start + covered]);
                }
            }
        } else {
            at += 1;
        }
    }
    ranges.sort_unstable();
    let mut merged: Vec<[usize; 2]> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range[0] <= last[1] => last[1] = last[1].max(range[1]),
            _ => merged.push(range),
        }
    }
    merged
}

/// The characters `start..end` as a snippet, with `…` at a cut end and the
/// parts of `ranges` inside it as byte ranges of the snippet's text.
fn cut_snippet(characters: &[char], start: usize, end: usize, ranges: &[[usize; 2]]) -> Snippet {
    const ELLIPSIS: char = '…';
    let mut text = String::new();
    if start > 0 {
        text.push(ELLIPSIS);
    }
    // The byte offset in `text` of each character from `start` to `end`.
    let mut offsets = Vec::with_capacity(end - start + 1);
    for character in &characters[start..end] {
        offsets.push(text.len());
        text.push(*character);
    }
    offsets.push(text.len());
    if end < characters.len() {
        text.push(ELLIPSIS);
    }
    let matches = ranges
        .iter()
        .filter_map(|&[from, to]| {
            let (from, to) = (from.max(start), to.min(end));
            (from < to).then(|| [offsets[from - start], offsets[to - start]])
        })
        .collect();
    Snippet { text, matches }
}

/// Adds the lowercase of `character` to an index word, within
/// [`MAX_TERM_BYTES`].
fn push_lower(word: &mut String, character: char) {
    for lower in character.to_lowercase() {
        if word.len() + lower.len_utf8() <= MAX_TERM_BYTES {
            word.push(lower);
        }
    }
}

fn terms(text: &str) -> Vec<Term> {
    let mut terms = Vec::new();
    let mut word = String::new();
    let mut run: Vec<char> = Vec::new();
    for character in text.chars() {
        if is_unspaced(character) {
            flush_word(&mut word, &mut terms);
            run.push(character);
        } else if character.is_alphanumeric() {
            flush_run(&mut run, &mut terms);
            push_lower(&mut word, character);
        } else {
            flush_word(&mut word, &mut terms);
            flush_run(&mut run, &mut terms);
        }
    }
    flush_word(&mut word, &mut terms);
    flush_run(&mut run, &mut terms);
    terms
}

fn flush_word(word: &mut String, terms: &mut Vec<Term>) {
    if !word.is_empty() {
        terms.push(Term {
            text: std::mem::take(word),
            kind: TermKind::Word,
        });
    }
}

fn flush_run(run: &mut Vec<char>, terms: &mut Vec<Term>) {
    for pair in run.windows(2) {
        terms.push(Term {
            text: pair.iter().collect(),
            kind: TermKind::Pair,
        });
    }
    if let Some(last) = run.last() {
        terms.push(Term {
            text: last.to_string(),
            kind: if run.len() == 1 {
                TermKind::Single
            } else {
                TermKind::Tail
            },
        });
    }
    run.clear();
}

/// Characters of scripts written without spaces between words: Han
/// ideographs, kana and Hangul syllables.
fn is_unspaced(character: char) -> bool {
    matches!(
        character as u32,
        // Hiragana and Katakana
        0x3040..=0x30FF
            // CJK Unified Ideographs Extension A
            | 0x3400..=0x4DBF
            // CJK Unified Ideographs
            | 0x4E00..=0x9FFF
            // Hangul Syllables
            | 0xAC00..=0xD7AF
            // CJK Compatibility Ideographs
            | 0xF900..=0xFAFF
            // CJK Unified Ideographs Extensions B to H
            | 0x20000..=0x323AF
    )
}
