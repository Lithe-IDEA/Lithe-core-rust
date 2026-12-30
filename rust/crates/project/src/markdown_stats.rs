//! Deterministic, single-pass streaming statistics for Markdown documents.
//!
//! Counts prose CJK characters, English/Latin words, character counts (with and
//! without spaces), prose paragraphs, total lines, and code block lines without
//! building a full AST or copying the entire document.

use serde::{Deserialize, Serialize};

/// Maximum buffered lines while checking whether a leading `---` closes as YAML front matter.
const MAX_FRONT_MATTER_LINES: usize = 256;
/// Maximum buffered bytes while checking whether a leading `---` closes as YAML front matter.
const MAX_FRONT_MATTER_BYTES: usize = 32 * 1024;
/// Maximum buffered line length kept intact for inline Markdown stripping before flushing.
const MAX_LINE_BYTES: usize = 64 * 1024;

/// Request payload for `markdown.stats` when the caller passes inline text instead of chunks.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownStatsRequest {
    /// Markdown source text to measure.
    pub source: String,
}

/// Deterministic prose and structure counts for a Markdown document.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownStats {
    /// Number of CJK unified ideograph characters in prose (excluding front matter, markup, and code).
    pub cjk_chars: u64,
    /// Number of Latin/digit words in prose (apostrophes, hyphens, and dots inside words stay joined).
    pub english_words: u64,
    /// Number of non-whitespace Unicode scalar values in prose (excluding line breaks).
    pub chars: u64,
    /// Number of Unicode scalar values in prose including inline spaces (excluding line breaks).
    pub chars_with_spaces: u64,
    /// Number of non-empty prose paragraphs (excluding front matter, blank lines, headings, rules, and code).
    pub paragraphs: u64,
    /// Total number of logical source lines in the document (`0` when empty).
    pub lines: u64,
    /// Number of source lines inside fenced or indented code blocks.
    pub code_lines: u64,
    /// Estimated reading time in minutes (`0` when prose has no words or CJK characters, else at least `1`).
    pub read_minutes: u64,
}

/// Computes Markdown statistics for a complete UTF-8 source string.
pub fn markdown_stats(source: &str) -> MarkdownStats {
    let mut scanner = MarkdownStatsScanner::new();
    scanner.feed_str(source);
    scanner.finish()
}

/// Stateful single-pass Markdown statistics scanner supporting arbitrary chunk boundaries.
#[derive(Debug, Default)]
pub struct MarkdownStatsScanner {
    stats: MarkdownStats,
    /// Pending bytes for the current incomplete line (may end with a split UTF-8 sequence).
    pending: Vec<u8>,
    /// Block classification belongs to the physical line, not to a read buffer.
    continuation: Continuation,
    /// Word and whitespace state for the current line, including oversized fragments.
    prose: ProseState,
    /// Whether the very first line has been inspected for optional BOM and front matter opening.
    started: bool,
    /// Pending lines buffered while deciding whether a leading `---` closes as YAML front matter.
    front_matter: FrontMatterState,
    /// Active fenced code block state when inside a fenced block.
    fence: Option<FenceState>,
    /// True while inside an indented code block (4 spaces or a tab after a non-paragraph boundary).
    in_indented_code: bool,
    /// True while inside a multi-line HTML comment (`<!-- ... -->`).
    in_html_comment: bool,
    /// Active paragraph tracking for paragraph counting and setext heading detection.
    paragraph: ParagraphState,
}

#[derive(Debug, Default)]
enum FrontMatterState {
    #[default]
    None,
    Collecting {
        lines: Vec<String>,
        bytes: usize,
    },
    Done,
}

#[derive(Debug, Clone, Copy)]
struct FenceState {
    marker: u8,
    length: usize,
    quote_depth: usize,
}

#[derive(Debug, Default, Clone, Copy)]
struct ParagraphState {
    active: bool,
    /// Number of lines in the current paragraph; used to roll back a 1-line paragraph turned into a setext heading.
    lines: usize,
    /// True when the current paragraph can be underlined into a setext heading (plain prose, not list/quote).
    setext_eligible: bool,
}

#[derive(Debug, Default)]
enum Continuation {
    #[default]
    First,
    Prose,
    Skip,
}

#[derive(Debug, Default)]
struct ProseState {
    has_text: bool,
    spaces: u64,
    word: bool,
    joiner: bool,
}

