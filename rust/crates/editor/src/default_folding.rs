//! Chooses which folding ranges a newly opened document collapses by default
//! (`editor.folding.defaultCollapsed`).
//!
//! The host supplies the folding ranges and document symbols its language
//! server or plugin reported, the user's four default-folding choices and the
//! lines that must stay visible. Core classifies ranges with standard LSP data
//! only: the folding range `kind` and start position and the document symbol
//! `SymbolKind` tree. No source text is read and no language or tool is
//! special-cased, so the same rule holds for every server; a server whose
//! ranges and symbols do not line up only gets fewer folds, never different
//! ones.

use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Maximum number of folding ranges in one request.
pub const MAX_RANGES: usize = 50_000;
/// Maximum number of document symbols, counted through every nesting level.
pub const MAX_SYMBOLS: usize = 50_000;
/// Maximum number of lines that must stay visible.
pub const MAX_VISIBLE_LINES: usize = 10_000;

/// LSP `FoldingRangeKind` of an import block.
const IMPORTS_KIND: &str = "imports";
/// LSP `FoldingRangeKind` of a comment, such as a documentation comment above a method.
const COMMENT_KIND: &str = "comment";
/// The column of a range that has no start column. LSP defines an absent
/// `startCharacter` as the end of the start line, which is after every symbol
/// that begins on that line.
const END_OF_LINE: u32 = u32::MAX;

// LSP `SymbolKind` values.
const CLASS: u32 = 5;
const METHOD: u32 = 6;
const CONSTRUCTOR: u32 = 9;
const ENUM: u32 = 10;
const INTERFACE: u32 = 11;
const FUNCTION: u32 = 12;
const STRUCT: u32 = 23;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    /// Folding ranges as the server reported them, in any order.
    ranges: Vec<FoldRange>,
    /// The server's document symbol tree; null when the host has none, which
    /// leaves only the import category able to match.
    #[serde(default)]
    symbols: Option<Vec<Symbol>>,
    preferences: Preferences,
    /// Zero-based lines that must not end up hidden, such as caret and
    /// selection-anchor lines.
    #[serde(default)]
    visible_lines: Vec<u32>,
}

/// One server folding range, in the shape Core's LSP client returns it. Extra
/// fields the host forwards unchanged (for example `collapsedText` and
/// `endUtf16Column`) are ignored.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FoldRange {
    /// Zero-based first line, which stays visible while the range is collapsed.
    start_line: u32,
    /// Zero-based UTF-16 column the range starts at, when the server sent one.
    /// It places the range against symbols that begin on its first line.
    #[serde(default)]
    start_utf16_column: Option<u32>,
    /// Zero-based last line hidden by the collapsed range.
    end_line: u32,
    /// LSP `FoldingRangeKind`, such as `imports`, `comment` or `region`.
    #[serde(default)]
    kind: Option<String>,
}

/// One document symbol. Fields other than kind, range and children (name,
/// detail, selection range, tags) are not needed and are ignored.
#[derive(Deserialize)]
struct Symbol {
    /// LSP `SymbolKind`.
    kind: u32,
    /// The whole declaration, from its first line (possibly a documentation
    /// comment or annotation) to its end, in zero-based lines.
    range: SymbolRange,
    #[serde(default)]
    children: Option<Vec<Symbol>>,
}

#[derive(Deserialize)]
struct SymbolRange {
    start: Position,
    /// Exclusive end position, as LSP reports it.
    end: Position,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Position {
    line: u32,
    utf16_column: u32,
}

/// The effective values of the four default-folding preferences, as
/// `editor.preferences.resolve` returns them.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Preferences {
    fold_imports_by_default: bool,
    fold_methods_by_default: bool,
    fold_nested_types_by_default: bool,
    fold_types_in_functions_by_default: bool,
}

/// One range the host collapses, exactly as it appeared in the request.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
struct Fold {
    start_line: u32,
    end_line: u32,
}

/// Where a symbol sits, judged by its nearest type or function ancestor.
/// Other symbols (namespaces, fields, variables) do not change the context.
#[derive(Clone, Copy)]
enum Context {
    TopLevel,
    InType,
    InFunction,
}

