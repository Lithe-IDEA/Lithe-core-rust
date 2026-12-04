//! The part of an agent's instruction file Lithe writes (plan API-45), and
//! the commands that write it, keep it in step with the library and move the
//! user's own text into the library.
//!
//! Lithe writes only its block: the lines between a begin line and an end
//! line. Every other line of the file is the user's and is kept byte for
//! byte; a new block goes after the user's text, and the block is taken out
//! when the library gives the agent nothing. The only text outside the block
//! Core touches is blank lines next to it, which it reduces to one. A file
//! that is not UTF-8 is read as unreadable and never written.
//!
//! `state.json` keeps, per agent, the SHA-256 of the text Core last put in
//! the block. A block that holds neither that text nor what the library gives
//! now was edited outside Lithe, and is replaced only when the user confirms
//! (`replace`). A Core that predates blocks kept the digest of the whole file
//! it wrote, so a file without a block that matches it is Lithe's text
//! throughout, and becomes a block of its own.

use super::{
    agent_paths, backups, check_name, digest, ensure_directory, invalid_change, invalid_library,
    is_item_id, not_granted, read_bounded, read_failure, real_file, refusal, revision_changed,
    too_large_file, unknown_item, write_failed, write_replacing, AgentPaths, Change, Config,
    InstructionSet, Instructions, Library, LibraryData, ReadFailure, StateFile,
    INSTRUCTIONS_BACKUP_ID, MAX_INSTRUCTIONS_FILE_BYTES,
};
use crate::catalog::CatalogAgent;
use crate::{log, Runtime};
use lithe_protocol::{CoreError, ErrorCode};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Instant;

/// The line Core writes before its block.
const BLOCK_BEGIN: &str = "<!-- lithe:begin (written by Lithe from the agent library) -->";
/// The line Core writes after its block.
const BLOCK_END: &str = "<!-- lithe:end -->";
/// A line that, trimmed, starts with this and ends with `-->` begins a
/// block, whatever words follow, so a begin line the user edited still
/// begins the block.
const BEGIN_PREFIX: &str = "<!-- lithe:begin";
/// Likewise for the line that ends a block.
const END_PREFIX: &str = "<!-- lithe:end";
/// What every marker line starts with. Library text that holds it gets
/// [`INERT_PREFIX`] instead, so no line of it can begin or end a block.
const MARKER_PREFIX: &str = "<!-- lithe:";
const INERT_PREFIX: &str = "<!-- lithe :";

/// The text Core puts in an agent's block for the library's composed text:
/// line breaks as `\n`, and every marker made inert.
pub(super) fn block_text(composed: &str) -> String {
    composed
        .replace("\r\n", "\n")
        .replace(MARKER_PREFIX, INERT_PREFIX)
}

// ---------------------------------------------------------------------------
// The file's layout.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Marker {
    Begin,
    End,
}

fn marker(line: &str) -> Option<Marker> {
    let line = line.trim();
    if !line.ends_with("-->") {
        return None;
    }
    if line.starts_with(BEGIN_PREFIX) {
        Some(Marker::Begin)
    } else if line.starts_with(END_PREFIX) {
        Some(Marker::End)
    } else {
        None
    }
}

/// An instruction file taken apart.
#[derive(Debug, Default)]
struct Layout {
    /// The user's text before the first block, byte for byte.
    before: String,
    /// The user's text after the first block, byte for byte, without later
    /// blocks and stray marker lines.
    after: String,
    /// The text inside each complete block, in file order, line breaks as
    /// `\n`.
    blocks: Vec<String>,
    /// Marker lines in no complete block: an end line no begin line opened,
    /// or a begin line no end line follows.
    strays: usize,
}

/// Takes an instruction file apart. A block runs from a begin line to the
/// first end line after it, so a begin line inside a block is part of that
/// block's text, and an end line after it is a stray.
fn layout(file: &str) -> Layout {
    let lines: Vec<&str> = file.split_inclusive('\n').collect();
    let markers: Vec<Option<Marker>> = lines.iter().map(|line| marker(line)).collect();
    // The first end line at or after each line, found in one pass from the
    // end, so a file of many begin lines without an end stays linear.
    let mut next_end = vec![None; lines.len() + 1];
    for index in (0..lines.len()).rev() {
        next_end[index] = if markers[index] == Some(Marker::End) {
            Some(index)
        } else {
            next_end[index + 1]
        };
    }
    let mut layout = Layout::default();
    let mut index = 0;
    while index < lines.len() {
        match markers[index] {
            Some(Marker::Begin) => {
                if let Some(end) = next_end[index + 1] {
                    let inner = lines[index + 1..end].concat().replace("\r\n", "\n");
                    layout.blocks.push(inner);
                    index = end + 1;
                    continue;
                }
                layout.strays += 1;
            }
            Some(Marker::End) => layout.strays += 1,
            None if layout.blocks.is_empty() => layout.before.push_str(lines[index]),
            None => layout.after.push_str(lines[index]),
        }
        index += 1;
    }
    layout
}

