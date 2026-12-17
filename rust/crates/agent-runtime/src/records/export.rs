//! `agentSessions.export`: a recorded session as Markdown, for the user to
//! save, share or hand to another agent. The session's own file is read
//! through the plugin's `read` function, as a page is; the user's messages,
//! the agent's replies and one line per tool call go in, in file order.
//! Thoughts and tool output stay out.
//!
//! The text is bounded by the request's `maxBytes`: whole messages from the
//! start or the end, the side the request keeps, and a line that says the
//! rest is left out. Reading stops once enough messages are in, so a long
//! session costs what the text holds, not the size of its file.
//!
//! Every word of the export comes from the request's `labels`, which the host
//! takes from its translations in the user's language. Core writes only
//! Markdown syntax, the session's own text, times and identifiers.

use super::{
    call_read, decode_messages, decode_title, find_session, line_batches, not_configured,
    readable_key, refusal, rooted_sources, source_index, text_lines, whole_lines, ReadMessage,
    Records, RECORD_PAGE_BYTES,
};
use crate::Runtime;
use lithe_agent_sessions::stats::civil_date_time;
use lithe_agent_sessions::{ByteRange, SessionEntry, SessionStore, MAX_READ_BYTES};
use lithe_protocol::{CoreError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;

/// The text a request gets when it names no `maxBytes`.
const DEFAULT_EXPORT_BYTES: usize = 1024 * 1024;
/// The bounds of `maxBytes`.
const MIN_EXPORT_BYTES: usize = 4 * 1024;
const MAX_EXPORT_BYTES: usize = 4 * 1024 * 1024;
/// Most bytes of the session file one export reads; a session whose messages
/// are mostly tool output would otherwise read its whole file.
const MAX_EXPORT_SOURCE_BYTES: u64 = 64 * 1024 * 1024;
/// Longest label, in bytes.
const MAX_LABEL_BYTES: usize = 256;
/// Longest command or tool title on a tool line, in bytes.
const MAX_TOOL_SUMMARY_BYTES: usize = 200;
/// Most file locations a tool line names.
const MAX_TOOL_SUMMARY_LOCATIONS: usize = 3;
/// The time zones `utcOffsetSeconds` may name: UTC-14:00 to UTC+14:00.
const MAX_UTC_OFFSET_SECONDS: i32 = 14 * 3600;

/// Which messages a bounded export keeps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Keep {
    /// The first messages, for reading a session from its beginning.
    #[default]
    Start,
    /// The last messages, for continuing where a session stopped.
    End,
}

/// The words of an export in the user's language. All are required, each 1
/// to [`MAX_LABEL_BYTES`] bytes on one line.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExportLabels {
    /// The title of a session whose title cannot be read.
    untitled: String,
    /// Header line: the agent's name and key.
    agent: String,
    /// Header line: the session's ID.
    session: String,
    /// Header line: the session's working directory.
    directory: String,
    /// Header line: when the session started.
    started: String,
    /// Header line: when the session was last active.
    last_active: String,
    /// Header line: the time zone of the times.
    time_zone: String,
    /// Heading of each of the user's messages.
    user: String,
    /// Heading of each of the agent's replies.
    assistant: String,
    /// Start of each tool call's line.
    tool: String,
    /// Marks a tool call that failed.
    failed: String,
    /// The line before the kept messages when earlier ones are left out.
    earlier_omitted: String,
    /// The line after the kept messages when later ones are left out.
    later_omitted: String,
}

impl ExportLabels {
    /// The labels of a request, `None` when one is missing, unknown, empty,
    /// too long or holds a control character.
    fn decode(value: Option<Value>) -> Option<Self> {
        let labels: Self = serde_json::from_value(value?).ok()?;
        let all = [
            &labels.untitled,
            &labels.agent,
            &labels.session,
            &labels.directory,
            &labels.started,
            &labels.last_active,
            &labels.time_zone,
            &labels.user,
            &labels.assistant,
            &labels.tool,
            &labels.failed,
            &labels.earlier_omitted,
            &labels.later_omitted,
        ];
        all.iter()
            .all(|label| {
                !label.trim().is_empty()
                    && label.len() <= MAX_LABEL_BYTES
                    && !label.chars().any(char::is_control)
            })
            .then_some(labels)
    }
}

