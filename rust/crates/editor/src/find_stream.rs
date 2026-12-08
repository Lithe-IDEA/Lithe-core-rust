//! Bounded search and single replacement over immutable host-owned document chunks.
//!
//! regex-cursor provides the same regex engine over discontiguous input. No source cache,
//! whole-document copy or bulk replacement is allowed on this path.

use lithe_protocol::{cancellation, CoreError, ErrorCode};
use regex_cursor::{
    engines::meta::Regex,
    regex_automata::{
        util::{interpolate, syntax},
        PatternID,
    },
    Cursor, Input,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};

const CHUNK: usize = 64 * 1024;
const MAX_SOURCE: usize = 2 * 1024 * 1024 * 1024;
const MAX_REPLACEMENT: usize = 8 * 1024 * 1024;

/// A host-owned immutable snapshot, borrowed only during a synchronous worker request.
pub trait Source {
    /// Total UTF-8 byte length, stable for the request's lifetime.
    fn len(&self) -> usize;
    /// Copies bytes at `offset` into the requested bounded buffer; zero reports failure.
    fn read(&self, offset: usize, buffer: &mut [u8]) -> usize;
    /// Whether the immutable source has no bytes.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Range {
    start: usize,
    end: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    query: String,
    #[serde(default)]
    case_sensitive: bool,
    #[serde(default)]
    whole_word: bool,
    #[serde(default)]
    regex: bool,
    range: Option<Range>,
    replacement: Option<String>,
    replace_start: Option<usize>,
    #[serde(default)]
    caret: usize,
    #[serde(default)]
    backwards: bool,
    /// Navigation excludes this exact match before wrapping; zero-width matches advance a rune.
    after: Option<Range>,
}

fn invalid(reason: &str) -> CoreError {
    CoreError::new(
        ErrorCode::InvalidRequest,
        "Editor search request was rejected",
    )
    .with_details(reason)
}

// Selection is a real input slice: anchors and word boundaries see its ends,
// while reader offsets still refer to the immutable host snapshot.
struct Scoped<'a> {
    source: &'a dyn Source,
    range: Range,
}

impl Source for Scoped<'_> {
    fn len(&self) -> usize {
        self.range.end - self.range.start
    }
    fn read(&self, offset: usize, buffer: &mut [u8]) -> usize {
        self.source.read(self.range.start + offset, buffer)
    }
}

/// One aligned block plus at most three bytes on either side of a UTF-8 boundary.
struct Blocks<'a> {
    source: &'a dyn Source,
    index: usize,
    bytes: Vec<u8>,
    lead: usize,
    through: usize,
}

impl Blocks<'_> {
    fn load(&mut self, index: usize) -> Result<(), CoreError> {
        cancellation::check()?;
        let offset = index * CHUNK;
        let length = (self.source.len() - offset).min(CHUNK + 4);
        let mut bytes = vec![0; length];
        if length != 0 && self.source.read(offset, &mut bytes) != length {
            return Err(invalid("source_unavailable"));
        }
        let mut lead = 0;
        while lead < length && bytes[lead] & 0xc0 == 0x80 {
            lead += 1;
        }
        let mut through = length.min(CHUNK);
        while through < length && bytes[through] & 0xc0 == 0x80 {
            through += 1;
        }
        // The previous block already owns a rune ending in a short final block.
        if lead == length && index > 0 {
            return self.load(index - 1);
        }
        if (index == 0 && lead != 0)
            || lead > 3
            || (through <= lead && !self.source.is_empty())
            || std::str::from_utf8(&bytes[lead..through]).is_err()
        {
            return Err(invalid("source_too_large_or_invalid"));
        }
        self.index = index;
        self.bytes = bytes;
        self.lead = lead;
        self.through = through;
        Ok(())
    }
}

impl Cursor for Blocks<'_> {
    fn chunk(&self) -> &[u8] {
        &self.bytes[self.lead..self.through]
    }
    fn offset(&self) -> usize {
        self.index * CHUNK + self.lead
    }
    fn total_bytes(&self) -> Option<usize> {
        Some(self.source.len())
    }
    fn advance(&mut self) -> bool {
        if self.offset() + self.chunk().len() >= self.source.len() {
            return false;
        }
        self.load(self.index + 1).unwrap_or_else(abort_read);
        true
    }
    fn backtrack(&mut self) -> bool {
        if self.index == 0 {
            return false;
        }
        self.load(self.index - 1).unwrap_or_else(abort_read);
        true
    }
}

// Cursor cannot return a reader error. Unwind only to our local search boundary,
// without invoking the panic hook; returning false would falsely signal EOF and
// can leave the upstream cursor seeking forever after a failed backtrack.
fn abort_read<T>(error: CoreError) -> T {
    resume_unwind(Box::new(error))
}

