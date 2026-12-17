//! Daily usage shared by the overview totals, breakdown and chart.
//! Each finished local day contains only observed combinations of model,
//! provider, account, purpose and outcome.
//! Its counts and speed block bounds can be read without loading the speed samples.

use super::*;
use crate::store::{sql_error, CallFilter, SessionStore};
use lithe_protocol::{cancellation, CoreError, ErrorCode};
use rusqlite::{params, OptionalExtension};
use std::rc::Rc;

/// One change in the calendar's UTC offset.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CalendarOffset {
    /// First instant using the new offset.
    pub at_ms: i64,
    /// Seconds east of UTC.
    pub seconds: i32,
}

/// What the host asks of an overview read: its local calendar, and whether
/// the models are also ranked by speed.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OverviewQuery {
    /// Midnight starting the still-changing day.
    pub today_ms: i64,
    /// Offset before the first change.
    pub initial_offset: i32,
    /// Subsequent changes in chronological order.
    #[serde(default)]
    pub offsets: Vec<CalendarOffset>,
    /// Whether [`Overview::speeds`] ranks the models by median output speed.
    #[serde(default)]
    pub speeds: bool,
}

impl OverviewQuery {
    /// Checks bounds before using the supplied calendar in date arithmetic.
    pub fn valid(&self) -> bool {
        let valid_offset = |v: i32| (-86399..=86399).contains(&v);
        self.offsets.len() <= 4096
            && valid_offset(self.initial_offset)
            && self.offsets.iter().all(|o| valid_offset(o.seconds))
            && self.offsets.windows(2).all(|w| w[0].at_ms < w[1].at_ms)
    }

    /// The local day that holds `at`: its first instant, the first instant
    /// of the next day and its date.
    pub(crate) fn day(&self, at: i64) -> (i64, i64, String) {
        let index = self.offsets.partition_point(|o| o.at_ms <= at);
        let offset = |i: usize| {
            if i == 0 {
                self.initial_offset
            } else {
                self.offsets[i - 1].seconds
            }
        };
        let date = civil_date(at, offset(index));
        let midnight = |ms: i64, seconds: i32| {
            let shift = i64::from(seconds) * 1000;
            ms.saturating_sub(
                (ms.rem_euclid(MILLISECONDS_PER_DAY) + shift).rem_euclid(MILLISECONDS_PER_DAY),
            )
        };
        let mut start = midnight(at, offset(index));
        for i in (1..=index).rev() {
            let transition = self.offsets[i - 1].at_ms;
            if start > transition {
                break;
            }
            let previous = transition.saturating_sub(1);
            if civil_date(previous, offset(i - 1)) != date {
                start = transition;
                break;
            }
            start = midnight(previous, offset(i - 1));
        }
        let mut end = midnight(at, offset(index)).saturating_add(MILLISECONDS_PER_DAY);
        for change in &self.offsets[index..] {
            if end < change.at_ms {
                break;
            }
            if civil_date(change.at_ms, change.seconds) != date {
                end = change.at_ms;
                break;
            }
            end = midnight(change.at_ms, change.seconds).saturating_add(MILLISECONDS_PER_DAY);
        }
        (start, end, date)
    }
}

/// Three projections of the same filtered records, from one database snapshot.
#[derive(Default, Serialize)]
pub struct Overview {
    /// Period totals (empty when there are no matching calls).
    pub summaries: Vec<Summary>,
    /// Breakdown by the selected dimension.
    pub groups: Vec<Summary>,
    /// Sparse hour or local day buckets, split by that dimension.
    pub series: Vec<Summary>,
    /// Median output speed ranking for the same calls, empty unless
    /// [`OverviewQuery::speeds`] is enabled.
    pub speeds: Vec<SpeedRank>,
    /// Cache fallback reason for the runtime log; never included in the command response.
    #[serde(skip)]
    pub cache_warning: Option<String>,
}

