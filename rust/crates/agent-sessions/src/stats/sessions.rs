//! Figures per session: how many sessions the calls of a range belong to,
//! the quantiles of their calls, tokens, cost and duration, and the costliest
//! of them.
//!
//! A session's figures add up only its calls in the range and kept by the
//! selector, so a session that began before the range counts from its first
//! call inside it. Quantiles are nearest-rank values: the value at rank
//! `ceil(p × n)` of the `n` sessions sorted ascending, so each is a figure a
//! real session has.

use std::collections::HashMap;

use serde::Serialize;

use super::{price_call, CostBasis, CostTotal, TokenTotals};
use crate::pricing::PriceTable;
use crate::store::CallEntry;

/// Most sessions [`SessionFigures`] lists as the costliest.
pub const MAX_COSTLIEST_SESSIONS: usize = 50;

/// Nearest-rank quantiles of one figure over the sessions that have it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Quantiles {
    /// Sessions the quantiles cover.
    pub sessions: u64,
    /// The mean over those sessions.
    pub mean: f64,
    /// The median.
    pub p50: f64,
    /// The 90th percentile.
    pub p90: f64,
    /// The 99th percentile.
    pub p99: f64,
    /// The largest value.
    pub max: f64,
}

impl Quantiles {
    /// The quantiles of `values`, or `None` when there are none.
    fn of(values: &mut [f64]) -> Option<Self> {
        if values.is_empty() {
            return None;
        }
        values.sort_by(f64::total_cmp);
        let count = values.len();
        // Nearest rank: the smallest value with at least `p` of the values at
        // or below it. Computed in integers so 0.9 × 10 is rank 9, not 10.
        let at = |percent: usize| values[(percent * count).div_ceil(100).max(1) - 1];
        Some(Self {
            sessions: count as u64,
            mean: values.iter().sum::<f64>() / count as f64,
            p50: at(50),
            p90: at(90),
            p99: at(99),
            max: values[count - 1],
        })
    }
}

/// One session's calls in the range, added up.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTotals {
    /// The agent that ran the session.
    pub agent: String,
    /// The session, in the agent's own ID format.
    #[serde(rename = "sessionID")]
    pub session_id: String,
    /// The session's working directory, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Calls of the session in the range.
    pub calls: u64,
    /// Their token totals.
    pub tokens: TokenTotals,
    /// What they would cost at API prices, when a price table was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<CostTotal>,
    /// The start of the first call, in Unix milliseconds.
    pub first_started_at_ms: i64,
    /// The end of the last call: its start plus its duration, or its start
    /// when it reports no duration.
    pub last_ended_at_ms: i64,
}

impl SessionTotals {
    fn all_tokens(&self) -> u64 {
        let tokens = &self.tokens;
        [
            tokens.input,
            tokens.output,
            tokens.cache_read,
            tokens.cache_write_5m,
            tokens.cache_write_1h,
        ]
        .into_iter()
        .fold(0, u64::saturating_add)
    }
}

/// The figures per session of a range.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionFigures {
    /// Sessions with at least one call in the range.
    pub count: u64,
    /// Calls per session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calls: Option<Quantiles>,
    /// Tokens per session: input, output, cache reads and cache writes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<Quantiles>,
    /// Tokens per session without the prompt cache: input and output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uncached_tokens: Option<Quantiles>,
    /// US dollars per session at API prices, over the sessions with at least
    /// one priced call; their unpriced calls add nothing.
    #[serde(rename = "costUSD", skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<Quantiles>,
    /// Milliseconds from the first call's start to the last call's end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<Quantiles>,
    /// The costliest sessions, most expensive first, at most the number
    /// asked for; sessions without a priced call are not listed.
    pub costliest: Vec<SessionTotals>,
}

/// Adds calls into per-session totals one at a time. It keeps one total per
/// session of the range, never the calls.
#[derive(Debug)]
pub struct SessionTally<'a> {
    prices: Option<&'a PriceTable>,
    sessions: HashMap<(String, String), SessionTotals>,
}

impl<'a> SessionTally<'a> {
    /// A tally that prices calls with `prices` when given.
    pub fn new(prices: Option<&'a PriceTable>) -> Self {
        Self {
            prices,
            sessions: HashMap::new(),
        }
    }

