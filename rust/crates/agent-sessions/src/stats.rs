//! Statistics of calls: token totals, cache hit rate, cost and output speed.
//!
//! Every client shows these numbers from here, so they have one definition:
//!
//! - token totals add the counts calls report, leaving absent counts out;
//! - the cache hit rate is cache reads over all input (uncached input, cache
//!   reads and cache writes), over the calls that report cache counts;
//! - cost is what the tokens would cost at API prices ([`CostBasis`]); calls
//!   without a price are counted apart, never as free;
//! - speed is output tokens per second after the first token; without the
//!   time of the first token, a long call gives a lower bound; failed and
//!   cancelled calls have none;
//! - a group's speed is the median over its calls with a speed and at least
//!   [`MIN_RANKED_OUTPUT_TOKENS`] output tokens, like a model's rank; its
//!   first-token time is the mean over its calls that neither failed nor were
//!   cancelled and report one;
//! - a session's figures ([`sessions`]) add up its calls in the range, and
//!   their quantiles are nearest-rank values over the sessions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::CallRecord;
use crate::pricing::{call_cost, PriceTable};
use crate::store::CallEntry;

/// Fastest plausible output; faster measurements come from bad timestamps.
pub const MAX_TOKENS_PER_SECOND: f64 = 10_000.0;

/// Fewest output tokens of a call that a speed ranking uses: shorter answers
/// are dominated by latency.
pub const MIN_RANKED_OUTPUT_TOKENS: u64 = 100;

/// Fewest output tokens and milliseconds a call without a first-token time
/// needs for its overall rate to say something about speed.
const MIN_LOWER_BOUND_OUTPUT_TOKENS: u64 = 1000;
const MIN_LOWER_BOUND_DURATION_MS: u64 = 1000;

const MILLISECONDS_PER_DAY: i64 = 86_400_000;

/// How [`summarize`] groups calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupBy {
    /// By calendar day of the start time, at a UTC offset in seconds (east is
    /// positive).
    Day {
        /// The offset of the user's time zone.
        utc_offset_seconds: i32,
    },
    /// By elapsed hours measured from an absolute instant.
    Hour {
        /// Start of any bucket in this hourly series, in Unix milliseconds.
        anchor_ms: i64,
    },
    /// By agent.
    Agent,
    /// By the model that answered, or the requested one when the answer did
    /// not name it.
    Model,
    /// By session.
    Session,
    /// By the working directory of the session.
    Cwd,
    /// By the provider that served the call, when the session file names it.
    Provider,
    /// By model and provider together, so one model served by two providers
    /// counts as two groups.
    ModelProvider,
    /// By the account that made the call, as the agent names it.
    Account,
    /// By what the call was for, as the agent names it.
    Purpose,
    /// All calls as one group, for totals that are not sums of other groups
    /// (a median speed, a hit rate).
    All,
}

/// The group a [`Summary`] covers.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum GroupKey {
    /// A calendar day, as `YYYY-MM-DD`.
    Day {
        /// The date.
        date: String,
    },
    /// An hour identified by its absolute start, including across clock changes.
    Hour {
        /// Start of the bucket in Unix milliseconds.
        #[serde(rename = "startMs")]
        start_ms: i64,
    },
    /// An agent.
    Agent {
        /// The agent.
        agent: String,
    },
    /// A model; absent for calls that name none.
    Model {
        /// The model.
        #[serde(skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
    /// A session of an agent.
    Session {
        /// The agent.
        agent: String,
        /// The session.
        #[serde(rename = "sessionID")]
        session_id: String,
    },
    /// A working directory; absent for sessions that do not record it.
    Cwd {
        /// The directory.
        #[serde(skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
    },
    /// A provider; absent for calls whose session file does not name it.
    Provider {
        /// The provider, as a models.dev provider ID.
        #[serde(skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
    },
    /// A model served by a provider; either is absent when the call names none.
    ModelProvider {
        /// The model.
        #[serde(skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// The provider.
        #[serde(skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
    },
    /// An account; absent for calls that do not name one.
    Account {
        /// The account, as the agent names it.
        #[serde(skip_serializing_if = "Option::is_none")]
        account: Option<String>,
    },
    /// A purpose; absent for calls that do not name one.
    Purpose {
        /// The purpose, as the agent names it.
        #[serde(skip_serializing_if = "Option::is_none")]
        purpose: Option<String>,
    },
    /// Every call.
    All,
}