impl Records {
    /// `agentSessions.export`: the session as Markdown, at most `maxBytes`.
    pub fn export(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct ExportRequest {
            agent: String,
            #[serde(rename = "sessionID")]
            session_id: String,
            #[serde(default)]
            max_bytes: Option<usize>,
            #[serde(default)]
            keep: Keep,
            #[serde(default)]
            utc_offset_seconds: i32,
            /// Checked by [`ExportLabels::decode`], so a missing or invalid
            /// label refuses as an invalid export, not an invalid payload.
            #[serde(default)]
            labels: Option<Value>,
        }
        let request: ExportRequest = crate::decode(payload)?;
        let max_bytes = request.max_bytes.unwrap_or(DEFAULT_EXPORT_BYTES);
        let labels = ExportLabels::decode(request.labels);
        let Some(labels) = labels.filter(|_| {
            (MIN_EXPORT_BYTES..=MAX_EXPORT_BYTES).contains(&max_bytes)
                && request.utc_offset_seconds.abs() <= MAX_UTC_OFFSET_SECONDS
        }) else {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.invalidExport",
                "Give every label, and ask for 4 KiB to 4 MiB of text at a UTC offset of at most 14 hours.",
            ));
        };
        let config = self.config().ok_or_else(not_configured)?;
        let agent = readable_key(runtime, &request.agent)?;
        let sources = rooted_sources(&agent, &config);
        let (session, title_bytes) = {
            let reader = self.lock_reader();
            let store = reader.as_ref().ok_or_else(not_configured)?;
            let session = find_session(store, &request.agent, &request.session_id)?;
            let title = match session.title_range {
                Some(range) => store.read_range(&session.agent, &session.path, range)?,
                None => None,
            };
            (session, title)
        };
        let source = source_index(&sources, Path::new(&session.path)).ok_or_else(|| {
            refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.outsideSources",
                "The file is not in a session directory of the agent.",
            )
        })?;
        let source = &sources[source].source;
        let title = title_bytes.and_then(|bytes| {
            let item = json!({ "path": session.path, "lines": text_lines(&bytes) });
            call_read(runtime, &agent, source, "titles", vec![item], false)
                .ok()?
                .first()
                .and_then(decode_title)
        });

        let read_batch = |bytes: &[u8]| -> Result<Vec<ReadMessage>, CoreError> {
            let item = json!({ "path": session.path, "lines": text_lines(bytes) });
            let answer = call_read(runtime, &agent, source, "messages", vec![item], true)?;
            decode_messages(answer.into_iter().next().unwrap_or_else(|| json!({})), true)
        };
        let Some((messages, unread)) =
            self.read_messages(&session, request.keep, max_bytes, read_batch)?
        else {
            return Ok(json!({ "changed": true }));
        };

        let header = header(
            &labels,
            title.as_deref(),
            &agent.agent.display_name,
            &request.agent,
            &session,
            request.utc_offset_seconds,
        );
        let blocks: Vec<String> = fold(messages)
            .iter()
            .filter_map(|message| block(&labels, message, request.utc_offset_seconds))
            .collect();
        let (markdown, count, truncated) =
            assemble(&labels, header, &blocks, request.keep, max_bytes, unread);
        Ok(json!({
            "changed": false,
            "markdown": markdown,
            "messages": count,
            "truncated": truncated,
        }))
    }

    /// Reads the messages of `session`'s file from the side `keep` names
    /// until their text passes `max_bytes`, the file ends, or
    /// [`MAX_EXPORT_SOURCE_BYTES`] are read. Returns them in file order and
    /// whether bytes were left unread, or `None` when the file changed.
    fn read_messages(
        &self,
        session: &SessionEntry,
        keep: Keep,
        max_bytes: usize,
        mut read_batch: impl FnMut(&[u8]) -> Result<Vec<ReadMessage>, CoreError>,
    ) -> Result<Option<(Vec<ReadMessage>, bool)>, CoreError> {
        let backward = keep == Keep::End;
        let size = session.read_bytes;
        let mut cursor = if backward { size } else { 0 };
        let mut windows: VecDeque<Vec<ReadMessage>> = VecDeque::new();
        let mut estimate = 0usize;
        let mut read = 0u64;
        loop {
            let done = if backward {
                cursor == 0
            } else {
                cursor == size
            };
            if done {
                return Ok(Some((windows.into_iter().flatten().collect(), false)));
            }
            if estimate >= max_bytes || read >= MAX_EXPORT_SOURCE_BYTES {
                return Ok(Some((windows.into_iter().flatten().collect(), true)));
            }
            let Some((start, bytes)) = self.window(session, cursor, backward)? else {
                return Ok(None);
            };
            if bytes.is_empty() {
                // One line longer than a read allows: leave the rest out.
                return Ok(Some((windows.into_iter().flatten().collect(), true)));
            }
            let end = start + bytes.len() as u64;
            cursor = if backward { start } else { end };
            read += bytes.len() as u64;
            let mut messages = Vec::new();
            for (low, high) in line_batches(&bytes) {
                messages.extend(read_batch(&bytes[low..high])?);
            }
            estimate += messages.iter().map(estimated_size).sum::<usize>();
            if backward {
                windows.push_front(messages);
            } else {
                windows.push_back(messages);
            }
        }
    }

    /// The whole lines of the session's file next to `cursor`, before it when
    /// `backward`, with their start; `None` when the file changed since it
    /// was listed. Empty when one line is longer than [`MAX_READ_BYTES`].
    fn window(
        &self,
        session: &SessionEntry,
        cursor: u64,
        backward: bool,
    ) -> Result<Option<(u64, Vec<u8>)>, CoreError> {
        let mut span = RECORD_PAGE_BYTES;
        loop {
            let (start, end) = if backward {
                (cursor.saturating_sub(span), cursor)
            } else {
                (cursor, cursor.saturating_add(span).min(session.read_bytes))
            };
            let reader = self.lock_reader();
            let store = reader.as_ref().ok_or_else(not_configured)?;
            if store.generation(&session.agent, &session.path)? != Some(session.generation) {
                return Ok(None);
            }
            let Some(mut bytes) = read(store, session, start, end)? else {
                return Ok(None);
            };
            let mut aligned = start;
            if backward && start > 0 {
                let Some(preceding) = read(store, session, start - 1, start)? else {
                    return Ok(None);
                };
                if preceding != b"\n" {
                    let skip = bytes
                        .iter()
                        .position(|byte| *byte == b'\n')
                        .map_or(bytes.len(), |index| index + 1);
                    bytes.drain(..skip);
                    aligned += skip as u64;
                }
            } else if !backward && end < session.read_bytes {
                bytes.truncate(whole_lines(&bytes));
            }
            let whole = if backward {
                start == 0
            } else {
                end == session.read_bytes
            };
            if !bytes.is_empty() || whole || span >= MAX_READ_BYTES {
                return Ok(Some((aligned, bytes)));
            }
            span = (span * 4).min(MAX_READ_BYTES);
        }
    }
}

