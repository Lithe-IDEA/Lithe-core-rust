//! TextMate lexical states and per-request matching budgets for editor workers.
//! The caller owns the text and passes one logical line, without its terminator.
//! Captures and token starts use UTF-8 byte offsets.

mod checkpoints;
mod grammar;
mod matcher;
mod scan;
mod selector;
#[cfg(test)]
mod tests;
pub use checkpoints::{Snapshot, ViewportStart, ViewportStates, Window};
pub use grammar::Grammars;

use grammar::Id;
use matcher::Pattern;
use std::{collections::HashMap, sync::Arc, time::Instant};

/// Longest logical line accepted by the editor's syntax worker.
pub const MAX_LINE_BYTES: usize = 20_000;
const MAX_PATTERN_BYTES: usize = 32 * 1024;

/// Reason why a scan could not produce a complete lexical transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// The document, viewport, or analysis request was superseded.
    Cancelled,
    /// The line reached its deadline.
    TimeLimit,
    /// One pattern exhausted its matching budget; try competing rules.
    PatternLimit,
    /// The line exceeded its supported byte length.
    LongLine,
    /// State depth, capture expansion or total line work reached its limit.
    WorkLimit,
    /// A state belongs to another worker.
    ForeignState,
    /// The regex engine returned an unexpected execution error.
    MatchError(i32),
}

/// One lexical token. Its scope path runs from the grammar root to the leaf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    /// Inclusive UTF-8 byte offset from the beginning of this line.
    pub start: usize,
    /// Ordered TextMate scope names, shared by tokens in the same context.
    pub scopes: Arc<[Arc<str>]>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct Frame {
    rule: Id,
    names: Arc<[Arc<str>]>,
    content: Arc<[Arc<str>]>,
    follow: Option<String>,
    captured_eol: bool,
    enter: Option<usize>,
    anchor: Option<usize>,
}

/// Reusable lexical checkpoint. Two checkpoints may converge within one worker.
#[derive(Debug, Clone)]
pub struct State {
    owner: Arc<()>,
    frames: Vec<Frame>,
    first: bool,
}

impl State {
    /// Whether both checkpoints resume the same grammar in the same context.
    pub fn equivalent(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &other.owner)
            && self.first == other.first
            && self.frames == other.frames
    }

    /// Scope path at the start of the next line, including open comments and strings.
    pub fn scopes(&self) -> &[Arc<str>] {
        &self.frames.last().expect("root frame").content
    }
}

/// Result for a display line. A partial result never advances its checkpoint.
pub struct Line {
    /// Tokens found before the end of the line or its budget.
    pub tokens: Vec<Token>,
    /// None for a complete result, otherwise the reason for the partial line.
    pub stopped: Option<Stop>,
    /// Searches skipped after exhausting their own time, stack, or retry budget.
    pub capped_searches: usize,
    /// First regex compilation error encountered, if a malformed rule was skipped.
    pub pattern_error: Option<Arc<str>>,
}

struct Budget<'a> {
    remaining: std::cell::Cell<usize>,
    deadline: Option<Instant>,
    cancelled: &'a dyn Fn() -> bool,
}

impl<'a> Budget<'a> {
    fn new(deadline: Option<Instant>, cancelled: &'a dyn Fn() -> bool) -> Self {
        Self {
            remaining: std::cell::Cell::new(1_000_000),
            deadline,
            cancelled,
        }
    }

    fn check(&self) -> Result<(), Stop> {
        if (self.cancelled)() {
            Err(Stop::Cancelled)
        } else if self.deadline.is_some_and(|d| Instant::now() >= d) {
            Err(Stop::TimeLimit)
        } else if let Some(left) = self.remaining.get().checked_sub(1) {
            self.remaining.set(left);
            Ok(())
        } else {
            Err(Stop::WorkLimit)
        }
    }
}

