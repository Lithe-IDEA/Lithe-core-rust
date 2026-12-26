//! Selection-scoped line comparison and restore planning
//! (`diff.compareSelection`).
//!
//! Hosts own reading both texts and applying any returned byte-range edit; Core
//! splits lines strictly on `\n` (keeping lone `\r` inside line content so byte
//! spans match rope-based editors exactly), reuses [`ComparisonBuilder`] for
//! patience diffing, similarity pairing, and UTF-16 inline highlights, filters
//! the result to the requested 1-based new-side line range, and plans a
//! minimal local-EOL restore edit.

use std::collections::HashSet;

use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use similar::{capture_diff_slices, Algorithm, DiffOp};

use crate::{ComparisonBuilder, TextDiffLine, TextDiffLineKind, TextDiffRow, MAX_TEXT_BYTES};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
/// Two complete texts owned by the caller plus a 1-based inclusive line range
/// in `new_text`.
pub struct CompareSelectionRequest {
    /// Baseline side, for example an older Local History snapshot.
    pub old_text: String,
    /// Compared side, for example the current editor buffer.
    pub new_text: String,
    /// First selected line in `new_text` (1-based, inclusive).
    pub start_line: usize,
    /// Last selected line in `new_text` (1-based, inclusive, `>= start_line`).
    pub end_line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// One UTF-8 byte-range replacement against `new_text`.
pub struct SelectionTextEdit {
    /// Inclusive start byte offset in `new_text`.
    pub start_byte: usize,
    /// Exclusive end byte offset in `new_text`.
    pub end_byte: usize,
    /// Replacement text encoded with the selected local line ending.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// Plan for restoring the effective selection range back to `old_text`.
pub struct SelectionRestorePlan {
    /// Whether the requested selection maps to a valid range in `new_text`.
    pub valid: bool,
    /// Whether applying the restore would change `new_text`.
    pub changed: bool,
    /// Effective 1-based inclusive start line in `new_text` (0 when invalid).
    pub start_line: usize,
    /// Effective 1-based inclusive end line in `new_text` (0 when invalid).
    pub end_line: usize,
    /// Minimal byte-range edit when `changed` is `true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit: Option<SelectionTextEdit>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// Filtered comparison for a selection together with its restore edit plan.
pub struct CompareSelectionResponse {
    /// Filtered side-by-side rows preserving original 1-based line numbers.
    pub rows: Vec<TextDiffRow>,
    /// Filtered unified lines preserving original 1-based line numbers.
    pub lines: Vec<TextDiffLine>,
    /// Logical line count of `old_text` under LF-only splitting.
    pub old_line_count: usize,
    /// Logical line count of `new_text` under LF-only splitting.
    pub new_line_count: usize,
    /// Number of kept added lines.
    pub additions: usize,
    /// Number of kept removed lines.
    pub deletions: usize,
    /// Restore edit plan for the effective selection range.
    pub restore: SelectionRestorePlan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LineSpan {
    content_start: usize,
    content_end: usize,
    after_newline: usize,
    has_newline: bool,
    is_crlf: bool,
}

impl LineSpan {
    fn content(self, text: &str) -> &str {
        &text[self.content_start..self.content_end]
    }
}

/// Command adapter for `diff.compareSelection`.
pub fn compare_selection_command(payload: Value) -> Result<Value, CoreError> {
    let request: CompareSelectionRequest = serde_json::from_value(payload).map_err(|error| {
        CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid selection comparison request",
        )
        .with_details(error.to_string())
    })?;
    let response = compare_selection(&request)?;
    Ok(serde_json::to_value(response).expect("selection comparison should encode"))
}

/// Compares two texts and projects the diff and restore plan onto a 1-based
/// inclusive line selection in `new_text`.
///
/// Lines are split strictly at `\n`; a `\r` immediately preceding `\n` is part
/// of the CRLF terminator, while lone `\r` bytes stay inside line content so
/// line indexes and byte spans match rope-based editors. Errors with
/// `invalid_request` when either text exceeds `MAX_TEXT_BYTES` or the line
/// range is not 1-based with `endLine >= startLine`.
pub fn compare_selection(
    request: &CompareSelectionRequest,
) -> Result<CompareSelectionResponse, CoreError> {
    if request.old_text.len() > MAX_TEXT_BYTES || request.new_text.len() > MAX_TEXT_BYTES {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Text is too large to compare",
        ));
    }
    if request.start_line == 0 || request.end_line < request.start_line {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Selection line range must be 1-based with endLine >= startLine",
        ));
    }

    let old_spans = split_lf_spans(&request.old_text);
    let new_spans = split_lf_spans(&request.new_text);
    let old_line_count = old_spans.len();
    let new_line_count = new_spans.len();

    if new_spans.is_empty()
        || request.start_line > new_line_count
        || request.end_line > new_line_count
    {
        return Ok(CompareSelectionResponse {
            rows: Vec::new(),
            lines: Vec::new(),
            old_line_count,
            new_line_count,
            additions: 0,
            deletions: 0,
            restore: invalid_restore_plan(),
        });
    }

    let old: Vec<&str> = old_spans
        .iter()
        .map(|span| span.content(&request.old_text))
        .collect();
    let new: Vec<&str> = new_spans
        .iter()
        .map(|span| span.content(&request.new_text))
        .collect();

    let builder = build_comparison(&old, &new);

    let start_line = request.start_line;
    let end_line = request.end_line;
    let mut kept_lines = Vec::new();
    let mut kept_old = HashSet::new();
    let mut kept_new = HashSet::new();
    let mut restore_lines = Vec::new();
    let mut expected_current_lines = Vec::new();
    let mut additions = 0usize;
    let mut deletions = 0usize;
    let mut effective_start = start_line;
    let mut effective_end = end_line;
    let mut last_context_new = 0usize;

    let mut index = 0usize;
    while index < builder.lines.len() {
        let line = &builder.lines[index];
        if line.kind == TextDiffLineKind::Context {
            let old_line = line.old_line.expect("context line has old_line");
            let new_line = line.new_line.expect("context line has new_line");
            last_context_new = new_line;
            if new_line >= start_line && new_line <= end_line {
                kept_old.insert(old_line);
                kept_new.insert(new_line);
                kept_lines.push(line.clone());
                restore_lines.push(line.content.as_str());
                expected_current_lines.push(line.content.as_str());
            }
            index += 1;
            continue;
        }

        // Group one contiguous changed block: ComparisonBuilder emits every
        // Removed line of a block before its Added lines.
        let block_start = index;
        let mut removed_end = index;
        while removed_end < builder.lines.len()
            && builder.lines[removed_end].kind == TextDiffLineKind::Removed
        {
            removed_end += 1;
        }
        let mut added_end = removed_end;
        while added_end < builder.lines.len()
            && builder.lines[added_end].kind == TextDiffLineKind::Added
        {
            added_end += 1;
        }
        let removed = &builder.lines[block_start..removed_end];
        let added = &builder.lines[removed_end..added_end];
        index = added_end;

        let prev_new = last_context_new;
        let next_new = builder
            .lines
            .get(index)
            .and_then(|next| next.new_line)
            .unwrap_or(new_line_count + 1);

        match (!removed.is_empty(), !added.is_empty()) {
            (false, true) => {
                // Pure additions are filtered line by line.
                for item in added {
                    let new_line = item.new_line.expect("added line has new_line");
                    if new_line >= start_line && new_line <= end_line {
                        kept_new.insert(new_line);
                        kept_lines.push(item.clone());
                        expected_current_lines.push(item.content.as_str());
                        additions += 1;
                    }
                }
            }
            (true, true) => {
                // Replacement blocks stay atomic when any added line overlaps the selection.
                let overlaps = added.iter().any(|item| {
                    let new_line = item.new_line.expect("added line has new_line");
                    new_line >= start_line && new_line <= end_line
                });
                if overlaps {
                    let first_added = added[0].new_line.expect("added line has new_line");
                    let last_added = added[added.len() - 1]
                        .new_line
                        .expect("added line has new_line");
                    effective_start = effective_start.min(first_added);
                    effective_end = effective_end.max(last_added);
                    for item in removed {
                        let old_line = item.old_line.expect("removed line has old_line");
                        kept_old.insert(old_line);
                        kept_lines.push(item.clone());
                        restore_lines.push(item.content.as_str());
                        deletions += 1;
                    }
                    for item in added {
                        let new_line = item.new_line.expect("added line has new_line");
                        kept_new.insert(new_line);
                        kept_lines.push(item.clone());
                        expected_current_lines.push(item.content.as_str());
                        additions += 1;
                    }
                }
            }
            (true, false) => {
                // Pure removals stay when both surrounding anchors lie within the selection.
                let after_start = prev_new >= start_line || (start_line == 1 && prev_new == 0);
                let before_end = next_new <= end_line
                    || (end_line == new_line_count && next_new == new_line_count + 1);
                if after_start && before_end {
                    for item in removed {
                        let old_line = item.old_line.expect("removed line has old_line");
                        kept_old.insert(old_line);
                        kept_lines.push(item.clone());
                        restore_lines.push(item.content.as_str());
                        deletions += 1;
                    }
                }
            }
            (false, false) => {}
        }
    }

    let rows: Vec<TextDiffRow> = builder
        .rows
        .into_iter()
        .filter(|row| {
            row.old_line.is_some_and(|line| kept_old.contains(&line))
                || row.new_line.is_some_and(|line| kept_new.contains(&line))
        })
        .collect();

    let has_changes = additions > 0 || deletions > 0;
    let restore = plan_restore(
        &request.new_text,
        &new_spans,
        effective_start,
        effective_end,
        &expected_current_lines,
        &restore_lines,
        has_changes,
    );

    Ok(CompareSelectionResponse {
        rows,
        lines: kept_lines,
        old_line_count,
        new_line_count,
        additions,
        deletions,
        restore,
    })
}