fn read(
    store: &SessionStore,
    session: &SessionEntry,
    start: u64,
    end: u64,
) -> Result<Option<Vec<u8>>, CoreError> {
    store.read_range(&session.agent, &session.path, ByteRange { start, end })
}

/// About how many bytes a message adds to the text, to stop reading early.
fn estimated_size(message: &ReadMessage) -> usize {
    match message.role.as_str() {
        "user" | "assistant" => message.text.len() + 48,
        "tool" => MAX_TOOL_SUMMARY_BYTES / 2,
        _ => 0,
    }
}

/// The messages to export, in file order: no thoughts, each mirrored record
/// once, and each tool call once, with the details its later records add.
fn fold(messages: Vec<ReadMessage>) -> Vec<ReadMessage> {
    let mut folded: Vec<ReadMessage> = Vec::new();
    let mut index: BTreeMap<(String, String), usize> = BTreeMap::new();
    for message in messages {
        if message.role == "thought" {
            continue;
        }
        let key = match (&message.tool_call_id, &message.id) {
            (Some(call), _) if message.role == "tool" => Some(("call".to_owned(), call.clone())),
            (_, Some(id)) => Some((message.role.clone(), id.clone())),
            _ => None,
        };
        if let Some(&at) = key.as_ref().and_then(|key| index.get(key)) {
            if message.role == "tool" {
                let earlier = &mut folded[at];
                if message.status.is_some() {
                    earlier.status = message.status;
                }
                earlier.title = earlier.title.take().or(message.title);
                earlier.command = earlier.command.take().or(message.command);
                earlier.tool_name = earlier.tool_name.take().or(message.tool_name);
                earlier.locations = earlier.locations.take().or(message.locations);
                earlier.at_ms = earlier.at_ms.or(message.at_ms);
            }
            continue;
        }
        if let Some(key) = key {
            index.insert(key, folded.len());
        }
        folded.push(message);
    }
    folded
}