impl MarkdownStatsScanner {
    /// Creates a new scanner positioned at the start of a document.
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds an arbitrary UTF-8 string chunk into the scanner.
    pub fn feed_str(&mut self, chunk: &str) {
        self.feed_bytes(chunk.as_bytes());
    }

    /// Feeds an arbitrary byte slice (UTF-8, possibly split mid-character across calls).
    pub fn feed_bytes(&mut self, bytes: &[u8]) {
        for part in bytes.split_inclusive(|&b| b == b'\n') {
            let end = part.ends_with(b"\n");
            let mut data = &part[..part.len() - usize::from(end)];
            while !data.is_empty() {
                if self.pending.len() == MAX_LINE_BYTES {
                    self.flush_oversized_segment();
                }
                let take = data.len().min(MAX_LINE_BYTES - self.pending.len());
                self.pending.extend_from_slice(&data[..take]);
                data = &data[take..];
            }
            if end {
                self.flush_line();
            }
        }
    }

    /// Finalizes scanning and returns the computed statistics.
    pub fn finish(mut self) -> MarkdownStats {
        if !self.pending.is_empty() {
            self.flush_line();
        }
        // An unclosed leading `---` is treated as normal Markdown so body text is never lost.
        if let FrontMatterState::Collecting { lines, .. } =
            std::mem::replace(&mut self.front_matter, FrontMatterState::Done)
        {
            for line in lines {
                self.process_body_line(&line);
            }
        }
        let total_units = self
            .stats
            .cjk_chars
            .saturating_add(self.stats.english_words);
        self.stats.read_minutes = if total_units == 0 {
            0
        } else {
            total_units.saturating_add(279) / 280
        };
        self.stats
    }

    fn flush_line(&mut self) {
        if self.pending.last() == Some(&b'\r') {
            self.pending.pop();
        }
        let line = String::from_utf8_lossy(&self.pending).into_owned();
        self.pending.clear();
        self.stats.lines += 1;
        self.process_fragment(line);
        self.continuation = Continuation::First;
    }

    /// Always split at the same byte in the logical line, independent of how the
    /// host partitions reads. Retain the last (possibly incomplete) scalar.
    fn flush_oversized_segment(&mut self) {
        let split = utf8_safe_prefix_len(&self.pending, MAX_LINE_BYTES - 1);
        let segment = String::from_utf8_lossy(&self.pending[..split]).into_owned();
        self.pending.drain(..split);
        self.process_fragment(segment);
    }

    fn process_fragment(&mut self, fragment: String) {
        match self.continuation {
            Continuation::First => {
                let before = self.stats.code_lines;
                self.process_raw_line(fragment);
                self.continuation = if self.stats.code_lines != before {
                    Continuation::Skip
                } else {
                    Continuation::Prose
                };
            }
            Continuation::Prose => {
                let text = if self.in_html_comment {
                    let Some((_, rest)) = fragment.split_once("-->") else {
                        return;
                    };
                    self.in_html_comment = false;
                    rest
                } else {
                    &fragment
                };
                let plain = self.strip_inline_markup(text);
                self.accumulate_prose_text(&plain);
            }
            Continuation::Skip => {}
        }
    }

    fn process_raw_line(&mut self, mut line: String) {
        if !self.started {
            self.started = true;
            if let Some(stripped) = line.strip_prefix('\u{FEFF}') {
                line = stripped.to_owned();
            }
            if is_front_matter_open(&line) {
                let bytes = line.len();
                self.front_matter = FrontMatterState::Collecting {
                    lines: vec![line],
                    bytes,
                };
                return;
            }
            self.front_matter = FrontMatterState::Done;
        }

        if let FrontMatterState::Collecting {
            mut lines,
            mut bytes,
        } = std::mem::replace(&mut self.front_matter, FrontMatterState::Done)
        {
            if is_front_matter_close(&line) {
                // Closed YAML front matter: excluded from prose counts and paragraphs.
                self.front_matter = FrontMatterState::Done;
                return;
            }
            bytes += line.len() + 1;
            lines.push(line);
            if lines.len() <= MAX_FRONT_MATTER_LINES && bytes <= MAX_FRONT_MATTER_BYTES {
                self.front_matter = FrontMatterState::Collecting { lines, bytes };
                return;
            }
            // Exceeded bounded lookahead without closing: replay as normal Markdown.
            for buffered in lines {
                self.process_body_line(&buffered);
            }
            return;
        }

        self.process_body_line(&line);
    }

