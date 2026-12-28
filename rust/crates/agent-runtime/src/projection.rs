//! In-memory transcript shared by live turns and the history pages loaded into a view.
//! Only accepted events enter this model; native controls keep their own draft and scroll state.

pub(crate) mod command;
mod history;
#[cfg(test)]
mod tests;
mod wire;

use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};

const MAX_ROWS: usize = 2000;
const MAX_BYTES: usize = 4 << 20;
const MAX_TEXT: usize = 256 << 10;
const MAX_OUTPUT: usize = 16 << 10;
const RECORD_BASE: u64 = 1 << 62;
const RECORD_FLOOR: u64 = 1 << 61;
const PAGE_BYTES: usize = 512 << 10;

// Numeric discriminants are part of the desktop row contract.
const USER: u8 = 0;
const ASSISTANT: u8 = 1;
const THOUGHT: u8 = 2;
const TOOL: u8 = 3;
const NOTICE: u8 = 4;
// Index namespace only, never sent as a row kind.
const TOOL_MIRROR_KEY: u8 = 5;

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn prefix(s: &str, bytes: usize) -> &str {
    &s[..s.floor_char_boundary(bytes.min(s.len()))]
}

fn tail(s: &str) -> &str {
    &s[s.ceil_char_boundary(s.len().saturating_sub(MAX_OUTPUT))..]
}

/// Resolve a reported change lexically; a deleted or moved file need not exist on disk.
fn changed_path(cwd: &std::path::Path, raw: &str) -> String {
    use std::path::{Component, PathBuf};
    if cwd.as_os_str().is_empty() {
        return raw.into();
    }
    let joined = cwd.join(raw);
    let mut clean = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir if clean.file_name().is_some() => {
                clean.pop();
            }
            Component::ParentDir if clean.has_root() => {}
            part => clean.push(part.as_os_str()),
        }
    }
    if clean.as_os_str().is_empty() {
        ".".into()
    } else {
        clean.to_string_lossy().into_owned()
    }
}

// A changed path can also appear in the session, turn and reply file lists.
fn location_bytes(cwd: &std::path::Path, path: &str, indexed: bool) -> usize {
    let payload = std::mem::size_of::<crate::events::ToolLocation>() + path.len();
    if !indexed {
        return payload;
    }
    let base = if std::path::Path::new(path).is_relative() {
        cwd.as_os_str().len() + 1
    } else {
        0
    };
    payload + 3 * (std::mem::size_of::<String>() + path.len() + base)
}

/// One retained row. Serial is stable across replacements, trims and historical prepends.
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    kind: u8,
    serial: u64,
    turn: u64,
    // Disk provenance is independent of the turn number assigned on CLI restart.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    recorded: bool,
    // A source message ID without a tool call is only for deduplicating disk mirrors.
    #[serde(skip)]
    mirror_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    attachments: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    references: Vec<crate::composer::Reference>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    supplement: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    status: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    tool_kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    command: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    locations: Vec<crate::events::ToolLocation>,
    #[serde(skip_serializing_if = "String::is_empty")]
    output: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    diff: Option<crate::events::ToolDiff>,
    #[serde(skip_serializing_if = "String::is_empty")]
    level: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    code: String,
    at_ms: i64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    retryable: bool,
}

impl Row {
    fn size(&self, cwd: &std::path::Path) -> usize {
        let indexed = matches!(self.tool_kind.as_str(), "edit" | "delete" | "move");
        64 + self.id.len()
            + self.mirror_id.len()
            + self.text.len()
            + self
                .locations
                .iter()
                .map(|l| location_bytes(cwd, &l.path, indexed))
                .sum::<usize>()
            + self.title.len()
            + self.command.len()
            + self.output.len()
            + self.diff.as_ref().map_or(0, |d| {
                64 + location_bytes(cwd, &d.path, true)
                    + d.new_text.len()
                    + d.old_text.as_deref().unwrap_or_default().len()
            })
            + self.attachments.iter().map(|s| s.len() + 16).sum::<usize>()
            + self
                .references
                .iter()
                .map(|r| r.id.len() + r.name.len() + 32)
                .sum::<usize>()
    }

