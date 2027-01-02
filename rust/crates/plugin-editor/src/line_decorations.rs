//! Whole-line decorations of the `lineDecorations` editor provider: a tint
//! behind the lines and a bar at the edge of the gutter.
//!
//! A provider names the styles it draws when it registers and answers with
//! line ranges that refer to them. Both channels merge on their own, so a
//! plugin that only marks the gutter never hides another one's background.

use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const MAX_STYLES: usize = 64;
const MAX_STYLE_ID_BYTES: usize = 128;
const MAX_DECORATIONS: usize = 10_000;
const MAX_SOURCES: usize = 64;
const MAX_SOURCE_ID_BYTES: usize = 257;

/// A color as the light and as the dark appearance draw it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ThemedColor {
    light: String,
    dark: String,
}

/// One registered style; at least one channel is set.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LineStyle {
    id: String,
    /// Tint behind the whole line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    background: Option<ThemedColor>,
    /// Bar at the edge of the gutter beside the line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    gutter: Option<ThemedColor>,
}

/// Both lines are zero-based and included.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LineDecoration {
    start_line: u32,
    end_line: u32,
    style_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LineDecorationResult {
    decorations: Vec<LineDecoration>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Source {
    source_id: String,
    style_legend: Vec<LineStyle>,
    value: Value,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Merge {
    sources: Vec<Source>,
}

fn invalid(message: &str) -> CoreError {
    CoreError::new(ErrorCode::InvalidRequest, message)
}

/// Whether a registration's styles have unique IDs, valid colors and
/// something to draw.
pub(crate) fn legend_valid(styles: &[LineStyle]) -> bool {
    let ids: BTreeSet<&str> = styles.iter().map(|style| style.id.as_str()).collect();
    let color_valid = |color: &ThemedColor| {
        crate::providers::hex_color_valid(&color.light)
            && crate::providers::hex_color_valid(&color.dark)
    };
    !styles.is_empty()
        && styles.len() <= MAX_STYLES
        && ids.len() == styles.len()
        && styles.iter().all(|style| {
            style.id.len() <= MAX_STYLE_ID_BYTES
                && style
                    .id
                    .starts_with(|first: char| first.is_ascii_alphanumeric())
                && style
                    .id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                && (style.background.is_some() || style.gutter.is_some())
                && style.background.iter().all(color_valid)
                && style.gutter.iter().all(color_valid)
        })
}

/// The decorations of one answer in line order.
fn parse(value: Value, styles: &[LineStyle]) -> Result<Vec<LineDecoration>, CoreError> {
    if !legend_valid(styles) {
        return Err(invalid(
            "A line decoration result needs its registered style legend.",
        ));
    }
    let mut decorations = serde_json::from_value::<LineDecorationResult>(value)
        .map_err(|_| invalid("A line decoration result has a decorations array."))?
        .decorations;
    if decorations.len() > MAX_DECORATIONS {
        return Err(invalid("A line decoration result exceeds 10000 ranges."));
    }
    let known: BTreeSet<&str> = styles.iter().map(|style| style.id.as_str()).collect();
    if decorations.iter().any(|decoration| {
        decoration.start_line > decoration.end_line || !known.contains(decoration.style_id.as_str())
    }) {
        return Err(invalid(
            "A line decoration has startLine <= endLine and a registered style ID.",
        ));
    }
    decorations.sort_by_key(|decoration| decoration.start_line);
    if decorations
        .windows(2)
        .any(|pair| pair[0].end_line >= pair[1].start_line)
    {
        return Err(invalid(
            "Line decorations from one source must not overlap.",
        ));
    }
    Ok(decorations)
}

/// Validates one provider's answer and returns it in line order.
pub(crate) fn result(value: Value, styles: Option<&[LineStyle]>) -> Result<Value, CoreError> {
    let styles =
        styles.ok_or_else(|| invalid("A line decoration result needs its style legend."))?;
    Ok(json!({ "decorations": parse(value, styles)? }))
}

/// A run of lines in one color, before it is written out.
struct Band<'a> {
    start: u64,
    /// The line after the last one.
    end: u64,
    color: &'a ThemedColor,
}

/// The bands of one channel. `ranges` holds `(start, end, source, color)`
/// with an exclusive end; the lowest source wins wherever several cover a line.
fn bands<'a>(ranges: &[(u64, u64, usize, &'a ThemedColor)]) -> Vec<Band<'a>> {
    let mut events: BTreeMap<u64, (Vec<usize>, Vec<usize>)> = BTreeMap::new();
    for (index, (start, end, _, _)) in ranges.iter().enumerate() {
        events.entry(*start).or_default().0.push(index);
        events.entry(*end).or_default().1.push(index);
    }
    // Keyed by source first, so the first entry is the one that shows.
    let mut active: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut merged: Vec<Band<'a>> = Vec::new();
    let mut events = events.into_iter().peekable();
    while let Some((line, (starts, ends))) = events.next() {
        for index in ends {
            active.remove(&(ranges[index].2, index));
        }
        for index in starts {
            active.insert((ranges[index].2, index));
        }
        let (Some((next, _)), Some((_, index))) = (events.peek(), active.first()) else {
            continue;
        };
        let (end, color) = (*next, ranges[*index].3);
        match merged.last_mut() {
            Some(last) if last.end == line && last.color == color => last.end = end,
            _ => merged.push(Band {
                start: line,
                end,
                color,
            }),
        }
    }
    merged
}

