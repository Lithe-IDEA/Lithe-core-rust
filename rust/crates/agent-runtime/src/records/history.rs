//! The rate-limit history: how much of each rate-limit window an agent had
//! used over time, from the snapshots Core keeps
//! (`agentUsage.rateLimitHistory`).
//!
//! Every snapshot Core keeps, whether an agent reported it while it ran, its
//! session files held it or the plugin read it when the user asked, adds a
//! point per window. Points of one window are at least [`POINT_GAP_MS`]
//! apart within a cycle: a reading closer to the last point replaces that
//! point's value and keeps its time. A new cycle (the reset time moves or the
//! used share drops) always starts a point. A reading equal to the last point
//! adds nothing.
//!
//! The history is user data: it lives in `rate-limit-history.json` in the
//! directory the host names in the platform's application data, owner-only,
//! never in the application bundle or the Caches directory. Points older than
//! [`HISTORY_DAYS`] days, and the oldest beyond [`MAX_POINTS_PER_WINDOW`] of
//! a window, are dropped when a point is added. `agentSessions.forget`
//! removes an agent's history with its last snapshot. A reading that only
//! replaces the last point's value is saved with the next point the history
//! adds; the latest value is in the snapshot file meanwhile.

use super::RateSnapshot;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Days of points the history keeps.
pub(crate) const HISTORY_DAYS: i64 = 35;

/// Most points the history keeps per window.
pub(crate) const MAX_POINTS_PER_WINDOW: usize = 4000;

/// Shortest time between two points of one window in one cycle.
pub(crate) const POINT_GAP_MS: i64 = 5 * 60_000;

/// How far a window's reset time may move within one cycle, for providers
/// that report it with some jitter.
const RESET_JITTER_MS: i64 = 60_000;

const MILLISECONDS_PER_DAY: i64 = 86_400_000;

/// One reading of a window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct HistoryPoint {
    pub at_ms: i64,
    pub used_percent: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<i64>,
}

impl HistoryPoint {
    /// Whether `next` belongs to a later cycle than this point.
    fn starts_cycle(&self, next: &HistoryPoint) -> bool {
        let reset_moved = match (self.resets_at_ms, next.resets_at_ms) {
            (Some(before), Some(after)) => (after - before).abs() > RESET_JITTER_MS,
            (None, None) => false,
            _ => true,
        };
        reset_moved || next.used_percent < self.used_percent
    }
}

/// The points of one window, with its last label and length.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WindowHistory {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    window_minutes: Option<u64>,
    points: Vec<HistoryPoint>,
}

/// What [`RateHistory::note`] changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Noted {
    /// The reading added nothing.
    Unchanged,
    /// It replaced the last point's value; saved with the next point.
    Replaced,
    /// It added a point.
    Added,
}

/// The history of every agent, by agent record key, then window ID.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RateHistory {
    agents: BTreeMap<String, BTreeMap<String, WindowHistory>>,
}

impl RateHistory {
    /// Adds the windows of a snapshot the agent `key` reported.
    pub fn note(&mut self, key: &str, snapshot: &RateSnapshot) -> Noted {
        let windows = self.agents.entry(key.to_string()).or_default();
        let mut noted = Noted::Unchanged;
        for window in &snapshot.windows {
            let history = windows.entry(window.id.clone()).or_default();
            history.label.clone_from(&window.label);
            history.window_minutes = window.window_minutes;
            let point = HistoryPoint {
                at_ms: snapshot.at_ms,
                used_percent: window.used_percent,
                resets_at_ms: window.resets_at_ms,
            };
            let outcome = match history.points.last_mut() {
                Some(last) if point.at_ms < last.at_ms => Noted::Unchanged,
                Some(last)
                    if last.used_percent == point.used_percent
                        && last.resets_at_ms == point.resets_at_ms =>
                {
                    Noted::Unchanged
                }
                Some(last)
                    if !last.starts_cycle(&point) && point.at_ms - last.at_ms < POINT_GAP_MS =>
                {
                    last.used_percent = point.used_percent;
                    last.resets_at_ms = point.resets_at_ms;
                    Noted::Replaced
                }
                _ => {
                    history.points.push(point);
                    Noted::Added
                }
            };
            noted = match (noted, outcome) {
                (Noted::Added, _) | (_, Noted::Added) => Noted::Added,
                (Noted::Replaced, _) | (_, Noted::Replaced) => Noted::Replaced,
                _ => Noted::Unchanged,
            };
        }
        if noted == Noted::Added {
            self.prune(snapshot.at_ms);
        }
        noted
    }

    /// Drops points older than [`HISTORY_DAYS`] before `now_ms` and the
    /// oldest beyond [`MAX_POINTS_PER_WINDOW`], then windows and agents left
    /// without points.
    pub fn prune(&mut self, now_ms: i64) {
        let oldest = now_ms.saturating_sub(HISTORY_DAYS * MILLISECONDS_PER_DAY);
        for windows in self.agents.values_mut() {
            for history in windows.values_mut() {
                history.points.retain(|point| point.at_ms >= oldest);
                let excess = history.points.len().saturating_sub(MAX_POINTS_PER_WINDOW);
                history.points.drain(..excess);
            }
            windows.retain(|_, history| !history.points.is_empty());
        }
        self.agents.retain(|_, windows| !windows.is_empty());
    }

    /// Forgets the agent `key`. Whether it had a history.
    pub fn forget(&mut self, key: &str) -> bool {
        self.agents.remove(key).is_some()
    }

    /// Keeps only agents and points that pass the checks a snapshot passes,
    /// for a history read from disk.
    pub fn retain_valid(&mut self, valid_key: impl Fn(&str) -> bool) {
        self.agents.retain(|key, _| valid_key(key));
        for windows in self.agents.values_mut() {
            windows.retain(|id, history| {
                history
                    .points
                    .retain(|point| (0.0..=100.0).contains(&point.used_percent));
                history.points.sort_by_key(|point| point.at_ms);
                !id.is_empty() && !history.points.is_empty()
            });
        }
        self.agents.retain(|_, windows| !windows.is_empty());
    }

    /// The windows of the agent `key`, or only `window`, with their points
    /// from `since_ms` (inclusive) to `until_ms` (exclusive), oldest first.
    pub fn query(
        &self,
        key: &str,
        window: Option<&str>,
        since_ms: Option<i64>,
        until_ms: Option<i64>,
    ) -> Vec<Value> {
        let Some(windows) = self.agents.get(key) else {
            return Vec::new();
        };
        windows
            .iter()
            .filter(|(id, _)| window.is_none_or(|window| window == id.as_str()))
            .map(|(id, history)| {
                let points: Vec<&HistoryPoint> = history
                    .points
                    .iter()
                    .filter(|point| {
                        since_ms.is_none_or(|since| point.at_ms >= since)
                            && until_ms.is_none_or(|until| point.at_ms < until)
                    })
                    .collect();
                let mut value = json!({ "window": id, "points": points });
                if let Some(label) = &history.label {
                    value["label"] = json!(label);
                }
                if let Some(minutes) = history.window_minutes {
                    value["windowMinutes"] = json!(minutes);
                }
                value
            })
            .collect()
    }
}
