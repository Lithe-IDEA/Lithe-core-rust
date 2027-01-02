//! Search path filters and the text matcher.

use super::*;
use std::borrow::Cow;

/// Include/exclude fragments are compiled once and applied before page caps.
pub(crate) struct SearchPathFilters {
    includes: Vec<Regex>,
    excludes: Vec<Regex>,
    prefix: String,
}

impl SearchPathFilters {
    pub(crate) fn new(
        includes: &[String],
        excludes: &[String],
        prefix: &str,
    ) -> Result<Self, CoreError> {
        fn compile(patterns: &[String]) -> Result<Vec<Regex>, CoreError> {
            patterns
                .iter()
                .filter(|pattern| !pattern.trim().is_empty())
                .map(|pattern| {
                    let mut source = String::new();
                    let mut chars = pattern.trim().chars().peekable();
                    while let Some(character) = chars.next() {
                        match character {
                            '*' if chars.peek() == Some(&'*') => {
                                chars.next();
                                source.push_str(".*");
                            }
                            '*' => source.push_str("[^/]*"),
                            '?' => source.push_str("[^/]"),
                            other => source.push_str(&regex::escape(&other.to_string())),
                        }
                    }
                    RegexBuilder::new(&source)
                        .case_insensitive(true)
                        .build()
                        .map_err(|error| {
                            CoreError::new(ErrorCode::InvalidRequest, "Invalid search path filter")
                                .with_details(error.to_string())
                        })
                })
                .collect()
        }
        Ok(Self {
            includes: compile(includes)?,
            excludes: compile(excludes)?,
            prefix: prefix.trim_end_matches('/').to_string(),
        })
    }

    pub(crate) fn allows(&self, path: &str) -> bool {
        if self.includes.is_empty() && self.excludes.is_empty() {
            return true;
        }
        let path = if self.prefix.is_empty() {
            path.to_string()
        } else {
            format!("{}/{}", self.prefix, path)
        };
        (self.includes.is_empty() || self.includes.iter().any(|filter| filter.is_match(&path)))
            && !self.excludes.iter().any(|filter| filter.is_match(&path))
    }
}

/// Parses a request-local scope; path ownership still comes from the project policy.
pub(crate) fn parse_search_scope(
    expression: &str,
    paths: &mut Vec<String>,
    includes: &mut Vec<String>,
    excludes: &mut Vec<String>,
) -> Result<(), CoreError> {
    for part in expression
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        let (excluded, value) = part
            .strip_prefix('!')
            .map_or((false, part), |value| (true, value));
        if value.is_empty() || value.starts_with('/') || value.split('/').any(|part| part == "..") {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Invalid project search scope",
            ));
        }
        if excluded {
            excludes.push(value.to_string());
        } else if value.contains(['*', '?']) {
            includes.push(value.to_string());
        } else {
            paths.push(safe_relative_path_string(value.trim_end_matches('/'))?);
        }
    }
    Ok(())
}

/// Splits a mask list such as `*.md, *.txt`; an empty list disables filtering.
pub(crate) fn parse_file_mask(mask: &str) -> Vec<String> {
    mask.split(',')
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .map(|part| part.to_string())
        .collect()
}