fn build_comparison(old: &[&str], new: &[&str]) -> ComparisonBuilder {
    let mut builder = ComparisonBuilder::default();
    for operation in capture_diff_slices(Algorithm::Patience, old, new) {
        match operation {
            DiffOp::Equal {
                old_index,
                new_index,
                len,
            } => {
                builder.flush(old, new);
                for offset in 0..len {
                    builder.context(
                        old_index + offset,
                        new_index + offset,
                        old[old_index + offset],
                    );
                }
            }
            DiffOp::Delete {
                old_index, old_len, ..
            } => builder.removed.extend(old_index..old_index + old_len),
            DiffOp::Insert {
                new_index, new_len, ..
            } => builder.added.extend(new_index..new_index + new_len),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                builder.removed.extend(old_index..old_index + old_len);
                builder.added.extend(new_index..new_index + new_len);
            }
        }
    }
    builder.flush(old, new);
    builder
}

/// Splits text strictly at `\n`. A `\r` immediately before `\n` belongs to the
/// CRLF terminator; lone `\r` bytes stay inside line content. One trailing `\n`
/// finishes the last line without adding an empty line.
fn split_lf_spans(text: &str) -> Vec<LineSpan> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut start = 0usize;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte != b'\n' {
            continue;
        }
        let is_crlf = index > start && bytes[index - 1] == b'\r';
        let content_end = if is_crlf { index - 1 } else { index };
        spans.push(LineSpan {
            content_start: start,
            content_end,
            after_newline: index + 1,
            has_newline: true,
            is_crlf,
        });
        start = index + 1;
    }
    if start < bytes.len() {
        spans.push(LineSpan {
            content_start: start,
            content_end: bytes.len(),
            after_newline: bytes.len(),
            has_newline: false,
            is_crlf: false,
        });
    }
    spans
}