/// Sums of the token counts calls report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenTotals {
    /// Uncached input tokens.
    pub input: u64,
    /// Output tokens, reasoning included.
    pub output: u64,
    /// Input tokens read from the prompt cache.
    pub cache_read: u64,
    /// Input tokens written to five-minute cache entries.
    pub cache_write_5m: u64,
    /// Input tokens written to one-hour cache entries.
    pub cache_write_1h: u64,
    /// Reasoning tokens, where agents record them.
    pub reasoning: u64,
}

/// What a cost stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CostBasis {
    /// The tokens priced at the provider's API prices, whatever the user
    /// actually pays; a subscription is not billed per call.
    ApiPriceEquivalent,
}

/// The cost of a group of calls.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CostTotal {
    /// US dollars, over the priced calls.
    pub usd: f64,
    /// What `usd` stands for.
    pub basis: CostBasis,
    /// Calls with a price.
    pub priced_calls: u64,
    /// Calls without a price or without input and output counts; `usd` leaves
    /// them out.
    pub unpriced_calls: u64,
    /// Priced calls with a count priced at a substitute (see
    /// [`CallCost::approximate`](crate::pricing::CallCost::approximate)).
    pub approximate_calls: u64,
}

/// The median output speed of a group of calls, over the calls a speed
/// ranking uses (see [`MIN_RANKED_OUTPUT_TOKENS`]).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedSummary {
    /// Calls the median covers.
    pub calls: u64,
    /// The median, in tokens per second.
    pub median_tokens_per_second: f64,
    /// Whether a lower bound is among the speeds, so the median may be low.
    pub lower_bound: bool,
}

/// The average wait for the first output token of a group of calls.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FirstTokenSummary {
    /// Successful calls that report the time of their first token.
    pub calls: u64,
    /// The mean of those times, in milliseconds.
    pub average_ms: f64,
}

/// Order in which [`sort_summaries`] ranks grouped summaries before slicing a
/// page or top-N list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SummaryOrder {
    /// Highest total tokens (including prompt cache reads and writes) first.
    Tokens,
    /// Highest uncached tokens (`input + output`) first.
    UncachedTokens,
    /// Priced groups by highest USD cost first, then unpriced groups by total
    /// tokens.
    Cost,
    /// Priced groups by highest USD cost first, then unpriced groups by
    /// uncached tokens.
    CostUncached,
    /// Most recently active group (`last_started_at_ms`) first.
    LastStartedAt,
}

