//! Checkpoint propagation for explicitly requested sequential analysis and
//! sparse checkpoints for live views. Neither store retains source text.

use super::{Line, State, Stop, Tokenizer};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::{Bound, Range},
    time::{Duration, Instant},
};

const SEGMENT: usize = 32;

/// One snapshot window. The caller reads these zero-based lines from a single
/// immutable text revision and gives them back to the originating snapshot.
#[derive(Clone, Debug)]
pub struct Window {
    owner: std::sync::Arc<()>,
    revision: u64,
    range: Range<usize>,
}

impl Window {
    /// Half-open line range, containing at most 32 lines.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }
}

/// Sparse lexical checkpoints for an explicit, sequential snapshot analysis.
/// A live editor must use viewport requests rather than draining this store.
pub struct Snapshot {
    worker: Tokenizer,
    count: usize,
    revision: u64,
    states: BTreeMap<usize, State>,
    dirty: BTreeSet<usize>,
}

impl Snapshot {
    /// Create a snapshot with a known line count. Empty text has one empty line.
    pub fn new(worker: Tokenizer, count: usize) -> Self {
        let states = BTreeMap::from([(0, worker.initial())]);
        Self {
            worker,
            count: count.max(1),
            revision: 0,
            states,
            dirty: BTreeSet::from([0]),
        }
    }

    /// Replace a nonempty range of old source lines with the given number of
    /// lines. The start state of the edited line is still valid. Checkpoints
    /// after the edit keep their old states until the dirty segment converges.
    pub fn edit(&mut self, old: Range<usize>, replacement_lines: usize) -> bool {
        if old.is_empty() || old.end > self.count || replacement_lines == 0 {
            return false;
        }
        let Some(count) = (self.count - old.len()).checked_add(replacement_lines) else {
            return false;
        };
        let start = *self
            .states
            .range(..=old.start)
            .next_back()
            .expect("initial state")
            .0;
        // Keep the mark at old.start, discard marks inside the edit, and move
        // whole unaffected segments without copying their lexical stacks.
        let tail = self.states.split_off(&old.end);
        drop(self.states.split_off(&(old.start + 1)));
        self.states.extend(
            tail.into_iter()
                .map(|(i, s)| (i - old.len() + replacement_lines, s)),
        );
        let tail = self.dirty.split_off(&old.end);
        drop(self.dirty.split_off(&(old.start + 1)));
        self.dirty
            .extend(tail.into_iter().map(|i| i - old.len() + replacement_lines));
        self.dirty.insert(start);
        self.count = count;
        self.revision += 1;
        true
    }

    /// Read only the next dirty segment. None means all known states converged.
    pub fn next_window(&self) -> Option<Window> {
        let first = *self.dirty.first()?;
        let next = self
            .states
            .range((Bound::Excluded(first), Bound::Unbounded))
            .next()
            .map_or(self.count, |(&i, _)| i);
        Some(Window {
            owner: self.worker.owner.clone(),
            revision: self.revision,
            range: first..next.min(first.saturating_add(SEGMENT)),
        })
    }

    /// Compute one requested batch and publish its checkpoint atomically.
    /// Stale or malformed windows return None. Cancellation drops all partial
    /// output and leaves the segment dirty so that a retry starts at the same state.
    pub fn advance(
        &mut self,
        window: &Window,
        lines: &[&str],
        line_limit: Option<Duration>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Vec<Line>>, Stop> {
        if !std::sync::Arc::ptr_eq(&window.owner, &self.worker.owner)
            || window.revision != self.revision
            || self.next_window().is_none_or(|w| w.range != window.range)
            || lines.len() != window.range.len()
        {
            return Ok(None);
        }
        let mut state = self.states[&window.range.start].clone();
        let mut result = Vec::with_capacity(lines.len());
        for text in lines {
            let deadline = line_limit.and_then(|limit| Instant::now().checked_add(limit));
            result.push(self.worker.line(text, &mut state, deadline, cancelled)?);
        }
        if cancelled() {
            return Err(Stop::Cancelled);
        }
        self.dirty.remove(&window.range.start);
        let end = window.range.end;
        if end < self.count
            && self
                .states
                .get(&end)
                .is_none_or(|old| !old.equivalent(&state))
        {
            self.states.insert(end, state);
            self.dirty.insert(end);
        }
        Ok(Some(result))
    }
}

/// Start-state recovery for a requested viewport line.
pub enum ViewportStart {
    /// Replay from the returned state through this bounded, half-open range.
    Replay(Range<usize>, State),
    /// Ask for indentation in this preceding range to estimate a distant state.
    Estimate(Range<usize>),
}

/// Bounded live-view state. Only explicitly requested windows add checkpoints.
pub struct ViewportStates {
    initial: State,
    states: BTreeMap<usize, State>,
    capacity: usize,
    request: u64,
}

impl ViewportStates {
    /// Create a live-view cache for one worker, sized to its display cache capacity.
    pub fn new(worker: &Tokenizer, capacity: usize) -> Self {
        Self {
            initial: worker.initial(),
            states: BTreeMap::new(),
            capacity,
            request: 0,
        }
    }

    /// Start a new viewport request, invalidating publication by older requests.
    pub fn request(&mut self) -> u64 {
        self.request += 1;
        self.request
    }

    /// Drop lexical states following a changed line without scheduling a scan.
    pub fn edit(&mut self, first: usize) {
        self.request();
        if let Some(after) = first.checked_add(1) {
            drop(self.states.split_off(&after));
        }
    }

    /// Select the nearest usable state, or at most 2,000 preceding lines of
    /// indentation context for a distant jump. No document-wide frontier exists.
    pub fn start(&self, line: usize) -> ViewportStart {
        let (from, state) = self
            .states
            .range(..=line)
            .next_back()
            .map_or((0, &self.initial), |(&i, s)| (i, s));
        if line - from <= 4 * SEGMENT {
            ViewportStart::Replay(from..line, state.clone())
        } else {
            ViewportStart::Estimate(line.saturating_sub(2000)..line)
        }
    }

    /// Select successively less-indented nonblank lines when estimating a
    /// distant state. The input slice ends immediately before the requested
    /// line. The returned source rows are in the order they must be tokenized.
    pub fn enclosing_lines(
        line: usize,
        indent: Option<usize>,
        preceding: &[Option<usize>],
    ) -> Vec<usize> {
        let mut indent = indent.unwrap_or(usize::MAX);
        let mut picked = Vec::new();
        for (distance, previous) in preceding.iter().rev().take(line.min(2000)).enumerate() {
            if indent == 0 {
                break;
            }
            if let Some(width) = previous.filter(|w| *w < indent) {
                picked.push(line - 1 - distance);
                indent = width;
            }
        }
        picked.reverse();
        picked
    }

    /// Save the boundary of a completed, current viewport batch. A state from a
    /// different worker or superseded viewport request is rejected.
    pub fn remember(&mut self, request: u64, line: usize, state: &State) -> bool {
        if request != self.request || !std::sync::Arc::ptr_eq(&self.initial.owner, &state.owner) {
            return false;
        }
        if self.capacity > 0 {
            if self.states.len() >= self.capacity && !self.states.contains_key(&line) {
                self.states.clear();
            }
            self.states.insert(line, state.clone());
        }
        true
    }
}