/// `text` without the blank lines it ends with; its last line keeps its
/// line break.
fn without_trailing_blank_lines(text: &str) -> &str {
    let Some(last) = text.rfind(|c: char| !c.is_whitespace()) else {
        return "";
    };
    match text[last..].find('\n') {
        Some(offset) => &text[..=last + offset],
        None => text,
    }
}

/// `text` without the blank lines it starts with; its first line keeps its
/// indentation.
fn without_leading_blank_lines(text: &str) -> &str {
    let Some(first) = text.find(|c: char| !c.is_whitespace()) else {
        return "";
    };
    match text[..first].rfind('\n') {
        Some(newline) => &text[newline + 1..],
        None => text,
    }
}

/// The user's own text: what is outside the blocks, without the blank
/// lines around it, line breaks as `\n` and no final line break. This is
/// what an import moves into the library, and its lines are `ownLines`.
fn own_text(layout: &Layout) -> String {
    [&layout.before, &layout.after]
        .into_iter()
        .map(|part| without_trailing_blank_lines(without_leading_blank_lines(part)))
        .filter(|part| !part.is_empty())
        .map(|part| {
            part.replace("\r\n", "\n")
                .trim_end_matches('\n')
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The file with its block holding `text` (from [`block_text`]), or without
/// a block when `text` is empty; without the user's text too unless
/// `keep_own`. Every other block and stray marker line goes. The block
/// stays where the first one was, a new one goes after the user's text, and
/// the parts are one blank line apart. Line breaks in the block follow the
/// file's: `\r\n` when the file has any.
fn rewrite(file: &str, text: &str, keep_own: bool) -> String {
    let layout = layout(file);
    let newline = if file.contains("\r\n") { "\r\n" } else { "\n" };
    let mut block = String::new();
    if !text.is_empty() {
        block.push_str(BLOCK_BEGIN);
        block.push_str(newline);
        block.push_str(&text.replace('\n', newline));
        if !text.ends_with('\n') {
            block.push_str(newline);
        }
        block.push_str(BLOCK_END);
        block.push_str(newline);
    }
    let (before, after) = if keep_own {
        (
            without_trailing_blank_lines(&layout.before),
            without_leading_blank_lines(&layout.after),
        )
    } else {
        ("", "")
    };
    let mut out = String::with_capacity(before.len() + block.len() + after.len() + 4);
    for part in [before, block.as_str(), after] {
        if part.trim().is_empty() {
            continue;
        }
        if !out.is_empty() {
            if !out.ends_with('\n') {
                out.push_str(newline);
            }
            out.push_str(newline);
        }
        out.push_str(part);
    }
    out
}

#[cfg(test)]
pub(crate) fn rewrite_for_test(file: &str, composed: &str, keep_own: bool) -> String {
    rewrite(file, &block_text(composed), keep_own)
}

// ---------------------------------------------------------------------------
// States.

/// What an agent's instruction file holds, compared with the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Nothing is at the path.
    Absent,
    /// The file has no block and the library gives the agent text, or it
    /// holds stray marker lines.
    NoBlock,
    /// The file holds one block with what the library gives the agent and
    /// no other marker line, or no block and no marker line while the
    /// library gives it nothing.
    Current,
    /// Lithe's text is out of date: each block holds what Core last wrote
    /// or what the library gives now, but the file is not current; or the
    /// whole file is the text a Core that predates blocks wrote.
    Stale,
    /// A block holds text Lithe did not write there.
    Edited,
    /// The file is larger than Core reads.
    TooLarge,
    /// The file cannot be read, or is not UTF-8.
    Unreadable,
}

impl State {
    /// Every state, in the order the contract lists them.
    #[cfg(test)]
    const ALL: [State; 7] = [
        State::Absent,
        State::NoBlock,
        State::Current,
        State::Stale,
        State::Edited,
        State::TooLarge,
        State::Unreadable,
    ];

    fn token(self) -> &'static str {
        match self {
            State::Absent => "absent",
            State::NoBlock => "noBlock",
            State::Current => "current",
            State::Stale => "stale",
            State::Edited => "edited",
            State::TooLarge => "tooLarge",
            State::Unreadable => "unreadable",
        }
    }
}

/// What a sync did to one agent's file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Synced {
    /// The block was written.
    Written,
    /// The file already held what the library gives the agent.
    Unchanged,
    /// The file was left alone on purpose; `reason` says why.
    Skipped,
    /// Writing the file failed; `reason` is the refusal code.
    Failed,
}