/// Orders `summaries` deterministically by `order`, breaking ties by group key
/// and split key.
pub fn sort_summaries(summaries: &mut [Summary], order: SummaryOrder) {
    let total_tokens = |s: &Summary| -> u64 {
        s.tokens
            .input
            .saturating_add(s.tokens.output)
            .saturating_add(s.tokens.cache_read)
            .saturating_add(s.tokens.cache_write_5m)
            .saturating_add(s.tokens.cache_write_1h)
    };
    let uncached_tokens = |s: &Summary| -> u64 { s.tokens.input.saturating_add(s.tokens.output) };
    let has_price = |s: &Summary| -> bool { s.cost.is_some_and(|c| c.priced_calls > 0) };
    summaries.sort_by(|a, b| {
        let primary = match order {
            SummaryOrder::Tokens => total_tokens(b).cmp(&total_tokens(a)),
            SummaryOrder::UncachedTokens => uncached_tokens(b).cmp(&uncached_tokens(a)),
            SummaryOrder::Cost => has_price(b)
                .cmp(&has_price(a))
                .then_with(|| {
                    if has_price(a) && has_price(b) {
                        b.cost
                            .map_or(0.0, |c| c.usd)
                            .total_cmp(&a.cost.map_or(0.0, |c| c.usd))
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
                .then_with(|| total_tokens(b).cmp(&total_tokens(a))),
            SummaryOrder::CostUncached => has_price(b)
                .cmp(&has_price(a))
                .then_with(|| {
                    if has_price(a) && has_price(b) {
                        b.cost
                            .map_or(0.0, |c| c.usd)
                            .total_cmp(&a.cost.map_or(0.0, |c| c.usd))
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
                .then_with(|| uncached_tokens(b).cmp(&uncached_tokens(a))),
            SummaryOrder::LastStartedAt => b.last_started_at_ms.cmp(&a.last_started_at_ms),
        };
        primary
            .then_with(|| a.key.cmp(&b.key))
            .then_with(|| a.split.cmp(&b.split))
    });
}

/// Statistics of one group of calls. Its serialized form is also used by the daily cache;
/// incompatible field changes require bumping [`crate::SCHEMA_VERSION`].
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// The group.
    pub key: GroupKey,
    /// The second key of a group that [`Summarizer::split_by`] splits further;
    /// absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub split: Option<GroupKey>,
    /// Calls in the group.
    pub calls: u64,
    /// Calls that failed.
    pub failed_calls: u64,
    /// Calls the agent made to compact its context.
    pub compaction_calls: u64,
    /// Calls cancelled before they finished; they are not failed calls.
    pub cancelled_calls: u64,
    /// Tool calls the responses asked for, over the calls that report it.
    pub tool_uses: u64,
    /// Token totals.
    pub tokens: TokenTotals,
    /// Cache reads over all input of the calls that report cache counts, or
    /// `None` when none does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_hit_rate: Option<f64>,
    /// The cost at API prices, when a price table was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<CostTotal>,
    /// The start of the first call, in Unix milliseconds.
    pub first_started_at_ms: i64,
    /// The start of the last call, in Unix milliseconds.
    pub last_started_at_ms: i64,
    /// The median output speed; only [`Summarizer::detailed`] summaries carry
    /// it, and only when a call of the group has a speed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<SpeedSummary>,
    /// The average wait for the first token; only [`Summarizer::detailed`]
    /// summaries carry it, and only when a call of the group reports one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_token: Option<FirstTokenSummary>,
}

/// Adds calls into groups one at a time, so a large history never has to be
/// in memory at once.
#[derive(Debug)]
pub struct Summarizer<'a> {
    group_by: GroupBy,
    split_by: Option<GroupBy>,
    detailed: bool,
    prices: Option<&'a PriceTable>,
    groups: BTreeMap<(GroupKey, Option<GroupKey>), Accumulator>,
}

/// Persisted daily counts. Bump [`crate::SCHEMA_VERSION`] for incompatible field changes.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Accumulator {
    summary: Summary,
    cache_read: u64,
    cache_input: u64,
    #[serde(skip)]
    speeds: Vec<f64>,
    lower_bound: bool,
    first_token_total_ms: u128,
    first_token_calls: u64,
}

impl<'a> Summarizer<'a> {
    /// Groups calls by `group_by`, pricing them with `prices` when given.
    pub fn new(group_by: GroupBy, prices: Option<&'a PriceTable>) -> Self {
        Self {
            group_by,
            split_by: None,
            detailed: false,
            prices,
            groups: BTreeMap::new(),
        }
    }

    /// Splits every group further by `split_by`: one summary per pair of keys,
    /// the second in [`Summary::split`].
    pub fn split_by(mut self, split_by: GroupBy) -> Self {
        self.split_by = Some(split_by);
        self
    }

    /// Also works out each group's median speed and average wait for the first
    /// token, which needs every speed of the group kept until the end.
    pub fn detailed(mut self) -> Self {
        self.detailed = true;
        self
    }

    /// Adds a call.
    pub fn add(&mut self, entry: &CallEntry) {
        let key = group_key(self.group_by, entry);
        let split = self.split_by.map(|split_by| group_key(split_by, entry));
        let accumulator = self
            .groups
            .entry((key.clone(), split.clone()))
            .or_insert_with(|| Accumulator::new(key, split, self.prices));
        accumulator.add(entry, self.prices, self.detailed);
    }

    /// The groups, in order of their keys, then of their second keys.
    pub fn finish(self) -> Vec<Summary> {
        self.groups.into_values().map(Accumulator::finish).collect()
    }
}

impl Accumulator {
    fn new(key: GroupKey, split: Option<GroupKey>, prices: Option<&PriceTable>) -> Self {
        Self {
            summary: Summary {
                key,
                split,
                calls: 0,
                failed_calls: 0,
                compaction_calls: 0,
                cancelled_calls: 0,
                tool_uses: 0,
                tokens: TokenTotals::default(),
                cache_hit_rate: None,
                cost: prices.map(|_| CostTotal {
                    usd: 0.0,
                    basis: CostBasis::ApiPriceEquivalent,
                    priced_calls: 0,
                    unpriced_calls: 0,
                    approximate_calls: 0,
                }),
                first_started_at_ms: i64::MAX,
                last_started_at_ms: i64::MIN,
                speed: None,
                first_token: None,
            },
            cache_read: 0,
            cache_input: 0,
            speeds: Vec::new(),
            lower_bound: false,
            first_token_total_ms: 0,
            first_token_calls: 0,
        }
    }

    fn finish(mut self) -> Summary {
        let mut summary = self.summary;
        summary.cache_hit_rate =
            (self.cache_input > 0).then(|| self.cache_read as f64 / self.cache_input as f64);
        if !self.speeds.is_empty() {
            summary.speed = Some(SpeedSummary {
                calls: self.speeds.len() as u64,
                median_tokens_per_second: median(&mut self.speeds),
                lower_bound: self.lower_bound,
            });
        }
        if self.first_token_calls > 0 {
            summary.first_token = Some(FirstTokenSummary {
                calls: self.first_token_calls,
                average_ms: self.first_token_total_ms as f64 / self.first_token_calls as f64,
            });
        }
        summary
    }

    fn merge_counts(&mut self, other: &Self) {
        let dst = &mut self.summary;
        let src = &other.summary;
        dst.calls += src.calls;
        dst.failed_calls += src.failed_calls;
        dst.compaction_calls += src.compaction_calls;
        dst.cancelled_calls += src.cancelled_calls;
        dst.tool_uses = dst.tool_uses.saturating_add(src.tool_uses);
        dst.first_started_at_ms = dst.first_started_at_ms.min(src.first_started_at_ms);
        dst.last_started_at_ms = dst.last_started_at_ms.max(src.last_started_at_ms);
        dst.tokens.input = dst.tokens.input.saturating_add(src.tokens.input);
        dst.tokens.output = dst.tokens.output.saturating_add(src.tokens.output);
        dst.tokens.cache_read = dst.tokens.cache_read.saturating_add(src.tokens.cache_read);
        dst.tokens.cache_write_5m = dst
            .tokens
            .cache_write_5m
            .saturating_add(src.tokens.cache_write_5m);
        dst.tokens.cache_write_1h = dst
            .tokens
            .cache_write_1h
            .saturating_add(src.tokens.cache_write_1h);
        dst.tokens.reasoning = dst.tokens.reasoning.saturating_add(src.tokens.reasoning);
        if let (Some(a), Some(b)) = (&mut dst.cost, &src.cost) {
            a.usd += b.usd;
            a.priced_calls += b.priced_calls;
            a.unpriced_calls += b.unpriced_calls;
            a.approximate_calls += b.approximate_calls;
        }
        self.cache_read = self.cache_read.saturating_add(other.cache_read);
        self.cache_input = self.cache_input.saturating_add(other.cache_input);
        self.first_token_total_ms += other.first_token_total_ms;
        self.first_token_calls += other.first_token_calls;
        self.lower_bound |= other.lower_bound;
    }

    fn add(&mut self, entry: &CallEntry, prices: Option<&PriceTable>, detailed: bool) {
        let call = &entry.call;
        let summary = &mut self.summary;
        summary.calls += 1;
        summary.failed_calls += u64::from(call.error_category.is_some());
        summary.compaction_calls += u64::from(call.compaction);
        summary.cancelled_calls += u64::from(call.cancelled);
        summary.tool_uses = summary
            .tool_uses
            .saturating_add(call.tool_uses.unwrap_or(0));
        summary.first_started_at_ms = summary.first_started_at_ms.min(call.started_at_ms);
        summary.last_started_at_ms = summary.last_started_at_ms.max(call.started_at_ms);

        let tokens = &call.tokens;
        let totals = &mut summary.tokens;
        for (total, count) in [
            (&mut totals.input, tokens.input),
            (&mut totals.output, tokens.output),
            (&mut totals.cache_read, tokens.cache_read),
            (&mut totals.cache_write_5m, tokens.cache_write_5m),
            (&mut totals.cache_write_1h, tokens.cache_write_1h),
            (&mut totals.reasoning, tokens.reasoning),
        ] {
            *total = total.saturating_add(count.unwrap_or(0));
        }
        if tokens.reports_cache() {
            let read = tokens.cache_read.unwrap_or(0);
            self.cache_read = self.cache_read.saturating_add(read);
            self.cache_input = [
                tokens.input,
                Some(read),
                tokens.cache_write_5m,
                tokens.cache_write_1h,
            ]
            .into_iter()
            .flatten()
            .fold(self.cache_input, u64::saturating_add);
        }

        if let (Some(prices), Some(cost)) = (prices, summary.cost.as_mut()) {
            let priced = price_call(prices, entry);
            match priced {
                Some(priced) => {
                    cost.usd += priced.usd;
                    cost.priced_calls += 1;
                    cost.approximate_calls += u64::from(priced.approximate);
                }
                None => cost.unpriced_calls += 1,
            }
        }

        if detailed {
            if let Some(speed) = ranked_speed(call) {
                self.speeds.push(speed.tokens_per_second());
                self.lower_bound |= matches!(speed, Speed::AtLeast(_));
            }
            if let (None, false, Some(first)) =
                (&call.error_category, call.cancelled, call.first_token_ms)
            {
                self.first_token_total_ms += u128::from(first);
                self.first_token_calls += 1;
            }
        }
    }
}

/// What the call of `entry` would cost at `prices`: the price the user set
/// for its agent's model, or the table's for its provider and model.
pub fn price_call(prices: &PriceTable, entry: &CallEntry) -> Option<crate::pricing::CallCost> {
    let call = &entry.call;
    model_name(call)
        .and_then(|model| prices.lookup_for(&entry.agent, call.provider.as_deref(), model))
        .and_then(|price| call_cost(price, &call.tokens))
}

/// Groups `entries` by `group_by`; see [`Summarizer`].
pub fn summarize<'e>(
    entries: impl IntoIterator<Item = &'e CallEntry>,
    group_by: GroupBy,
    prices: Option<&PriceTable>,
) -> Vec<Summary> {
    let mut summarizer = Summarizer::new(group_by, prices);
    for entry in entries {
        summarizer.add(entry);
    }
    summarizer.finish()
}

/// The output speed of a call, in tokens per second.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "tokensPerSecond")]
pub enum Speed {
    /// Output tokens over the time from the first token to the last.
    Measured(f64),
    /// Output tokens over the whole call, the wait for the first token
    /// included: the actual speed is at least this.
    AtLeast(f64),
}

impl Speed {
    /// The tokens per second.
    pub fn tokens_per_second(self) -> f64 {
        match self {
            Speed::Measured(speed) | Speed::AtLeast(speed) => speed,
        }
    }
}

/// The speed of a call, or `None` when it failed or was cancelled, lacks the
/// counts, or its timing says nothing reliable.
pub fn call_speed(call: &CallRecord) -> Option<Speed> {
    if call.error_category.is_some() || call.cancelled {
        return None;
    }
    let output = call.tokens.output.filter(|output| *output > 0)?;
    let duration = call.duration_ms?;
    let speed = match call.first_token_ms {
        Some(first) if duration > first => Speed::Measured(per_second(output, duration - first)),
        _ if output >= MIN_LOWER_BOUND_OUTPUT_TOKENS && duration >= MIN_LOWER_BOUND_DURATION_MS => {
            Speed::AtLeast(per_second(output, duration))
        }
        _ => return None,
    };
    (speed.tokens_per_second() <= MAX_TOKENS_PER_SECOND).then_some(speed)
}

/// The speed of a call a ranking or a group median uses: one with at least
/// [`MIN_RANKED_OUTPUT_TOKENS`] output tokens and a [`call_speed`].
fn ranked_speed(call: &CallRecord) -> Option<Speed> {
    if call.tokens.output.unwrap_or(0) < MIN_RANKED_OUTPUT_TOKENS {
        return None;
    }
    call_speed(call)
}

/// The median speed of a model.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedRank {
    /// The model that answered, or the requested one.
    pub model: String,
    /// Calls the median covers.
    pub calls: u64,
    /// The median, in tokens per second.
    pub median_tokens_per_second: f64,
    /// Whether a lower bound is among the speeds, so the median may be low.
    pub lower_bound: bool,
}

/// Ranks models by median speed, fastest first, over calls with at least
/// [`MIN_RANKED_OUTPUT_TOKENS`] output tokens and a speed.
#[cfg(test)]
pub(super) fn rank_speed<'c>(calls: impl IntoIterator<Item = &'c CallRecord>) -> Vec<SpeedRank> {
    let mut ranker = SpeedRanker::default();
    for call in calls {
        ranker.add(call);
    }
    ranker.finish()
}

