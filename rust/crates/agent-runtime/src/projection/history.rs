//! Historical pages share the live transcript's row IDs and retention budget.
//! Pages are supplied only after the existing record reader checks the source generation.

use super::{
    prefix, text, Projection, Row, Value, ASSISTANT, MAX_BYTES, MAX_ROWS, RECORD_BASE,
    RECORD_FLOOR, THOUGHT, TOOL, USER,
};

impl Row {
    fn from_record(m: &Value, kind: u8, turn: u64, cwd: &std::path::Path) -> Self {
        let mut row = Self {
            recorded: true,
            turn,
            kind,
            at_ms: m["atMs"].as_i64().unwrap_or_default(),
            ..Self::default()
        };
        if kind == TOOL {
            row.id = text(m, "toolCallID").into();
            if row.id.is_empty() {
                row.mirror_id = text(m, "id").into();
            }
            row.tool_update(m, true, cwd);
            if row.title.is_empty() {
                row.title = prefix(text(m, "toolName"), 1024).into();
            }
        } else {
            row.id = text(m, "id").into();
            row.set_text(text(m, "text"));
        }
        row
    }
}

impl Projection {
    /// Measure a complete standalone page after all partial calls and mirrors have been folded.
    pub(crate) fn record_page_fits(cwd: &std::path::Path, messages: &[Value]) -> bool {
        let mut page = Self {
            cwd: cwd.into(),
            ..Self::default()
        };
        page.fold_history(messages, false);
        page.rows.len() <= MAX_ROWS && page.bytes <= MAX_BYTES
    }

    /// A retried read of the same byte range can return after its first result was lost.
    pub(crate) fn page(
        &mut self,
        ticket: u64,
        range: (u64, u64, bool),
        messages: &[Value],
        viewer: bool,
        replace: bool,
    ) -> bool {
        if ticket > self.ticket {
            if replace || self.last_page != Some(range) {
                self.restarted = self.history(messages, range.2, viewer, replace);
                self.last_page = Some(range);
            }
            self.ticket = ticket;
        }
        self.restarted
    }

    /// Folds a previously authorized page in file order. A prepend may join a tool
    /// call with a later result already visible at the start of the next page.
    pub(crate) fn history(
        &mut self,
        messages: &[Value],
        before: bool,
        viewer: bool,
        replace: bool,
    ) -> bool {
        let mut restart =
            viewer && (self.rows.len() >= MAX_ROWS * 3 / 4 || self.bytes >= MAX_BYTES * 3 / 4);
        if restart {
            self.trimmed = 0;
            self.lost_output = 0;
        }
        if restart || replace {
            self.clear_history()
        }
        self.fold_history(messages, before);
        if viewer && !restart && (self.rows.len() > MAX_ROWS || self.bytes > MAX_BYTES) {
            // The source page fits on its own. Preserve its full range, including overlaps.
            self.clear_history();
            self.trimmed = 0;
            self.lost_output = 0;
            self.fold_history(messages, before);
            restart = true;
        }
        self.reset_readers();
        restart
    }

    /// Merge in file order without trimming or publishing a partial window.
    fn fold_history(&mut self, messages: &[Value], before: bool) {
        self.has_record_cache |= !messages.is_empty();
        if self.high == 0 {
            self.high = RECORD_BASE;
            self.low = RECORD_BASE
        }
        // A mirrored prompt spans both pages. Keep its original turn so that
        // replies already visible after it stay in the same group.
        let mut fresh_ids = std::collections::HashSet::new();
        let users = messages
            .iter()
            .filter(|m| {
                if m["role"] != "user" {
                    return false;
                }
                let id = text(m, "id");
                id.is_empty()
                    || (!self.index.contains_key(&(true, USER, id.into())) && fresh_ids.insert(id))
            })
            .count() as u64;
        let mut next_turn = if before { self.low - users } else { self.high };
        let mut turn = next_turn;
        if before {
            self.low = next_turn
        } else {
            self.high += users
        }
        let mut page = Projection {
            serial: self.serial,
            ..Projection::default()
        };
        for m in messages {
            let role = text(m, "role");

            let kind = match role {
                "user" => USER,
                "assistant" => ASSISTANT,
                "thought" => THOUGHT,
                "tool" => TOOL,
                _ => continue,
            };
            if kind == USER {
                let id = text(m, "id");
                let key = (true, USER, id.to_owned());
                turn = page
                    .index
                    .get(&key)
                    .map(|&i| page.rows[i].turn)
                    .or_else(|| self.index.get(&key).map(|&i| self.rows[i].turn))
                    .unwrap_or_else(|| {
                        next_turn += 1;
                        next_turn
                    });
            }
            let mut row = Row::from_record(m, kind, turn, &self.cwd);
            let key = row.key();
            if let Some(&at) = key.as_ref().and_then(|k| page.index.get(k)) {
                if kind == TOOL {
                    page.rows[at].tool_update(m, true, &self.cwd)
                }
                continue;
            }
            if let Some(&at) = key.as_ref().and_then(|k| self.index.get(k)) {
                let later = &mut self.rows[at];
                if !later.recorded {
                    continue;
                }
                if !before {
                    if kind == TOOL {
                        later.tool_update(m, true, &self.cwd)
                    }
                    continue;
                }
                if kind == TOOL {
                    if !later.status.is_empty() {
                        row.status.clone_from(&later.status)
                    }
                    if !later.title.is_empty() {
                        row.title.clone_from(&later.title)
                    }
                    if !later.tool_kind.is_empty() {
                        row.tool_kind.clone_from(&later.tool_kind)
                    }
                    if !later.command.is_empty() {
                        row.command.clone_from(&later.command)
                    }
                    if !later.output.is_empty() {
                        row.output.clone_from(&later.output)
                    }
                    if later.diff.is_some() {
                        row.diff.clone_from(&later.diff);
                    }
                    if !later.locations.is_empty() {
                        row.locations.clone_from(&later.locations)
                    }
                    if row.at_ms == 0 {
                        row.at_ms = later.at_ms
                    }
                }
                let serial = later.serial;
                later.serial = 0;
                let pos = page.append(row);
                page.rows[pos].serial = serial;
            } else {
                page.append(row);
            }
        }
        self.serial = page.serial;
        for row in &mut page.rows {
            if row.kind == TOOL && row.status.is_empty() {
                row.status = "completed".into()
            }
        }
        self.rows.retain(|r| r.serial != 0);
        if before {
            page.rows.append(&mut self.rows);
            self.rows = page.rows
        } else {
            let live = self
                .rows
                .iter()
                .position(|r| !r.recorded)
                .unwrap_or(self.rows.len());
            self.rows.splice(live..live, page.rows);
        }
        self.reindex();
    }

    pub(crate) fn clear_history(&mut self) {
        self.has_record_cache = false;
        self.rows.retain(|r| !r.recorded);
        self.last_page = None;
        self.low = 0;
        self.high = self
            .rows
            .iter()
            .map(|row| row.turn)
            .filter(|turn| *turn >= RECORD_FLOOR)
            .max()
            .unwrap_or(0);
        if self.high != 0 {
            self.low = RECORD_BASE;
        }
        self.reindex();
        self.reset_readers();
    }

    fn reset_readers(&mut self) {
        self.wire.clear();
        self.snapshot = None;
        self.trim();
        self.revision += 1;
        self.journal.clear();
        self.journal_bytes = 0;
        self.changed_files();
    }
}