    fn key(&self) -> Option<(bool, u8, String)> {
        if !self.recorded && self.turn >= RECORD_FLOOR {
            return None;
        }
        if !self.mirror_id.is_empty() {
            return Some((true, TOOL_MIRROR_KEY, self.mirror_id.clone()));
        }
        (!self.id.is_empty() && self.kind <= TOOL)
            .then(|| (self.recorded, self.kind, self.id.clone()))
    }

    fn set_text(&mut self, original: &str) {
        self.text = prefix(original, MAX_TEXT).into();
        self.retryable = self.kind == USER
            && !self.supplement
            && self.turn != 0
            && original.len() <= MAX_TEXT
            && (!self.text.is_empty() || !self.attachments.is_empty());
    }

    fn tool_update(&mut self, later: &Value, recorded: bool, cwd: &std::path::Path) {
        for (target, value) in [
            (&mut self.status, text(later, "status")),
            (&mut self.tool_kind, text(later, "toolKind")),
            (&mut self.title, prefix(text(later, "title"), 1024)),
            (
                &mut self.command,
                prefix(text(later, "command"), MAX_OUTPUT),
            ),
            (
                &mut self.output,
                tail(text(later, if recorded { "text" } else { "output" })),
            ),
        ] {
            if !value.is_empty() {
                target.clear();
                target.push_str(value);
            }
        }
        if let Some(diff) = later["diff"].as_object() {
            self.diff = Some(crate::events::ToolDiff {
                path: prefix(
                    diff.get("path").and_then(Value::as_str).unwrap_or_default(),
                    1024,
                )
                .into(),
                old_text: diff
                    .get("oldText")
                    .and_then(Value::as_str)
                    .map(|s| prefix(s, MAX_TEXT).into()),
                new_text: prefix(
                    diff.get("newText")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                    MAX_TEXT,
                )
                .into(),
            });
        }
        if let Some(locations) = later["locations"].as_array().filter(|a| !a.is_empty()) {
            let mut budget = 4 * MAX_TEXT;
            self.locations = locations
                .iter()
                .filter_map(|v| {
                    let path = text(v, "path");
                    // Keep whole, usable paths. A status update may later turn a read into an edit.
                    let cost = location_bytes(cwd, path, true);
                    budget = budget.checked_sub(cost)?;
                    Some(crate::events::ToolLocation {
                        path: path.into(),
                        line: v["line"].as_u64(),
                    })
                })
                .collect();
        }
        if self.at_ms == 0 {
            self.at_ms = later["atMs"].as_i64().unwrap_or_default();
        }
    }
}

/// The replay log contains row edits, bounded independently of retained history.
/// A reader which falls behind replaces its local rows from bounded snapshot pages.
#[derive(Default)]
pub(crate) struct Projection {
    pub(super) cwd: std::path::PathBuf,
    rows: Vec<Row>,
    index: HashMap<(bool, u8, String), usize>,
    serial: u64,
    opening: Option<usize>,
    bytes: usize,
    trimmed: usize,
    lost_output: usize,
    low: u64,
    high: u64,
    revision: u64,
    ticket: u64,
    pub(crate) owner: Option<String>,
    // Frames and snapshots can outlive the last recorded row in the current window.
    has_record_cache: bool,
    restarted: bool,
    last_page: Option<(u64, u64, bool)>,
    journal: VecDeque<(u64, Value, usize)>,
    journal_bytes: usize,
    wire: wire::Frames,
    // Pin one multi-page read so continuous output cannot force a reader back
    // to the first page. A history mutation or view release discards the pin.
    snapshot: Option<(u64, Vec<Row>)>,
    header: Value,
    header_revision: u64,
    files: Value,
    files_revision: u64,
}

impl Projection {
    pub(crate) fn new() -> Self {
        Self {
            header: json!({"activeTurn":0,"canPrompt":true}),
            files: json!({"session":[],"turns":{}}),
            ..Self::default()
        }
    }