/// Collects one call at a time for the median speed ranking, keeping only each
/// model's speeds, so a large history never has to be in memory at once.
#[derive(Debug, Default)]
pub struct SpeedRanker {
    by_model: BTreeMap<String, (Vec<f64>, bool)>,
}

impl SpeedRanker {
    /// Adds a call; one too short or without a speed is left out.
    pub fn add(&mut self, call: &CallRecord) {
        let (Some(model), Some(speed)) = (model_name(call), ranked_speed(call)) else {
            return;
        };
        let (speeds, lower_bound) = self.by_model.entry(model.to_string()).or_default();
        speeds.push(speed.tokens_per_second());
        *lower_bound |= matches!(speed, Speed::AtLeast(_));
    }

    /// The ranking, fastest first; models tie by name.
    pub fn finish(self) -> Vec<SpeedRank> {
        let mut ranks: Vec<SpeedRank> = self
            .by_model
            .into_iter()
            .map(|(model, (mut speeds, lower_bound))| SpeedRank {
                calls: speeds.len() as u64,
                median_tokens_per_second: median(&mut speeds),
                model,
                lower_bound,
            })
            .collect();
        sort_ranks(&mut ranks);
        ranks
    }
}

/// Puts a speed ranking in order: fastest first, models tying by name.
pub(crate) fn sort_ranks(ranks: &mut [SpeedRank]) {
    ranks.sort_by(|left, right| {
        right
            .median_tokens_per_second
            .total_cmp(&left.median_tokens_per_second)
            .then_with(|| left.model.cmp(&right.model))
    });
}

