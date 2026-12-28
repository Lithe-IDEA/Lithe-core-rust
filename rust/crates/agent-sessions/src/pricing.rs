//! Model prices from a models.dev table, and what a call would cost at them.
//!
//! Agents that run on a subscription do not bill per call, so the cost here
//! is what the same tokens would cost at the provider's API prices. The table
//! is models.dev's `api.json`: providers by ID, each with models by ID, each
//! with a `cost` in US dollars per million tokens.
//!
//! The user may also set a price for a model of one agent, which applies to
//! that agent's calls before the table's ([`PriceTable::set_overrides`]).

use std::collections::HashMap;

use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::Tokens;

/// Largest price table accepted, in bytes.
pub const MAX_PRICE_TABLE_BYTES: usize = 32 * 1024 * 1024;

/// The prompt size above which models.dev's `context_over_200k` prices apply.
const CONTEXT_OVER_200K_TOKENS: u64 = 200_000;

/// First-party provider IDs in models.dev whose direct model listings are
/// preferred when a call has no provider and resellers list different prices.
const DIRECT_PROVIDERS: &[&str] = &[
    "anthropic",
    "openai",
    "google",
    "deepseek",
    "xai",
    "mistral",
    "moonshotai",
    "zhipuai",
    "minimax",
    "alibaba",
    "cohere",
    "perplexity",
    "groq",
    "fireworks-ai",
    "togetherai",
];

/// Reasoning effort suffixes that some callers append to a model ID.
const EFFORT_SUFFIXES: &[&str] = &[
    "-xhigh", "-medium", "-minimal", "-high", "-low", "-max", "-none",
];

/// Prices of one model in one context range, in US dollars per million tokens.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rates {
    /// Uncached input.
    pub input: f64,
    /// Output, reasoning included unless `reasoning` is set.
    pub output: f64,
    /// Reasoning output, when priced apart from other output.
    pub reasoning: Option<f64>,
    /// Input read from the prompt cache.
    pub cache_read: Option<f64>,
    /// Input written to the prompt cache.
    pub cache_write: Option<f64>,
}

/// Prices that apply when a prompt is larger than `above_prompt_tokens`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Tier {
    /// Prompt tokens (input, cache reads and cache writes) the prompt must exceed.
    pub above_prompt_tokens: u64,
    /// The prices.
    pub rates: Rates,
}

/// Prices of one model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Price {
    /// Prices of prompts no larger than the first tier.
    pub base: Rates,
    /// Prices of larger prompts, by ascending `above_prompt_tokens`.
    pub tiers: Vec<Tier>,
}

impl Price {
    /// The prices of a prompt of `prompt_tokens`: those of the largest tier it
    /// exceeds, or the base prices.
    pub fn rates_for(&self, prompt_tokens: u64) -> &Rates {
        self.tiers
            .iter()
            .rev()
            .find(|tier| prompt_tokens > tier.above_prompt_tokens)
            .map_or(&self.base, |tier| &tier.rates)
    }
}

/// What a call would cost at API prices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CallCost {
    /// The cost in US dollars.
    pub usd: f64,
    /// Whether a count was priced at a substitute: cache tokens without a
    /// cache price are priced as input, and one-hour cache writes at the
    /// table's single cache-write price.
    pub approximate: bool,
}

/// Pointer to a model entry inside [`PriceTable::prices`].
#[derive(Debug, Clone)]
struct PriceRef {
    provider: String,
    model: String,
}

/// Prices by provider and model, and the prices the user set by agent and
/// model.
#[derive(Debug, Clone, Default)]
pub struct PriceTable {
    prices: HashMap<String, HashMap<String, Price>>,
    /// Per-provider lookup by lower-cased bare model ID (without routing prefix).
    provider_bare: HashMap<String, HashMap<String, String>>,
    /// Per-provider lookup by bare model ID with `.` normalized to `-`.
    provider_dashed: HashMap<String, HashMap<String, String>>,
    /// For a model without a known provider: the entry whose price to use,
    /// or `None` when no first-party maker is listed and providers disagree.
    by_model: HashMap<String, Option<PriceRef>>,
    /// Same as `by_model`, keyed by bare model ID with `.` normalized to `-`.
    by_dashed: HashMap<String, Option<PriceRef>>,
    /// The prices the user set, by agent record key, then model name as calls
    /// are counted under it. They apply whatever provider served the call.
    overrides: HashMap<String, HashMap<String, Price>>,
}

