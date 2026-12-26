//! Deterministic Markdown content width, split layout and view-mode memory rules.
//!
//! Shared across every platform so column width clamping, horizontal/vertical split
//! ratio bounds, default open mode, per-file mode precedence and bounded LRU history
//! behave identically everywhere.

use serde::{Deserialize, Serialize};

/// Narrow readable column width in pixels.
pub const MARKDOWN_WIDTH_NARROW: u32 = 640;
/// Standard readable column width in pixels.
pub const MARKDOWN_WIDTH_STANDARD: u32 = 760;
/// Wide readable column width in pixels (matches the web preview baseline).
pub const MARKDOWN_WIDTH_WIDE: u32 = 960;
/// Minimum allowed custom column width in pixels.
pub const MARKDOWN_WIDTH_MIN: u32 = 360;
/// Maximum allowed custom column width in pixels.
pub const MARKDOWN_WIDTH_MAX: u32 = 2400;
/// Default split ratio when none has been persisted yet.
pub const MARKDOWN_DEFAULT_SPLIT_RATIO: f64 = 0.5;
/// Minimum ratio bound before viewport minimum-pane clamping.
pub const MARKDOWN_MIN_SPLIT_RATIO: f64 = 0.15;
/// Maximum ratio bound before viewport minimum-pane clamping.
pub const MARKDOWN_MAX_SPLIT_RATIO: f64 = 0.85;
/// Minimum size kept for both the source and preview panes in pixels.
pub const MARKDOWN_MIN_PANE_PX: f64 = 180.0;
/// Maximum number of per-file remembered modes kept in LRU order.
pub const MARKDOWN_MAX_REMEMBERED_FILES: usize = 256;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
/// One remembered Markdown view mode entry in most-recently-used order.
pub struct MarkdownFileModeEntry {
    /// Document path or stable key.
    pub path: String,
    /// Remembered view mode (`source`, `split` or `preview`).
    pub mode: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
/// Request for [`markdown_resolve_layout`].
pub struct MarkdownLayoutRequest {
    /// Width preset: `narrow`, `standard`, `wide`, `full` or `custom`.
    pub width_preset: String,
    /// Custom maximum width in pixels when `widthPreset` is `custom`.
    pub custom_width: u32,
    /// Available viewport width in pixels for centering computation.
    pub viewport_width: f64,
    /// Horizontal padding on each side in pixels.
    pub padding: f64,
    /// Preview placement in split mode: `right`, `left`, `bottom` or `top`.
    pub split_placement: String,
    /// Persisted source-side ratio for left/right splits (`0` uses `0.5`).
    pub horizontal_ratio: f64,
    /// Persisted source-side ratio for top/bottom splits (`0` uses `0.5`).
    pub vertical_ratio: f64,
    /// Optional container span along the active split axis (width or height in px).
    pub available_span: f64,
    /// Default open mode: `split`, `source` or `preview`.
    pub default_mode: String,
    /// Whether per-file mode memory takes precedence over `defaultMode`.
    pub remember_per_file: bool,
    /// Optional document identifier for per-file mode lookup/update.
    pub file_key: String,
    /// Existing remembered entries in MRU order.
    pub remembered_modes: Vec<MarkdownFileModeEntry>,
    /// Optional newly selected mode to record for `fileKey` when memory is enabled.
    pub record_mode: Option<String>,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
/// Resolved Markdown layout geometry, split policy and effective open mode.
pub struct MarkdownLayoutResponse {
    /// Normalized width preset.
    pub width_preset: String,
    /// Maximum readable width in pixels (`0` means unconstrained full width).
    pub max_width: u32,
    /// Effective inner content width in pixels.
    pub content_width: f64,
    /// Horizontal centering offset from the left padded edge in pixels.
    pub offset_x: f64,
    /// Normalized preview placement (`right`, `left`, `bottom` or `top`).
    pub split_placement: String,
    /// Whether the active split axis is vertical (`top` or `bottom`).
    pub vertical: bool,
    /// Whether the preview pane precedes the source pane (`left` or `top`).
    pub preview_first: bool,
    /// Normalized source-side ratio for horizontal splits.
    pub horizontal_ratio: f64,
    /// Normalized source-side ratio for vertical splits.
    pub vertical_ratio: f64,
    /// Clamped ratio for the active axis (accounting for `availableSpan`).
    pub active_ratio: f64,
    /// Normalized default open mode (`split`, `source` or `preview`).
    pub default_mode: String,
    /// Effective mode to open `fileKey` in.
    pub effective_mode: String,
    /// Whether `effectiveMode` came from per-file memory rather than `defaultMode`.
    pub mode_from_file_memory: bool,
    /// Normalized, deduplicated, LRU-bounded per-file mode history.
    pub remembered_modes: Vec<MarkdownFileModeEntry>,
}

fn normalize_width_preset(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "narrow" => "narrow",
        "standard" => "standard",
        "wide" => "wide",
        "full" => "full",
        "custom" => "custom",
        _ => "wide",
    }
}

fn normalize_placement(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "left" => "left",
        "bottom" => "bottom",
        "top" => "top",
        _ => "right",
    }
}