/// The model a call is counted under: the one that answered, or the one asked
/// for when the answer did not name it.
pub fn model_name(call: &CallRecord) -> Option<&str> {
    call.model.as_deref().or(call.requested_model.as_deref())
}

/// The median of non-empty `values`; the mean of the middle two for an even count.
fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) / 2.0
    } else {
        values[middle]
    }
}

fn per_second(tokens: u64, milliseconds: u64) -> f64 {
    tokens as f64 * 1000.0 / milliseconds as f64
}

fn group_key(group_by: GroupBy, entry: &CallEntry) -> GroupKey {
    match group_by {
        GroupBy::Day { utc_offset_seconds } => GroupKey::Day {
            date: civil_date(entry.call.started_at_ms, utc_offset_seconds),
        },
        GroupBy::Hour { anchor_ms } => GroupKey::Hour {
            start_ms: hour_start(entry.call.started_at_ms, anchor_ms),
        },
        GroupBy::Agent => GroupKey::Agent {
            agent: entry.agent.clone(),
        },
        GroupBy::Model => GroupKey::Model {
            model: model_name(&entry.call).map(str::to_string),
        },
        GroupBy::Session => GroupKey::Session {
            agent: entry.agent.clone(),
            session_id: entry.call.session_id.clone(),
        },
        GroupBy::Cwd => GroupKey::Cwd {
            cwd: entry.cwd.clone(),
        },
        GroupBy::Provider => GroupKey::Provider {
            provider: entry.call.provider.clone(),
        },
        GroupBy::ModelProvider => GroupKey::ModelProvider {
            model: model_name(&entry.call).map(str::to_string),
            provider: entry.call.provider.clone(),
        },
        GroupBy::Account => GroupKey::Account {
            account: entry.call.account.clone(),
        },
        GroupBy::Purpose => GroupKey::Purpose {
            purpose: entry.call.purpose.clone(),
        },
        GroupBy::All => GroupKey::All,
    }
}