/// The title, then one `- <label>: <value>` line each for the agent, the
/// session and the session's directory, times and time zone.
fn header(
    labels: &ExportLabels,
    title: Option<&str>,
    display_name: &str,
    agent: &str,
    session: &SessionEntry,
    utc_offset_seconds: i32,
) -> String {
    let title = title.unwrap_or(&labels.untitled);
    let mut text = format!("# {}\n\n", one_line(title));
    let mut line = |label: &str, value: String| {
        text.push_str(&format!("- {label}: {value}\n"));
    };
    line(
        &labels.agent,
        format!("{} ({})", one_line(display_name), code_span(agent)),
    );
    line(&labels.session, code_span(&session.session_id));
    if let Some(cwd) = &session.cwd {
        line(&labels.directory, code_span(cwd));
    }
    let time = |at_ms: i64| civil_date_time(at_ms, utc_offset_seconds);
    if let Some(at_ms) = session.started_at_ms {
        line(&labels.started, time(at_ms));
    }
    if let Some(at_ms) = session.updated_at_ms {
        line(&labels.last_active, time(at_ms));
    }
    line(&labels.time_zone, utc_offset_label(utc_offset_seconds));
    text
}

/// A message as Markdown: a heading and the text for the user's messages and
/// the agent's replies, one list line for a tool call. `None` for a message
/// with nothing to show.
fn block(labels: &ExportLabels, message: &ReadMessage, utc_offset_seconds: i32) -> Option<String> {
    let time = message
        .at_ms
        .map(|at_ms| format!(" · {}", civil_date_time(at_ms, utc_offset_seconds)))
        .unwrap_or_default();
    match message.role.as_str() {
        "user" | "assistant" => {
            let text = message.text.trim();
            if text.is_empty() {
                return None;
            }
            let who = if message.role == "user" {
                &labels.user
            } else {
                &labels.assistant
            };
            Some(format!("\n## {who}{time}\n\n{text}\n"))
        }
        "tool" => Some(format!(
            "\n- {}{time}: {}\n",
            labels.tool,
            tool_summary(labels, message)
        )),
        _ => None,
    }
}

/// One line for a tool call: its name, title or command, status and the
/// first files it touched. The call's output is left out.
fn tool_summary(labels: &ExportLabels, message: &ReadMessage) -> String {
    let mut parts = Vec::new();
    if let Some(name) = &message.tool_name {
        parts.push(code_span(&cut(name, MAX_TOOL_SUMMARY_BYTES)));
    }
    if let Some(command) = &message.command {
        parts.push(code_span(&cut(command, MAX_TOOL_SUMMARY_BYTES)));
    } else if let Some(title) = message
        .title
        .as_deref()
        .filter(|title| message.tool_name.as_deref() != Some(*title))
    {
        parts.push(cut(title, MAX_TOOL_SUMMARY_BYTES));
    } else if message.tool_name.is_none() {
        parts.push(cut(&message.text, MAX_TOOL_SUMMARY_BYTES));
    }
    if let Some(locations) = &message.locations {
        let paths: Vec<String> = locations
            .iter()
            .take(MAX_TOOL_SUMMARY_LOCATIONS)
            .map(|location| code_span(&cut(&location.path, MAX_TOOL_SUMMARY_BYTES)))
            .collect();
        if !paths.is_empty() {
            parts.push(paths.join(", "));
        }
    }
    if message.status.as_deref() == Some("failed") {
        parts.push(format!("({})", labels.failed));
    }
    parts.retain(|part| !part.trim().is_empty());
    if parts.is_empty() {
        "-".to_owned()
    } else {
        parts.join(" ")
    }
}