    /// A restarted CLI starts numbering turns at one again. Keep the source window's
    /// row identities and page boundaries, and give its finished turns historical IDs. A last
    /// prompt sent here can still be sent again, as the CLI goes on with its session; one read
    /// from the agent's record may not be what the user typed.
    pub(crate) fn resume_rows(&mut self, source: &Self, include_history: bool) {
        self.rows.extend(
            source
                .rows
                .iter()
                .filter(|row| include_history || !row.recorded)
                .cloned(),
        );
        self.has_record_cache = self.rows.iter().any(|row| row.recorded);
        self.serial = source.serial;
        self.low = if source.low == 0 {
            RECORD_BASE
        } else {
            source.low
        };
        self.high = source.high.max(RECORD_BASE);
        let mut turns = HashMap::new();
        for row in &mut self.rows {
            if row.turn < RECORD_FLOOR && row.turn != 0 {
                row.turn = *turns.entry(row.turn).or_insert_with(|| {
                    self.high += 1;
                    self.high
                });
            }
            row.retryable &= !row.recorded;
        }
        self.trimmed = source.trimmed;
        self.lost_output = source.lost_output;
        self.ticket = source.ticket;
        self.last_page = if include_history {
            source.last_page
        } else {
            None
        };
        self.reindex();
        self.trim();
        self.opening = self.opening.filter(|&at| self.rows[at].retryable);
        self.changed_files();
    }

    /// The state reader can see exit ahead of the wait cursor. The host drains
    /// through this sequence to deliver every final recovery and notification.
    pub(crate) fn set_exit_sequence(&mut self, seq: u64) {
        self.header["exitSequence"] = seq.into();
    }

    pub(crate) fn can_retry(&self, serial: u64, text: &str, paths: &[&str]) -> bool {
        self.header["canPrompt"] == true
            && self
                .opening
                .and_then(|i| self.rows.get(i))
                .is_some_and(|r| {
                    r.serial == serial && r.retryable && r.text == text && r.attachments == paths
                })
    }

    fn reindex(&mut self) {
        self.index.clear();
        self.opening = None;
        self.bytes = 0;
        for (at, row) in self.rows.iter().enumerate() {
            if row.kind == USER && !row.supplement {
                self.opening = Some(at);
            }
            if let Some(key) = row.key() {
                self.index.insert(key, at);
            }
            self.bytes += row.size(&self.cwd);
        }
    }

    fn trim(&mut self) -> usize {
        let mut cut = 0;
        while self.rows.len() > 1 && (self.rows.len() > MAX_ROWS || self.bytes > MAX_BYTES) {
            let n = (self.rows.len() / 4).max(1);
            self.rows.drain(..n);
            self.reindex();
            cut += n;
        }
        self.trimmed += cut;
        cut
    }

    fn changed_files(&mut self) {
        let mut all = Vec::new();
        let mut turns = std::collections::BTreeMap::<u64, Vec<String>>::new();
        let mut seen = HashSet::new();
        let mut turn_seen = HashSet::new();
        let mut spans = std::collections::BTreeMap::<u64, Vec<String>>::new();
        let mut span_seen = HashSet::new();
        let mut previous = None;
        let mut span = 0;
        for row in &self.rows {
            if row.kind == USER {
                previous = None;
                continue;
            }
            if previous != Some(row.turn) || row.turn == 0 {
                span = row.serial;
                previous = Some(row.turn)
            }
            if row.kind != TOOL {
                continue;
            }
            let locations = row
                .locations
                .iter()
                .filter(|_| matches!(row.tool_kind.as_str(), "edit" | "delete" | "move"))
                .map(|l| l.path.as_str());
            let paths = row.diff.iter().map(|d| d.path.as_str()).chain(locations);
            for raw in paths.filter(|p| !p.is_empty()) {
                let path = changed_path(&self.cwd, raw);
                if seen.insert(path.clone()) {
                    all.push(path.clone());
                }
                if span_seen.insert((span, path.clone())) {
                    spans.entry(span).or_default().push(path.clone());
                }
                if turn_seen.insert((row.turn, path.clone())) {
                    turns.entry(row.turn).or_default().push(path);
                }
            }
        }
        let next = json!({"session":all,"turns":turns,"spans":spans});
        if self.files != next {
            self.files = next;
            self.files_revision = self.revision;
        }
    }