/// Matches masks against the file name only and accepts any matching pattern.
pub(crate) fn file_mask_allows(masks: &[String], path: &str) -> bool {
    if masks.is_empty() {
        return true;
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    masks.iter().any(|mask| glob_matches(mask, name))
}

/// Literal or regular-expression search semantics compiled for repeated matches.
pub(crate) struct Matcher {
    kind: MatcherKind,
}

enum MatcherKind {
    Regex(Regex),
    Literal(Literal),
}

/// A literal query. Without `case_sensitive` it is found in the lowercase of a text, so the
/// query is kept in lowercase too.
struct Literal {
    needle: String,
    /// Finds `needle` with ASCII letters in either case unless `case_sensitive`. Compiled once,
    /// it skips through a text many bytes at a time.
    finder: Regex,
    case_sensitive: bool,
    whole_words: bool,
}

impl Literal {
    fn new(query: &str, case_sensitive: bool, whole_words: bool) -> Result<Self, CoreError> {
        let needle = if case_sensitive {
            query.to_string()
        } else {
            query.to_lowercase()
        };
        let finder = RegexBuilder::new(&regex::escape(&needle))
            .unicode(false)
            .case_insensitive(!case_sensitive)
            // An escaped literal is as large as the query, which has no other limit.
            .size_limit(usize::MAX)
            .build()
            .map_err(|error| {
                CoreError::new(ErrorCode::InvalidRequest, "Invalid search query")
                    .with_details(error.to_string())
            })?;
        Ok(Self {
            needle,
            finder,
            case_sensitive,
            whole_words,
        })
    }

    /// The text `finder` reads in place of `text`: its lowercase, or `text` itself when the
    /// finder treats it the same. The offsets of both are equal for an ASCII text.
    fn folded<'t>(&self, text: &'t str) -> Cow<'t, str> {
        if self.case_sensitive || text.is_ascii() {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(text.to_lowercase())
        }
    }

    /// The matches in a text [`Literal::folded`] returned.
    fn find_iter<'t>(&'t self, folded: &'t str) -> impl Iterator<Item = (usize, usize)> + 't {
        self.finder
            .find_iter(folded)
            .map(|found| (found.start(), found.end()))
            .filter(|(start, end)| {
                // An empty query occurs nowhere.
                start < end
                    && (!self.whole_words
                        || (!folded[..*start]
                            .chars()
                            .next_back()
                            .is_some_and(is_word_character)
                            && !folded[*end..].chars().next().is_some_and(is_word_character)))
            })
    }

    /// Finds literal matches in the original line, preserving UTF-8 boundaries.
    fn match_ranges(&self, text: &str) -> Vec<(usize, usize)> {
        let folded = self.folded(text);
        let ranges = self.find_iter(&folded).collect::<Vec<_>>();
        match folded {
            Cow::Borrowed(_) => ranges,
            // Lowercase expansions can change byte offsets relative to the original.
            Cow::Owned(_) => original_ranges_for_lowercase_matches(text, &ranges),
        }
    }

    /// See [`Matcher::may_match_a_line`].
    fn may_match(&self, text: &str) -> bool {
        if self.finder.is_match(text) {
            return true;
        }
        if self.case_sensitive || text.is_ascii() {
            return false;
        }
        // Only these two letters outside ASCII have ASCII in their lowercase.
        if self.needle.is_ascii() && !text.contains('\u{130}') && !text.contains('\u{212A}') {
            return false;
        }
        self.finder.is_match(&text.to_lowercase())
    }
}

impl Matcher {
    /// Whether a line of `text` may match. `false` is certain and takes one pass over the
    /// whole text, so a file without a match is not split into lines.
    pub(crate) fn may_match_a_line(&self, text: &str) -> bool {
        match &self.kind {
            // What an expression matches can depend on where the line starts and ends.
            MatcherKind::Regex(_) => true,
            MatcherKind::Literal(literal) => literal.may_match(text),
        }
    }

    /// Counts occurrences without constructing replacement text.
    pub(crate) fn occurrence_count(&self, text: &str) -> usize {
        match &self.kind {
            MatcherKind::Regex(regex) => regex.find_iter(text).count(),
            MatcherKind::Literal(literal) => literal.find_iter(&literal.folded(text)).count(),
        }
    }

    /// Projects original byte ranges into the editor's UTF-16 coordinate space.
    pub(crate) fn content_ranges(&self, text: &str) -> Vec<crate::contracts::SearchNameRange> {
        let ranges = match &self.kind {
            MatcherKind::Regex(regex) => regex
                .find_iter(text)
                .map(|item| (item.start(), item.end()))
                .collect::<Vec<_>>(),
            MatcherKind::Literal(literal) => literal.match_ranges(text),
        };
        let (mut offset, mut units) = (0, 0);
        ranges
            .into_iter()
            .map(|(start, end)| {
                units += text[offset..start].encode_utf16().count();
                let first = units;
                units += text[start..end].encode_utf16().count();
                offset = end;
                crate::contracts::SearchNameRange {
                    start: first,
                    length: units - first,
                }
            })
            .collect()
    }

    pub(crate) fn new(
        query: &str,
        case_sensitive: bool,
        whole_words: bool,
        regular_expression: bool,
    ) -> Result<Self, CoreError> {
        if regular_expression {
            let pattern = query.to_string();
            let regex = RegexBuilder::new(&pattern)
                .case_insensitive(!case_sensitive)
                .build()
                .map_err(|error| {
                    CoreError::new(ErrorCode::ParseFailed, "Invalid search expression")
                        .with_details(error.to_string())
                })?;
            Ok(Self {
                kind: MatcherKind::Regex(regex),
            })
        } else {
            Literal::new(query, case_sensitive, whole_words).map(|literal| Self {
                kind: MatcherKind::Literal(literal),
            })
        }
    }

    pub(crate) fn matches(&self, text: &str) -> bool {
        match &self.kind {
            MatcherKind::Regex(regex) => regex.is_match(text),
            // An empty query matches every text, as an empty string is in each.
            MatcherKind::Literal(literal) => {
                literal.needle.is_empty()
                    || literal.find_iter(&literal.folded(text)).next().is_some()
            }
        }
    }