fn normalize_mode(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "source" => Some("source"),
        "split" => Some("split"),
        "preview" => Some("preview"),
        _ => None,
    }
}

fn clamp_ratio(raw: f64, available_span: f64) -> f64 {
    let mut ratio = if !raw.is_finite() || raw <= 0.0 {
        MARKDOWN_DEFAULT_SPLIT_RATIO
    } else {
        raw.clamp(MARKDOWN_MIN_SPLIT_RATIO, MARKDOWN_MAX_SPLIT_RATIO)
    };
    if available_span.is_finite() && available_span > 0.0 {
        let min_ratio = (MARKDOWN_MIN_PANE_PX / available_span).min(0.5);
        let lo = MARKDOWN_MIN_SPLIT_RATIO.max(min_ratio);
        let hi = (1.0 - lo).max(lo);
        ratio = ratio.clamp(lo, hi);
    }
    (ratio * 10000.0).round() / 10000.0
}

fn normalize_remembered(
    entries: Vec<MarkdownFileModeEntry>,
    record: Option<(&str, &str)>,
) -> Vec<MarkdownFileModeEntry> {
    let mut out = Vec::with_capacity(entries.len().min(MARKDOWN_MAX_REMEMBERED_FILES) + 1);
    if let Some((path, mode)) = record {
        if !path.is_empty() {
            out.push(MarkdownFileModeEntry {
                path: path.to_owned(),
                mode: mode.to_owned(),
            });
        }
    }
    for entry in entries {
        if out.len() >= MARKDOWN_MAX_REMEMBERED_FILES {
            break;
        }
        let path = entry.path.trim();
        if path.is_empty() {
            continue;
        }
        let Some(mode) = normalize_mode(&entry.mode) else {
            continue;
        };
        if out.iter().any(|existing| existing.path == path) {
            continue;
        }
        out.push(MarkdownFileModeEntry {
            path: path.to_owned(),
            mode: mode.to_owned(),
        });
    }
    out
}

