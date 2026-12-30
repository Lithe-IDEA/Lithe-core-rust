//! Deterministic table-of-contents projection for native Markdown previews.
//!
//! Computes heading hierarchy, stable disambiguation keys for duplicate titles,
//! hierarchical numbering with skipped-level compaction, body section block
//! ranges, search filtering with ancestor context, and jump-target unfold
//! plans. Both host native preview and standalone Markdown views share this
//! contract via `rust/fixtures/editor/markdown-toc-v1.json`.

use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// One parsed Markdown heading in document reading order.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownTocHeadingInput {
    /// Heading level from 1 to 6; values outside the range are clamped.
    pub level: u8,
    /// Display text of the heading without synthetic numbering.
    pub text: String,
    /// Zero-based block index of the heading in the parsed document.
    #[serde(default)]
    pub block_index: usize,
    /// Byte offset of the heading in the rendered source window.
    #[serde(default)]
    pub start: usize,
    /// One-based file-absolute source line of the heading.
    #[serde(default)]
    pub line: usize,
}

/// Request payload for `markdown.toc`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownTocRequest {
    /// Headings in document order, excluding front matter and fenced code.
    pub headings: Vec<MarkdownTocHeadingInput>,
    /// Total number of blocks in the parsed document, bounding the final section.
    #[serde(default)]
    pub block_count: usize,
    /// Whether hierarchical numbering is shown and searchable in the TOC.
    #[serde(default)]
    pub numbering: bool,
    /// Optional case-insensitive filter query.
    #[serde(default)]
    pub query: String,
    /// Stable keys of TOC nodes whose child headings are collapsed in the tree.
    #[serde(default)]
    pub toc_collapsed: Vec<String>,
    /// Stable keys of headings whose body sections are folded in the preview.
    #[serde(default)]
    pub body_folded: Vec<String>,
    /// Optional zero-based heading index being jumped to, used to compute `unfoldKeys`.
    #[serde(default)]
    pub jump_index: Option<usize>,
}

/// One normalized heading node in document order.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownTocNode {
    /// Zero-based index into [`MarkdownTocResponse::nodes`].
    pub index: usize,
    /// Stable structural key unique even among duplicate sibling headings.
    pub key: String,
    /// Heading level clamped to `1..=6`.
    pub level: u8,
    /// Normalized display text with collapsed internal whitespace.
    pub text: String,
    /// Hierarchical section number such as `"1"`, `"1.1"`, or `"1.1.1"`.
    pub number: String,
    /// Zero-based tree nesting depth.
    pub depth: usize,
    /// Index of the parent heading, or `None` for top-level headings.
    pub parent: Option<usize>,
    /// True when at least one child heading nests directly under this node.
    pub has_children: bool,
    /// Zero-based block index of the heading itself.
    pub block_index: usize,
    /// Exclusive block index where this heading's body section ends.
    pub section_end_block: usize,
    /// True when at least one block follows this heading before `sectionEndBlock`.
    pub foldable: bool,
    /// Byte offset of the heading in the rendered source window.
    pub start: usize,
    /// One-based file-absolute source line.
    pub line: usize,
}

/// One visible row in the TOC list after applying `query` or `tocCollapsed`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownTocRow {
    /// Index into [`MarkdownTocResponse::nodes`].
    pub index: usize,
    /// True when the heading matched `query` directly (always true when `query` is empty).
    pub direct_match: bool,
    /// True when this node's TOC children are collapsed (always false while filtering).
    pub toc_collapsed: bool,
    /// True when this node's body section is folded in the preview.
    pub body_folded: bool,
}

/// Response payload for `markdown.toc`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownTocResponse {
    /// All heading nodes in reading order.
    pub nodes: Vec<MarkdownTocNode>,
    /// Rows currently visible in the TOC tree.
    pub visible_rows: Vec<MarkdownTocRow>,
    /// Count of headings directly matching `query` (`0` when `query` is empty).
    pub match_count: usize,
    /// Sorted block indices hidden by folded body sections.
    pub hidden_blocks: Vec<usize>,
    /// Folded body section keys (root-to-target order) that must unfold for `jumpIndex`.
    pub unfold_keys: Vec<String>,
}

// The desktop parses at most a 4 MiB source window. Even one block per
// byte must fit, but a sparse request cannot justify a larger bitmap.
const MAX_TOC_BLOCKS: usize = 4 * 1024 * 1024;