/// Returns `{folds:[{startLine,endLine}]}`: the ranges to collapse, ordered by
/// start line, at most one per start line (the longest when two categories pick
/// ranges that share a first line).
///
/// - Imports: ranges whose kind is `imports`.
/// - Methods: Method, Constructor and Function symbols.
/// - Nested types: Class, Interface, Enum and Struct symbols whose nearest type
///   or function ancestor is a type. Top-level types are never collapsed.
/// - Types in functions: the same type kinds whose nearest type or function
///   ancestor is a method or function, which covers anonymous and local classes.
///
/// A symbol's range is the outermost non-comment, non-import folding range that
/// starts inside the symbol before its last line and ends on its last line or
/// the line before it (servers differ on whether the closing line is folded), and
/// that does not lie wholly inside one of the symbol's children. Start columns
/// decide which side of a symbol that begins on the range's first line the
/// range starts on; a range without one starts at the end of its first line. A
/// range that would hide a visible line is skipped; its first line stays shown,
/// so a visible first line does not prevent the fold.
pub fn default_collapsed_command(payload: Value) -> Result<Value, CoreError> {
    let request: Request = serde_json::from_value(payload).map_err(|_| {
        CoreError::new(ErrorCode::InvalidRequest, "Invalid default folding request")
    })?;
    if request.ranges.len() > MAX_RANGES {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Default folding ranges exceed 50000 entries",
        ));
    }
    if request.visible_lines.len() > MAX_VISIBLE_LINES {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Default folding visible lines exceed 10000 entries",
        ));
    }
    let mut visible = request.visible_lines;
    visible.sort_unstable();
    visible.dedup();
    let hides_visible = |fold: Fold| {
        // A collapsed range hides the lines after its first line through its last.
        let first_hidden = visible.partition_point(|line| *line <= fold.start_line);
        visible
            .get(first_hidden)
            .is_some_and(|line| *line <= fold.end_line)
    };

    let preferences = request.preferences;
    let mut folds = Vec::new();
    if preferences.fold_imports_by_default {
        folds.extend(
            request
                .ranges
                .iter()
                .filter(|range| range.kind.as_deref() == Some(IMPORTS_KIND))
                .filter_map(foldable),
        );
    }
    let wants_symbols = preferences.fold_methods_by_default
        || preferences.fold_nested_types_by_default
        || preferences.fold_types_in_functions_by_default;
    if let (true, Some(symbols)) = (wants_symbols, request.symbols.as_deref()) {
        let structural = StructuralRanges::new(&request.ranges);
        let mut pending: Vec<(&Symbol, Context)> = symbols
            .iter()
            .rev()
            .map(|symbol| (symbol, Context::TopLevel))
            .collect();
        let mut visited = 0_usize;
        while let Some((symbol, context)) = pending.pop() {
            visited += 1;
            if visited > MAX_SYMBOLS {
                return Err(CoreError::new(
                    ErrorCode::InvalidRequest,
                    "Default folding symbols exceed 50000 entries",
                ));
            }
            let is_function = matches!(symbol.kind, METHOD | CONSTRUCTOR | FUNCTION);
            let is_type = matches!(symbol.kind, CLASS | INTERFACE | ENUM | STRUCT);
            let wanted = if is_function {
                preferences.fold_methods_by_default
            } else if is_type {
                match context {
                    Context::TopLevel => false,
                    Context::InType => preferences.fold_nested_types_by_default,
                    Context::InFunction => preferences.fold_types_in_functions_by_default,
                }
            } else {
                false
            };
            if wanted {
                folds.extend(structural.outermost(symbol));
            }
            let child_context = if is_function {
                Context::InFunction
            } else if is_type {
                Context::InType
            } else {
                context
            };
            if let Some(children) = &symbol.children {
                pending.extend(children.iter().rev().map(|child| (child, child_context)));
            }
        }
    }

    folds.retain(|fold| !hides_visible(*fold));
    // One collapsed range per first line: the view keys collapsed ranges by
    // their first line, so keep the longest of any that share one.
    folds.sort_unstable_by(|a, b| {
        a.start_line
            .cmp(&b.start_line)
            .then(b.end_line.cmp(&a.end_line))
    });
    folds.dedup_by_key(|fold| fold.start_line);
    Ok(serde_json::json!({ "folds": folds }))
}

/// A range the view can collapse: it must span at least two lines.
fn foldable(range: &FoldRange) -> Option<Fold> {
    (range.end_line > range.start_line).then_some(Fold {
        start_line: range.start_line,
        end_line: range.end_line,
    })
}

/// A range a symbol may own: where it starts and the last line it hides.
#[derive(Clone, Copy)]
struct Structural {
    /// The first line and start column; a range without a start column starts
    /// at [`END_OF_LINE`].
    start: Position,
    end_line: u32,
}

/// The ranges a symbol may own, sorted by last line and then start position, so
/// the outermost range ending on a given line is found by binary search.
struct StructuralRanges(Vec<Structural>);

impl StructuralRanges {
    fn new(ranges: &[FoldRange]) -> Self {
        let mut folds: Vec<Structural> = ranges
            .iter()
            // A documentation comment above a method or an import block inside a
            // type is not the symbol's body.
            .filter(|range| !matches!(range.kind.as_deref(), Some(IMPORTS_KIND | COMMENT_KIND)))
            .filter_map(|range| {
                foldable(range).map(|fold| Structural {
                    start: Position {
                        line: fold.start_line,
                        utf16_column: range.start_utf16_column.unwrap_or(END_OF_LINE),
                    },
                    end_line: fold.end_line,
                })
            })
            .collect();
        folds.sort_unstable_by_key(|fold| (fold.end_line, fold.start));
        Self(folds)
    }