/// The labels a day's calls are summed apart by: every dimension a filter or
/// split of an overview can name, so a finished day serves them all.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct CellKey {
    agent: String,
    model: Option<String>,
    provider: Option<String>,
    failed: bool,
    account: Option<String>,
    purpose: Option<String>,
    cancelled: bool,
}

impl CellKey {
    fn of(entry: &CallEntry) -> Self {
        Self {
            agent: entry.agent.clone(),
            model: model_name(&entry.call).map(str::to_owned),
            provider: entry.call.provider.clone(),
            failed: entry.call.error_category.is_some(),
            account: entry.call.account.clone(),
            purpose: entry.call.purpose.clone(),
            cancelled: entry.call.cancelled,
        }
    }

    fn keeps(&self, selector: &CallSelector) -> bool {
        selector.keeps_labels(
            self.model.as_deref(),
            self.provider.as_deref(),
            self.account.as_deref(),
            self.purpose.as_deref(),
            self.failed,
            self.cancelled,
        )
    }

    fn group(&self, by: GroupBy) -> GroupKey {
        match by {
            GroupBy::Agent => GroupKey::Agent {
                agent: self.agent.clone(),
            },
            GroupBy::Model => GroupKey::Model {
                model: self.model.clone(),
            },
            GroupBy::Provider => GroupKey::Provider {
                provider: self.provider.clone(),
            },
            GroupBy::ModelProvider => GroupKey::ModelProvider {
                model: self.model.clone(),
                provider: self.provider.clone(),
            },
            GroupBy::Account => GroupKey::Account {
                account: self.account.clone(),
            },
            GroupBy::Purpose => GroupKey::Purpose {
                purpose: self.purpose.clone(),
            },
            _ => unreachable!("validated overview split"),
        }
    }
}

const SPEEDS_PER_BLOCK: usize = 32;

/// Bounds let the median read just blocks that can contain a middle value.
#[derive(Clone, Serialize, Deserialize)]
struct Block {
    low: f64,
    high: f64,
    count: usize,
    offset: usize,
}

#[derive(Serialize, Deserialize)]
struct Cell {
    key: CellKey,
    counts: Accumulator,
    blocks: Vec<Block>,
}

#[derive(Clone)]
enum Samples {
    Stored(i64),
    Fresh(Rc<[u8]>),
}

// Only invalid cached bytes trigger an exact retry. SQLite read and cancellation errors propagate.
enum ReadFailure {
    Query(CoreError),
    Damaged(i64),
}

impl From<CoreError> for ReadFailure {
    fn from(error: CoreError) -> Self {
        Self::Query(error)
    }
}

impl Samples {
    fn invalid(&self) -> ReadFailure {
        match self {
            Self::Stored(id) => ReadFailure::Damaged(*id),
            Self::Fresh(_) => ReadFailure::Query(cache_error()),
        }
    }

    fn read(&self, store: &SessionStore, block: &Block) -> Result<Vec<u8>, ReadFailure> {
        let size = block.count * 8;
        match self {
            Self::Stored(id) => {
                let blob = store
                    .connection
                    .blob_open(
                        rusqlite::DatabaseName::Main,
                        "usage_days",
                        "samples",
                        *id,
                        true,
                    )
                    .map_err(db_error)?;
                let mut bytes = vec![0; size];
                blob.read_at_exact(&mut bytes, block.offset)
                    .map_err(db_error)?;
                Ok(bytes)
            }
            Self::Fresh(bytes) => Ok(bytes[block.offset..block.offset + size].to_vec()),
        }
    }
}

struct Group {
    counts: Accumulator,
    blocks: Vec<(Block, Samples)>,
}

#[derive(Default)]
struct Projection {
    groups: BTreeMap<(GroupKey, Option<GroupKey>), Group>,
}

impl Projection {
    fn add(&mut self, key: GroupKey, split: Option<GroupKey>, cell: &Cell, samples: &Samples) {
        use std::collections::btree_map::Entry;
        let blocks = match self.groups.entry((key.clone(), split.clone())) {
            Entry::Occupied(mut entry) => {
                entry.get_mut().counts.merge_counts(&cell.counts);
                &mut entry.into_mut().blocks
            }
            Entry::Vacant(entry) => {
                let mut counts = cell.counts.clone();
                counts.summary.key = key;
                counts.summary.split = split;
                &mut entry
                    .insert(Group {
                        counts,
                        blocks: Vec::new(),
                    })
                    .blocks
            }
        };
        blocks.extend(cell.blocks.iter().map(|b| (b.clone(), samples.clone())));
    }