/// Resolves Markdown column width, split placement/ratios and per-file open mode precedence.
pub fn markdown_resolve_layout(request: MarkdownLayoutRequest) -> MarkdownLayoutResponse {
    let width_preset = normalize_width_preset(&request.width_preset);
    let max_width = match width_preset {
        "narrow" => MARKDOWN_WIDTH_NARROW,
        "standard" => MARKDOWN_WIDTH_STANDARD,
        "wide" => MARKDOWN_WIDTH_WIDE,
        "full" => 0,
        "custom" => {
            if request.custom_width == 0 {
                MARKDOWN_WIDTH_STANDARD
            } else {
                request
                    .custom_width
                    .clamp(MARKDOWN_WIDTH_MIN, MARKDOWN_WIDTH_MAX)
            }
        }
        _ => MARKDOWN_WIDTH_WIDE,
    };

    let padding = if request.padding.is_finite() && request.padding >= 0.0 {
        request.padding
    } else {
        0.0
    };
    let available = if request.viewport_width.is_finite() && request.viewport_width > 2.0 * padding
    {
        request.viewport_width - 2.0 * padding
    } else {
        0.0
    };
    let (content_width, offset_x) = if max_width == 0 || available <= f64::from(max_width) {
        (available, 0.0)
    } else {
        let clamped = f64::from(max_width);
        (clamped, ((available - clamped) * 0.5).floor())
    };

    let split_placement = normalize_placement(&request.split_placement);
    let vertical = matches!(split_placement, "top" | "bottom");
    let preview_first = matches!(split_placement, "left" | "top");
    let horizontal_ratio = clamp_ratio(request.horizontal_ratio, 0.0);
    let vertical_ratio = clamp_ratio(request.vertical_ratio, 0.0);
    let active_ratio = clamp_ratio(
        if vertical {
            vertical_ratio
        } else {
            horizontal_ratio
        },
        request.available_span,
    );

    let default_mode = normalize_mode(&request.default_mode).unwrap_or("split");
    let file_key = request.file_key.trim();
    let record_pair = request
        .record_mode
        .as_deref()
        .and_then(normalize_mode)
        .filter(|_| request.remember_per_file && !file_key.is_empty())
        .map(|mode| (file_key, mode));
    let remembered_modes = normalize_remembered(request.remembered_modes, record_pair);

    let (effective_mode, mode_from_file_memory) = if request.remember_per_file && !file_key.is_empty()
    {
        if let Some(found) = remembered_modes.iter().find(|entry| entry.path == file_key) {
            (found.mode.clone(), true)
        } else {
            (default_mode.to_owned(), false)
        }
    } else {
        (default_mode.to_owned(), false)
    };

    MarkdownLayoutResponse {
        width_preset: width_preset.to_owned(),
        max_width,
        content_width,
        offset_x,
        split_placement: split_placement.to_owned(),
        vertical,
        preview_first,
        horizontal_ratio,
        vertical_ratio,
        active_ratio,
        default_mode: default_mode.to_owned(),
        effective_mode,
        mode_from_file_memory,
        remembered_modes,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        markdown_resolve_layout, MarkdownFileModeEntry, MarkdownLayoutRequest,
        MARKDOWN_MAX_REMEMBERED_FILES,
    };

    #[test]
    fn satisfies_shared_layout_fixture() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/editor/markdown-layout-v1.json"
        ))
        .expect("Markdown layout fixture should decode");
        for case in fixture["cases"].as_array().expect("fixture cases") {
            let name = case["name"].as_str().expect("case name");
            let request: MarkdownLayoutRequest =
                serde_json::from_value(case["request"].clone()).expect("case request");
            let actual = serde_json::to_value(markdown_resolve_layout(request))
                .expect("response should serialize");
            assert_eq!(actual, case["expected"], "fixture case failed: {name}");
        }
    }

    #[test]
    fn enforces_lru_bound_and_memory_precedence() {
        let entries = (0..(MARKDOWN_MAX_REMEMBERED_FILES + 10))
            .map(|i| MarkdownFileModeEntry {
                path: format!("/docs/f{i}.md"),
                mode: "preview".to_owned(),
            })
            .collect();
        let res = markdown_resolve_layout(MarkdownLayoutRequest {
            default_mode: "split".to_owned(),
            remember_per_file: true,
            file_key: "/docs/new.md".to_owned(),
            remembered_modes: entries,
            record_mode: Some("source".to_owned()),
            ..Default::default()
        });
        assert_eq!(res.remembered_modes.len(), MARKDOWN_MAX_REMEMBERED_FILES);
        assert_eq!(res.remembered_modes[0].path, "/docs/new.md");
        assert_eq!(res.effective_mode, "source");
        assert!(res.mode_from_file_memory);

        let disabled = markdown_resolve_layout(MarkdownLayoutRequest {
            default_mode: "preview".to_owned(),
            remember_per_file: false,
            file_key: "/docs/new.md".to_owned(),
            remembered_modes: res.remembered_modes,
            ..Default::default()
        });
        assert_eq!(disabled.effective_mode, "preview");
        assert!(!disabled.mode_from_file_memory);
    }
}
