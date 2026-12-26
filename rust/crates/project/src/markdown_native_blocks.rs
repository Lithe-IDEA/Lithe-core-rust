//! Native preview metadata for leading YAML Front Matter and GitHub Alerts.
//!
//! Desktop hosts render Markdown natively without a web engine when requested or
//! when no web engine is available. This module owns the deterministic parsing
//! rules for closed leading YAML Front Matter and the five GitHub Alert kinds so
//! every platform classifies the same blocks and keeps exact UTF-8 byte ranges.

use serde::{Deserialize, Serialize};

/// UTF-8 byte order mark allowed immediately before a document's front matter.
const UTF8_BOM: &str = "\u{FEFF}";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
/// Request for [`markdown_native_blocks`].
pub struct MarkdownNativeBlocksRequest {
    /// Markdown window text to scan.
    pub source: String,
    /// Absolute byte offset of `source` in the full document; non-zero windows
    /// never treat a leading `---` line as document Front Matter.
    #[serde(default)]
    pub window_start: usize,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
/// Leading Front Matter and GitHub Alert spans found in the Markdown window.
pub struct MarkdownNativeBlocksResponse {
    /// Closed YAML Front Matter at the start of the document, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub front_matter: Option<MarkdownFrontMatter>,
    /// GitHub Alert callouts in document order.
    pub alerts: Vec<MarkdownAlert>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
/// Closed leading YAML Front Matter block.
pub struct MarkdownFrontMatter {
    /// Start UTF-8 byte offset within `source` (always `0`, including any BOM).
    pub start: usize,
    /// Exclusive end UTF-8 byte offset within `source` (after the closing line break).
    pub end: usize,
    /// Raw YAML text between the opening and closing delimiters, with LF endings.
    pub raw: String,
    /// Top-level key/value summary entries extracted for read-only display.
    pub entries: Vec<MarkdownFrontMatterEntry>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
/// One read-only property row extracted from YAML Front Matter.
pub struct MarkdownFrontMatterEntry {
    /// Property key.
    pub key: String,
    /// Human-readable single-line summary value.
    pub value: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
/// One recognized GitHub Alert blockquote in `source`.
pub struct MarkdownAlert {
    /// Canonical lowercase kind: `note`, `tip`, `important`, `warning` or `caution`.
    pub kind: String,
    /// Start UTF-8 byte offset of the alert blockquote in `source`.
    pub start: usize,
    /// Exclusive end UTF-8 byte offset of the alert blockquote (before final line break).
    pub end: usize,
    /// Start UTF-8 byte offset of the `[!KIND]` marker line in `source`.
    pub marker_start: usize,
    /// Exclusive end UTF-8 byte offset of the `[!KIND]` marker line (including its line break).
    pub marker_end: usize,
}

#[derive(Clone, Copy)]
struct LineSlice<'a> {
    start: usize,
    /// Exclusive end of the line content without `\r` or `\n`.
    content_end: usize,
    /// Exclusive end of the line including its line ending (`\n` or `\r\n`).
    next: usize,
    text: &'a str,
}

fn split_lines(source: &str, from: usize) -> Vec<LineSlice<'_>> {
    let bytes = source.as_bytes();
    let mut lines = Vec::new();
    let mut i = from;
    while i < bytes.len() {
        let start = i;
        while i < bytes.len() && bytes[i] != b'\n' {
            i += 1;
        }
        let next = if i < bytes.len() { i + 1 } else { i };
        let mut content_end = i;
        if content_end > start && bytes[content_end - 1] == b'\r' {
            content_end -= 1;
        }
        lines.push(LineSlice {
            start,
            content_end,
            next,
            text: &source[start..content_end],
        });
        i = next;
    }
    lines
}

fn is_yaml_open(line: &str) -> bool {
    line.starts_with("---") && line[3..].bytes().all(|b| matches!(b, b' ' | b'\t'))
}

fn is_yaml_close(line: &str) -> bool {
    (line.starts_with("---") || line.starts_with("..."))
        && line[3..].bytes().all(|b| matches!(b, b' ' | b'\t'))
}

/// Parses a closed leading YAML Front Matter block at offset 0 (allowing a leading UTF-8 BOM).
pub(crate) fn parse_leading_front_matter(source: &str) -> Option<MarkdownFrontMatter> {
    let scan_from = if source.starts_with(UTF8_BOM) {
        UTF8_BOM.len()
    } else {
        0
    };
    let lines = split_lines(source, scan_from);
    let first = lines.first()?;
    if !is_yaml_open(first.text) {
        return None;
    }
    for (idx, line) in lines.iter().enumerate().skip(1) {
        if is_yaml_close(line.text) {
            let body_lines = &lines[1..idx];
            let raw = body_lines
                .iter()
                .map(|l| l.text)
                .collect::<Vec<_>>()
                .join("\n");
            let entries = parse_front_matter_entries(body_lines);
            return Some(MarkdownFrontMatter {
                start: 0,
                end: line.next,
                raw,
                entries,
            });
        }
    }
    None
}

fn parse_front_matter_entries(lines: &[LineSlice<'_>]) -> Vec<MarkdownFrontMatterEntry> {
    let mut entries: Vec<MarkdownFrontMatterEntry> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let raw_line = lines[i].text;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            i += 1;
            continue;
        }
        // Only top-level unindented keys start a new property row.
        if raw_line.starts_with(' ') || raw_line.starts_with('\t') {
            i += 1;
            continue;
        }
        let Some((key_raw, val_raw)) = raw_line.split_once(':') else {
            i += 1;
            continue;
        };
        let key = key_raw.trim();
        if key.is_empty() {
            i += 1;
            continue;
        }
        let mut value = unquote_yaml_scalar(val_raw.trim());
        // Fold indented continuation lines (lists or multi-line scalars) into a concise summary.
        let mut extras: Vec<String> = Vec::new();
        let mut j = i + 1;
        while j < lines.len() {
            let next_raw = lines[j].text;
            let next_trim = next_raw.trim();
            if next_trim.is_empty() {
                j += 1;
                continue;
            }
            if !next_raw.starts_with(' ') && !next_raw.starts_with('\t') {
                break;
            }
            if !next_trim.starts_with('#') {
                let item = next_trim
                    .strip_prefix("- ")
                    .map(str::trim)
                    .unwrap_or(next_trim);
                if !item.is_empty() {
                    extras.push(unquote_yaml_scalar(item));
                }
            }
            j += 1;
        }
        if !extras.is_empty() {
            if value.is_empty() || matches!(value.as_str(), "|" | ">" | "|-" | ">-" | "|+" | ">+") {
                value = extras.join(", ");
            } else {
                value.push(' ');
                value.push_str(&extras.join(", "));
            }
        }
        entries.push(MarkdownFrontMatterEntry {
            key: key.to_owned(),
            value,
        });
        i = j;
    }
    entries
}

fn unquote_yaml_scalar(raw: &str) -> String {
    if raw.len() >= 2
        && ((raw.starts_with('"') && raw.ends_with('"'))
            || (raw.starts_with('\'') && raw.ends_with('\'')))
    {
        raw[1..raw.len() - 1].to_owned()
    } else {
        raw.to_owned()
    }
}

#[derive(Clone, Copy)]
struct FenceState {
    marker: u8,
    len: usize,
    quoted: bool,
}

fn strip_quote_prefix(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && i < 3 && bytes[i] == b' ' {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'>' {
        return None;
    }
    i += 1;
    if i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    Some(&line[i..])
}

fn fence_run(line: &str) -> Option<(u8, usize, &str)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && i < 3 && bytes[i] == b' ' {
        i += 1;
    }
    if i >= bytes.len() || !matches!(bytes[i], b'`' | b'~') {
        return None;
    }
    let marker = bytes[i];
    let start = i;
    while i < bytes.len() && bytes[i] == marker {
        i += 1;
    }
    let len = i - start;
    if len < 3 {
        return None;
    }
    Some((marker, len, &line[i..]))
}

fn update_fence(state: &mut Option<FenceState>, line: &str) -> bool {
    let (quoted, body) = match strip_quote_prefix(line) {
        Some(rest) => (true, rest),
        None => (false, line),
    };
    if let Some(active) = *state {
        if active.quoted && !quoted {
            // Left the enclosing blockquote, so the quoted fence ended.
            *state = None;
        } else {
            if let Some((marker, len, rest)) = fence_run(body) {
                if marker == active.marker
                    && len >= active.len
                    && rest.bytes().all(|b| matches!(b, b' ' | b'\t'))
                {
                    *state = None;
                    return true;
                }
            }
            return true;
        }
    }
    if let Some((marker, len, rest)) = fence_run(body) {
        if marker == b'`' && rest.as_bytes().contains(&b'`') {
            return false;
        }
        *state = Some(FenceState {
            marker,
            len,
            quoted,
        });
        return true;
    }
    false
}

fn parse_alert_marker(line: &str) -> Option<&'static str> {
    let rest = strip_quote_prefix(line)?;
    let trimmed = rest.trim_matches(|c| matches!(c, ' ' | '\t'));
    if !trimmed.starts_with("[!") || !trimmed.ends_with(']') {
        return None;
    }
    let tag = &trimmed[2..trimmed.len() - 1];
    if tag.eq_ignore_ascii_case("NOTE") {
        Some("note")
    } else if tag.eq_ignore_ascii_case("TIP") {
        Some("tip")
    } else if tag.eq_ignore_ascii_case("IMPORTANT") {
        Some("important")
    } else if tag.eq_ignore_ascii_case("WARNING") {
        Some("warning")
    } else if tag.eq_ignore_ascii_case("CAUTION") {
        Some("caution")
    } else {
        None
    }
}