    /// Preserve Case applies only to literal replacements; regex keeps captures.
    pub(crate) fn replace_with_options(
        &self,
        text: &str,
        replacement: &str,
        preserve_case: bool,
    ) -> (String, usize) {
        let literal = match &self.kind {
            MatcherKind::Regex(regex) => {
                let count = regex.find_iter(text).count();
                return (regex.replace_all(text, replacement).into_owned(), count);
            }
            MatcherKind::Literal(literal) => literal,
        };
        let ranges = literal.match_ranges(text);
        let mut result = String::with_capacity(text.len());
        let mut cursor = 0;
        for (start, end) in &ranges {
            result.push_str(&text[cursor..*start]);
            if preserve_case {
                result.push_str(&apply_case_pattern(&text[*start..*end], replacement));
            } else {
                result.push_str(replacement);
            }
            cursor = *end;
        }
        result.push_str(&text[cursor..]);
        (result, ranges.len())
    }

    /// Finds the first replacement touching or following a UTF-16 column.
    pub(crate) fn replace_first_from(
        &self,
        text: &str,
        replacement: &str,
        column: usize,
    ) -> Option<String> {
        let mut utf16 = 0usize;
        let mut column_byte = text.len();
        for (index, character) in text.char_indices() {
            if utf16 + character.len_utf16() > column {
                column_byte = index;
                break;
            }
            utf16 += character.len_utf16();
        }
        let follows = |start: usize, end: usize| {
            start >= column_byte || (column_byte >= start && column_byte < end)
        };
        let (start, end, value) = match &self.kind {
            MatcherKind::Regex(regex) => {
                let captures = regex.captures_iter(text).find(|capture| {
                    capture
                        .get(0)
                        .is_some_and(|matched| follows(matched.start(), matched.end()))
                })?;
                let matched = captures.get(0)?;
                let mut value = String::new();
                captures.expand(replacement, &mut value);
                (matched.start(), matched.end(), value)
            }
            MatcherKind::Literal(literal) => {
                let (start, end) = literal
                    .match_ranges(text)
                    .into_iter()
                    .find(|(start, end)| follows(*start, *end))?;
                (start, end, replacement.to_string())
            }
        };
        Some(format!("{}{}{}", &text[..start], value, &text[end..]))
    }
}

/// Maps ordered lowercase-match byte ranges to complete original characters.
fn original_ranges_for_lowercase_matches(
    text: &str,
    ranges: &[(usize, usize)],
) -> Vec<(usize, usize)> {
    let mut chars = text.char_indices();
    let (mut source_start, mut source_end, mut folded_end) = (0, 0, 0);
    let mut result: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for &(start, end) in ranges {
        while folded_end <= start {
            let Some((index, character)) = chars.next() else {
                break;
            };
            source_start = index;
            source_end = index + character.len_utf8();
            folded_end += character.to_lowercase().map(char::len_utf8).sum::<usize>();
        }
        let original_start = source_start;
        while folded_end < end {
            let Some((index, character)) = chars.next() else {
                break;
            };
            source_end = index + character.len_utf8();
            folded_end += character.to_lowercase().map(char::len_utf8).sum::<usize>();
        }
        if let Some(previous) = result
            .last_mut()
            .filter(|previous| original_start < previous.1)
        {
            previous.1 = previous.1.max(source_end);
        } else {
            result.push((original_start, source_end));
        }
    }
    result
}

/// Reads a single file using the user-selected search budget.
pub(crate) fn read_searchable_text_limit(path: &Path, limit: u64) -> Option<String> {
    read_searchable_bytes(path, limit).and_then(searchable_bytes_text)
}

/// Captures the exact bounded bytes used for a replacement preview identity.
pub(crate) fn read_searchable_bytes(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    read_searchable_bytes_of_length(path, metadata.len(), limit)
}

/// [`read_searchable_text_limit`] for a regular file the caller has just found to be `length`
/// bytes long, which is not asked for again.
pub(crate) fn read_searchable_text_of_length(
    path: &Path,
    length: u64,
    limit: u64,
) -> Option<String> {
    read_searchable_bytes_of_length(path, length, limit).and_then(searchable_bytes_text)
}

fn read_searchable_bytes_of_length(path: &Path, length: u64, limit: u64) -> Option<Vec<u8>> {
    if length > limit {
        return None;
    }
    use std::io::Read;
    let mut bytes = Vec::with_capacity(length as usize);
    fs::File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > limit {
        return None;
    }
    // Outside UTF-16 a zero byte decodes to U+0000, which plain text excludes,
    // so binary files are rejected before any decoding is attempted.
    if !encoding::starts_with_utf16_bom(&bytes) && bytes.contains(&0) {
        return None;
    }
    Some(bytes)
}