    fn process_body_line(&mut self, raw: &str) {
        self.prose = ProseState::default();
        // 1. Active fenced code block.
        if let Some(fence) = self.fence {
            self.stats.code_lines += 1;
            if is_closing_fence(raw, fence) {
                self.fence = None;
            }
            return;
        }

        // 2. Active multi-line HTML comment.
        if self.in_html_comment {
            if let Some(pos) = raw.find("-->") {
                self.in_html_comment = false;
                let rest = &raw[pos + 3..];
                if rest.trim().is_empty() {
                    return;
                }
                self.process_body_line(rest);
            }
            return;
        }

        // 3. Blank line resets paragraphs and indented code blocks.
        if raw.trim().is_empty() {
            self.paragraph = ParagraphState::default();
            self.in_indented_code = false;
            return;
        }

        // 4. Indented code block (only outside an active paragraph).
        if !self.paragraph.active && (self.in_indented_code || has_code_indent(raw)) {
            if has_code_indent(raw) {
                self.in_indented_code = true;
                self.stats.code_lines += 1;
                return;
            }
            self.in_indented_code = false;
        }

        // 5. Check for opening fenced code block (optionally inside block quotes).
        if let Some(fence) = parse_opening_fence(raw) {
            self.fence = Some(fence);
            self.paragraph = ParagraphState::default();
            self.in_indented_code = false;
            self.stats.code_lines += 1;
            return;
        }

        // 6. Setext heading underline (converts a single-line plain paragraph into a heading).
        if self.paragraph.active && self.paragraph.setext_eligible && is_setext_underline(raw) {
            if self.paragraph.lines == 1 && self.stats.paragraphs > 0 {
                self.stats.paragraphs -= 1;
            }
            self.paragraph = ParagraphState::default();
            return;
        }

        // 7. Strip block quote prefixes and measure block structure.
        let (after_quotes, quote_depth) = strip_blockquote_prefixes(raw);
        let trimmed = after_quotes.trim();
        if trimmed.is_empty() {
            self.paragraph = ParagraphState::default();
            return;
        }

        // 8. Link reference definitions (`[label]: url`) do not contribute to prose counts.
        if !self.paragraph.active && quote_depth == 0 && is_link_reference_definition(after_quotes)
        {
            return;
        }

        // 9. Thematic breaks (`---`, `***`, `___`) end paragraphs and carry no prose.
        if is_thematic_break(after_quotes) {
            self.paragraph = ParagraphState::default();
            return;
        }

        // 10. ATX headings count toward prose text but are excluded from paragraph count.
        if let Some(heading_text) = strip_atx_heading(after_quotes) {
            self.paragraph = ParagraphState::default();
            let plain = self.strip_inline_markup(heading_text);
            self.accumulate_prose_text(&plain);
            return;
        }

        // 11. List items (including task list checkboxes) start their own paragraph.
        let (content, is_list_item) = strip_list_marker(after_quotes);
        if is_list_item {
            self.paragraph = ParagraphState::default();
        }

        let plain = self.strip_inline_markup(content);
        let has_prose = plain.chars().any(|ch| !ch.is_whitespace());
        if has_prose {
            if !self.paragraph.active {
                self.stats.paragraphs += 1;
                self.paragraph = ParagraphState {
                    active: true,
                    lines: 1,
                    setext_eligible: quote_depth == 0 && !is_list_item,
                };
            } else {
                self.paragraph.lines += 1;
            }
            self.accumulate_prose_text(&plain);
        }
    }

