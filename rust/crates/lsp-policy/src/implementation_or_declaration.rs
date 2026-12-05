//! Whether a go-to-implementation gesture shows the implementations or falls
//! back to the declaration (`lsp.implementationOrDeclaration`).
//!
//! Go to Implementation that leaves the caret where it was looks like a dead
//! shortcut. That happens in two cases: the symbol has no implementations (a
//! class without subclasses), and the gesture was made in the header of the
//! only implementing declaration (`class AA extends A`, on `A`), where the
//! answer is the `AA` on the same line. In both the user wants the symbol
//! itself, so hosts ask for its definition instead. Core owns the decision so
//! every host and gesture agree.

use lithe_protocol::{CoreError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};

/// The most implementation locations one decision accepts. Hosts cap the
/// answer they present well below this, so more is a malformed request.
const MAX_IMPLEMENTATIONS: usize = 100;

/// Zero-based line and UTF-16 column, as the host's semantic requests use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Position {
    line: u32,
    utf16_column: u32,
}

/// A half-open range; `start` never follows `end`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Range {
    start: Position,
    end: Position,
}

/// One implementation location as the host received it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Place {
    uri: String,
    range: Range,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    /// The document the gesture was made in, as the semantic request named it.
    uri: String,
    /// Where the gesture was made: the caret or the clicked character.
    position: Position,
    /// The implementation answer for that position, in the server's order.
    implementations: Vec<Place>,
}

/// Returns `{ action }`: `declaration` when the answer is empty or every
/// implementation is the declaration whose header the gesture was made in,
/// otherwise `implementations`.
///
/// A location is that declaration when it is in the same document, starts on
/// the gesture's line and does not contain the position. A location that
/// contains the position (end included, because an editor resolves the
/// identifier left of the caret) is the gesture's own symbol, which has no
/// other declaration to open.
pub fn decide_command(payload: Value) -> Result<Value, CoreError> {
    let request: Request = serde_json::from_value(payload).map_err(|error| {
        invalid("Invalid implementation-or-declaration request").with_details(error.to_string())
    })?;
    if request.uri.is_empty()
        || request.implementations.len() > MAX_IMPLEMENTATIONS
        || request
            .implementations
            .iter()
            .any(|place| place.uri.is_empty() || place.range.end < place.range.start)
    {
        return Err(invalid("Invalid implementation-or-declaration request"));
    }
    let enclosing_header = |place: &Place| {
        place.uri == request.uri
            && place.range.start.line == request.position.line
            && !(place.range.start <= request.position && request.position <= place.range.end)
    };
    let declaration = request.implementations.iter().all(enclosing_header);
    Ok(json!({ "action": if declaration { "declaration" } else { "implementations" } }))
}

fn invalid(message: &str) -> CoreError {
    CoreError::new(ErrorCode::InvalidRequest, message)
}