impl PriceTable {
    /// Reads models.dev's `api.json`. Models without a valid input and output
    /// price are left out, and so are tiers of a kind other than context size.
    pub fn from_models_dev(json: &[u8]) -> Result<Self, CoreError> {
        if json.len() > MAX_PRICE_TABLE_BYTES {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "The model price table is too large",
            ));
        }
        let root: Value = serde_json::from_slice(json).map_err(|_| {
            CoreError::new(
                ErrorCode::ParseFailed,
                "The model price table is not valid JSON",
            )
        })?;
        let Some(providers) = root.as_object() else {
            return Err(CoreError::new(
                ErrorCode::ParseFailed,
                "The model price table is not a map of providers",
            ));
        };
        let mut table = PriceTable::default();
        let mut canonicals: HashMap<(String, String), String> = HashMap::new();
        for (provider_id, provider) in providers {
            let Some(models) = provider.get("models").and_then(Value::as_object) else {
                continue;
            };
            let mut prices = HashMap::new();
            for (model_id, model) in models {
                if let Some(price) = model.get("cost").and_then(price) {
                    prices.insert(model_id.clone(), price);
                    if let Some(canonical) = model
                        .get("canonical_model_id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        canonicals.insert(
                            (provider_id.clone(), model_id.clone()),
                            canonical.to_string(),
                        );
                    }
                }
            }
            if !prices.is_empty() {
                table.prices.insert(provider_id.clone(), prices);
            }
        }
        table.index_models(&canonicals);
        Ok(table)
    }

    /// The price of `model` from `provider`. Without a provider, prefers the
    /// model's first-party maker when listed, or uses the shared price when
    /// every provider that lists it charges the same; otherwise the call
    /// cannot be priced. Also normalizes routing prefixes, `:tag`/`(variant)`
    /// or reasoning-effort suffixes, and `.`/`-` version separators when an
    /// exact match is absent.
    pub fn lookup(&self, provider: Option<&str>, model: &str) -> Option<&Price> {
        if model.trim().is_empty() {
            return None;
        }
        match provider {
            Some(provider) => self.lookup_in_provider(provider, model),
            None => self.lookup_global(model),
        }
    }

    /// The price of `model` for a call of `agent`: the one the user set for
    /// the agent's model, otherwise [`lookup`](Self::lookup). When `provider`
    /// is not a provider in this table (for example a local proxy or tool
    /// identifier), falls back to looking up the model without a provider.
    pub fn lookup_for(&self, agent: &str, provider: Option<&str>, model: &str) -> Option<&Price> {
        self.overrides
            .get(agent)
            .and_then(|models| models.get(model))
            .or_else(|| self.lookup(provider, model))
            .or_else(|| {
                let p = provider?;
                if self.prices.contains_key(p) {
                    None
                } else {
                    self.lookup(None, model)
                }
            })
    }

    /// Replaces the prices the user set, by agent record key and model.
    pub fn set_overrides(&mut self, overrides: HashMap<String, HashMap<String, Price>>) {
        self.overrides = overrides;
    }

    /// Whether the user set any price.
    pub fn has_overrides(&self) -> bool {
        self.overrides.values().any(|models| !models.is_empty())
    }

    /// Models with a price in the table, counted once per provider; prices
    /// the user set are not counted.
    pub fn len(&self) -> usize {
        self.prices.values().map(HashMap::len).sum()
    }

    /// Whether the table has no prices; prices the user set are not counted.
    pub fn is_empty(&self) -> bool {
        self.prices.is_empty()
    }

    fn lookup_in_provider(&self, provider: &str, model: &str) -> Option<&Price> {
        let models = self.prices.get(provider)?;
        if let Some(price) = models.get(model) {
            return Some(price);
        }
        let bare_map = self.provider_bare.get(provider);
        let dashed_map = self.provider_dashed.get(provider);
        for candidate in normalized_candidates(model) {
            if let Some(key) = bare_map.and_then(|m| m.get(&candidate)) {
                if let Some(price) = models.get(key) {
                    return Some(price);
                }
            }
            let dashed = candidate.replace('.', "-");
            if let Some(key) = dashed_map.and_then(|m| m.get(&dashed)) {
                if let Some(price) = models.get(key) {
                    return Some(price);
                }
            }
        }
        None
    }

    fn lookup_global(&self, model: &str) -> Option<&Price> {
        for candidate in normalized_candidates(model) {
            if let Some(Some(entry)) = self.by_model.get(&candidate) {
                if let Some(price) = self
                    .prices
                    .get(&entry.provider)
                    .and_then(|m| m.get(&entry.model))
                {
                    return Some(price);
                }
            }
        }
        for candidate in normalized_candidates(model) {
            let dashed = candidate.replace('.', "-");
            if let Some(Some(entry)) = self.by_dashed.get(&dashed) {
                if let Some(price) = self
                    .prices
                    .get(&entry.provider)
                    .and_then(|m| m.get(&entry.model))
                {
                    return Some(price);
                }
            }
        }
        None
    }

    fn index_models(&mut self, canonicals: &HashMap<(String, String), String>) {
        let mut providers: Vec<String> = self.prices.keys().cloned().collect();
        providers.sort();

        // Collect candidates in deterministic (provider, model) order so
        // tie-breaking and resolution never depend on HashMap iteration order.
        let mut bare_candidates: HashMap<String, Vec<(bool, String, String)>> = HashMap::new();
        let mut dashed_candidates: HashMap<String, Vec<(bool, String, String)>> = HashMap::new();

        for provider in &providers {
            let mut models: Vec<String> = self.prices[provider].keys().cloned().collect();
            models.sort();
            let mut p_bare = HashMap::new();
            let mut p_dashed = HashMap::new();
            for model in &models {
                let bare = bare_id(model);
                if bare.is_empty() {
                    continue;
                }
                p_bare.entry(bare.clone()).or_insert_with(|| model.clone());
                p_dashed
                    .entry(bare.replace('.', "-"))
                    .or_insert_with(|| model.clone());

                let canonical = canonicals.get(&(provider.clone(), model.clone()));
                let canon_maker = canonical
                    .and_then(|c| c.split_once('/'))
                    .map(|(maker, _)| maker.to_ascii_lowercase());
                let is_maker = canon_maker.as_deref() == Some(provider.as_str())
                    || (DIRECT_PROVIDERS.contains(&provider.as_str()) && !model.contains('/'));

                let mut keys = vec![bare];
                if let Some(canonical) = canonical {
                    let cb = bare_id(canonical);
                    if !cb.is_empty() && !keys.contains(&cb) {
                        keys.push(cb);
                    }
                }
                for key in keys {
                    let dashed = key.replace('.', "-");
                    bare_candidates.entry(key).or_default().push((
                        is_maker,
                        provider.clone(),
                        model.clone(),
                    ));
                    dashed_candidates.entry(dashed).or_default().push((
                        is_maker,
                        provider.clone(),
                        model.clone(),
                    ));
                }
            }
            self.provider_bare.insert(provider.clone(), p_bare);
            self.provider_dashed.insert(provider.clone(), p_dashed);
        }

        self.by_model = bare_candidates
            .into_iter()
            .map(|(key, cands)| (key, self.resolve_candidates(&cands)))
            .collect();
        self.by_dashed = dashed_candidates
            .into_iter()
            .map(|(key, cands)| (key, self.resolve_candidates(&cands)))
            .collect();
    }

    fn resolve_candidates(&self, candidates: &[(bool, String, String)]) -> Option<PriceRef> {
        // 1. Prefer first-party makers when listed.
        let mut maker_ref: Option<&(bool, String, String)> = None;
        for cand in candidates.iter().filter(|c| c.0) {
            match maker_ref {
                None => maker_ref = Some(cand),
                Some(first) => {
                    if self.prices[&first.1][&first.2] != self.prices[&cand.1][&cand.2] {
                        // Multiple first-party makers disagree; keep the first
                        // only if its provider ID matches the exact direct
                        // listing, otherwise fall through to strict check.
                        if first.2.contains('/') && !cand.2.contains('/') {
                            maker_ref = Some(cand);
                        }
                    }
                }
            }
        }
        if let Some((_, provider, model)) = maker_ref {
            return Some(PriceRef {
                provider: provider.clone(),
                model: model.clone(),
            });
        }

        // 2. Without a first-party maker, only price when all providers agree.
        let (_, first_provider, first_model) = candidates.first()?;
        let first_price = &self.prices[first_provider][first_model];
        if candidates
            .iter()
            .skip(1)
            .all(|(_, p, m)| &self.prices[p][m] == first_price)
        {
            Some(PriceRef {
                provider: first_provider.clone(),
                model: first_model.clone(),
            })
        } else {
            None
        }
    }
}