/// Merges the answers of several registrations by stable source identity. The
/// lexicographically earlier source wins on each line, separately for the
/// background and the gutter.
pub(crate) fn merge(value: Value) -> Result<Value, CoreError> {
    let mut sources = serde_json::from_value::<Merge>(value)
        .map_err(|_| invalid("A line decoration merge has sources."))?
        .sources;
    sources.sort_by(|left, right| left.source_id.cmp(&right.source_id));
    if sources.len() > MAX_SOURCES
        || sources.iter().any(|source| {
            source.source_id.is_empty()
                || source.source_id.len() > MAX_SOURCE_ID_BYTES
                || source.source_id.chars().any(char::is_control)
        })
        || sources
            .windows(2)
            .any(|pair| pair[0].source_id == pair[1].source_id)
    {
        return Err(invalid(
            "A line decoration merge has at most 64 sources with unique, valid IDs.",
        ));
    }
    let mut answers = Vec::with_capacity(sources.len());
    for source in &mut sources {
        answers.push(parse(source.value.take(), &source.style_legend)?);
    }
    if answers.iter().map(Vec::len).sum::<usize>() > MAX_DECORATIONS {
        return Err(invalid("A line decoration merge exceeds 10000 ranges."));
    }
    let (mut backgrounds, mut gutters) = (Vec::new(), Vec::new());
    for (index, (source, decorations)) in sources.iter().zip(&answers).enumerate() {
        let styles: BTreeMap<&str, &LineStyle> = source
            .style_legend
            .iter()
            .map(|style| (style.id.as_str(), style))
            .collect();
        for decoration in decorations {
            let style = styles[decoration.style_id.as_str()];
            let lines = (
                u64::from(decoration.start_line),
                u64::from(decoration.end_line) + 1,
            );
            if let Some(color) = &style.background {
                backgrounds.push((lines.0, lines.1, index, color));
            }
            if let Some(color) = &style.gutter {
                gutters.push((lines.0, lines.1, index, color));
            }
        }
    }
    let encode = |ranges: &[(u64, u64, usize, &ThemedColor)]| {
        bands(ranges)
            .into_iter()
            .map(|band| {
                json!({
                    "startLine": band.start,
                    "endLine": band.end - 1,
                    "light": band.color.light,
                    "dark": band.color.dark,
                })
            })
            .collect::<Vec<_>>()
    };
    Ok(json!({ "backgrounds": encode(&backgrounds), "gutters": encode(&gutters) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn color(light: &str) -> Value {
        json!({"light": light, "dark": "#000000"})
    }

    fn source(id: &str, style: Value, lines: &[(u32, u32)]) -> Value {
        json!({
            "sourceId": id,
            "styleLegend": [style],
            "value": {"decorations": lines.iter().map(|(start, end)| {
                json!({"startLine": start, "endLine": end, "styleId": "s"})
            }).collect::<Vec<_>>()},
        })
    }

    #[test]
    fn a_later_source_shows_only_where_an_earlier_one_does_not() {
        let merged = merge(json!({"sources": [
            source("z", json!({"id": "s", "background": color("#222222")}), &[(0, 9)]),
            source("a", json!({"id": "s", "background": color("#111111")}), &[(3, 4)]),
        ]}))
        .unwrap();
        assert_eq!(
            merged["backgrounds"],
            json!([
                {"startLine": 0, "endLine": 2, "light": "#222222", "dark": "#000000"},
                {"startLine": 3, "endLine": 4, "light": "#111111", "dark": "#000000"},
                {"startLine": 5, "endLine": 9, "light": "#222222", "dark": "#000000"},
            ])
        );
        assert_eq!(merged["gutters"], json!([]));
    }

    #[test]
    fn the_gutter_and_the_background_merge_separately() {
        let merged = merge(json!({"sources": [
            source("a", json!({"id": "s", "gutter": color("#111111")}), &[(0, 1)]),
            source("b", json!({"id": "s", "background": color("#222222"), "gutter": color("#333333")}), &[(1, 2)]),
        ]}))
        .unwrap();
        assert_eq!(
            merged,
            json!({
                "backgrounds": [{"startLine": 1, "endLine": 2, "light": "#222222", "dark": "#000000"}],
                "gutters": [
                    {"startLine": 0, "endLine": 1, "light": "#111111", "dark": "#000000"},
                    {"startLine": 2, "endLine": 2, "light": "#333333", "dark": "#000000"},
                ],
            })
        );
    }

    #[test]
    fn adjacent_lines_of_one_color_become_one_band_up_to_the_last_line() {
        let merged = merge(json!({"sources": [
            source("a", json!({"id": "s", "gutter": color("#111111")}), &[(u32::MAX - 1, u32::MAX), (u32::MAX - 2, u32::MAX - 2)]),
        ]}))
        .unwrap();
        assert_eq!(
            merged["gutters"],
            json!([{"startLine": u32::MAX - 2, "endLine": u32::MAX, "light": "#111111", "dark": "#000000"}])
        );
    }
}