/// The start of the hour bucket that holds `at_ms`, for buckets aligned to
/// `anchor_ms`.
fn hour_start(at_ms: i64, anchor_ms: i64) -> i64 {
    const HOUR: i64 = 3_600_000;
    // Reduce both operands before subtracting so distant anchors cannot overflow.
    let elapsed = (at_ms.rem_euclid(HOUR) - anchor_ms.rem_euclid(HOUR)).rem_euclid(HOUR);
    at_ms.saturating_sub(elapsed)
}

/// Which calls a statistics request keeps beyond what the store filters by
/// agent, session and time. Every filter given must hold.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallSelector {
    /// Models that answered ([`model_name`]); the empty name stands for calls
    /// that name none. Empty keeps every model.
    pub models: Vec<String>,
    /// Providers; the empty name stands for calls whose session file names
    /// none. Empty keeps every provider.
    pub providers: Vec<String>,
    /// `true` keeps only failed calls, `false` only successful ones.
    pub failed: Option<bool>,
    /// Accounts; the empty name stands for calls that name none. Empty keeps
    /// every account.
    pub accounts: Vec<String>,
    /// Purposes; the empty name stands for calls that name none. Empty keeps
    /// every purpose.
    pub purposes: Vec<String>,
    /// `true` keeps only cancelled calls, `false` only the others.
    pub cancelled: Option<bool>,
    /// Working directories of the calls' sessions, matched exactly, so
    /// `/work/a` keeps neither `/work/a-2` nor `/work/a/b`; the empty name
    /// stands for sessions that record none. Empty keeps every directory.
    pub cwds: Vec<String>,
    /// Words that must each appear, ignoring case, in the model, requested
    /// model, provider, account, purpose, agent, session or directory of the
    /// call.
    pub words: Vec<String>,
}