    /// Adds a call to its session.
    pub fn add(&mut self, entry: &CallEntry) {
        let call = &entry.call;
        let ended = call
            .duration_ms
            .and_then(|duration| i64::try_from(duration).ok())
            .map_or(call.started_at_ms, |duration| {
                call.started_at_ms.saturating_add(duration)
            });
        let prices = self.prices;
        let totals = self
            .sessions
            .entry((entry.agent.clone(), call.session_id.clone()))
            .or_insert_with(|| SessionTotals {
                agent: entry.agent.clone(),
                session_id: call.session_id.clone(),
                cwd: entry.cwd.clone(),
                calls: 0,
                tokens: TokenTotals::default(),
                cost: prices.map(|_| CostTotal {
                    usd: 0.0,
                    basis: CostBasis::ApiPriceEquivalent,
                    priced_calls: 0,
                    unpriced_calls: 0,
                    approximate_calls: 0,
                }),
                first_started_at_ms: call.started_at_ms,
                last_ended_at_ms: ended,
            });
        totals.calls += 1;
        totals.first_started_at_ms = totals.first_started_at_ms.min(call.started_at_ms);
        totals.last_ended_at_ms = totals.last_ended_at_ms.max(ended);
        let tokens = &call.tokens;
        for (total, count) in [
            (&mut totals.tokens.input, tokens.input),
            (&mut totals.tokens.output, tokens.output),
            (&mut totals.tokens.cache_read, tokens.cache_read),
            (&mut totals.tokens.cache_write_5m, tokens.cache_write_5m),
            (&mut totals.tokens.cache_write_1h, tokens.cache_write_1h),
            (&mut totals.tokens.reasoning, tokens.reasoning),
        ] {
            *total = total.saturating_add(count.unwrap_or(0));
        }
        if let (Some(prices), Some(cost)) = (prices, totals.cost.as_mut()) {
            match price_call(prices, entry) {
                Some(priced) => {
                    cost.usd += priced.usd;
                    cost.priced_calls += 1;
                    cost.approximate_calls += u64::from(priced.approximate);
                }
                None => cost.unpriced_calls += 1,
            }
        }
    }

    /// The figures, with at most `costliest` (capped at
    /// [`MAX_COSTLIEST_SESSIONS`]) of the costliest sessions.
    pub fn finish(self, costliest: usize) -> SessionFigures {
        let sessions: Vec<SessionTotals> = self.sessions.into_values().collect();
        let figure = |value: &dyn Fn(&SessionTotals) -> Option<f64>| {
            let mut values: Vec<f64> = sessions.iter().filter_map(value).collect();
            Quantiles::of(&mut values)
        };
        let priced = |totals: &SessionTotals| {
            totals
                .cost
                .filter(|cost| cost.priced_calls > 0)
                .map(|cost| cost.usd)
        };
        let calls = figure(&|totals| Some(totals.calls as f64));
        let tokens = figure(&|totals| Some(totals.all_tokens() as f64));
        let uncached_tokens =
            figure(&|totals| Some(totals.tokens.input.saturating_add(totals.tokens.output) as f64));
        let cost_usd = figure(&priced);
        let duration_ms = figure(&|totals| {
            Some(
                totals
                    .last_ended_at_ms
                    .saturating_sub(totals.first_started_at_ms) as f64,
            )
        });
        let mut ranked: Vec<SessionTotals> = sessions
            .iter()
            .filter(|totals| priced(totals).is_some())
            .cloned()
            .collect();
        // Ties go by agent and session ID, so the list is the same on every
        // read of the same records.
        ranked.sort_by(|left, right| {
            priced(right)
                .unwrap_or(0.0)
                .total_cmp(&priced(left).unwrap_or(0.0))
                .then_with(|| left.agent.cmp(&right.agent))
                .then_with(|| left.session_id.cmp(&right.session_id))
        });
        ranked.truncate(costliest.min(MAX_COSTLIEST_SESSIONS));
        SessionFigures {
            count: sessions.len() as u64,
            calls,
            tokens,
            uncached_tokens,
            cost_usd,
            duration_ms,
            costliest: ranked,
        }
    }
}