    fn finish(self, store: &SessionStore) -> Result<Vec<Summary>, ReadFailure> {
        self.groups
            .into_values()
            .map(|Group { mut counts, blocks }| {
                if !blocks.is_empty() {
                    let n = blocks.iter().try_fold(0usize, |n, (block, source)| {
                        n.checked_add(block.count).ok_or_else(|| source.invalid())
                    })?;
                    counts.summary.speed = Some(SpeedSummary {
                        calls: n as u64,
                        median_tokens_per_second: block_median(store, &blocks, n)?,
                        lower_bound: counts.lower_bound,
                    });
                }
                Ok(counts.finish())
            })
            .collect()
    }
}

fn block_median(
    store: &SessionStore,
    blocks: &[(Block, Samples)],
    n: usize,
) -> Result<f64, ReadFailure> {
    let invalid = || {
        blocks
            .iter()
            .find_map(|(_, source)| match source {
                Samples::Stored(id) => Some(ReadFailure::Damaged(*id)),
                Samples::Fresh(_) => None,
            })
            .unwrap_or_else(|| ReadFailure::Query(cache_error()))
    };
    let bound = |upper: bool, rank: usize| {
        let mut ends: Vec<_> = blocks
            .iter()
            .map(|(b, _)| (if upper { b.high } else { b.low }, b.count))
            .collect();
        ends.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut remaining = rank;
        for (value, count) in ends {
            if remaining < count {
                return Ok(value);
            }
            remaining -= count;
        }
        Err(invalid())
    };
    let last = n.checked_sub(1).ok_or_else(invalid)?;
    let low = bound(false, last / 2)?;
    let high = bound(true, n / 2)?;
    if low == high {
        return Ok(low);
    }
    let mut below = 0;
    let mut middle = Vec::new();
    for (block, source) in blocks {
        cancellation::check()?;
        if block.high < low {
            below += block.count;
        } else if block.low <= high {
            let bytes = source.read(store, block)?;
            // Metadata for a stored block was checked against the blob length before use.
            // Verify the values we actually read before trusting their ranks.
            let values = bytes.as_chunks::<8>().0;
            if values.first().map(|v| f64::from_le_bytes(*v)) != Some(block.low)
                || values.last().map(|v| f64::from_le_bytes(*v)) != Some(block.high)
            {
                return Err(source.invalid());
            }
            for value in values {
                let speed = f64::from_le_bytes(*value);
                if !(block.low..=block.high).contains(&speed) {
                    return Err(source.invalid());
                }
                if speed < low {
                    below += 1;
                } else if speed <= high {
                    middle.push(speed);
                }
            }
        }
    }
    middle.sort_unstable_by(f64::total_cmp);
    let at = |rank: usize| {
        rank.checked_sub(below)
            .and_then(|i| middle.get(i))
            .ok_or_else(invalid)
    };
    Ok((at(last / 2)? + at(n / 2)?) / 2.0)
}

/// The speed ranking of per-model summaries: those with a median speed.
fn speed_ranks(models: Vec<Summary>) -> Vec<SpeedRank> {
    let mut ranks: Vec<SpeedRank> = models
        .into_iter()
        .filter_map(|summary| {
            let (GroupKey::Model { model: Some(model) }, Some(speed)) =
                (summary.key, summary.speed)
            else {
                return None;
            };
            Some(SpeedRank {
                model,
                calls: speed.calls,
                median_tokens_per_second: speed.median_tokens_per_second,
                lower_bound: speed.lower_bound,
            })
        })
        .collect();
    sort_ranks(&mut ranks);
    ranks
}