/// Decodes one captured source under the same text policy as the editor.
pub(crate) fn searchable_bytes_text(bytes: Vec<u8>) -> Option<String> {
    let text = encoding::decode_detected_text(bytes).ok()?;
    is_plain_text(&text).then_some(text)
}

/// `line` without the carriage return that ends a CRLF line, so `$`, word
/// boundaries and match ranges are the same on CRLF and LF files.
pub(crate) fn line_content(line: &str) -> &str {
    line.strip_suffix('\r').unwrap_or(line)
}

/// Whether `text` has no NUL or other control characters besides tab, line feed, vertical tab, form feed, carriage return and ANSI escape.
pub fn is_plain_text(text: &str) -> bool {
    // Every excluded character is a single byte in UTF-8, and no byte of a longer character has
    // its value. Blocks without an early exit are checked many bytes at a time.
    text.as_bytes().chunks(4096).all(|block| {
        !block.iter().fold(false, |found, &byte| {
            found | (byte < 0x09) | (byte > 0x0D && byte < 0x20 && byte != 0x1B) | (byte == 0x7F)
        })
    })
}

fn is_word_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_' || character == '$'
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The matches the definition of a literal search gives, as byte ranges of the folded text.
    fn expected(text: &str, query: &str, case: bool, words: bool) -> Vec<(usize, usize)> {
        let (text, query) = if case {
            (text.to_string(), query.to_string())
        } else {
            (text.to_lowercase(), query.to_lowercase())
        };
        text.match_indices(&query)
            .map(|(start, found)| (start, start + found.len()))
            .filter(|&(start, end)| {
                let before = text[..start].chars().next_back();
                let after = text[end..].chars().next();
                !words
                    || !(before.is_some_and(is_word_character)
                        || after.is_some_and(is_word_character))
            })
            .collect()
    }

    #[test]
    fn literal_matches_follow_the_lowercase_of_the_text() {
        let texts = [
            "",
            "Value value VALUE value1 _value $value",
            "aaaa AAAA",
            "a.b(c) A.B(C) axb",
            "\u{212A}elvin kelvin \u{130}stanbul istanbul i\u{307}",
            "\u{3A3}\u{3AF}\u{3C3}\u{3C5}\u{3C6}\u{3BF}\u{3C2} \u{17F}low slow STRASSE stra\u{DF}e",
            "中文 Value 查找中文，é É",
        ];
        let queries = [
            "value", "Value", "aa", "a.b(", "k", "K", "i", "\u{130}", "\u{307}", "s", "\u{3C2}",
            "\u{3A3}", "中文", "É", "ss", "ß", " ",
        ];
        for text in texts {
            for query in queries {
                for options in 0..4 {
                    let (case, words) = (options & 1 == 1, options & 2 == 2);
                    let expected = expected(text, query, case, words);
                    let matcher = Matcher::new(query, case, words, false).unwrap();
                    let what = format!("{query:?} in {text:?}, case {case}, words {words}");
                    assert_eq!(matcher.occurrence_count(text), expected.len(), "{what}");
                    assert_eq!(matcher.matches(text), !expected.is_empty(), "{what}");
                    assert!(
                        expected.is_empty() || matcher.may_match_a_line(text),
                        "{what}"
                    );
                    if case {
                        let MatcherKind::Literal(literal) = &matcher.kind else {
                            unreachable!()
                        };
                        assert_eq!(literal.match_ranges(text), expected, "{what}");
                    }
                }
            }
        }
    }

    #[test]
    fn only_two_letters_outside_ascii_have_ascii_in_their_lowercase() {
        let found: Vec<char> = ('\u{80}'..=char::MAX)
            .filter(|letter| letter.to_lowercase().any(|lower| lower.is_ascii()))
            .collect();
        assert_eq!(found, ['\u{130}', '\u{212A}']);
    }

    #[test]
    fn a_text_without_the_query_is_ruled_out() {
        let matcher = Matcher::new("value", false, false, false).unwrap();
        assert!(!matcher.may_match_a_line("other 中文"));
        assert!(matcher.may_match_a_line("中文 VALUE"));
    }

    #[test]
    fn control_characters_other_than_white_space_and_escape_are_no_text() {
        for value in 0..=0xFFu32 {
            let character = char::from_u32(value).unwrap();
            let plain = matches!(value, 0x09..=0x0D | 0x1B | 0x20..=0x7E | 0x80..);
            // Before and after the end of the first checked block.
            for text in [
                format!("{character}中"),
                format!("{}{character}", "a".repeat(4096)),
            ] {
                assert_eq!(is_plain_text(&text), plain, "{value:#x}");
            }
        }
    }
}