    /// The outermost range that starts at or after the symbol's start, before
    /// its last line, and ends on its last line or the line before. An earlier
    /// start wins; on a tie, the range ending on the last line wins.
    ///
    /// A range that lies wholly inside one of the symbol's children belongs to
    /// that child, so a class whose server gave it no range of its own does not
    /// take the range of its last method. Starts compare as positions, so a
    /// method range that starts before an anonymous class opened later on the
    /// same line stays the method's. Checking the direct children is enough: a
    /// range inside a deeper descendant is inside one of them too. For each end
    /// line only the earliest-starting range is a candidate; when a child holds
    /// it, every later-starting range with the same end is inside that child too.
    fn outermost(&self, symbol: &Symbol) -> Option<Fold> {
        let (start, last) = symbol_span(&symbol.range)?;
        let children = symbol.children.as_deref().unwrap_or_default();
        let inside_a_child = |fold: &Structural| {
            children.iter().any(|child| {
                symbol_span(&child.range).is_some_and(|(child_start, child_last)| {
                    child_start <= fold.start && fold.end_line <= child_last
                })
            })
        };
        [Some(last), last.checked_sub(1)]
            .into_iter()
            .flatten()
            .filter_map(|end_line| {
                let index = self
                    .0
                    .partition_point(|fold| (fold.end_line, fold.start) < (end_line, start));
                self.0
                    .get(index)
                    .filter(|fold| fold.end_line == end_line && fold.start.line < last)
                    .filter(|fold| !inside_a_child(fold))
                    .copied()
            })
            .min_by_key(|fold| fold.start)
            .map(|fold| Fold {
                start_line: fold.start.line,
                end_line: fold.end_line,
            })
    }
}

/// The start position and last line of a symbol. LSP ends are exclusive, so an
/// end at column zero of a later line means the symbol ended on the line before.
/// Returns `None` for a reversed range.
fn symbol_span(range: &SymbolRange) -> Option<(Position, u32)> {
    if range.end < range.start {
        return None;
    }
    let last = if range.end.utf16_column == 0 && range.end.line > range.start.line {
        range.end.line - 1
    } else {
        range.end.line
    };
    Some((range.start, last))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn all_categories() -> Value {
        json!({
            "foldImportsByDefault": true,
            "foldMethodsByDefault": true,
            "foldNestedTypesByDefault": true,
            "foldTypesInFunctionsByDefault": true,
        })
    }

    fn symbol(kind: u32, first: u32, last: u32, children: Value) -> Value {
        json!({
            "name": "s", "kind": kind,
            "range": {"start": {"line": first, "utf16Column": 0}, "end": {"line": last, "utf16Column": 1}},
            "children": children,
        })
    }

    #[test]
    fn limits_reject_oversized_requests() {
        let ranges = vec![json!({"startLine": 0, "endLine": 1}); MAX_RANGES + 1];
        let error = default_collapsed_command(json!({
            "ranges": ranges, "preferences": all_categories(),
        }))
        .unwrap_err();
        assert!(matches!(error.code, ErrorCode::InvalidRequest));

        let error = default_collapsed_command(json!({
            "ranges": [], "preferences": all_categories(),
            "visibleLines": vec![0; MAX_VISIBLE_LINES + 1],
        }))
        .unwrap_err();
        assert!(matches!(error.code, ErrorCode::InvalidRequest));

        // The symbol bound counts every nesting level, not only the top level.
        let leaf = symbol(13, 0, 0, Value::Null);
        let children = vec![leaf; MAX_SYMBOLS];
        let error = default_collapsed_command(json!({
            "ranges": [], "preferences": all_categories(),
            "symbols": [symbol(CLASS, 0, 1, json!(children))],
        }))
        .unwrap_err();
        assert!(matches!(error.code, ErrorCode::InvalidRequest));
    }

    #[test]
    fn symbols_are_not_walked_when_only_imports_are_wanted() {
        // Without a symbol category the symbol bound does not apply, because
        // the tree is never read.
        let leaf = symbol(13, 0, 0, Value::Null);
        let value = default_collapsed_command(json!({
            "ranges": [{"startLine": 0, "endLine": 2, "kind": "imports"}],
            "preferences": {
                "foldImportsByDefault": true, "foldMethodsByDefault": false,
                "foldNestedTypesByDefault": false, "foldTypesInFunctionsByDefault": false,
            },
            "symbols": vec![leaf; MAX_SYMBOLS + 1],
        }))
        .unwrap();
        assert_eq!(value, json!({"folds": [{"startLine": 0, "endLine": 2}]}));
    }
}
