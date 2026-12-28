//! Shared composer rules for API-45. Positions and highlight spans are UTF-8
//! byte offsets. This module never logs draft text, item IDs or names.

use crate::{refusal, Runtime};
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::Arc;

const MAX_TEXT: usize = 1024 * 1024;
const MAX_ITEMS: usize = 512;
const MAX_REFERENCES: usize = 64;

/// The public item kind, also carried by prompt references.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Kind {
    Command,
    Skill,
    Mcp,
}

/// A tracked selection; IDs are opaque to Core and never interpreted as paths.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reference {
    pub kind: Kind,
    pub id: String,
    pub name: String,
}

/// One candidate reported by the CLI, or read from an enabled library item.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Item {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    #[serde(
        default,
        deserialize_with = "optional_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub description: Option<String>,
    #[serde(
        default,
        deserialize_with = "optional_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub argument_hint: Option<String>,
    /// An opaque display label, not an enum or a trust assertion.
    #[serde(
        default,
        deserialize_with = "optional_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub source: Option<String>,
}

fn optional_string<'de, D: serde::Deserializer<'de>>(
    decoder: D,
) -> Result<Option<String>, D::Error> {
    String::deserialize(decoder).map(Some)
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Items {
    pub items: Vec<Item>,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with(['/', '$'])
        && !name.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn valid_identity(id: &str, name: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && valid_name(name)
}

impl Item {
    pub(crate) fn valid(&self) -> bool {
        valid_identity(&self.id, &self.name)
            && self.description.as_ref().is_none_or(|v| v.len() <= 1024)
            && self.argument_hint.as_ref().is_none_or(|v| v.len() <= 256)
            && self.source.as_ref().is_none_or(|v| v.len() <= 64)
    }
}

impl Items {
    /// Reuses the host protocol's existing invalid-parameter and limit codes.
    pub(crate) fn check(&self) -> Result<(), (&'static str, String)> {
        if self.items.len() > MAX_ITEMS {
            return Err((
                lithe_plugin_rpc::codes::HOST_LIMIT_EXCEEDED,
                "exceeds 512 composer items".into(),
            ));
        }
        let mut ids = BTreeSet::new();
        if self
            .items
            .iter()
            .any(|item| !item.valid() || !ids.insert((item.kind, &item.id)))
        {
            return Err((
                lithe_plugin_rpc::codes::HOST_INVALID_PARAMS,
                "has an invalid or repeated composer item".into(),
            ));
        }
        Ok(())
    }
}

pub(crate) fn check_references(references: &[Reference]) -> Result<(), CoreError> {
    if references.len() > MAX_REFERENCES {
        return Err(invalid(
            "agents.tooManyReferences",
            "A prompt carries at most 64 references.",
        ));
    }
    if references.iter().any(|r| !valid_identity(&r.id, &r.name)) {
        return Err(invalid(
            "agents.invalidReferences",
            "A reference needs a kind, an ID of 1–256 bytes and a valid name of 1–128 bytes.",
        ));
    }
    Ok(())
}

/// Empty references are omitted on the wire and retain the original input budget.
pub(crate) fn reference_bytes(references: &[Reference]) -> usize {
    if references.is_empty() {
        0
    } else {
        serde_json::to_vec(references)
            .expect("references serialize")
            .len()
    }
}

/// Keeps whole, whitespace-delimited tokens, then deduplicates by kind and ID.
pub(crate) fn reconcile(text: &str, references: Vec<Reference>) -> Vec<Reference> {
    let tokens: BTreeSet<_> = text.split_whitespace().collect();
    let mut seen = BTreeSet::new();
    references
        .into_iter()
        .filter(|r| {
            let prefix = if r.kind == Kind::Command { '/' } else { '$' };
            tokens.contains(format!("{prefix}{}", r.name).as_str())
                && seen.insert((r.kind, r.id.clone()))
        })
        .collect()
}

fn invalid(code: &'static str, message: &str) -> CoreError {
    refusal(ErrorCode::InvalidRequest, code, message)
}

/// Deserialization failures cannot quote draft content in a Core error or log.
pub(crate) fn decode<T: serde::de::DeserializeOwned>(payload: Value) -> Result<T, CoreError> {
    serde_json::from_value(payload)
        .map_err(|_| invalid("agents.invalidPayload", "Invalid agent composer payload."))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnalyzeRequest {
    text: String,
    cursor: usize,
}

fn analyze(text: &str, cursor: usize) -> Result<Value, CoreError> {
    if text.len() > MAX_TEXT {
        return Err(invalid(
            "agents.invalidComposerText",
            "Composer text is at most 1 MiB.",
        ));
    }
    if !text.is_char_boundary(cursor) {
        return Err(invalid(
            "agents.invalidComposerCursor",
            "Cursor must be a UTF-8 byte boundary within text.",
        ));
    }
    let start = text[..cursor]
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8());
    let token = &text[start..cursor];
    let trigger = token.chars().next();
    let kind = match trigger {
        Some('/') => "command",
        Some('$' | '¥') => "resource",
        Some('@') => "file",
        _ => {
            return Ok(
                json!({"active":false,"triggerKind":null,"replaceStart":cursor,"replaceEnd":cursor,"query":""}),
            )
        }
    };
    let end = text[cursor..]
        .char_indices()
        .find(|(_, c)| c.is_whitespace())
        .map_or(text.len(), |(i, _)| cursor + i);
    Ok(
        json!({"active":true,"triggerKind":kind,"replaceStart":start,"replaceEnd":end,"query":&token[trigger.expect("active trigger").len_utf8()..]}),
    )
}

pub(crate) fn analyze_command(payload: Value) -> Result<Value, CoreError> {
    let request: AnalyzeRequest = decode(payload)?;
    analyze(&request.text, request.cursor)
}

/// Case-insensitive Unicode scalar matching with spans into the original name.
/// Lowercase expansion maps back to the original scalar's byte interval.
fn matching(name: &str, query: &str) -> Option<(u8, Vec<[usize; 2]>)> {
    let mut chars = Vec::new();
    let mut ranges = Vec::new();
    for (start, c) in name.char_indices() {
        for folded in c.to_lowercase() {
            chars.push(folded);
            ranges.push([start, start + c.len_utf8()]);
        }
    }
    let query: Vec<_> = query.chars().flat_map(char::to_lowercase).collect();
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    let (rank, indices) = if let Some(start) = chars.windows(query.len()).position(|v| v == query) {
        (
            u8::from(start != 0),
            (start..start + query.len()).collect::<Vec<_>>(),
        )
    } else {
        let mut indices = Vec::new();
        let mut from = 0;
        for c in query {
            let at = chars[from..].iter().position(|v| *v == c)? + from;
            indices.push(at);
            from = at + 1;
        }
        (2, indices)
    };
    let mut spans: Vec<[usize; 2]> = Vec::new();
    for at in indices {
        let range = ranges[at];
        if let Some(last) = spans.last_mut().filter(|last| last[1] >= range[0]) {
            last[1] = last[1].max(range[1]);
        } else {
            spans.push(range);
        }
    }
    Some((rank, spans))
}

pub(crate) fn suggest(runtime: &Arc<Runtime>, payload: Value) -> Result<Value, CoreError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        text: String,
        cursor: usize,
        #[serde(default, deserialize_with = "optional_string")]
        session: Option<String>,
        #[serde(default, deserialize_with = "optional_string")]
        agent: Option<String>,
        #[serde(default = "default_limit")]
        limit: usize,
    }
    fn default_limit() -> usize {
        50
    }
    let request: Request = decode(payload)?;
    if !(1..=50).contains(&request.limit) {
        return Err(invalid(
            "agents.invalidComposerLimit",
            "Composer limit is between 1 and 50.",
        ));
    }
    let analysis = analyze(&request.text, request.cursor)?;
    let mut out = json!({"analysis":analysis,"source":"none","items":[]});
    if analysis["active"] != true || analysis["triggerKind"] == "file" {
        return Ok(out);
    }
    let mut agent = request.agent;
    let mut items = None;
    if let Some(id) = request.session {
        let session = runtime.live.session(&id)?;
        let key = crate::catalog::record_key(&session.plugin_id, &session.agent_id);
        if agent.as_ref().is_some_and(|a| a != &key) {
            return Err(invalid(
                "agents.unknownAgent",
                "The session belongs to another agent.",
            ));
        }
        agent = Some(key);
        items = session.lock_turns().composer_items.clone();
    }
    let items = match items {
        Some(items) => {
            out["source"] = json!("session");
            items
        }
        None => match agent {
            Some(key) => {
                out["source"] = json!("library");
                Arc::new(runtime.library.composer_items(runtime, &key)?)
            }
            None => Arc::new(Vec::new()),
        },
    };
    let command = analysis["triggerKind"] == "command";
    let query = analysis["query"].as_str().unwrap_or_default();
    let mut matches: Vec<_> = items
        .iter()
        .filter(|item| (item.kind == Kind::Command) == command)
        .filter_map(|item| {
            matching(&item.name, query)
                .map(|(rank, spans)| (rank, item.name.to_lowercase(), item, spans))
        })
        .collect();
    matches.sort_by(|a, b| {
        (a.0, &a.1, &a.2.name, a.2.kind, &a.2.id).cmp(&(b.0, &b.1, &b.2.name, b.2.kind, &b.2.id))
    });
    out["items"] = json!(matches
        .into_iter()
        .take(request.limit)
        .map(|(_, _, item, spans)| {
            let mut value = serde_json::to_value(item).expect("composer item serializes");
            value["matchSpans"] = json!(spans);
            value["insertText"] =
                json!(format!("{}{} ", if command { '/' } else { '$' }, item.name));
            value
        })
        .collect::<Vec<_>>());
    Ok(out)
}

pub(crate) fn reconcile_command(payload: Value) -> Result<Value, CoreError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        text: String,
        references: Vec<Reference>,
    }
    let request: Request = decode(payload)?;
    if request.text.len() > MAX_TEXT {
        return Err(invalid(
            "agents.invalidComposerText",
            "Composer text is at most 1 MiB.",
        ));
    }
    check_references(&request.references)?;
    Ok(json!({"references":reconcile(&request.text, request.references)}))
}