impl Synced {
    #[cfg(test)]
    const ALL: [Synced; 4] = [
        Synced::Written,
        Synced::Unchanged,
        Synced::Skipped,
        Synced::Failed,
    ];

    fn token(self) -> &'static str {
        match self {
            Synced::Written => "written",
            Synced::Unchanged => "unchanged",
            Synced::Skipped => "skipped",
            Synced::Failed => "failed",
        }
    }
}

/// The tokens of `instructions.state` in `agentLibrary.read`.
#[cfg(test)]
pub(crate) fn state_tokens() -> Vec<&'static str> {
    State::ALL.iter().map(|state| state.token()).collect()
}

/// The tokens of `result` in a sync's answer.
#[cfg(test)]
pub(crate) fn sync_result_tokens() -> Vec<&'static str> {
    Synced::ALL.iter().map(|result| result.token()).collect()
}

/// A file read and compared with the library.
struct Assessment {
    state: State,
    /// Lines of the user's own text.
    own_lines: usize,
    /// Whether the whole file is the text a Core that predates blocks
    /// wrote; none of it is the user's.
    legacy: bool,
}

/// Compares the file (none when nothing is there) with `wanted`, the block
/// text the library gives the agent, given `written`, the digest of what
/// Core last put there.
fn assess(file: Option<&str>, wanted: &str, written: Option<&str>) -> Assessment {
    let Some(file) = file else {
        return Assessment {
            state: State::Absent,
            own_lines: 0,
            legacy: false,
        };
    };
    let layout = layout(file);
    let written_here =
        |text: &str| written.is_some_and(|written| written == digest(text.as_bytes()));
    if layout.blocks.is_empty()
        && layout.strays == 0
        && !file.trim().is_empty()
        && written_here(file)
    {
        return Assessment {
            state: State::Stale,
            own_lines: 0,
            legacy: true,
        };
    }
    let state = if layout.blocks.is_empty() {
        if wanted.is_empty() && layout.strays == 0 {
            State::Current
        } else {
            State::NoBlock
        }
    } else if layout.blocks.len() == 1 && layout.strays == 0 && layout.blocks[0] == wanted {
        State::Current
    } else if layout
        .blocks
        .iter()
        .all(|block| block == wanted || written_here(block))
    {
        State::Stale
    } else {
        State::Edited
    };
    Assessment {
        state,
        own_lines: own_text(&layout).lines().count(),
        legacy: false,
    }
}

/// The instruction file's text; a file that is not UTF-8 cannot be read.
fn read_text(path: &Path) -> Result<Option<String>, ReadFailure> {
    read_bounded(path, MAX_INSTRUCTIONS_FILE_BYTES)?
        .map(|bytes| {
            String::from_utf8(bytes).map_err(|_| ReadFailure::Io(std::io::ErrorKind::InvalidData))
        })
        .transpose()
}

/// An agent's `instructions` in `agentLibrary.read`: `{path, state,
/// ownLines?}`, `ownLines` whenever the file could be read.
pub(super) fn entry(path: &Path, wanted: &str, written: Option<&str>) -> Value {
    let mut entry = json!({ "path": path.to_string_lossy() });
    match read_text(path) {
        Ok(file) => {
            let assessed = assess(file.as_deref(), wanted, written);
            entry["state"] = json!(assessed.state.token());
            entry["ownLines"] = json!(assessed.own_lines);
        }
        Err(ReadFailure::TooLarge) => entry["state"] = json!(State::TooLarge.token()),
        Err(ReadFailure::Io(_)) => entry["state"] = json!(State::Unreadable.token()),
    }
    entry
}

// ---------------------------------------------------------------------------
// Refusals.

fn no_instructions() -> CoreError {
    refusal(
        ErrorCode::NotSupported,
        "agentLibrary.noInstructions",
        "The agent keeps no instruction file.",
    )
}

