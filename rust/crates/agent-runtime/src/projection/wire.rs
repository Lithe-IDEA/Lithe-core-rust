//! Split unusually large rows, file lists or interaction headers at the application boundary.
//! Normal deltas take the fast path without allocating another serialized copy.
use super::{Value, PAGE_BYTES};
use crate::live::refusal;
use lithe_protocol::{CoreError, ErrorCode};
use serde_json::json;
use std::collections::VecDeque;

// Each source byte may expand to six bytes inside a JSON string. Leave room for the envelope.
const CHUNK_BYTES: usize = (PAGE_BYTES - 1024) / 6;

#[derive(Default)]
pub(super) struct Frames {
    next: u64,
    // One event read can overlap a historical page read in the same window.
    pending: VecDeque<(u64, String)>,
}

fn fits(v: &Value, budget: &mut usize) -> bool {
    let cost = match v {
        Value::String(s) => s.len().saturating_mul(6) + 3,
        Value::Array(items) => {
            if !items.iter().all(|v| fits(v, budget)) {
                return false;
            }
            3
        }
        Value::Object(fields) => {
            for (key, val) in fields {
                let key_bytes = key.len() * 6 + 4;
                if *budget < key_bytes {
                    return false;
                }
                *budget -= key_bytes;
                if !fits(val, budget) {
                    return false;
                }
            }
            3
        }
        _ => 32,
    };
    if *budget < cost {
        return false;
    }
    *budget -= cost;
    true
}

impl Frames {
    pub(super) fn clear(&mut self) {
        self.pending.clear()
    }

    pub(super) fn encode(&mut self, page: Value) -> Value {
        let mut budget = PAGE_BYTES - 512;
        if fits(&page, &mut budget) {
            return page;
        }
        let raw = page.to_string();
        if raw.len() <= PAGE_BYTES - 512 {
            return page;
        }
        self.next += 1;
        if self.pending.len() == 2 {
            self.pending.pop_front();
        }
        self.pending.push_back((self.next, raw));
        self.chunk(self.next, 0)
            .expect("new frame starts at byte zero")
    }

    pub(super) fn chunk(&mut self, id: u64, offset: usize) -> Result<Value, CoreError> {
        let invalid = || {
            refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.invalidPage",
                "The projection frame or byte offset is no longer available.",
            )
        };
        let at = self
            .pending
            .iter()
            .position(|(key, _)| *key == id)
            .ok_or_else(invalid)?;
        let raw = &self.pending[at].1;
        if offset >= raw.len() || !raw.is_char_boundary(offset) {
            return Err(invalid());
        }
        let end = raw.floor_char_boundary((offset + CHUNK_BYTES).min(raw.len()));
        let more = end < raw.len();
        let part = json!({"frame":id,"chunk":&raw[offset..end],"nextByte":if more{end}else{0}});
        if !more {
            self.pending.remove(at);
        }
        Ok(part)
    }
}