    fn log_edit(&mut self, edit: Value) {
        let size = edit.to_string().len();
        self.journal_bytes += size;
        self.journal.push_back((self.revision, edit, size));
        while self.journal.len() > 512 || self.journal_bytes > MAX_BYTES {
            if let Some((_, _, n)) = self.journal.pop_front() {
                self.journal_bytes -= n
            }
        }
    }

    fn append(&mut self, mut row: Row) -> usize {
        self.serial += 1;
        row.serial = self.serial;
        let at = self.rows.len();
        if row.kind == USER && !row.supplement {
            self.opening = Some(at);
        }
        if let Some(key) = row.key() {
            self.index.insert(key, at);
        }
        self.bytes += row.size(&self.cwd);
        self.rows.push(row);
        at
    }

    /// Applies an event under the same lock that assigns its delivery sequence.
    pub(crate) fn event(&mut self, e: &Value) {
        let turn = e["turn"].as_u64().unwrap_or_default();
        let kind = text(e, "kind");
        self.revision += 1;
        let mut files = false;
        let mut edit = Value::Null;
        match kind {
            "message" => {
                let id = text(e, "messageID");
                let role = if e["role"] == "thought" {
                    THOUGHT
                } else {
                    ASSISTANT
                };
                let data = text(e, "text");
                if let Some(&at) = self.index.get(&(false, role, id.into())) {
                    let row = &mut self.rows[at];
                    let before = row.text.len();
                    if e["delta"] == true {
                        let add = prefix(data, MAX_TEXT - before);
                        row.text.push_str(add);
                        edit = json!({"at":at,"append":add});
                    } else {
                        row.text = prefix(data, MAX_TEXT).into();
                        edit = json!({"at":at,"row":row});
                    }
                    self.bytes = self.bytes - before + row.text.len();
                } else {
                    let at = self.append(Row {
                        kind: role,
                        turn,
                        id: id.into(),
                        text: prefix(data, MAX_TEXT).into(),
                        ..Row::default()
                    });
                    edit = json!({"at":at,"row":self.rows[at]});
                }
            }
            "toolCall" => {
                let id = text(e, "toolCallID");
                let at = if let Some(&at) = self.index.get(&(false, TOOL, id.into())) {
                    at
                } else {
                    self.append(Row {
                        kind: TOOL,
                        turn,
                        id: id.into(),
                        ..Row::default()
                    })
                };
                let row = &mut self.rows[at];
                let before = row.size(&self.cwd);
                files = e.get("locations").is_some()
                    || e.get("toolKind").is_some()
                    || e.get("diff").is_some();
                row.tool_update(e, false, &self.cwd);
                self.bytes = self.bytes - before + row.size(&self.cwd);
                edit = json!({"at":at,"row":row});
            }
            "promptDispatched" | "inputResolved"
                if kind == "promptDispatched" || e["accepted"] == true =>
            {
                if let Some(content) = e.get("content").filter(|v| v.is_object()) {
                    let mut row = Row {
                        turn,
                        id: text(content, "id").into(),
                        attachments: content["attachments"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|v| text(v, "path").into())
                            .collect(),
                        supplement: kind == "inputResolved",
                        references: content
                            .get("references")
                            .and_then(|r| serde_json::from_value(r.clone()).ok())
                            .unwrap_or_default(),
                        ..Row::default()
                    };
                    row.set_text(text(content, "text"));
                    let at = self.append(row);
                    edit = json!({"at":at,"row":self.rows[at]});
                }
            }
            "promptRetracted" => {
                if let Some(at) = self.rows.iter().position(|r| {
                    r.kind == 0
                        && r.turn < RECORD_FLOOR
                        && r.id == text(e, "input")
                        && (!r.id.is_empty() || r.turn == turn)
                }) {
                    self.rows.remove(at);
                    self.reindex();
                    edit = json!({"at":at,"remove":true});
                }
            }
            "notice" | "turnEnded" => {
                if kind == "notice" || !matches!(text(e, "reason"), "" | "completed") {
                    let notice = kind == "notice";
                    let at = self.append(Row {
                        kind: NOTICE,
                        turn: if notice {
                            self.header["activeTurn"].as_u64().unwrap_or(0)
                        } else {
                            turn
                        },
                        level: if notice { text(e, "level") } else { "warning" }.into(),
                        code: prefix(
                            text(e, if notice { "code" } else { "reason" }),
                            if notice { 128 } else { 64 },
                        )
                        .into(),
                        text: prefix(text(e, if notice { "text" } else { "message" }), MAX_TEXT)
                            .into(),
                        ..Row::default()
                    });
                    edit = json!({"at":at,"row":self.rows[at]});
                }
            }
            "outputLineDropped" => self.lost_output += 1,
            _ => {}
        }
        let cut = self.trim();
        if cut > 0 {
            edit["cut"] = cut.into();
        }
        if files || cut > 0 {
            self.changed_files()
        }
        let h = &mut self.header;
        match kind {
            "started" => {
                h["pluginID"] = e["pluginID"].clone();
                h["agentID"] = e["agentID"].clone();
                if let Some(v) = e.get("resume") {
                    h["agentSessionID"] = v.clone()
                }
            }
            "session" => {
                for k in ["agentSessionID", "model", "effort", "agentVersion"] {
                    if let Some(v) = e
                        .get(k)
                        .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                    {
                        h[k] = v.clone()
                    }
                }
            }
            "interactionState" => {
                h["interaction"] = e.clone();
                h["activeTurn"] = e["activeTurn"].clone();
                h["canPrompt"] = e["canPrompt"].clone();
            }
            "turnStarted" => {
                h["activeTurn"] = turn.into();
                h["canPrompt"] = false.into();
            }
            "turnEnded" => {
                if h["activeTurn"] == turn {
                    h["activeTurn"] = 0.into();
                    h["canPrompt"] = h["interaction"].is_null().into();
                }
                if let Some(p) = h["pending"].as_array_mut() {
                    p.retain(|v| v["turn"] != turn)
                }
            }
            "permissionRequested" | "permissionDecided" => {
                if !h["pending"].is_array() {
                    h["pending"] = json!([])
                }
                let p = h["pending"].as_array_mut().expect("pending list");
                p.retain(|v| v["permission"] != e["permission"]);
                if kind == "permissionRequested" {
                    p.push(e.clone())
                }
            }
            "plan" => h["plan"] = e["entries"].clone(),
            "configOptions" => h["configOptions"] = e["configOptions"].clone(),
            "composerItems" => h["composerItems"] = e["items"].clone(),
            "usage" => {
                let mut usage = e.clone();
                if text(e, "model").is_empty() {
                    usage["model"] = h["model"].clone()
                }
                h["usage"] = usage;
            }
            "rateLimits" => {
                h["rateLimits"] = e["windows"].clone();
                h["ratePlan"] = e["plan"].clone();
            }
            "exited" => {
                h["exit"] = json!({"reason":e["reason"],"exitCode":e["exitCode"],"stderrTail":e["stderrTail"]});
                h["activeTurn"] = 0.into();
                h["pending"] = Value::Null;
                h["configOptions"] = Value::Null;
                h["composerItems"] = Value::Null;
                h["interaction"] = Value::Null;
                h["canPrompt"] = false.into();
            }
            _ => {
                self.log_edit(edit);
                return;
            }
        }
        self.header_revision = self.revision;
        self.log_edit(edit);
    }