/// Projects heading hierarchy, numbering, TOC visibility, hidden body blocks,
/// and jump-unfold keys from parsed headings.
///
/// # Errors
/// Returns an invalid request error if the declared block range cannot
/// contain the supplied headings or exceeds the preview window limit.
pub fn project_toc(request: MarkdownTocRequest) -> Result<MarkdownTocResponse, CoreError> {
    let limit = if request.block_count == 0 {
        MAX_TOC_BLOCKS
    } else {
        request.block_count
    };
    if limit > MAX_TOC_BLOCKS || request.headings.iter().any(|h| h.block_index >= limit) {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid Markdown TOC block range",
        )
        .with_details("invalid_toc_block_range"));
    }
    let mut nodes: Vec<MarkdownTocNode> = Vec::with_capacity(request.headings.len());
    let mut stack: Vec<(u8, usize)> = Vec::new();
    let mut sibling_counts: HashMap<Option<usize>, usize> = HashMap::new();
    let mut seen_keys: HashMap<(Option<usize>, u8, String), usize> = HashMap::new();

    let max_block = request
        .headings
        .iter()
        .map(|heading| heading.block_index.saturating_add(1))
        .max()
        .unwrap_or(0);
    let block_count = request.block_count.max(max_block);

    for heading in request.headings {
        let level = heading.level.clamp(1, 6);
        let text = collapse_whitespace(&heading.text);

        while let Some(&(open_level, open_idx)) = stack.last() {
            if open_level >= level {
                nodes[open_idx].section_end_block =
                    heading.block_index.max(nodes[open_idx].block_index + 1);
                nodes[open_idx].foldable =
                    nodes[open_idx].section_end_block > nodes[open_idx].block_index + 1;
                stack.pop();
            } else {
                break;
            }
        }

        let parent = stack.last().map(|&(_, idx)| idx);
        let depth = stack.len();
        if let Some(parent_idx) = parent {
            nodes[parent_idx].has_children = true;
        }

        let sibling_pos = {
            let entry = sibling_counts.entry(parent).or_insert(0);
            *entry += 1;
            *entry
        };
        let number = match parent {
            Some(parent_idx) => format!("{}.{sibling_pos}", nodes[parent_idx].number),
            None => sibling_pos.to_string(),
        };

        let occurrence = {
            let entry = seen_keys.entry((parent, level, text.clone())).or_insert(0);
            let current = *entry;
            *entry += 1;
            current
        };
        let key = match parent {
            Some(parent_idx) => format!("{}\n{level}:{text}#{occurrence}", nodes[parent_idx].key),
            None => format!("{level}:{text}#{occurrence}"),
        };

        let index = nodes.len();
        let section_end_block = block_count.max(heading.block_index + 1);
        let foldable = section_end_block > heading.block_index + 1;
        nodes.push(MarkdownTocNode {
            index,
            key,
            level,
            text,
            number,
            depth,
            parent,
            has_children: false,
            block_index: heading.block_index,
            section_end_block,
            foldable,
            start: heading.start,
            line: heading.line,
        });
        stack.push((level, index));
    }

    let toc_collapsed: HashSet<&str> = request.toc_collapsed.iter().map(String::as_str).collect();
    let body_folded: HashSet<&str> = request.body_folded.iter().map(String::as_str).collect();

    let (visible_rows, match_count) = compute_visible_rows(
        &nodes,
        &request.query,
        request.numbering,
        &toc_collapsed,
        &body_folded,
    );
    let hidden_blocks = compute_hidden_blocks(&nodes, block_count, &body_folded);
    let unfold_keys = compute_unfold_keys(&nodes, request.jump_index, &body_folded);

    Ok(MarkdownTocResponse {
        nodes,
        visible_rows,
        match_count,
        hidden_blocks,
        unfold_keys,
    })
}