    /// Strips inline Markdown syntax (code spans, links/images URLs, emphasis markers, HTML tags/comments)
    /// while preserving visible prose text.
    fn strip_inline_markup(&mut self, source: &str) -> String {
        let mut out = String::with_capacity(source.len());
        let mut i = 0;
        let mut pairs = None;
        let mut labels: Vec<(usize, usize)> = Vec::new();

        while i < source.len() {
            // Stay inside the label while scanning it. Nested images and links
            // share the same output buffer and never recurse on the native stack.
            let limit = if let Some(&(end, next)) = labels.last() {
                if i == end {
                    labels.pop();
                    i = next;
                    continue;
                }
                end
            } else {
                source.len()
            };
            let input = &source[..limit];
            let bytes = input.as_bytes();
            // HTML comments (may span multiple lines).
            if bytes[i..].starts_with(b"<!--") {
                if let Some(rel) = input[i + 4..].find("-->") {
                    i += 4 + rel + 3;
                    continue;
                }
                self.in_html_comment = true;
                break;
            }

            // Backslash escape of ASCII punctuation.
            if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_punctuation() {
                out.push(bytes[i + 1] as char);
                i += 2;
                continue;
            }

            // Inline code span: matched backtick runs are excluded from prose counts.
            if bytes[i] == b'`' {
                let run = count_byte_run(bytes, i, b'`');
                if let Some(close) = find_matching_backticks(bytes, i + run, run) {
                    let after = close + run;
                    if out.ends_with(' ') && bytes.get(after) == Some(&b' ') {
                        // Avoid leaving a double space where an inline code span sat between spaces.
                        i = after + 1;
                    } else {
                        if !out.ends_with(' ') && !out.is_empty() && bytes.get(after) != Some(&b' ')
                        {
                            // Prevent adjacent words separated only by inline code from merging.
                            out.push(' ');
                        }
                        i = after;
                    }
                    continue;
                }
                for _ in 0..run {
                    out.push('`');
                }
                i += run;
                continue;
            }

            // Compute delimiter pairs once. A sequence of unmatched '['
            // characters must not rescan the rest of the line for each opener.
            let open = i + usize::from(bytes[i] == b'!');
            if bytes.get(open) == Some(&b'[') {
                let ends = pairs.get_or_insert_with(|| link_delimiters(source.as_bytes()));
                let end = ends[open];
                if end > open && end + 1 < limit && matches!(bytes[end + 1], b'(' | b'[') {
                    let close = ends[end + 1];
                    if close > end + 1 && close < limit {
                        labels.push((end, close + 1));
                        i = open + 1;
                        continue;
                    }
                }
            }

            // Autolinks `<https://...>` and inline HTML tags `<tag ...>` / `</tag>`.
            if bytes[i] == b'<' {
                if let Some(next) = skip_angle_construct(input, i) {
                    i = next;
                    continue;
                }
            }

            // Highlight `==` and strikethrough `~~`.
            if (bytes[i] == b'=' || bytes[i] == b'~')
                && i + 1 < bytes.len()
                && bytes[i + 1] == bytes[i]
            {
                let run = count_byte_run(bytes, i, bytes[i]);
                i += run;
                continue;
            }

            // Emphasis `*` and `_` (keep intra-word underscores such as `foo_bar`).
            if bytes[i] == b'*' {
                i += 1;
                continue;
            }
            if bytes[i] == b'_' {
                let prev_alnum = out.chars().next_back().is_some_and(char::is_alphanumeric);
                let next_alnum = input[i + 1..]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphanumeric);
                if prev_alnum && next_alnum {
                    out.push('_');
                }
                i += 1;
                continue;
            }

            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
        out
    }

    fn accumulate_prose_text(&mut self, plain: &str) {
        let state = &mut self.prose;
        for ch in plain.chars() {
            if ch.is_whitespace() {
                if state.has_text {
                    state.spaces += 1;
                }
                state.word = false;
                state.joiner = false;
                continue;
            }
            // Delay spaces until there is visible text on both sides of them.
            self.stats.chars += 1;
            self.stats.chars_with_spaces += 1 + std::mem::take(&mut state.spaces);
            state.has_text = true;
            if is_cjk_ideograph(ch) {
                self.stats.cjk_chars += 1;
            } else if ch.is_alphanumeric() && !is_kana_or_hangul(ch) {
                if !state.word {
                    self.stats.english_words += 1;
                }
                state.word = true;
                state.joiner = false;
                continue;
            } else if state.word
                && !state.joiner
                && matches!(ch, '\'' | '\u{2019}' | '-' | '_' | '.')
            {
                // The next letter may arrive in another fragment.
                state.joiner = true;
                continue;
            }
            state.word = false;
            state.joiner = false;
        }
    }
}