fn is_lazy_continuation_breaker(line: &str) -> bool {
    let trimmed = line.trim_start_matches(' ');
    let indent = line.len() - trimmed.len();
    if trimmed.is_empty() || indent >= 4 {
        return true;
    }
    if trimmed.starts_with('#') || trimmed.starts_with('>') {
        return true;
    }
    if fence_run(line).is_some() {
        return true;
    }
    // Thematic break or list marker ends a lazy blockquote continuation.
    if (trimmed.starts_with("---") || trimmed.starts_with("***") || trimmed.starts_with("___"))
        && trimmed
            .bytes()
            .all(|b| matches!(b, b'-' | b'*' | b'_' | b' ' | b'\t'))
    {
        return true;
    }
    if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ") {
        return true;
    }
    false
}

/// Scans `request.source` for closed leading YAML Front Matter and GitHub Alerts.
pub fn markdown_native_blocks(
    request: MarkdownNativeBlocksRequest,
) -> MarkdownNativeBlocksResponse {
    let source = request.source.as_str();
    let front_matter = if request.window_start == 0 {
        parse_leading_front_matter(source)
    } else {
        None
    };
    let scan_from = match &front_matter {
        Some(fm) => fm.end,
        None if request.window_start == 0 && source.starts_with(UTF8_BOM) => UTF8_BOM.len(),
        None => 0,
    };

    let lines = split_lines(source, scan_from);
    let mut alerts = Vec::new();
    let mut fence: Option<FenceState> = None;
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        if update_fence(&mut fence, line.text) {
            i += 1;
            continue;
        }
        // Only start an alert at the beginning of a blockquote (previous line was not a quote).
        let prev_quoted = i > 0 && strip_quote_prefix(lines[i - 1].text).is_some();
        if !prev_quoted {
            if let Some(kind) = parse_alert_marker(line.text) {
                let start = line.start;
                let marker_start = line.start;
                let marker_end = line.next;
                let mut end = line.content_end;
                let mut alert_fence: Option<FenceState> = None;
                let mut j = i + 1;
                while j < lines.len() {
                    let next_line = lines[j];
                    if let Some(quoted_body) = strip_quote_prefix(next_line.text) {
                        update_fence(&mut alert_fence, next_line.text);
                        let _ = quoted_body;
                        end = next_line.content_end;
                        j += 1;
                    } else if alert_fence.is_none()
                        && !next_line.text.trim().is_empty()
                        && !is_lazy_continuation_breaker(next_line.text)
                    {
                        // Lazy paragraph continuation line belongs to the blockquote.
                        end = next_line.content_end;
                        j += 1;
                    } else {
                        break;
                    }
                }
                alerts.push(MarkdownAlert {
                    kind: kind.to_owned(),
                    start,
                    end,
                    marker_start,
                    marker_end,
                });
                i = j;
                continue;
            }
        }
        i += 1;
    }

    MarkdownNativeBlocksResponse {
        front_matter,
        alerts,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        markdown_native_blocks, MarkdownNativeBlocksRequest, MarkdownNativeBlocksResponse,
    };

    fn scan(source: &str, window_start: usize) -> MarkdownNativeBlocksResponse {
        markdown_native_blocks(MarkdownNativeBlocksRequest {
            source: source.to_owned(),
            window_start,
        })
    }

    #[test]
    fn satisfies_shared_native_blocks_fixture() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/editor/markdown-native-blocks-v1.json"
        ))
        .expect("Markdown native blocks fixture should decode");
        for case in fixture["cases"].as_array().expect("fixture cases") {
            let name = case["name"].as_str().expect("case name");
            let request: MarkdownNativeBlocksRequest =
                serde_json::from_value(case["request"].clone()).expect("case request");
            let actual = serde_json::to_value(markdown_native_blocks(request))
                .expect("response should serialize");
            assert_eq!(actual, case["expected"], "fixture case failed: {name}");
        }
    }

    #[test]
    fn handles_bom_crlf_unclosed_and_body_thematic_break() {
        let bom_doc = "\u{FEFF}---\r\ntitle: \"Guide\"\r\ntags:\r\n  - rust\r\n  - viva\r\n---\r\n# Intro\r\n";
        let res = scan(bom_doc, 0);
        let fm = res.front_matter.expect("BOM + CRLF front matter");
        assert_eq!(fm.start, 0);
        assert_eq!(&bom_doc[fm.end..], "# Intro\r\n");
        assert_eq!(fm.entries.len(), 2);
        assert_eq!(fm.entries[0].key, "title");
        assert_eq!(fm.entries[0].value, "Guide");
        assert_eq!(fm.entries[1].key, "tags");
        assert_eq!(fm.entries[1].value, "rust, viva");

        let unclosed = "---\ntitle: Draft\n# Not closed\n";
        assert!(scan(unclosed, 0).front_matter.is_none());

        let hr_only = "# Heading\n\n---\n\ntitle: Not front matter\n---\n";
        assert!(scan(hr_only, 0).front_matter.is_none());

        let mid_window = "---\ntitle: Window chunk\n---\n";
        assert!(scan(mid_window, 1024).front_matter.is_none());
    }

    #[test]
    fn recognizes_five_alerts_and_ignores_plain_quotes_and_fences() {
        let doc = concat!(
            "> [!NOTE]\n> Remember this.\n\n",
            "> [!tip]\n> Helpful hint.\n\n",
            "> [!IMPORTANT]\n> Key detail.\n\n",
            "> [!WARNING]\n> Watch out.\n\n",
            "> [!CAUTION]\n> Dangerous.\n\n",
            "> Plain quote\n> [!NOTE]\n> Not at start of quote.\n\n",
            "> [!NOTE] inline text disqualifies\n\n",
            "```md\n> [!WARNING]\n> Inside code fence\n```\n",
        );
        let res = scan(doc, 0);
        let kinds: Vec<&str> = res.alerts.iter().map(|a| a.kind.as_str()).collect();
        assert_eq!(kinds, vec!["note", "tip", "important", "warning", "caution"]);
        assert_eq!(
            &doc[res.alerts[0].marker_start..res.alerts[0].marker_end],
            "> [!NOTE]\n"
        );
        assert_eq!(
            &doc[res.alerts[0].start..res.alerts[0].end],
            "> [!NOTE]\n> Remember this."
        );
    }
}