    /// The common streaming case fits in the wait reply. Combine adjacent
    /// suffixes for the same retained row, preserving the reader's base version.
    pub(crate) fn inline_text(&self, after: u64) -> Option<Value> {
        let count = usize::try_from(self.revision.checked_sub(after)?).ok()?;
        if count == 0 || count > self.journal.len() {
            return None;
        }
        let mut edits = self.journal.range(self.journal.len() - count..);
        let first = &edits.next()?.1;
        let at = first.get("at")?.as_u64()?;
        let suffix = first.get("append")?.as_str()?;
        if first.get("cut").is_some() || suffix.len() > 4096 {
            return None;
        }
        let mut combined = suffix.to_owned();
        for (_, edit, _) in edits {
            let next = edit.get("append")?.as_str()?;
            if edit["at"] != at || edit.get("cut").is_some() || combined.len() + next.len() > 4096 {
                return None;
            }
            combined.push_str(next);
        }
        Some(
            json!({"revision":self.revision,"at":at,"text":combined,"room":self.rows.len()<MAX_ROWS*3/4 && self.bytes<MAX_BYTES*3/4,"ticket":self.ticket,"dropped":self.trimmed+self.lost_output}),
        )
    }

    /// Reads an ordered batch or a snapshot window after journal eviction.
    pub(crate) fn read(&mut self, after: u64, offset: usize, snapshot: Option<u64>) -> Value {
        let reset = after == 0
            || snapshot.is_some()
            || after > self.revision
            || self
                .journal
                .front()
                .map_or(after < self.revision, |(first, _, _)| {
                    after.saturating_add(1) < *first
                });
        let opening = self.opening.map_or(0, |at| self.rows[at].serial);
        let mut out = json!({"opening":opening,"reset":reset,"ticket":self.ticket,"revision":self.revision,"dropped":self.trimmed+self.lost_output,"trimmed":self.trimmed,"outputDropped":self.lost_output,"room":self.rows.len()<MAX_ROWS*3/4 && self.bytes<MAX_BYTES*3/4});
        if reset {
            let pinned = self.snapshot.as_ref().filter(|(v, _)| Some(*v) == snapshot);
            let (revision, rows, start) = match pinned {
                Some((v, rows)) => (*v, rows.as_slice(), offset.min(rows.len())),
                None => (self.revision, self.rows.as_slice(), 0),
            };
            let mut bytes = 0;
            let rows_in_page: Vec<_> = rows[start..]
                .iter()
                .take(128)
                .take_while(|r| {
                    if bytes > 0 && bytes + r.size(&self.cwd) > PAGE_BYTES {
                        return false;
                    }
                    bytes += r.size(&self.cwd);
                    true
                })
                .collect();
            let next = start + rows_in_page.len();
            out["revision"] = revision.into();
            out["start"] = start.into();
            out["rows"] = json!(rows_in_page);
            if next < rows.len() {
                out["nextOffset"] = next.into();
                if pinned.is_none() {
                    self.snapshot = Some((self.revision, self.rows.clone()));
                }
            } else {
                self.snapshot = None;
                out["more"] = (revision < self.revision).into();
            }
            if start == 0 {
                out["header"] = self.header.clone();
                out["files"] = self.files.clone();
            }
            return out;
        } else {
            let mut bytes = 0;
            let mut next = after;
            let edits: Vec<_> = self
                .journal
                .iter()
                .filter(|(r, _, _)| *r > after)
                .take(256)
                .take_while(|(_, _, n)| {
                    if bytes != 0 && bytes + n > PAGE_BYTES {
                        return false;
                    }
                    bytes += n;
                    true
                })
                .filter_map(|(r, edit, _)| {
                    next = *r;
                    (!edit.is_null()).then_some(edit)
                })
                .collect();
            out["edits"] = json!(edits);
            out["more"] = (next < self.revision).into();
            out["revision"] = next.into();
        }
        let delivered = out["revision"].as_u64().unwrap_or_default();
        if after < self.header_revision && delivered >= self.header_revision {
            out["header"] = self.header.clone()
        }
        if after < self.files_revision && delivered >= self.files_revision {
            out["files"] = self.files.clone()
        }
        out
    }
}