fn bare_id(model: &str) -> String {
    let trimmed = model.trim();
    let tail = trimmed.rsplit('/').next().unwrap_or(trimmed);
    tail.to_ascii_lowercase()
}

fn strip_effort(model: &str) -> Option<&str> {
    for suffix in EFFORT_SUFFIXES {
        if let Some(stripped) = model.strip_suffix(suffix) {
            if !stripped.is_empty() {
                return Some(stripped);
            }
        }
    }
    None
}

fn normalized_candidates(model: &str) -> Vec<String> {
    let bare = bare_id(model);
    if bare.is_empty() {
        return Vec::new();
    }
    let mut out = vec![bare.clone()];
    for delim in ['(', ':'] {
        if let Some((head, _)) = bare.split_once(delim) {
            if !head.is_empty() && !out.iter().any(|s| s == head) {
                out.push(head.to_string());
            }
        }
    }
    if let Some(stripped) = strip_effort(&bare) {
        if !out.iter().any(|s| s == stripped) {
            out.push(stripped.to_string());
        }
    }
    out
}

/// What a call would cost, or `None` without its input or output count.
pub fn call_cost(price: &Price, tokens: &Tokens) -> Option<CallCost> {
    let input = tokens.input?;
    let output = tokens.output?;
    let cache_read = tokens.cache_read.unwrap_or(0);
    let write_5m = tokens.cache_write_5m.unwrap_or(0);
    let write_1h = tokens.cache_write_1h.unwrap_or(0);
    let prompt = input
        .saturating_add(cache_read)
        .saturating_add(write_5m)
        .saturating_add(write_1h);
    let rates = price.rates_for(prompt);
    let mut approximate = false;
    let mut substitute = |count: u64, rate: Option<f64>, exact: bool| -> f64 {
        if count == 0 {
            return 0.0;
        }
        match rate {
            Some(rate) => {
                approximate |= !exact;
                count as f64 * rate
            }
            None => {
                approximate = true;
                count as f64 * rates.input
            }
        }
    };
    let mut micro_usd = input as f64 * rates.input;
    micro_usd += match (tokens.reasoning, rates.reasoning) {
        (Some(reasoning), Some(rate)) => {
            output.saturating_sub(reasoning) as f64 * rates.output + reasoning as f64 * rate
        }
        _ => output as f64 * rates.output,
    };
    micro_usd += substitute(cache_read, rates.cache_read, true);
    micro_usd += substitute(write_5m, rates.cache_write, true);
    micro_usd += substitute(write_1h, rates.cache_write, false);
    Some(CallCost {
        usd: micro_usd / 1_000_000.0,
        approximate,
    })
}