fn utf8_safe_prefix_len(bytes: &[u8], limit: usize) -> usize {
    let mut end = limit.min(bytes.len());
    while end > 0 && end < bytes.len() && (bytes[end] & 0b1100_0000) == 0b1000_0000 {
        end -= 1;
    }
    // Malformed continuation bytes have no valid boundary. Consume a
    // bounded fragment and let the lossy decoder replace them.
    if end == 0 && limit >= 4 {
        return limit.min(bytes.len());
    }
    end
}

fn is_front_matter_open(line: &str) -> bool {
    line.trim_end_matches([' ', '\t']) == "---"
}

fn is_front_matter_close(line: &str) -> bool {
    let trimmed = line.trim_end_matches([' ', '\t']);
    trimmed == "---" || trimmed == "..."
}

fn has_code_indent(line: &str) -> bool {
    let mut cols = 0;
    for b in line.bytes() {
        match b {
            b' ' => cols += 1,
            b'\t' => cols += 4,
            _ => break,
        }
        if cols >= 4 {
            return true;
        }
    }
    false
}

fn strip_blockquote_prefixes(mut s: &str) -> (&str, usize) {
    let mut depth = 0;
    loop {
        let rest = trim_up_to_three_spaces(s);
        if let Some(after) = rest.strip_prefix('>') {
            depth += 1;
            s = after.strip_prefix(' ').unwrap_or(after);
            continue;
        }
        return (s, depth);
    }
}

fn trim_up_to_three_spaces(s: &str) -> &str {
    let mut count = 0;
    for b in s.bytes() {
        if b == b' ' && count < 3 {
            count += 1;
        } else {
            break;
        }
    }
    &s[count..]
}

fn parse_opening_fence(raw: &str) -> Option<FenceState> {
    let (after_quotes, quote_depth) = strip_blockquote_prefixes(raw);
    let rest = trim_up_to_three_spaces(after_quotes);
    let bytes = rest.as_bytes();
    let marker = *bytes.first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let length = count_byte_run(bytes, 0, marker);
    if length < 3 {
        return None;
    }
    let info = &rest[length..];
    // CommonMark forbids backticks in the info string of a backtick fence.
    if marker == b'`' && info.contains('`') {
        return None;
    }
    Some(FenceState {
        marker,
        length,
        quote_depth,
    })
}

fn is_closing_fence(raw: &str, fence: FenceState) -> bool {
    let (after_quotes, quote_depth) = strip_blockquote_prefixes(raw);
    if quote_depth < fence.quote_depth {
        return false;
    }
    let rest = trim_up_to_three_spaces(after_quotes);
    let bytes = rest.as_bytes();
    if bytes.first() != Some(&fence.marker) {
        return false;
    }
    let length = count_byte_run(bytes, 0, fence.marker);
    length >= fence.length && rest[length..].trim().is_empty()
}

fn is_setext_underline(raw: &str) -> bool {
    let rest = trim_up_to_three_spaces(raw).trim_end_matches([' ', '\t']);
    let bytes = rest.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    (first == b'=' || first == b'-') && bytes.iter().all(|&b| b == first)
}

fn is_thematic_break(line: &str) -> bool {
    let rest = trim_up_to_three_spaces(line);
    let mut marker = None;
    let mut count = 0;
    for b in rest.bytes() {
        match b {
            b' ' | b'\t' => continue,
            b'-' | b'*' | b'_' => {
                if let Some(m) = marker {
                    if m != b {
                        return false;
                    }
                } else {
                    marker = Some(b);
                }
                count += 1;
            }
            _ => return false,
        }
    }
    count >= 3
}

fn is_link_reference_definition(line: &str) -> bool {
    let rest = trim_up_to_three_spaces(line);
    let Some(after_open) = rest.strip_prefix('[') else {
        return false;
    };
    let Some(close) = after_open.find("]:") else {
        return false;
    };
    let label = after_open[..close].trim();
    if label.is_empty() || label.contains('[') || label.contains(']') {
        return false;
    }
    !after_open[close + 2..].trim().is_empty()
}