/// The header and as many whole blocks as fit in `max_bytes`, from the side
/// `keep` names, with a line where messages are left out. A first block
/// longer than the room is cut rather than dropped. Returns the text, how
/// many blocks it holds and whether anything was left out; `unread` says the
/// file had more than `blocks`.
fn assemble(
    labels: &ExportLabels,
    header: String,
    blocks: &[String],
    keep: Keep,
    max_bytes: usize,
    unread: bool,
) -> (String, usize, bool) {
    let omission = match keep {
        Keep::Start => format!("\n*{}*\n", labels.later_omitted),
        Keep::End => format!("\n*{}*\n", labels.earlier_omitted),
    };
    let header = fit(&header, max_bytes / 2);
    let room = max_bytes - header.len() - omission.len();
    let mut kept: VecDeque<String> = VecDeque::new();
    let mut used = 0;
    let mut cut_one = false;
    let ordered: Box<dyn Iterator<Item = &String>> = match keep {
        Keep::Start => Box::new(blocks.iter()),
        Keep::End => Box::new(blocks.iter().rev()),
    };
    for block in ordered {
        if used + block.len() > room {
            if kept.is_empty() {
                kept.push_back(fit(block, room));
                cut_one = true;
            }
            break;
        }
        used += block.len();
        match keep {
            Keep::Start => kept.push_back(block.clone()),
            Keep::End => kept.push_front(block.clone()),
        }
    }
    let count = kept.len();
    let truncated = unread || cut_one || count < blocks.len();
    let mut text = header;
    if truncated && keep == Keep::End {
        text.push_str(&omission);
    }
    for block in kept {
        text.push_str(&block);
    }
    if truncated && keep == Keep::Start {
        text.push_str(&omission);
    }
    (text, count, truncated)
}

/// `text` cut to at most `max` bytes at a character boundary, ending with
/// `…` and a line break when cut.
fn fit(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max.saturating_sub(" …\n".len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{} …\n", &text[..end])
}

/// `text` on one line: line breaks become spaces.
fn one_line(text: &str) -> String {
    text.split(['\n', '\r'])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `text`, on one line, as a Markdown code span: fenced with one more
/// backtick than its longest run, and padded when it starts or ends with one.
fn code_span(text: &str) -> String {
    let text = one_line(text);
    let mut longest = 0;
    let mut run = 0;
    for character in text.chars() {
        run = if character == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat(longest + 1);
    if text.starts_with('`') || text.ends_with('`') {
        format!("{fence} {text} {fence}")
    } else {
        format!("{fence}{text}{fence}")
    }
}

/// The first line of `text`, at most `max` bytes, cut at a character
/// boundary and marked with `…` when cut.
fn cut(text: &str, max: usize) -> String {
    let line = text.trim().lines().next().unwrap_or_default();
    let more = line.len() < text.trim().len();
    if line.len() <= max && !more {
        return line.to_owned();
    }
    let mut end = line.len().min(max.saturating_sub('…'.len_utf8()));
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &line[..end])
}

/// `UTC`, or `UTC+08:00` and the like.
fn utc_offset_label(utc_offset_seconds: i32) -> String {
    if utc_offset_seconds == 0 {
        return "UTC".to_owned();
    }
    let sign = if utc_offset_seconds < 0 { '-' } else { '+' };
    let minutes = utc_offset_seconds.unsigned_abs() / 60;
    format!("UTC{sign}{:02}:{:02}", minutes / 60, minutes % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_spans_fence_backticks_and_stay_on_one_line() {
        assert_eq!(code_span("ls -la"), "`ls -la`");
        assert_eq!(code_span("echo `date`"), "`` echo `date` ``");
        assert_eq!(code_span("a\nb"), "`a b`");
        assert_eq!(code_span("``x"), "``` ``x ```");
    }

    #[test]
    fn cuts_keep_the_first_line_and_whole_characters() {
        assert_eq!(cut("short", 10), "short");
        assert_eq!(cut("first\nsecond", 100), "first…");
        assert_eq!(cut("一二三四五", 10), "一二…");
        assert_eq!(utc_offset_label(8 * 3600), "UTC+08:00");
        assert_eq!(utc_offset_label(-(9 * 3600 + 1800)), "UTC-09:30");
        assert_eq!(utc_offset_label(0), "UTC");
        assert_eq!(fit("abc", 10), "abc");
        assert_eq!(fit("line one\nline two\n", 12), "line on …\n");
    }
}