impl CallSelector {
    /// A selector that keeps calls whose text holds every word of `search`.
    pub fn with_search(mut self, search: &str) -> Self {
        self.words = search.split_whitespace().map(str::to_lowercase).collect();
        self
    }

    /// Whether the selector keeps every call.
    pub fn is_open(&self) -> bool {
        self.models.is_empty()
            && self.providers.is_empty()
            && self.failed.is_none()
            && self.accounts.is_empty()
            && self.purposes.is_empty()
            && self.cancelled.is_none()
            && self.cwds.is_empty()
            && self.words.is_empty()
    }

    /// Whether a call with these labels passes the selector's name filters
    /// (models, providers, accounts, purposes) and its outcome filters.
    pub(crate) fn keeps_labels(
        &self,
        model: Option<&str>,
        provider: Option<&str>,
        account: Option<&str>,
        purpose: Option<&str>,
        failed: bool,
        cancelled: bool,
    ) -> bool {
        let listed = |names: &[String], value: Option<&str>| {
            names.is_empty() || names.iter().any(|name| name == value.unwrap_or(""))
        };
        listed(&self.models, model)
            && listed(&self.providers, provider)
            && listed(&self.accounts, account)
            && listed(&self.purposes, purpose)
            && self.failed.is_none_or(|wanted| wanted == failed)
            && self.cancelled.is_none_or(|wanted| wanted == cancelled)
    }