fn strip_atx_heading(line: &str) -> Option<&str> {
    let rest = trim_up_to_three_spaces(line);
    let bytes = rest.as_bytes();
    if bytes.first() != Some(&b'#') {
        return None;
    }
    let hashes = count_byte_run(bytes, 0, b'#');
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let after = &rest[hashes..];
    if !after.is_empty() && !after.starts_with(' ') && !after.starts_with('\t') {
        return None;
    }
    let mut title = after.trim();
    // Strip optional closing ATX hash sequence (`## Title ##`).
    let without_hashes = title.trim_end_matches('#');
    if without_hashes.len() < title.len()
        && (without_hashes.is_empty()
            || without_hashes.ends_with(' ')
            || without_hashes.ends_with('\t'))
    {
        title = without_hashes.trim_end();
    }
    Some(title)
}

fn strip_list_marker(line: &str) -> (&str, bool) {
    let rest = line.trim_start_matches([' ', '\t']);
    let bytes = rest.as_bytes();
    let after_marker = if matches!(bytes.first(), Some(b'-' | b'*' | b'+'))
        && matches!(bytes.get(1), Some(b' ' | b'\t'))
    {
        &rest[2..]
    } else {
        let mut digits = 0;
        while digits < bytes.len() && digits < 9 && bytes[digits].is_ascii_digit() {
            digits += 1;
        }
        if digits > 0
            && matches!(bytes.get(digits), Some(b'.' | b')'))
            && matches!(bytes.get(digits + 1), Some(b' ' | b'\t'))
        {
            &rest[digits + 2..]
        } else {
            return (line, false);
        }
    };
    let trimmed = after_marker.trim_start_matches([' ', '\t']);
    let content = trimmed
        .strip_prefix("[ ] ")
        .or_else(|| trimmed.strip_prefix("[x] "))
        .or_else(|| trimmed.strip_prefix("[X] "))
        .unwrap_or(trimmed);
    (content, true)
}

fn count_byte_run(bytes: &[u8], start: usize, target: u8) -> usize {
    let mut n = 0;
    while start + n < bytes.len() && bytes[start + n] == target {
        n += 1;
    }
    n
}

fn find_matching_backticks(bytes: &[u8], mut i: usize, expected: usize) -> Option<usize> {
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let run = count_byte_run(bytes, i, b'`');
            if run == expected {
                return Some(i);
            }
            i += run;
            continue;
        }
        i += 1;
    }
    None
}

/// Index matching label and destination delimiters within a bounded line fragment.
/// Zero denotes an unmatched opener, since a closing offset is always positive.
fn link_delimiters(bytes: &[u8]) -> Vec<usize> {
    let mut ends = vec![0; bytes.len()];
    let mut brackets = Vec::new();
    let mut parentheses = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'[' => brackets.push(i),
            b'(' => parentheses.push(i),
            b']' | b')' => {
                let stack = if bytes[i] == b']' {
                    &mut brackets
                } else {
                    &mut parentheses
                };
                if let Some(open) = stack.pop() {
                    ends[open] = i;
                }
            }
            _ => {}
        }
        i += 1;
    }
    ends
}

/// Skips an autolink (`<https://...>`, `<mailto:...>`) or inline HTML tag (`<span>`, `</span>`, `<br/>`).
fn skip_angle_construct(input: &str, start: usize) -> Option<usize> {
    let rest = &input[start + 1..];
    let close = rest.find('>')?;
    let inner = &rest[..close];
    if inner.is_empty() {
        return None;
    }
    // Autolink (`scheme:...` or email `a@b.c` without spaces).
    let is_autolink = !inner.contains(char::is_whitespace)
        && (inner.contains("://")
            || inner.starts_with("mailto:")
            || (inner.contains('@') && inner.contains('.')));
    // Inline HTML open/close/self-closing tag starting with ASCII letter or `/`.
    let bytes = inner.as_bytes();
    let is_html_tag = match bytes[0] {
        b'/' => bytes.get(1).is_some_and(u8::is_ascii_alphabetic),
        b if b.is_ascii_alphabetic() => inner.split_whitespace().next().is_some_and(|name| {
            let name = name.trim_end_matches('/');
            !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        }),
        _ => false,
    };
    if is_autolink || is_html_tag {
        Some(start + 1 + close + 1)
    } else {
        None
    }
}

fn is_cjk_ideograph(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2CEAF
            | 0x2CEB0..=0x2EBEF
            | 0x2F800..=0x2FA1F
            | 0x30000..=0x323AF
    )
}

fn is_kana_or_hangul(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30FF | 0x31F0..=0x31FF | 0xAC00..=0xD7AF | 0x1100..=0x11FF
    )
}