fn instructions_off() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentLibrary.instructionsOff",
        "The library's instructions are off for this agent.",
    )
}

/// The block holds text Lithe did not write there; writing over it needs
/// `replace`.
fn other_instructions() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentLibrary.otherInstructions",
        "Lithe's part of the instruction file holds text Lithe did not write.",
    )
}

fn set_exists() -> CoreError {
    refusal(
        ErrorCode::EntryExists,
        "agentLibrary.setExists",
        "The library already has an instruction set with this id.",
    )
}

/// Codes of a sync that left an agent alone on purpose, rather than failed.
const SKIPPED: [&str; 4] = [
    "agentLibrary.otherInstructions",
    "agentLibrary.notGranted",
    "agentLibrary.noInstructions",
    "agentLibrary.instructionsOff",
];

// ---------------------------------------------------------------------------
// Writing.

/// Records `wanted` as what Core last put in the agent's block; no block,
/// no record.
fn record_written(state: &mut StateFile, key: &str, wanted: &str) {
    state.version = 0;
    if wanted.is_empty() {
        state.instructions.remove(key);
    } else {
        state
            .instructions
            .insert(key.to_string(), digest(wanted.as_bytes()));
    }
}

impl Instructions {
    /// Puts `own` into the set `id`: a new set named `name`, on for the
    /// agent `key` alone, or the end of the existing set, unless it holds
    /// the text already. An existing set is switched on and, when it lists
    /// agents, lists `key` too. The agent then follows the library, so it
    /// still reads the text.
    fn import(
        &mut self,
        key: &str,
        id: &str,
        name: Option<&str>,
        own: &str,
    ) -> Result<(), CoreError> {
        match name {
            Some(name) => {
                if self.sets.iter().any(|set| set.id == id) {
                    return Err(set_exists());
                }
                self.sets.push(InstructionSet {
                    id: id.to_string(),
                    name: name.to_string(),
                    text: own.to_string(),
                    on: true,
                    agents: vec![key.to_string()],
                });
            }
            None => {
                let set = self
                    .sets
                    .iter_mut()
                    .find(|set| set.id == id)
                    .ok_or_else(unknown_item)?;
                if !set.text.contains(own) {
                    let kept = set.text.trim_end();
                    set.text = if kept.is_empty() {
                        own.to_string()
                    } else {
                        format!("{kept}\n\n{own}")
                    };
                }
                set.on = true;
                if !set.agents.is_empty() && !set.agents.iter().any(|agent| agent == key) {
                    set.agents.push(key.to_string());
                }
            }
        }
        self.agents.entry(key.to_string()).or_default().enabled = true;
        Ok(())
    }
}

/// The instruction file's path, or the refusal for an agent without one.
fn instruction_path(paths: &AgentPaths) -> Result<&Path, CoreError> {
    paths.instructions.as_deref().ok_or_else(no_instructions)
}

/// Refuses a file larger than Core reads back.
fn check_size(next: &str) -> Result<(), CoreError> {
    if next.len() as u64 > MAX_INSTRUCTIONS_FILE_BYTES {
        return Err(too_large_file());
    }
    Ok(())
}

impl Library {
    /// `apply` of `{category: "instructions", op: "write", replace?}`:
    /// brings the agent's block up to date. Answers whether the file
    /// changed.
    pub(super) fn apply_instructions(
        &self,
        config: &Config,
        key: &str,
        paths: &AgentPaths,
        replace: bool,
    ) -> Result<bool, CoreError> {
        let path = instruction_path(paths)?;
        // The library is read under the lock, so a save that lands meanwhile
        // is never overwritten by the text before it.
        let _writing = self.lock_writing();
        let (library, _) = self.load(config)?;
        if !library.instructions.follows(key) {
            return Err(instructions_off());
        }
        let wanted = block_text(&library.compose(key));
        self.write_block(config, key, paths, path, &wanted, replace)
    }