fn collapse_whitespace(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_space = false;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

fn compute_visible_rows(
    nodes: &[MarkdownTocNode],
    query: &str,
    numbering: bool,
    toc_collapsed: &HashSet<&str>,
    body_folded: &HashSet<&str>,
) -> (Vec<MarkdownTocRow>, usize) {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        let mut rows = Vec::with_capacity(nodes.len());
        let mut collapsed_depth: Option<usize> = None;
        for node in nodes {
            if let Some(depth) = collapsed_depth {
                if node.depth > depth {
                    continue;
                }
                collapsed_depth = None;
            }
            let is_toc_collapsed = node.has_children && toc_collapsed.contains(node.key.as_str());
            if is_toc_collapsed {
                collapsed_depth = Some(node.depth);
            }
            rows.push(MarkdownTocRow {
                index: node.index,
                direct_match: true,
                toc_collapsed: is_toc_collapsed,
                body_folded: node.foldable && body_folded.contains(node.key.as_str()),
            });
        }
        return (rows, 0);
    }

    let mut direct = vec![false; nodes.len()];
    let mut keep = vec![false; nodes.len()];
    let mut match_count = 0usize;
    for (idx, node) in nodes.iter().enumerate() {
        let matched = node.text.to_lowercase().contains(&needle)
            || (numbering && node.number.to_lowercase().contains(&needle));
        if matched {
            direct[idx] = true;
            keep[idx] = true;
            match_count += 1;
        }
    }
    // Propagate kept flags up parent links so matched descendants retain hierarchy context.
    for idx in (0..nodes.len()).rev() {
        if keep[idx] {
            if let Some(parent) = nodes[idx].parent {
                keep[parent] = true;
            }
        }
    }

    let mut rows = Vec::new();
    for (idx, node) in nodes.iter().enumerate() {
        if !keep[idx] {
            continue;
        }
        rows.push(MarkdownTocRow {
            index: node.index,
            direct_match: direct[idx],
            toc_collapsed: false,
            body_folded: node.foldable && body_folded.contains(node.key.as_str()),
        });
    }
    (rows, match_count)
}

fn compute_hidden_blocks(
    nodes: &[MarkdownTocNode],
    block_count: usize,
    body_folded: &HashSet<&str>,
) -> Vec<usize> {
    if block_count == 0 || body_folded.is_empty() {
        return Vec::new();
    }
    let mut hidden = vec![false; block_count];
    for node in nodes {
        if !node.foldable || !body_folded.contains(node.key.as_str()) {
            continue;
        }
        let start = node.block_index + 1;
        let end = node.section_end_block.min(block_count);
        for slot in &mut hidden[start..end] {
            *slot = true;
        }
    }
    hidden
        .into_iter()
        .enumerate()
        .filter_map(|(idx, is_hidden)| is_hidden.then_some(idx))
        .collect()
}

fn compute_unfold_keys(
    nodes: &[MarkdownTocNode],
    jump_index: Option<usize>,
    body_folded: &HashSet<&str>,
) -> Vec<String> {
    let Some(target) = jump_index else {
        return Vec::new();
    };
    if target >= nodes.len() || body_folded.is_empty() {
        return Vec::new();
    }
    let mut chain = Vec::new();
    let mut cursor = Some(target);
    while let Some(idx) = cursor {
        chain.push(idx);
        cursor = nodes[idx].parent;
    }
    chain.reverse();
    chain
        .into_iter()
        .filter_map(|idx| {
            let node = &nodes[idx];
            (node.foldable && body_folded.contains(node.key.as_str())).then(|| node.key.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{project_toc, MarkdownTocHeadingInput, MarkdownTocRequest};
    use serde_json::Value;

    #[test]
    fn satisfies_shared_toc_fixture() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../fixtures/editor/markdown-toc-v1.json"
        ))
        .expect("Markdown TOC fixture should decode");
        for case in fixture["cases"].as_array().expect("fixture cases") {
            let name = case["name"].as_str().expect("case name");
            let request: MarkdownTocRequest =
                serde_json::from_value(case["request"].clone()).expect("case request");
            let actual = serde_json::to_value(project_toc(request).expect("valid TOC request"))
                .expect("response json");
            assert_eq!(actual, case["expected"], "{name}");
        }
    }

    #[test]
    fn toc_collapse_and_body_fold_states_stay_independent() {
        let response = project_toc(MarkdownTocRequest {
            headings: vec![
                MarkdownTocHeadingInput {
                    level: 1,
                    text: "Guide".into(),
                    block_index: 0,
                    start: 0,
                    line: 1,
                },
                MarkdownTocHeadingInput {
                    level: 2,
                    text: "Install".into(),
                    block_index: 2,
                    start: 20,
                    line: 4,
                },
                MarkdownTocHeadingInput {
                    level: 2,
                    text: "Usage".into(),
                    block_index: 5,
                    start: 60,
                    line: 9,
                },
            ],
            block_count: 7,
            numbering: true,
            query: String::new(),
            toc_collapsed: vec!["1:Guide#0".into()],
            body_folded: vec!["1:Guide#0\n2:Install#0".into()],
            jump_index: Some(1),
        })
        .expect("valid nested headings");

        assert_eq!(response.visible_rows.len(), 1);
        assert!(response.visible_rows[0].toc_collapsed);
        assert!(!response.visible_rows[0].body_folded);
        assert_eq!(response.hidden_blocks, vec![3, 4]);
        assert_eq!(response.unfold_keys, vec!["1:Guide#0\n2:Install#0"]);
    }
}