fn boundary(source: &dyn Source, at: usize) -> Result<bool, CoreError> {
    if at == source.len() {
        return Ok(true);
    }
    let mut byte = [0];
    cancellation::check()?;
    if source.read(at, &mut byte) != 1 {
        return Err(invalid("source_unavailable"));
    }
    Ok(byte[0] & 0xc0 != 0x80)
}

fn read_text(source: &dyn Source, start: usize, end: usize) -> Result<String, CoreError> {
    cancellation::check()?;
    if end - start > MAX_REPLACEMENT {
        return Err(invalid("replacement_too_large"));
    }
    let mut bytes = vec![0; end - start];
    if !bytes.is_empty() && source.read(start, &mut bytes) != bytes.len() {
        return Err(invalid("source_unavailable"));
    }
    String::from_utf8(bytes).map_err(|_| invalid("invalid_range"))
}

/// Returns one navigable match or one bounded replacement. All offsets refer to the exact
/// host snapshot. Bulk requests fail before reading any source, regardless of its size.
pub fn command(payload: Value, source: &dyn Source) -> Result<Value, CoreError> {
    let original = payload.clone();
    let request: Request =
        serde_json::from_value(payload).map_err(|_| invalid("invalid_request"))?;
    if request.replacement.is_some() && request.replace_start.is_none() {
        return Err(invalid("bulk_replace_unavailable"));
    }
    if source.len() > MAX_SOURCE {
        return Err(invalid("source_too_large"));
    }
    if request.query.len() > 4096 {
        return Err(invalid("query_too_large"));
    }
    let range = request.range.unwrap_or(Range {
        start: 0,
        end: source.len(),
    });
    if range.start > range.end
        || range.end > source.len()
        || !boundary(source, range.start)?
        || !boundary(source, range.end)?
    {
        return Err(invalid("invalid_range"));
    }
    if let Some(after) = request.after {
        if after.start < range.start
            || after.start > after.end
            || after.end > range.end
            || !boundary(source, after.start)?
            || !boundary(source, after.end)?
        {
            return Err(invalid("invalid_range"));
        }
    }
    if let Some(at) = request.replace_start {
        if at < range.start || at > range.end || !boundary(source, at)? {
            return Err(invalid("invalid_range"));
        }
    }
    let mut pattern = if request.regex {
        request.query.clone()
    } else {
        regex::escape(&request.query)
    };
    if request.whole_word {
        pattern = format!(r"\b(?:{pattern})\b");
    }
    let matcher = Regex::builder()
        .syntax(
            syntax::Config::new()
                .case_insensitive(!request.case_sensitive)
                .multi_line(true)
                .nest_limit(64),
        )
        .configure(
            Regex::config()
                .nfa_size_limit(Some(1024 * 1024))
                .hybrid_cache_capacity(2 * 1024 * 1024),
        )
        .build(&pattern)
        .map_err(|_| invalid("invalid_pattern"))?;
    let empty = || json!({"matches":[],"edits":[],"selected":null,"truncated":false});
    if request.query.is_empty() {
        return Ok(empty());
    }
    let scoped = Scoped { source, range };
    let seek = |from: usize, before: Option<usize>, last: bool| -> Result<_, CoreError> {
        let search = catch_unwind(AssertUnwindSafe(|| {
            let mut blocks = Blocks {
                source: &scoped,
                index: 0,
                bytes: Vec::new(),
                lead: 0,
                through: 0,
            };
            // Start near the caret. The scope is a real slice for anchors; navigation
            // never shortens its end, which could create partial greedy matches.
            let from = from - range.start;
            let block = (from / CHUNK).min(scoped.len().saturating_sub(1) / CHUNK);
            blocks.load(block)?;
            let mut input = Input::new(blocks);
            input.span(from..scoped.len());
            let mut found = None;
            for caps in matcher.captures_iter(input) {
                cancellation::check()?;
                let m = caps.get_match().expect("successful captures have a match");
                if before.is_some_and(|at| range.start + m.start() >= at) {
                    break;
                }
                if request.after.is_some_and(|a| {
                    range.start + m.start() == a.start && range.start + m.end() == a.end
                }) {
                    continue;
                }
                found = Some(caps);
                if !last {
                    break;
                }
            }
            Ok(found)
        }));
        match search {
            Ok(result) => result,
            Err(error) => match error.downcast::<CoreError>() {
                Ok(error) => Err(*error),
                Err(panic) => resume_unwind(panic),
            },
        }
    };
    let caret = request.caret.clamp(range.start, range.end);
    let found = if let Some(at) = request.replace_start {
        seek(at, None, false)?.filter(|caps| {
            caps.get_match()
                .is_some_and(|m| range.start + m.start() == at)
        })
    } else if request.backwards {
        let at = request.after.map_or(caret, |r| r.start);
        match seek(range.start, Some(at), true)? {
            Some(caps) => Some(caps),
            None => seek(range.start, None, true)?,
        }
    } else {
        let at = request.after.map_or(caret, |r| r.end);
        match seek(at, None, false)? {
            Some(caps) => Some(caps),
            None => seek(range.start, None, false)?,
        }
    };
    // A single occurrence remains selected when navigation wraps to itself.
    if found.is_none() && request.replacement.is_none() {
        if let Some(after) = request.after {
            let mut retry = original;
            retry
                .as_object_mut()
                .expect("decoded request is an object")
                .remove("after");
            retry["caret"] = json!(after.start);
            retry["backwards"] = json!(false);
            return command(retry, source);
        }
    }
    let Some(caps) = found else {
        return Ok(empty());
    };
    let matched = caps.get_match().expect("successful captures have a match");
    let (start, end) = (range.start + matched.start(), range.start + matched.end());
    let mut result =
        json!({"matches":[{"start":start,"end":end}],"edits":[],"selected":0,"truncated":false});
    if let Some(replacement) = request.replacement {
        if replacement.len() > MAX_REPLACEMENT {
            return Err(invalid("replacement_too_large"));
        }
        let inserted = if request.regex {
            let mut text = String::new();
            let mut error = None;
            interpolate::string(
                &replacement,
                |index, dst| {
                    if error.is_some() {
                        return;
                    }
                    if let Some(span) = caps.get_group(index) {
                        if dst.len().saturating_add(span.len()) > MAX_REPLACEMENT {
                            error = Some(invalid("replacement_too_large"));
                            return;
                        }
                        match read_text(source, range.start + span.start, range.start + span.end) {
                            Ok(value) => dst.push_str(&value),
                            Err(e) => error = Some(e),
                        }
                    }
                },
                |name| matcher.group_info().to_index(PatternID::ZERO, name),
                &mut text,
            );
            if let Some(error) = error {
                return Err(error);
            }
            text
        } else {
            replacement
        };
        if inserted.len() > MAX_REPLACEMENT {
            return Err(invalid("replacement_too_large"));
        }
        result["edits"] = json!([{"start":start,"end":end,"text":inserted}]);
        if request.range.is_some() {
            result["range"] =
                json!({"start":range.start,"end":range.end-(end-start)+inserted.len()});
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Text(Vec<u8>);
    impl Source for Text {
        fn len(&self) -> usize {
            self.0.len()
        }
        fn read(&self, at: usize, out: &mut [u8]) -> usize {
            out.copy_from_slice(&self.0[at..at + out.len()]);
            out.len()
        }
    }
    #[test]
    fn crosses_chunks_unicode_and_regex_captures_without_bulk_edits() {
        let source = Text(format!("{}😀needle\nnext needle", "x".repeat(CHUNK - 2)).into_bytes());
        let result = command(
            json!({"query":"😀(needle)","regex":true,"replacement":"${1}!","replaceStart":CHUNK-2}),
            &source,
        )
        .unwrap();
        assert_eq!(
            result["edits"],
            json!([{"start":CHUNK-2,"end":CHUNK+8,"text":"needle!"}])
        );
        let error = command(json!({"query":"needle","replacement":"x"}), &source).unwrap_err();
        assert_eq!(error.details.as_deref(), Some("bulk_replace_unavailable"));
    }
    #[test]
    fn navigation_wraps_and_zero_width_moves_to_another_match() {
        let source = Text(b"one two one".to_vec());
        let result = command(json!({"query":"one","after":{"start":8,"end":11}}), &source).unwrap();
        assert_eq!(result["matches"], json!([{"start":0,"end":3}]));
        let result = command(
            json!({"query":"one","backwards":true,"after":{"start":8,"end":11}}),
            &source,
        )
        .unwrap();
        assert_eq!(result["matches"], json!([{"start":0,"end":3}]));
        let result = command(
            json!({"query":"\\b","regex":true,"after":{"start":0,"end":0}}),
            &source,
        )
        .unwrap();
        assert_eq!(result["matches"], json!([{"start":3,"end":3}]));
    }

    #[test]
    fn navigation_keeps_complete_greedy_matches_and_real_anchor_context() {
        let source = Text(b"alpha beta gamma".to_vec());
        for (payload, expected) in [
            (
                json!({"query":"[a-z]+","regex":true,"caret":8,"backwards":true}),
                json!([{"start":6,"end":10}]),
            ),
            (
                json!({"query":"alpha","after":{"start":0,"end":5}}),
                json!([{"start":0,"end":5}]),
            ),
            (
                json!({"query":"a$","regex":true,"caret":2}),
                json!([{"start":15,"end":16}]),
            ),
            (
                json!({"query":"^beta$","regex":true,"range":{"start":6,"end":10}}),
                json!([{"start":6,"end":10}]),
            ),
        ] {
            let result = command(payload.clone(), &source).unwrap();
            assert_eq!(result["matches"], expected, "{payload}");
        }
        let empty = command(
            json!({"query":"^$","regex":true,"replacement":"x","replaceStart":0}),
            &Text(vec![]),
        )
        .unwrap();
        assert_eq!(empty["edits"], json!([{"start":0,"end":0,"text":"x"}]));
    }

    #[test]
    fn rejects_invalid_ranges_and_bulk_without_reading_or_editing() {
        let source = Text("😀cat".as_bytes().to_vec());
        for payload in [
            json!({"query":"cat","range":{"start":1,"end":7}}),
            json!({"query":"cat","range":{"start":0,"end":3}}),
            json!({"query":"cat","after":{"start":7,"end":8}}),
            json!({"query":"cat","replacement":"x","replaceStart":1}),
        ] {
            assert_eq!(
                command(payload, &source).unwrap_err().details.as_deref(),
                Some("invalid_range")
            );
        }
        struct NeverRead;
        impl Source for NeverRead {
            fn len(&self) -> usize {
                MAX_SOURCE
            }
            fn read(&self, _: usize, _: &mut [u8]) -> usize {
                panic!("bulk replacement read source")
            }
        }
        assert_eq!(
            command(json!({"query":"x","replacement":"y"}), &NeverRead)
                .unwrap_err()
                .details
                .as_deref(),
            Some("bulk_replace_unavailable")
        );
    }

    #[test]
    fn searches_near_the_end_of_two_gibibytes_with_bounded_reads() {
        use std::cell::Cell;
        struct Virtual {
            reads: Cell<usize>,
        }
        impl Source for Virtual {
            fn len(&self) -> usize {
                MAX_SOURCE
            }
            fn read(&self, at: usize, out: &mut [u8]) -> usize {
                assert!(out.len() <= CHUNK + 4);
                assert!(at + out.len() <= MAX_SOURCE);
                self.reads.set(self.reads.get() + 1);
                assert!(
                    self.reads.get() < 20,
                    "forward navigation traversed earlier content"
                );
                out.fill(b'x');
                let needle = b"needle";
                for (i, c) in out.iter_mut().enumerate() {
                    if (MAX_SOURCE - needle.len()..MAX_SOURCE).contains(&(at + i)) {
                        *c = needle[at + i - (MAX_SOURCE - needle.len())];
                    }
                }
                out.len()
            }
        }
        let source = Virtual {
            reads: Cell::new(0),
        };
        let result = command(json!({"query":"needle","caret":MAX_SOURCE-6,"replacement":"y","replaceStart":MAX_SOURCE-6}), &source).unwrap();
        assert_eq!(
            result["edits"],
            json!([{"start":MAX_SOURCE-6,"end":MAX_SOURCE,"text":"y"}])
        );
    }

    #[test]
    fn reader_failure_and_cancellation_abort_without_partial_match() {
        struct Broken;
        impl Source for Broken {
            fn len(&self) -> usize {
                CHUNK * 3
            }
            fn read(&self, at: usize, out: &mut [u8]) -> usize {
                if at >= CHUNK {
                    return 0;
                }
                out.fill(b'x');
                out.len()
            }
        }
        assert_eq!(
            command(json!({"query":"needle"}), &Broken)
                .unwrap_err()
                .details
                .as_deref(),
            Some("source_unavailable")
        );
        struct Cancelled;
        impl Source for Cancelled {
            fn len(&self) -> usize {
                CHUNK * 2
            }
            fn read(&self, _: usize, out: &mut [u8]) -> usize {
                cancellation::cancel("stream-cancel-test");
                out.fill(b'x');
                out.len()
            }
        }
        let _scope = cancellation::Scope::begin(Some("stream-cancel-test".into()), None);
        assert!(matches!(
            command(json!({"query":"needle"}), &Cancelled)
                .unwrap_err()
                .code,
            ErrorCode::Cancelled
        ));
    }
    #[test]
    fn final_rune_crossing_a_block_does_not_create_an_empty_cursor_chunk() {
        for character in ["é", "中", "😀"] {
            for crossing in 1..character.len() {
                let text = format!("{}{}", "x".repeat(CHUNK - crossing), character);
                let source = Text(text.into_bytes());
                for caret in [0, CHUNK - crossing, source.len()] {
                    let result =
                        command(json!({"query":character,"caret":caret}), &source).unwrap();
                    assert_eq!(
                        result["matches"],
                        json!([{"start":CHUNK-crossing,"end":source.len()}])
                    );
                }
                let result = command(json!({"query":"missing"}), &source).unwrap();
                assert_eq!(result["matches"], json!([]));
            }
        }
    }
}