    /// Puts `wanted` in the block of the agent `key`'s instruction file at
    /// `path`, keeping the user's text, and records it. Refuses a block
    /// edited outside Lithe unless `replace`. The caller holds the writing
    /// lock. Answers whether the file changed.
    fn write_block(
        &self,
        config: &Config,
        key: &str,
        paths: &AgentPaths,
        path: &Path,
        wanted: &str,
        replace: bool,
    ) -> Result<bool, CoreError> {
        let real = real_file(path)?;
        let current = read_text(&real).map_err(read_failure)?;
        let mut state = Self::load_state(config);
        let assessed = assess(
            current.as_deref(),
            wanted,
            state.instructions.get(key).map(String::as_str),
        );
        match assessed.state {
            State::Current => return Ok(false),
            State::Edited if !replace => return Err(other_instructions()),
            _ => {}
        }
        let next = rewrite(
            current.as_deref().unwrap_or_default(),
            wanted,
            !assessed.legacy,
        );
        if current.as_deref() == Some(next.as_str()) || (current.is_none() && next.is_empty()) {
            return Ok(false);
        }
        check_size(&next)?;
        let backup_id = paths.backup_id(path, INSTRUCTIONS_BACKUP_ID);
        Self::replace_file(config, key, &backup_id, &real, current.as_deref(), &next)?;
        record_written(&mut state, key, wanted);
        Self::store_state(config, &state)?;
        Ok(true)
    }

    /// Backs the instruction file `real` up, then replaces it with `next`.
    /// Answers the backup, which a later step of the same change that fails
    /// takes back.
    fn replace_file(
        config: &Config,
        key: &str,
        backup_id: &str,
        real: &Path,
        current: Option<&str>,
        next: &str,
    ) -> Result<backups::Taken, CoreError> {
        let taken = backups::take(
            config,
            key,
            backup_id,
            current.map(str::as_bytes),
            Some(next.as_bytes()),
        )
        .map_err(backups::BackupFailed::library)?;
        let written = real
            .parent()
            .map_or(Ok(()), ensure_directory)
            .and_then(|()| write_replacing(real, next.as_bytes()).map_err(|_| write_failed()));
        if let Err(error) = written {
            backups::undo(taken);
            return Err(error);
        }
        Ok(taken)
    }

    /// Brings the block of every agent `library` says follows it up to date,
    /// in catalog order, except the agent `except`; a block edited outside
    /// Lithe is left as it is. Each agent's outcome is one entry, `{agent,
    /// result, reason?}`; one agent's failure never stops the others.
    pub(super) fn sync_instructions(
        &self,
        runtime: &Runtime,
        config: &Config,
        library: &LibraryData,
        except: Option<&str>,
    ) -> Vec<Value> {
        runtime
            .catalog
            .configurable()
            .into_iter()
            .filter(|agent| {
                let key = agent.record_key();
                except != Some(key.as_str()) && library.instructions.follows(&key)
            })
            .map(|agent| self.sync_agent(config, &agent))
            .collect()
    }

    fn sync_agent(&self, config: &Config, agent: &CatalogAgent) -> Value {
        let started = Instant::now();
        let key = agent.record_key();
        let outcome = if agent.may_configure {
            let configuration = agent
                .agent
                .configuration
                .as_ref()
                .expect("configurable agents declare configuration");
            // The library is read again under the lock: a save after the one
            // that started this sync may have changed what the agent gets.
            self.apply_instructions(config, &key, &agent_paths(config, configuration), false)
        } else {
            Err(not_granted())
        };
        let mut entry = json!({ "agent": key });
        match outcome {
            Ok(changed) => {
                let result = if changed {
                    Synced::Written
                } else {
                    Synced::Unchanged
                };
                entry["result"] = json!(result.token());
                // An agent already up to date changed nothing to record.
                if changed {
                    log(
                        "agent.library.change_applied",
                        [
                            ("plugin", json!(agent.plugin_id)),
                            ("agent", json!(agent.agent.id)),
                            ("category", json!("instructions")),
                            ("change", json!("write")),
                            ("changed", json!(true)),
                            (
                                "duration_ms",
                                json!(u64::try_from(started.elapsed().as_millis())
                                    .unwrap_or(u64::MAX)),
                            ),
                        ],
                    );
                }
            }
            Err(error) => {
                let reason = error
                    .details
                    .unwrap_or_else(|| "agentLibrary.writeFailed".to_string());
                let result = if SKIPPED.contains(&reason.as_str()) {
                    Synced::Skipped
                } else {
                    Synced::Failed
                };
                entry["result"] = json!(result.token());
                log(
                    "agent.library.change_failed",
                    [
                        ("plugin", json!(agent.plugin_id)),
                        ("agent", json!(agent.agent.id)),
                        ("category", json!("instructions")),
                        ("change", json!("write")),
                        ("reason", json!(reason)),
                    ],
                );
                entry["reason"] = json!(reason);
            }
        }
        entry
    }