fn db_error(e: rusqlite::Error) -> CoreError {
    sql_error("Could not read or update daily agent usage", e)
}

fn cache_error() -> CoreError {
    CoreError::new(ErrorCode::ParseFailed, "Invalid daily agent usage data.")
}

fn pack(groups: BTreeMap<CellKey, Accumulator>) -> (Vec<Cell>, Vec<u8>) {
    let mut bytes = Vec::new();
    let cells = groups
        .into_iter()
        .map(|(key, mut counts)| {
            let mut speeds = std::mem::take(&mut counts.speeds);
            speeds.sort_unstable_by(f64::total_cmp);
            let mut blocks = Vec::new();
            for part in speeds.chunks(SPEEDS_PER_BLOCK) {
                blocks.push(Block {
                    low: part[0],
                    high: part[part.len() - 1],
                    count: part.len(),
                    offset: bytes.len(),
                });
                for speed in part {
                    bytes.extend_from_slice(&speed.to_le_bytes());
                }
            }
            Cell {
                key,
                counts,
                blocks,
            }
        })
        .collect();
    (cells, bytes)
}

struct Period<'a> {
    filter: &'a CallFilter,
    calendar: &'a OverviewQuery,
    prices: Option<&'a PriceTable>,
}

impl Period<'_> {
    // Only the rates used by this day's models matter. Updating an unrelated
    // model in the price catalog, or a price the user set for another agent
    // or model, keeps every statistic of this day reusable.
    //
    // Gateway marks change which provider and model a call is read as, so a
    // day built under other marks is rebuilt. Without marks the saved key is
    // the bare price list.
    fn day_prices(
        &self,
        gateways: &std::collections::BTreeSet<String>,
        cells: &[Cell],
    ) -> Result<Vec<u8>, CoreError> {
        let used = self.prices.map(|table| {
            cells
                .iter()
                .filter_map(|cell| {
                    Some((
                        cell.key.agent.as_str(),
                        cell.key.model.as_deref()?,
                        cell.key.provider.as_deref(),
                    ))
                })
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .map(|(agent, model, provider)| {
                    (
                        agent,
                        model,
                        provider,
                        table.lookup_for(agent, provider, model),
                    )
                })
                .collect::<Vec<_>>()
        });
        if gateways.is_empty() {
            serde_json::to_vec(&used)
        } else {
            serde_json::to_vec(&serde_json::json!({ "gateways": gateways, "prices": used }))
        }
        .map_err(|_| cache_error())
    }

    fn prices_match(&self, gateways: &std::collections::BTreeSet<String>, saved: &[u8]) -> bool {
        if gateways.is_empty() {
            return self.bare_prices_match(saved);
        }
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Keyed {
            gateways: std::collections::BTreeSet<String>,
            prices: serde_json::Value,
        }
        serde_json::from_slice::<Keyed>(saved).is_ok_and(|keyed| {
            &keyed.gateways == gateways
                && serde_json::to_vec(&keyed.prices)
                    .is_ok_and(|prices| self.bare_prices_match(&prices))
        })
    }

    fn bare_prices_match(&self, saved: &[u8]) -> bool {
        let Some(table) = self.prices else {
            return saved == b"null";
        };
        type ModelPrice = (
            String,
            String,
            Option<String>,
            Option<crate::pricing::Price>,
        );
        let Ok(Some(rows)) = serde_json::from_slice::<Option<Vec<ModelPrice>>>(saved) else {
            return false;
        };

        rows.iter().all(|(agent, model, provider, price)| {
            table.lookup_for(agent, provider.as_deref(), model) == price.as_ref()
        })
    }

    fn visit_days<E: From<CoreError>>(
        &self,
        store: &SessionStore,
        mut visit: impl FnMut(&str, i64, i64, String, bool) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut next = store.connection.prepare_cached(
            "SELECT started_at_ms FROM selected_calls WHERE agent = ?1 AND started_at_ms >= ?2 AND started_at_ms <= ?3 ORDER BY started_at_ms LIMIT 1"
        ).map_err(db_error)?;
        let all_agents;
        let agents = if self.filter.agents.is_empty() {
            let mut query = store
                .connection
                .prepare_cached("SELECT DISTINCT agent FROM selected_calls")
                .map_err(db_error)?;
            all_agents = query
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(db_error)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(db_error)?;
            &all_agents
        } else {
            &self.filter.agents
        };
        // Gateway history depends on other agents' presence and grants. Its
        // totals cannot be reused from an agent-only cache. Probe the session
        // ID index once per snapshot, keeping native days on the fast path.
        let mut sources = store
            .connection
            .prepare_cached(
                "SELECT DISTINCT f.agent FROM sessions s JOIN files f ON f.id = s.file_id
             WHERE s.session_id GLOB 'gateway:?*:?*'",
            )
            .map_err(db_error)?;
        let history = sources
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(db_error)?
            .collect::<rusqlite::Result<std::collections::BTreeSet<_>>>()
            .map_err(db_error)?;
        for agent in agents.iter().collect::<std::collections::BTreeSet<_>>() {
            let cacheable = !history.contains(agent);
            let mut from = self.filter.since_ms.unwrap_or(i64::MIN);
            let last = match self.filter.until_ms {
                Some(ms) => match ms.checked_sub(1) {
                    Some(ms) => ms,
                    None => continue,
                },
                None => i64::MAX,
            };
            while from <= last {
                cancellation::check()?;
                let at: Option<i64> = next
                    .query_row(params![agent, from, last], |r| r.get(0))
                    .optional()
                    .map_err(db_error)?;
                let Some(at) = at else {
                    break;
                };
                let (start, end, date) = self.calendar.day(at);
                let complete = start >= self.filter.since_ms.unwrap_or(i64::MIN)
                    && end <= self.filter.until_ms.unwrap_or(i64::MAX)
                    && end <= self.calendar.today_ms
                    && end > at;
                visit(agent, start, end, date, complete && cacheable)?;
                if end <= at || end == i64::MAX {
                    break;
                }
                from = end;
            }
        }
        Ok(())
    }

    fn warm(&self, store: &SessionStore) -> Result<Option<String>, CoreError> {
        let mut warning = None;
        self.visit_days::<CoreError>(store, |agent, start, end, _, complete| {
            if complete && warning.is_none() {
                warning = self.warm_day(store, agent, start, end, false)?;
            }
            Ok(())
        })?;
        Ok(warning)
    }

    fn warm_day(
        &self,
        store: &SessionStore,
        agent: &str,
        start: i64,
        end: i64,
        repair: bool,
    ) -> Result<Option<String>, CoreError> {
        let tx = store.connection.unchecked_transaction().map_err(db_error)?;
        let saved: Option<Vec<u8>> = tx
            .query_row(
                "SELECT CAST(prices AS BLOB) FROM usage_days WHERE agent=?1 AND start_ms=?2 AND end_ms=?3",
                params![agent, start, end],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        if !repair && saved.is_some_and(|saved| self.prices_match(&store.gateways, &saved)) {
            return Ok(None);
        }
        let filter = CallFilter {
            agents: vec![agent.to_owned()],
            since_ms: Some(start),
            until_ms: Some(end),
            session_id: None,
            session_ids: Vec::new(),
        };
        let mut cells = BTreeMap::new();
        store.for_each_call(&filter, |entry| {
            cells
                .entry(CellKey::of(&entry))
                .or_insert_with(|| Accumulator::new(GroupKey::All, None, self.prices))
                .add(&entry, self.prices, true);
            Ok(())
        })?;
        // A sync can remove the last copy between discovering a day and opening
        // its snapshot. In particular, never recreate a forgotten agent's cache row.
        if cells.is_empty() {
            return Ok(None);
        }
        let (cells, bytes) = pack(cells);
        let data = serde_json::to_vec(&cells).map_err(|_| cache_error())?;

        // Build under a read snapshot. If a sync has taken the writer or changed
        // that snapshot, skip publishing. The final read still has its exact path.
        let prices = self.day_prices(&store.gateways, &cells)?;
        let publish = || -> rusqlite::Result<()> {
            tx.execute(
                "DELETE FROM usage_days WHERE agent=?1 AND start_ms < ?3 AND end_ms > ?2",
                params![agent, start, end],
            )?;
            tx.execute(
                "INSERT INTO usage_days(agent,start_ms,end_ms,prices,counts,samples)
                VALUES(?1,?2,?3,?4,?5,?6)",
                params![agent, start, end, prices, data, bytes],
            )?;
            tx.commit()
        };
        if let Err(error) = publish() {
            cancellation::check()?;
            if error.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted) {
                return Err(db_error(error));
            }
            // Aggregate publication diagnostics at the request boundary without logging SQL or paths.
            return Ok(Some(
                error
                    .sqlite_error_code()
                    .map_or_else(|| "writeFailed".into(), |code| format!("{code:?}")),
            ));
        }
        Ok(None)
    }
}