fn invalid_restore_plan() -> SelectionRestorePlan {
    SelectionRestorePlan {
        valid: false,
        changed: false,
        start_line: 0,
        end_line: 0,
        edit: None,
    }
}

fn plan_restore(
    new_text: &str,
    new_spans: &[LineSpan],
    effective_start: usize,
    effective_end: usize,
    expected_current_lines: &[&str],
    restore_lines: &[&str],
    has_changes: bool,
) -> SelectionRestorePlan {
    if effective_start == 0
        || effective_end < effective_start
        || effective_end > new_spans.len()
        || effective_end - effective_start + 1 != expected_current_lines.len()
    {
        return invalid_restore_plan();
    }

    for (offset, expected) in expected_current_lines.iter().enumerate() {
        if new_spans[effective_start - 1 + offset].content(new_text) != *expected {
            return invalid_restore_plan();
        }
    }

    if !has_changes {
        return SelectionRestorePlan {
            valid: true,
            changed: false,
            start_line: effective_start,
            end_line: effective_end,
            edit: None,
        };
    }

    let first = new_spans[effective_start - 1];
    let last = new_spans[effective_end - 1];

    if !restore_lines.is_empty() {
        let eol = choose_eol(new_spans, effective_start, effective_end);
        let start_byte = first.content_start;
        let end_byte = last.content_end;
        let text = restore_lines.join(eol);
        let changed = &new_text[start_byte..end_byte] != text.as_str();
        let edit = changed.then_some(SelectionTextEdit {
            start_byte,
            end_byte,
            text,
        });
        return SelectionRestorePlan {
            valid: true,
            changed,
            start_line: effective_start,
            end_line: effective_end,
            edit,
        };
    }

    // Pure deletion of added lines.
    let (start_byte, end_byte) = if last.has_newline {
        (first.content_start, last.after_newline)
    } else if effective_start > 1 {
        let prev = new_spans[effective_start - 2];
        (prev.content_end, last.content_end)
    } else {
        (0, last.content_end)
    };
    let changed = start_byte < end_byte;
    let edit = changed.then(|| SelectionTextEdit {
        start_byte,
        end_byte,
        text: String::new(),
    });
    SelectionRestorePlan {
        valid: true,
        changed,
        start_line: effective_start,
        end_line: effective_end,
        edit,
    }
}

fn choose_eol(spans: &[LineSpan], effective_start: usize, effective_end: usize) -> &'static str {
    let (range_crlf, range_lf) = count_eols(&spans[effective_start - 1..effective_end]);
    if range_crlf > range_lf {
        return "\r\n";
    }
    if range_lf > 0 {
        return "\n";
    }
    if effective_start > 1 {
        let prev = spans[effective_start - 2];
        if prev.has_newline {
            return if prev.is_crlf { "\r\n" } else { "\n" };
        }
    }
    "\n"
}

fn count_eols(spans: &[LineSpan]) -> (usize, usize) {
    let mut crlf = 0usize;
    let mut lf = 0usize;
    for span in spans {
        if span.has_newline {
            if span.is_crlf {
                crlf += 1;
            } else {
                lf += 1;
            }
        }
    }
    (crlf, lf)
}