/// A worker for one root grammar. Mutable caches are local to this worker.
pub struct Tokenizer {
    grammars: Arc<Grammars>,
    root: Id,
    owner: Arc<()>,
    scanners: HashMap<Id, Arc<[Id]>>,
    resolved: HashMap<String, Pattern>,
}

impl Tokenizer {
    fn new(grammars: Arc<Grammars>, root: Id) -> Self {
        Self {
            grammars,
            root,
            owner: Arc::new(()),
            scanners: HashMap::new(),
            resolved: HashMap::new(),
        }
    }

    /// Start a document at its root. The first search may match the document anchor.
    pub fn initial(&self) -> State {
        let names: Arc<[Arc<str>]> =
            vec![Arc::from(self.grammars.rules[self.root].name.as_str())].into();
        State {
            owner: self.owner.clone(),
            first: true,
            frames: vec![Frame {
                rule: self.root,
                content: names.clone(),
                names,
                follow: None,
                captured_eol: false,
                enter: None,
                anchor: None,
            }],
        }
    }

    /// Tokenize one line, advancing the checkpoint only on completion. Cancellation
    /// discards the entire result. Time-limited display results keep the input state.
    pub fn line(
        &mut self,
        text: &str,
        state: &mut State,
        deadline: Option<Instant>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Line, Stop> {
        if !Arc::ptr_eq(&self.owner, &state.owner) {
            return Err(Stop::ForeignState);
        }
        let budget = Budget::new(deadline, cancelled);
        if cancelled() {
            return Err(Stop::Cancelled);
        }
        if text.len() > MAX_LINE_BYTES {
            return Ok(Line {
                tokens: vec![Token {
                    start: 0,
                    scopes: Arc::from([]),
                }],
                stopped: Some(Stop::LongLine),
                capped_searches: 0,
                pattern_error: None,
            });
        }
        let mut source = String::with_capacity(text.len() + 1);
        source.push_str(text);
        source.push('\n');
        let mut frames = state.frames.clone();
        let mut pass = scan::Pass::new(self, budget);
        let stopped = match pass.run(&source, 0, state.first, &mut frames, true, 0) {
            Ok(()) => None,
            Err(reason @ (Stop::TimeLimit | Stop::WorkLimit)) => Some(reason),
            Err(reason) => return Err(reason),
        };
        if cancelled() {
            return Err(Stop::Cancelled);
        }
        if pass.tokens.last().is_some_and(|t| t.start == text.len()) {
            pass.tokens.pop();
        }
        if pass.tokens.is_empty() {
            pass.tokens.push(Token {
                start: 0,
                scopes: frames.last().expect("root").content.clone(),
            });
        }
        if stopped.is_none() {
            for f in &mut frames {
                f.enter = None;
                f.anchor = None;
            }
            state.frames = frames;
            state.first = false;
        }
        Ok(Line {
            capped_searches: pass.matcher.capped,
            pattern_error: pass.matcher.first_error,
            tokens: pass.tokens,
            stopped,
        })
    }

    fn scanner(&mut self, id: Id, budget: &Budget<'_>) -> Result<Arc<[Id]>, Stop> {
        if let Some(list) = self.scanners.get(&id) {
            return Ok(list.clone());
        }
        let mut pending: Vec<Id> = self.grammars.rules[id]
            .children
            .iter()
            .rev()
            .copied()
            .collect();
        let mut seen = std::collections::HashSet::new();
        let mut ordered = Vec::new();
        while let Some(next) = pending.pop() {
            budget.check()?;
            if !seen.insert(next) {
                continue;
            }
            let rule = &self.grammars.rules[next];
            if !rule.include.is_empty() {
                if let Some(target) = self.grammars.include(next, self.root) {
                    pending.push(target);
                }
            } else if rule.start.is_some() {
                ordered.push(next);
            } else {
                pending.extend(rule.children.iter().rev().copied());
            }
            if pending.len() > 65_536 {
                return Err(Stop::WorkLimit);
            }
        }
        let list: Arc<[Id]> = ordered.into();
        self.scanners.insert(id, list.clone());
        Ok(list)
    }
}
