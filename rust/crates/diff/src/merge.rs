//! Three-way merge layout for a conflicted text (`diff.mergeLayout`).
//!
//! The host supplies the two sides of a merge, the common ancestor when it has
//! one, and the current result: the working file in which the VCS left its
//! conflict markers. Core parses the marker blocks, aligns each side's
//! complete text with the result so the host can scroll the three panes in step
//! and join corresponding ranges, marks what each side changed against the
//! ancestor down to words, and offers an automatic resolution for every block
//! whose two sides do not really collide.
//!
//! Lines are split at `\n`; a `\r` before it belongs to the terminator, and the
//! text after the last `\n` is a line even when it is empty, so line `n` is the
//! same line an editor shows as line `n`. Line ranges are zero-based and
//! half-open; byte ranges index the UTF-8 result.

use crate::{inline_changes, pair_lines, ColumnRanges, MAX_TEXT_BYTES};
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use similar::{capture_diff_slices, Algorithm, DiffOp};

/// Length of every conflict marker Git writes with the default `conflict-marker-size`.
const MARKER_SIZE: usize = 7;

/// Largest combined size of a block's three texts for which a word-level
/// resolution is attempted; larger blocks still resolve when one side kept the
/// ancestor or both sides agree.
const MAX_WORD_MERGE_BYTES: usize = 64 * 1024;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
/// The texts of one conflicted file, all owned by the caller.
pub struct MergeLayoutRequest {
    /// Complete text of the current side (Git's stage 2).
    pub ours: String,
    /// Complete text of the incoming side (Git's stage 3).
    pub theirs: String,
    /// Complete text of the common ancestor (Git's stage 1); absent when both
    /// sides added the file.
    #[serde(default)]
    pub base: Option<String>,
    /// Current result with conflict markers, usually the editor buffer.
    pub result: String,
    /// Compares lines and blocks with all whitespace removed.
    #[serde(default)]
    pub ignore_whitespace: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// One range of the result, by lines and by UTF-8 bytes.
pub struct MergeRange {
    /// Zero-based half-open line range.
    pub lines: [usize; 2],
    /// Half-open byte range; a section's range includes its line terminators.
    pub bytes: [usize; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// Why a block can be resolved without the user choosing a side.
pub enum MergeResolutionKind {
    /// Both sides hold the same text.
    Identical,
    /// The sides differ in whitespace only, which the request ignores.
    Whitespace,
    /// One side kept the ancestor, so the other side's change applies.
    OneSided,
    /// The sides changed different words of the ancestor.
    Words,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// Text that replaces a whole block, markers included.
pub struct MergeResolution {
    /// Replacement for the block's `whole` byte range.
    pub text: String,
    /// Why the resolution is safe.
    pub kind: MergeResolutionKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// One conflict block of the result.
pub struct MergeBlock {
    /// The block from its opening marker line through its closing marker line.
    pub whole: MergeRange,
    /// Lines between the opening marker and the ancestor or separator marker.
    pub ours: MergeRange,
    /// Lines of a diff3 ancestor section, when the block has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<MergeRange>,
    /// Lines between the separator and the closing marker.
    pub theirs: MergeRange,
    /// Label after the opening marker, such as `HEAD`.
    pub ours_label: String,
    /// Label after the closing marker, such as a branch name.
    pub theirs_label: String,
    /// Clean ancestor text for this block (from diff3 or aligned stage-1 base),
    /// absent when no ancestor is available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_text: Option<String>,
    /// Automatic resolution, absent when the sides really collide.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<MergeResolution>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// A range of one side and the range of the result it corresponds to.
pub struct MergeFragment {
    /// Lines of the side's complete text.
    pub side: [usize; 2],
    /// Lines of the result.
    pub result: [usize; 2],
    /// Index of the conflict block the fragment shows; absent for a change the
    /// result already took from the other side.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// How a run of a side's lines differs from the ancestor.
pub enum MergeChangeKind {
    /// Lines the side added.
    Added,
    /// Lines the side changed.
    Modified,
    /// Ancestor lines the side removed; the range is empty and marks where.
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// A run of a side's lines that differs from the ancestor.
pub struct MergeChange {
    /// Lines of the side's complete text.
    pub lines: [usize; 2],
    /// How they differ.
    pub kind: MergeChangeKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// A stretch of one line that differs word by word.
pub struct MergeWord {
    /// Line of the side's complete text.
    pub line: usize,
    /// Half-open UTF-16 columns.
    pub columns: [usize; 2],
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// How one side's complete text lines up with the result and the ancestor.
pub struct MergeSide {
    /// Logical line count of the side.
    pub line_count: usize,
    /// Ranges that differ from the result, ascending in both coordinates.
    pub fragments: Vec<MergeFragment>,
    /// Runs that differ from the ancestor, ascending.
    pub changes: Vec<MergeChange>,
    /// Changed words: against the ancestor, or against the other side inside a
    /// block without an ancestor.
    pub words: Vec<MergeWord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// Complete layout of a conflicted text.
pub struct MergeLayoutResponse {
    /// Conflict blocks of the result in order.
    pub blocks: Vec<MergeBlock>,
    /// Logical line count of the result.
    pub result_line_count: usize,
    /// The current side.
    pub ours: MergeSide,
    /// The incoming side.
    pub theirs: MergeSide,
}

/// Command adapter for `diff.mergeLayout`.
pub fn merge_layout_command(payload: Value) -> Result<Value, CoreError> {
    let request: MergeLayoutRequest = serde_json::from_value(payload).map_err(|error| {
        CoreError::new(ErrorCode::InvalidRequest, "Invalid merge layout request")
            .with_details(error.to_string())
    })?;
    let response = merge_layout(&request)?;
    Ok(serde_json::to_value(response).expect("merge layout should encode"))
}

/// Lays out a conflicted text; errors with `invalid_request` when a text
/// exceeds the comparison size bound.
pub fn merge_layout(request: &MergeLayoutRequest) -> Result<MergeLayoutResponse, CoreError> {
    let sizes = [
        request.ours.len(),
        request.theirs.len(),
        request.result.len(),
        request.base.as_ref().map_or(0, String::len),
    ];
    if sizes.iter().any(|size| *size > MAX_TEXT_BYTES) {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Text is too large to merge",
        ));
    }
    let ws = request.ignore_whitespace;
    let result = Lines::new(&request.result);
    let ours = Lines::new(&request.ours);
    let theirs = Lines::new(&request.theirs);
    let base = request.base.as_deref().map(Lines::new);
    let mut blocks = parse_blocks(&result, &request.ours, &request.theirs);
    let mut ours_side = side_layout(&result, &blocks, &ours, Section::Ours, ws);
    let mut theirs_side = side_layout(&result, &blocks, &theirs, Section::Theirs, ws);
    // How each side changed the ancestor, computed once for every block.
    let ancestry = base.as_ref().map(|base| {
        let ours_ops = line_diff(base, &ours, ws);
        let theirs_ops = line_diff(base, &theirs, ws);
        (ours_side.changes, ours_side.words) = base_changes(base, &ours, &ours_ops);
        (theirs_side.changes, theirs_side.words) = base_changes(base, &theirs, &theirs_ops);
        (base, ours_ops, theirs_ops)
    });
    for (index, block) in blocks.iter_mut().enumerate() {
        let ours_span = block_span(&ours_side.fragments, index);
        let theirs_span = block_span(&theirs_side.fragments, index);
        let base_text = match (block.base, &ancestry, ours_span, theirs_span) {
            (Some(section), ..) => Some(&request.result[section.bytes[0]..section.bytes[1]]),
            (None, Some((base, ours_ops, theirs_ops)), Some(ours_span), Some(theirs_span)) => {
                // Only when both sides map unambiguously to the same ancestor lines.
                match (
                    map_to_base_exact(base, ours_ops, ours_span),
                    map_to_base_exact(base, theirs_ops, theirs_span),
                ) {
                    (Some(from_ours), Some(from_theirs)) if from_ours == from_theirs => {
                        let range = base.range(from_ours);
                        Some(&base.text[range.bytes[0]..range.bytes[1]])
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        let ours_text = &request.result[block.ours.bytes[0]..block.ours.bytes[1]];
        let theirs_text = &request.result[block.theirs.bytes[0]..block.theirs.bytes[1]];
        let real_ours = exact_side_text(ours_text, &ours, ours_span);
        let real_theirs = exact_side_text(theirs_text, &theirs, theirs_span);
        let at_eof = block.whole.bytes[1] == request.result.len();
        let real_base = base_text.map(|text| {
            if block.base.is_some() && at_eof {
                if let Some((base, _, _)) = &ancestry {
                    if !base.text.ends_with('\n') && text.ends_with('\n') {
                        let trimmed = strip_one_newline(text);
                        if base.text.ends_with(trimmed) {
                            return trimmed;
                        }
                    }
                }
            }
            text
        });
        block.base_text = real_base.map(str::to_string);
        block.resolution = resolve(real_ours, real_theirs, real_base, ws)
            .filter(|res| at_eof || res.text.is_empty() || res.text.ends_with('\n'));
        if base.is_none() {
            if let (Some(ours_span), Some(theirs_span)) = (ours_span, theirs_span) {
                let (left, right) = block_words(&ours, ours_span, &theirs, theirs_span);
                ours_side.words.extend(left);
                theirs_side.words.extend(right);
            }
        }
    }
    ours_side
        .words
        .sort_by_key(|word| (word.line, word.columns[0]));
    theirs_side
        .words
        .sort_by_key(|word| (word.line, word.columns[0]));
    Ok(MergeLayoutResponse {
        blocks,
        result_line_count: result.len(),
        ours: ours_side,
        theirs: theirs_side,
    })
}

/// A text's lines without terminators and the byte offset each line starts at.
struct Lines<'a> {
    text: &'a str,
    lines: Vec<&'a str>,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    fn new(text: &'a str) -> Self {
        let mut lines = Vec::new();
        let mut starts = vec![0];
        for (index, byte) in text.bytes().enumerate() {
            if byte == b'\n' {
                let start = *starts.last().expect("a start per line");
                lines.push(text[start..index].trim_end_matches('\r'));
                starts.push(index + 1);
            }
        }
        let start = *starts.last().expect("a start per line");
        lines.push(&text[start..]);
        Lines {
            text,
            lines,
            starts,
        }
    }

    fn len(&self) -> usize {
        self.lines.len()
    }

    /// Byte offset of the start of `line`, or the text's end past the last line.
    fn start(&self, line: usize) -> usize {
        self.starts.get(line).copied().unwrap_or(self.text.len())
    }

    fn range(&self, lines: [usize; 2]) -> MergeRange {
        MergeRange {
            lines,
            bytes: [self.start(lines[0]), self.start(lines[1])],
        }
    }
}

fn marker(line: &str, symbol: char) -> Option<&str> {
    let rest = line.strip_prefix(&symbol.to_string().repeat(MARKER_SIZE))?;
    if rest.is_empty() {
        return Some("");
    }
    rest.strip_prefix(' ')
}

/// Parses complete marker blocks; an opening marker without a well-formed
/// remainder is skipped and parsing resumes on the next line.
/// Parses standard and diff3 conflict marker blocks from `result`. When a
/// block contains multiple `=======` lines (e.g. a Markdown setext underline
/// inside one side), the full `ours` and `theirs` texts disambiguate which
/// line is the real divider; blocks that remain ambiguous are skipped.
fn parse_blocks(result: &Lines, ours_full: &str, theirs_full: &str) -> Vec<MergeBlock> {
    let lines = &result.lines;
    let mut blocks = Vec::new();
    let mut index = 0;
    let divider = "=".repeat(MARKER_SIZE);
    'outer: while index < lines.len() {
        let Some(ours_label) = marker(lines[index], '<') else {
            index += 1;
            continue;
        };
        let open = index;
        let mut base_candidates = Vec::new();
        let mut sep_candidates = Vec::new();
        let mut cursor = open + 1;
        while cursor < lines.len() {
            let line = lines[cursor];
            if marker(line, '<').is_some() {
                index = open + 1;
                continue 'outer;
            }
            if marker(line, '|').is_some() {
                base_candidates.push(cursor);
            } else if line == divider {
                sep_candidates.push(cursor);
            } else if let Some(theirs_label) = marker(line, '>') {
                if sep_candidates.is_empty() {
                    break;
                }
                let chosen = choose_block_split(
                    result,
                    open,
                    cursor,
                    &base_candidates,
                    &sep_candidates,
                    ours_full,
                    theirs_full,
                );
                if let Some((base_start, separator)) = chosen {
                    let ours_end = base_start.unwrap_or(separator);
                    blocks.push(MergeBlock {
                        whole: result.range([open, cursor + 1]),
                        ours: result.range([open + 1, ours_end]),
                        base: base_start.map(|start| result.range([start + 1, separator])),
                        theirs: result.range([separator + 1, cursor]),
                        ours_label: ours_label.to_string(),
                        theirs_label: theirs_label.to_string(),
                        base_text: None,
                        resolution: None,
                    });
                    index = cursor + 1;
                    continue 'outer;
                }
                break;
            }
            cursor += 1;
        }
        index = open + 1;
    }
    blocks
}

fn choose_block_split(
    result: &Lines,
    open: usize,
    close: usize,
    base_candidates: &[usize],
    sep_candidates: &[usize],
    ours_full: &str,
    theirs_full: &str,
) -> Option<(Option<usize>, usize)> {
    if sep_candidates.len() == 1 && base_candidates.len() <= 1 {
        let sep = sep_candidates[0];
        let base = base_candidates.first().copied();
        if base.is_none_or(|b| b < sep) {
            return Some((base, sep));
        }
        return None;
    }
    if ours_full.is_empty() && theirs_full.is_empty() {
        return None;
    }
    let mut matched = None;
    let base_options: Vec<Option<usize>> = std::iter::once(None)
        .chain(base_candidates.iter().copied().map(Some))
        .collect();
    for &sep in sep_candidates {
        for &base in &base_options {
            if base.is_some_and(|b| b >= sep) {
                continue;
            }
            let ours_end = base.unwrap_or(sep);
            let o = result.range([open + 1, ours_end]);
            let t = result.range([sep + 1, close]);
            let ours_slice = &result.text[o.bytes[0]..o.bytes[1]];
            let theirs_slice = &result.text[t.bytes[0]..t.bytes[1]];
            let ours_ok = ours_full.contains(ours_slice)
                || (!ours_full.ends_with('\n')
                    && ours_full.contains(strip_one_newline(ours_slice)));
            let theirs_ok = theirs_full.contains(theirs_slice)
                || (!theirs_full.ends_with('\n')
                    && theirs_full.contains(strip_one_newline(theirs_slice)));
            if ours_ok && theirs_ok {
                if matched.is_some() {
                    return None;
                }
                matched = Some((base, sep));
            }
        }
    }
    matched
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Ours,
    Theirs,
}

/// Where a projection line of the result came from.
#[derive(Clone, Copy)]
enum Origin {
    Result(usize),
    Block(usize),
}

fn key(line: &str, ignore_whitespace: bool) -> String {
    if ignore_whitespace {
        line.chars().filter(|c| !c.is_whitespace()).collect()
    } else {
        line.to_string()
    }
}

fn keys(lines: &[&str], ignore_whitespace: bool) -> Vec<String> {
    lines
        .iter()
        .map(|line| key(line, ignore_whitespace))
        .collect()
}

fn side_layout(
    result: &Lines,
    blocks: &[MergeBlock],
    side: &Lines,
    section: Section,
    ws: bool,
) -> MergeSide {
    // The result as this side would read it: every block replaced by the side's section.
    let mut projection: Vec<&str> = Vec::with_capacity(result.len());
    let mut origins = Vec::with_capacity(result.len());
    // Projection span of each block's section.
    let mut sections = Vec::with_capacity(blocks.len());
    let mut copy = |lines: [usize; 2], origin: &dyn Fn(usize) -> Origin| {
        for (line, text) in result.lines[lines[0]..lines[1]].iter().enumerate() {
            projection.push(text);
            origins.push(origin(lines[0] + line));
        }
    };
    let mut next = 0;
    let mut dropped = 0;
    for (index, block) in blocks.iter().enumerate() {
        copy([next, block.whole.lines[0]], &Origin::Result);
        let range = match section {
            Section::Ours => block.ours.lines,
            Section::Theirs => block.theirs.lines,
        };
        // Projection length so far: every result line before the block, less
        // the lines earlier blocks dropped.
        let start = block.whole.lines[0] - dropped;
        sections.push([start, start + range[1] - range[0]]);
        dropped += (block.whole.lines[1] - block.whole.lines[0]) - (range[1] - range[0]);
        copy(range, &|_| Origin::Block(index));
        next = block.whole.lines[1];
    }
    copy([next, result.len()], &Origin::Result);
    let projected = keys(&projection, ws);
    let own = keys(&side.lines, ws);
    // Projection fragments: (side span, projection span, block).
    let mut raw: Vec<([usize; 2], [usize; 2], Option<usize>)> = Vec::new();
    // Side position of each projection line and its end.
    let mut at = vec![[0usize; 2]; projection.len()];
    for op in capture_diff_slices(Algorithm::Patience, &projected, &own) {
        let (old_index, old_len, new_index, new_len) = op_ranges(&op);
        for offset in 0..old_len {
            at[old_index + offset] = match op {
                DiffOp::Equal { .. } => [new_index + offset, new_index + offset + 1],
                _ => [new_index, new_index + new_len],
            };
        }
        if !matches!(op, DiffOp::Equal { .. }) {
            raw.push((
                [new_index, new_index + new_len],
                [old_index, old_index + old_len],
                None,
            ));
        }
    }
    for (index, [start, end]) in sections.into_iter().enumerate() {
        let side_span = if start == end {
            // An empty section sits where the next projection line lands.
            let position = at.get(start).map_or(side.len(), |span| span[0]);
            [position, position]
        } else {
            [at[start][0], at[end - 1][1]]
        };
        raw.push((side_span, [start, end], Some(index)));
    }
    raw.sort_by_key(|(side, projection, block)| (projection[0], side[0], block.is_none()));
    let mut merged: Vec<([usize; 2], [usize; 2], Option<usize>)> = Vec::new();
    for (side_span, span, block) in raw {
        if let Some(last) = merged.last_mut() {
            // Touching ranges join, except two different blocks, which stay
            // apart so each keeps its own fragment.
            let distinct_blocks = matches!((last.2, block), (Some(a), Some(b)) if a != b);
            if span[0] <= last.1[1] && !distinct_blocks {
                last.0 = [last.0[0].min(side_span[0]), last.0[1].max(side_span[1])];
                last.1 = [last.1[0].min(span[0]), last.1[1].max(span[1])];
                last.2 = last.2.or(block);
                continue;
            }
        }
        merged.push((side_span, span, block));
    }
    let result_start = |position: usize| match origins.get(position) {
        Some(Origin::Result(line)) => *line,
        Some(Origin::Block(index)) => blocks[*index].whole.lines[0],
        None => result.len(),
    };
    let result_end = |position: usize| {
        if position == 0 {
            return 0;
        }
        match origins.get(position - 1) {
            Some(Origin::Result(line)) => line + 1,
            Some(Origin::Block(index)) => blocks[*index].whole.lines[1],
            None => result.len(),
        }
    };
    let fragments = merged
        .into_iter()
        .map(|(side_span, span, block)| {
            let result_span = match block {
                Some(index) => {
                    let whole = blocks[index].whole.lines;
                    [
                        whole[0].min(result_start(span[0])),
                        whole[1].max(result_end(span[1]).max(whole[0])),
                    ]
                }
                None if span[0] == span[1] => {
                    let line = result_start(span[0]);
                    [line, line]
                }
                None => [result_start(span[0]), result_end(span[1])],
            };
            MergeFragment {
                side: side_span,
                result: result_span,
                block,
            }
        })
        .collect();
    MergeSide {
        line_count: side.len(),
        fragments,
        ..MergeSide::default()
    }
}

fn op_ranges(op: &DiffOp) -> (usize, usize, usize, usize) {
    match *op {
        DiffOp::Equal {
            old_index,
            new_index,
            len,
        } => (old_index, len, new_index, len),
        DiffOp::Delete {
            old_index,
            old_len,
            new_index,
        } => (old_index, old_len, new_index, 0),
        DiffOp::Insert {
            old_index,
            new_index,
            new_len,
        } => (old_index, 0, new_index, new_len),
        DiffOp::Replace {
            old_index,
            old_len,
            new_index,
            new_len,
        } => (old_index, old_len, new_index, new_len),
    }
}

fn line_diff(base: &Lines, side: &Lines, ws: bool) -> Vec<DiffOp> {
    capture_diff_slices(
        Algorithm::Patience,
        &keys(&base.lines, ws),
        &keys(&side.lines, ws),
    )
}

fn base_changes(base: &Lines, side: &Lines, ops: &[DiffOp]) -> (Vec<MergeChange>, Vec<MergeWord>) {
    let mut changes = Vec::new();
    let mut words = Vec::new();
    for op in ops {
        let (old_index, old_len, new_index, new_len) = op_ranges(op);
        match op {
            DiffOp::Equal { .. } => {}
            DiffOp::Delete { .. } => changes.push(MergeChange {
                lines: [new_index, new_index],
                kind: MergeChangeKind::Removed,
            }),
            DiffOp::Insert { .. } => changes.push(MergeChange {
                lines: [new_index, new_index + new_len],
                kind: MergeChangeKind::Added,
            }),
            DiffOp::Replace { .. } => {
                changes.push(MergeChange {
                    lines: [new_index, new_index + new_len],
                    kind: MergeChangeKind::Modified,
                });
                let removed = &base.lines[old_index..old_index + old_len];
                let added = &side.lines[new_index..new_index + new_len];
                for (left, right) in pair_lines(removed, added) {
                    if let (Some(left), Some(right)) = (left, right) {
                        if let Some((_, ranges)) = inline_changes(removed[left], added[right]) {
                            push_words(&mut words, new_index + right, ranges);
                        }
                    }
                }
            }
        }
    }
    (changes, words)
}

fn push_words(words: &mut Vec<MergeWord>, line: usize, ranges: ColumnRanges) {
    words.extend(
        ranges
            .into_iter()
            .map(|columns| MergeWord { line, columns }),
    );
}

fn block_span(fragments: &[MergeFragment], index: usize) -> Option<[usize; 2]> {
    fragments
        .iter()
        .find(|fragment| fragment.block == Some(index))
        .map(|fragment| fragment.side)
}

/// Words that differ between the two sides of a block without an ancestor.
fn block_words(
    ours: &Lines,
    ours_span: [usize; 2],
    theirs: &Lines,
    theirs_span: [usize; 2],
) -> (Vec<MergeWord>, Vec<MergeWord>) {
    let left = &ours.lines[ours_span[0]..ours_span[1]];
    let right = &theirs.lines[theirs_span[0]..theirs_span[1]];
    let mut left_words = Vec::new();
    let mut right_words = Vec::new();
    for (l, r) in pair_lines(left, right) {
        if let (Some(l), Some(r)) = (l, r) {
            if let Some((a, b)) = inline_changes(left[l], right[r]) {
                push_words(&mut left_words, ours_span[0] + l, a);
                push_words(&mut right_words, theirs_span[0] + r, b);
            }
        }
    }
    (left_words, right_words)
}

/// The ancestor lines a span of a side corresponds to, returning `None` if
/// either boundary falls strictly inside an unsplittable non-equal diff op.
fn map_to_base_exact(base: &Lines, ops: &[DiffOp], span: [usize; 2]) -> Option<[usize; 2]> {
    for op in ops {
        let (_, _, new_index, new_len) = op_ranges(op);
        if matches!(op, DiffOp::Equal { .. }) {
            continue;
        }
        let new_end = new_index + new_len;
        if (new_index < span[0] && span[0] < new_end) || (new_index < span[1] && span[1] < new_end)
        {
            return None;
        }
    }
    Some(map_to_base(base, ops, span))
}

/// Removes one trailing `\n` (or `\r\n`).
fn strip_one_newline(text: &str) -> &str {
    text.strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text)
}

/// Reconciles a marker section with the side's full text when Git inserted a
/// synthetic trailing newline before the marker at EOF.
fn exact_side_text<'a>(section: &'a str, side: &Lines<'a>, span: Option<[usize; 2]>) -> &'a str {
    let Some(span) = span else {
        return section;
    };
    if span[1] >= side.len() && !side.text.ends_with('\n') && section.ends_with('\n') {
        let trimmed = strip_one_newline(section);
        let range = side.range(span);
        if &side.text[range.bytes[0]..range.bytes[1]] == trimmed {
            return trimmed;
        }
    }
    section
}

/// The ancestor lines a span of a side corresponds to.
fn map_to_base(base: &Lines, ops: &[DiffOp], span: [usize; 2]) -> [usize; 2] {
    let mut start = None;
    let mut end = 0;
    for op in ops {
        let (old_index, old_len, new_index, new_len) = op_ranges(op);
        let equal = matches!(op, DiffOp::Equal { .. });
        let new_end = new_index + new_len;
        // Lines of this op inside the span, or the span's empty position.
        let overlaps = span[0] < new_end && new_index < span[1]
            || span[0] == span[1] && new_index <= span[0] && span[0] < new_end.max(new_index + 1);
        if !overlaps {
            continue;
        }
        let (first, last) = if equal {
            let first = old_index + span[0].max(new_index) - new_index;
            let last = old_index + span[1].min(new_end) - new_index;
            (first, last.max(first))
        } else {
            (old_index, old_index + old_len)
        };
        start.get_or_insert(first);
        end = end.max(last);
    }
    match start {
        Some(start) => [start, end.max(start)],
        None => {
            let position = base.len().min(span[0]);
            [position, position]
        }
    }
}

fn resolve(ours: &str, theirs: &str, base: Option<&str>, ws: bool) -> Option<MergeResolution> {
    let resolution = |text: &str, kind| {
        Some(MergeResolution {
            text: text.to_string(),
            kind,
        })
    };
    if ours == theirs {
        return resolution(ours, MergeResolutionKind::Identical);
    }
    let normal = |text: &str| key(text, true);
    if ws && normal(ours) == normal(theirs) {
        return resolution(ours, MergeResolutionKind::Whitespace);
    }
    let base = base?;
    let same = |a: &str, b: &str| a == b || ws && normal(a) == normal(b);
    if same(base, ours) {
        return resolution(theirs, MergeResolutionKind::OneSided);
    }
    if same(base, theirs) {
        return resolution(ours, MergeResolutionKind::OneSided);
    }
    if base.len() + ours.len() + theirs.len() > MAX_WORD_MERGE_BYTES {
        return None;
    }
    merge_words(base, ours, theirs).map(|text| MergeResolution {
        text,
        kind: MergeResolutionKind::Words,
    })
}

/// Splits text into words, whitespace runs, and single other characters.
fn tokens(text: &str) -> Vec<&str> {
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            0
        } else if c == '\n' || c == '\r' {
            // Every line terminator is its own token, so a change on one line
            // never absorbs the start of the next.
            3
        } else if c.is_whitespace() {
            1
        } else {
            2
        }
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut previous = None;
    for (index, c) in text.char_indices() {
        let current = class(c);
        let joins = previous == Some(current) && (current == 0 || current == 1);
        if index > start && !joins {
            out.push(&text[start..index]);
            start = index;
        }
        previous = Some(current);
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// One edit of the ancestor tokens: replace `[start, end)` with `text`.
struct Edit {
    start: usize,
    end: usize,
    text: String,
}

fn edits(base: &[&str], side: &[&str]) -> Vec<Edit> {
    capture_diff_slices(Algorithm::Myers, base, side)
        .into_iter()
        .filter(|op| !matches!(op, DiffOp::Equal { .. }))
        .map(|op| {
            let (old_index, old_len, new_index, new_len) = op_ranges(&op);
            Edit {
                start: old_index,
                end: old_index + old_len,
                text: side[new_index..new_index + new_len].concat(),
            }
        })
        .collect()
}

/// Applies both sides' word edits to the ancestor when no edit of one side
/// overlaps or touches an edit of the other; the same edit on both sides
/// applies once.
fn merge_words(base: &str, ours: &str, theirs: &str) -> Option<String> {
    let base_tokens = tokens(base);
    let mut all: Vec<Edit> = edits(&base_tokens, &tokens(ours));
    let ours_count = all.len();
    for edit in edits(&base_tokens, &tokens(theirs)) {
        let ours_edits = &all[..ours_count];
        if ours_edits.iter().any(|other| {
            other.start == edit.start && other.end == edit.end && other.text == edit.text
        }) {
            continue;
        }
        // Closed intervals: an insertion next to a change is as ambiguous as
        // an overlap, because the order of the two texts is unknown.
        if ours_edits
            .iter()
            .any(|other| edit.start <= other.end && other.start <= edit.end)
        {
            return None;
        }
        all.push(edit);
    }
    all.sort_by_key(|edit| (edit.start, edit.end));
    let mut out = String::with_capacity(base.len());
    let mut position = 0;
    for edit in &all {
        if edit.start < position {
            return None;
        }
        out.extend(base_tokens[position..edit.start].iter().copied());
        out.push_str(&edit.text);
        position = edit.end;
    }
    out.extend(base_tokens[position..].iter().copied());
    Some(out)
}

#[cfg(test)]
mod tests;