impl SessionStore {
    /// Reads the three overview projections. The caller supplies the readable agents,
    /// a day or hour series and a validated non-temporal split dimension.
    pub fn usage_overview(
        &self,
        filter: &CallFilter,
        selector: &CallSelector,
        prices: Option<&PriceTable>,
        series: GroupBy,
        split: GroupBy,
        calendar: &OverviewQuery,
    ) -> Result<Overview, CoreError> {
        if !calendar.valid()
            || !matches!(series, GroupBy::Day { .. } | GroupBy::Hour { .. })
            || !matches!(
                split,
                GroupBy::Model
                    | GroupBy::Agent
                    | GroupBy::Provider
                    | GroupBy::ModelProvider
                    | GroupBy::Account
                    | GroupBy::Purpose
            )
        {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Invalid usage overview grouping or calendar.",
            ));
        }
        let period = Period {
            filter,
            calendar,
            prices,
        };
        // Cached days keep no directory, so a directory filter reads the calls.
        let reusable = matches!(series, GroupBy::Day { .. })
            && selector.words.is_empty()
            && selector.cwds.is_empty()
            && filter.session_id.is_none()
            && filter.session_ids.is_empty();
        let mut warning = if reusable { period.warm(self)? } else { None };
        let snapshot = self.connection.unchecked_transaction().map_err(db_error)?;
        let mut repair: Option<(String, i64, i64)> = None;
        let mut answer = match period.read(self, selector, series, split, reusable) {
            Ok(answer) => answer,
            Err(ReadFailure::Query(error)) => return Err(error),
            Err(ReadFailure::Damaged(id)) => {
                repair = Some(
                    snapshot
                        .query_row(
                            "SELECT agent,start_ms,end_ms FROM usage_days WHERE id=?1",
                            [id],
                            |row| row.try_into(),
                        )
                        .map_err(db_error)?,
                );
                // Reuse the same snapshot so indexing cannot change an answer halfway through.
                match period.read(self, selector, series, split, false) {
                    Ok(answer) => answer,
                    Err(ReadFailure::Query(error)) => return Err(error),
                    Err(ReadFailure::Damaged(_)) => return Err(cache_error()),
                }
            }
        };
        snapshot.commit().map_err(db_error)?;
        if let Some((agent, start, end)) = repair {
            warning = period
                .warm_day(self, &agent, start, end, true)?
                .or_else(|| Some("invalidData".into()));
        }
        answer.cache_warning = warning;
        Ok(answer)
    }
}