    /// `apply` of `{category: "instructions", op: "import", id, name?,
    /// revision, replace?}`: moves the user's own text out of the agent's
    /// instruction file into the set `id` (a new set when `name` is given),
    /// leaves the file holding only the block, then brings every other
    /// following agent up to date, since the set may give them the text
    /// too. Answers `{changed, revision, instructions}`.
    pub(super) fn import_instructions(
        &self,
        runtime: &Runtime,
        config: &Config,
        agent: &CatalogAgent,
        paths: &AgentPaths,
        change: &Change,
    ) -> Result<Value, CoreError> {
        let key = agent.record_key();
        let path = instruction_path(paths)?;
        let (Some(id), Some(revision)) = (
            change.id.as_deref().filter(|id| is_item_id(id)),
            change.revision.as_deref(),
        ) else {
            return Err(invalid_change(
                "Importing instructions names a set by its id, and the library revision.",
            ));
        };
        if let Some(name) = change.name.as_deref() {
            check_name(name, "name").map_err(|_| {
                invalid_change("A new set's name is 1–128 characters without leading or trailing spaces or control characters.")
            })?;
        }
        let writing = self.lock_writing();
        let (library, current_revision) = self.load(config)?;
        if current_revision != revision {
            return Err(revision_changed());
        }
        let unchanged = |revision: String| json!({ "changed": false, "revision": revision, "instructions": [] });
        let real = real_file(path)?;
        let Some(file) = read_text(&real).map_err(read_failure)? else {
            return Ok(unchanged(current_revision));
        };
        let mut state = Self::load_state(config);
        let written = state.instructions.get(&key).map(String::as_str);
        let assessed = assess(Some(&file), &block_text(&library.compose(&key)), written);
        let own = if assessed.legacy {
            String::new()
        } else {
            own_text(&layout(&file))
        };
        if own.is_empty() {
            return Ok(unchanged(current_revision));
        }
        if assessed.state == State::Edited && !change.replace {
            return Err(other_instructions());
        }

        let mut imported = library.clone();
        imported
            .instructions
            .import(&key, id, change.name.as_deref(), &own)?;
        if let Err(field) = imported.check() {
            return Err(invalid_library(&field));
        }
        let wanted = block_text(&imported.compose(&key));
        let next = rewrite(&file, &wanted, false);
        check_size(&next)?;
        // The file goes first: should the library then fail to save, the
        // file is put back, and were that to fail too, the user's text is
        // still what the agent reads, inside a block Core holds no record
        // of, which reads as edited and is never written over unasked.
        let backup_id = paths.backup_id(path, INSTRUCTIONS_BACKUP_ID);
        let taken = Self::replace_file(config, &key, &backup_id, &real, Some(&file), &next)?;
        let revision = if imported == library {
            current_revision
        } else {
            match Self::store_library(config, &imported) {
                Ok(revision) => revision,
                Err(error) => {
                    // log-exempt: Same failure already recorded: this put-back follows the library write failure returned below, which `apply` logs as agent.library.change_failed; were it to fail, the file holds the user's text in a block that reads as edited.
                    let _ = write_replacing(&real, file.as_bytes());
                    backups::undo(taken);
                    return Err(error);
                }
            }
        };
        record_written(&mut state, &key, &wanted);
        Self::store_state(config, &state)?;
        drop(writing);

        let mut instructions = vec![json!({ "agent": key, "result": Synced::Written.token() })];
        instructions.extend(self.sync_instructions(runtime, config, &imported, Some(&key)));
        Ok(json!({ "changed": true, "revision": revision, "instructions": instructions }))
    }

    /// Stops the agent `key` following the library's instructions, for a
    /// restore that puts its instruction file back: otherwise the next save
    /// would write the block into the restored file again. Answers whether
    /// the agent was following. The caller holds the writing lock.
    pub(super) fn stop_following(&self, config: &Config, key: &str) -> Result<bool, CoreError> {
        let mut library = match self.load(config) {
            Ok((library, _)) => library,
            // No save can replace a library file Core cannot read as one:
            // the host has no revision of it to save over, so nothing would
            // write the block back.
            Err(error) if error.details.as_deref() == Some("agentLibrary.invalidLibraryFile") => {
                return Ok(false)
            }
            Err(error) => return Err(error),
        };
        match library.instructions.agents.get_mut(key) {
            Some(agent) if agent.enabled => agent.enabled = false,
            _ => return Ok(false),
        }
        Self::store_library(config, &library)?;
        Ok(true)
    }
}