    /// Whether the selector keeps `entry`.
    pub fn keeps(&self, entry: &CallEntry) -> bool {
        let call = &entry.call;
        if !self.keeps_labels(
            model_name(call),
            call.provider.as_deref(),
            call.account.as_deref(),
            call.purpose.as_deref(),
            call.error_category.is_some(),
            call.cancelled,
        ) {
            return false;
        }
        let cwd = entry.cwd.as_deref().unwrap_or("");
        if !self.cwds.is_empty() && !self.cwds.iter().any(|wanted| wanted == cwd) {
            return false;
        }
        if self.words.is_empty() {
            return true;
        }
        let fields = [
            call.model.as_deref(),
            call.requested_model.as_deref(),
            call.provider.as_deref(),
            call.account.as_deref(),
            call.purpose.as_deref(),
            Some(entry.agent.as_str()),
            Some(call.session_id.as_str()),
            entry.cwd.as_deref(),
        ]
        .map(|field| field.map(str::to_lowercase));
        self.words.iter().all(|word| {
            fields
                .iter()
                .flatten()
                .any(|field| field.contains(word.as_str()))
        })
    }
}

/// The calendar date and time, as `YYYY-MM-DD HH:MM`, of `at_ms` at a UTC
/// offset in seconds (east is positive).
pub fn civil_date_time(at_ms: i64, utc_offset_seconds: i32) -> String {
    let local_ms = at_ms.saturating_add(i64::from(utc_offset_seconds) * 1000);
    let minutes = local_ms.rem_euclid(MILLISECONDS_PER_DAY) / 60_000;
    format!(
        "{} {:02}:{:02}",
        civil_date(at_ms, utc_offset_seconds),
        minutes / 60,
        minutes % 60
    )
}

/// The calendar date, as `YYYY-MM-DD`, of `at_ms` at a UTC offset.
pub(crate) fn civil_date(at_ms: i64, utc_offset_seconds: i32) -> String {
    let local_ms = at_ms.saturating_add(i64::from(utc_offset_seconds) * 1000);
    let days = local_ms.div_euclid(MILLISECONDS_PER_DAY);
    // Days since 1970-01-01 to a proleptic Gregorian date, counting in
    // 400-year eras that start on March 1st so leap days end each year.
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

pub mod messages;
mod overview;
pub mod sessions;
pub use overview::{CalendarOffset, Overview, OverviewQuery};