impl Period<'_> {
    fn cached_day(
        &self,
        store: &SessionStore,
        agent: &str,
        start: i64,
        end: i64,
    ) -> Result<Option<(Vec<Cell>, Samples)>, ReadFailure> {
        let cached: Option<(i64, Vec<u8>, Vec<u8>, usize)> = store
            .connection
            .query_row(
                "SELECT id, CAST(counts AS BLOB), CAST(prices AS BLOB), length(samples)
               FROM usage_days WHERE agent=?1 AND start_ms=?2 AND end_ms=?3",
                params![agent, start, end],
                |row| row.try_into(),
            )
            .optional()
            .map_err(db_error)?;
        let Some((id, bytes, rates, length)) = cached else {
            return Ok(None);
        };
        if !self.prices_match(&store.gateways, &rates) {
            return Ok(None);
        }
        let cells: Vec<Cell> =
            serde_json::from_slice(&bytes).map_err(|_| ReadFailure::Damaged(id))?;
        // Blocks are packed consecutively across cells, with at most one chunk of speeds each.
        // Check their layout without reading the blob; warm queries fetch only median candidates.
        let mut offset = 0usize;
        for block in cells.iter().flat_map(|cell| &cell.blocks) {
            if !(1..=SPEEDS_PER_BLOCK).contains(&block.count)
                || block.low > block.high
                || block.offset != offset
            {
                return Err(ReadFailure::Damaged(id));
            }
            offset = offset
                .checked_add(block.count * 8)
                .ok_or(ReadFailure::Damaged(id))?;
        }
        if cells.is_empty() || offset != length {
            return Err(ReadFailure::Damaged(id));
        }
        Ok(Some((cells, Samples::Stored(id))))
    }

    fn read(
        &self,
        store: &SessionStore,
        selector: &CallSelector,
        series: GroupBy,
        split: GroupBy,
        reusable: bool,
    ) -> Result<Overview, ReadFailure> {
        let filter = self.filter;
        let prices = self.prices;
        let (mut totals, mut groups, mut chart) = (
            Projection::default(),
            Projection::default(),
            Projection::default(),
        );
        // Cells keep the same speeds a ranking takes, so one per model ranks them.
        let mut ranking = self.calendar.speeds.then(Projection::default);
        let mut consume = |cell: &Cell, time: &GroupKey, samples: &Samples| {
            let group = cell.key.group(split);
            totals.add(GroupKey::All, None, cell, samples);
            groups.add(group.clone(), None, cell, samples);
            chart.add(time.clone(), Some(group), cell, samples);
            if let (Some(ranking), Some(_)) = (ranking.as_mut(), &cell.key.model) {
                ranking.add(cell.key.group(GroupBy::Model), None, cell, samples);
            }
        };
        self.visit_days::<ReadFailure>(store, |agent, start, end, date, complete| {
            let day = GroupKey::Day { date };
            if reusable && complete {
                if let Some((cells, source)) = self.cached_day(store, agent, start, end)? {
                    for cell in cells.iter().filter(|cell| cell.key.keeps(selector)) {
                        consume(cell, &day, &source);
                    }
                    return Ok(());
                }
            }

            let mut part = filter.clone();
            part.agents = vec![agent.to_owned()];
            part.since_ms = Some(start.max(filter.since_ms.unwrap_or(i64::MIN)));
            if end < i64::MAX {
                part.until_ms = Some(end.min(filter.until_ms.unwrap_or(i64::MAX)));
            }
            let mut buckets = BTreeMap::<GroupKey, BTreeMap<CellKey, Accumulator>>::new();
            store.for_each_call_in_scope(&part, &filter.agents, |entry| {
                if selector.keeps(&entry) {
                    let time = match series {
                        GroupBy::Hour { .. } => group_key(series, &entry),
                        _ => day.clone(),
                    };
                    buckets
                        .entry(time)
                        .or_default()
                        .entry(CellKey::of(&entry))
                        .or_insert_with(|| Accumulator::new(GroupKey::All, None, prices))
                        .add(&entry, prices, true);
                }
                Ok(())
            })?;
            for (time, entries) in buckets {
                let (cells, bytes) = pack(entries);
                let samples = Samples::Fresh(bytes.into());
                for cell in &cells {
                    consume(cell, &time, &samples);
                }
            }
            Ok(())
        })?;
        let speeds = match ranking {
            Some(ranking) => speed_ranks(ranking.finish(store)?),
            None => Vec::new(),
        };
        Ok(Overview {
            summaries: totals.finish(store)?,
            groups: groups.finish(store)?,
            series: chart.finish(store)?,
            speeds,
            cache_warning: None,
        })
    }
}