fn price(cost: &Value) -> Option<Price> {
    let base = rates(cost)?;
    let mut tiers = Vec::new();
    if let Some(rates) = cost.get("context_over_200k").and_then(rates) {
        tiers.push(Tier {
            above_prompt_tokens: CONTEXT_OVER_200K_TOKENS,
            rates,
        });
    }
    for tier in cost
        .get("tiers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(kind) = tier.get("tier") else {
            continue;
        };
        if kind.get("type").and_then(Value::as_str) != Some("context") {
            continue;
        }
        let (Some(size), Some(rates)) = (kind.get("size").and_then(Value::as_u64), rates(tier))
        else {
            continue;
        };
        tiers.push(Tier {
            above_prompt_tokens: size,
            rates,
        });
    }
    tiers.sort_by_key(|tier| tier.above_prompt_tokens);
    tiers.dedup_by_key(|tier| tier.above_prompt_tokens);
    Some(Price { base, tiers })
}

fn rates(cost: &Value) -> Option<Rates> {
    Some(Rates {
        input: rate(cost, "input")?,
        output: rate(cost, "output")?,
        reasoning: rate(cost, "reasoning"),
        cache_read: rate(cost, "cache_read"),
        cache_write: rate(cost, "cache_write"),
    })
}

fn rate(cost: &Value, field: &str) -> Option<f64> {
    cost.get(field)
        .and_then(Value::as_f64)
        .filter(|rate| rate.is_finite() && *rate >= 0.0)
}