#[cfg(test)]
mod tests {
    use super::{markdown_stats, MarkdownStats, MarkdownStatsScanner};

    #[test]
    fn satisfies_shared_stats_fixture() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/editor/markdown-stats-v1.json"
        ))
        .expect("Markdown stats fixture should decode");
        for case in fixture["cases"].as_array().expect("fixture cases") {
            let name = case["name"].as_str().expect("case name");
            let source = case["source"].as_str().expect("case source");
            let expected: MarkdownStats =
                serde_json::from_value(case["expected"].clone()).expect("expected stats");
            let actual = markdown_stats(source);
            assert_eq!(actual, expected, "whole-string mismatch on case {name}");

            // Feeding 1 byte at a time must yield identical stats across UTF-8 boundaries.
            let mut byte_scanner = MarkdownStatsScanner::new();
            for chunk in source.as_bytes().chunks(1) {
                byte_scanner.feed_bytes(chunk);
            }
            assert_eq!(
                byte_scanner.finish(),
                expected,
                "1-byte chunk mismatch on case {name}"
            );
        }
    }

    #[test]
    fn link_labels_keep_nested_visible_text_and_drop_destinations() {
        for text in [
            "[![中文](image.png) news](https://example.com)",
            "[![中文][picture] news][page]",
            r"[中文 news](a_(b\)c))",
        ] {
            assert_eq!(markdown_stats(text), markdown_stats("中文 news"), "{text}");
        }
        let nested = format!("{}label{}", "![".repeat(256), "](img)".repeat(256));
        assert_eq!(markdown_stats(&nested), markdown_stats("label"));
    }

    #[test]
    fn fragment_split_always_consumes_input() {
        assert_eq!(super::utf8_safe_prefix_len("ab中".as_bytes(), 4), 2);
        assert_eq!(super::utf8_safe_prefix_len(&[0x80; 8], 7), 7);
    }

    #[test]
    fn long_prose_preserves_words_and_space_across_input_chunks() {
        let word = "a".repeat(super::MAX_LINE_BYTES + 13);
        let line = format!("{word}  中文 {word}\r\n");
        for size in [1, 3, 32_768, 65_536, line.len()] {
            let mut scanner = MarkdownStatsScanner::new();
            for chunk in line.as_bytes().chunks(size) {
                scanner.feed_bytes(chunk);
            }
            let result = scanner.finish();
            assert_eq!(result.english_words, 2, "chunk size {size}");
            assert_eq!(result.cjk_chars, 2);
            assert_eq!(result.chars, word.len() as u64 * 2 + 2);
            assert_eq!(result.chars_with_spaces, result.chars + 3);
            assert_eq!((result.lines, result.paragraphs), (1, 1));
        }
    }

    #[test]
    fn long_code_lines_never_count_as_multiple_lines_or_as_prose() {
        let data = "字".repeat(super::MAX_LINE_BYTES);
        for source in [format!("~~~\n{data}\n~~~\n"), format!("    {data}\n")] {
            let lines = source.lines().count() as u64;
            for size in [7, 65_536, source.len()] {
                let mut scanner = MarkdownStatsScanner::new();
                for chunk in source.as_bytes().chunks(size) {
                    scanner.feed_bytes(chunk);
                }
                let result = scanner.finish();
                assert_eq!(result.code_lines, lines, "chunk size {size}");
                assert_eq!(result.lines, lines);
                assert_eq!((result.chars, result.paragraphs), (0, 0));
            }
        }
    }

    #[test]
    fn arbitrary_chunk_sizes_match_full_scan() {
        let sample = "---\ntitle: 测试\n---\n\n# 标题 Heading\n\n第一段中文与 cross-platform 英文，含 `inline_code` 与 [链接](https://example.com/a_(b))。\n\n```rust\nfn ignored() {}\n```\n\n第二段 don't 换行继续。\n";
        let expected = markdown_stats(sample);
        for chunk_size in [1, 2, 3, 5, 13, 64] {
            let mut scanner = MarkdownStatsScanner::new();
            for chunk in sample.as_bytes().chunks(chunk_size) {
                scanner.feed_bytes(chunk);
            }
            assert_eq!(
                scanner.finish(),
                expected,
                "chunk_size={chunk_size} diverged"
            );
        }
    }
}
