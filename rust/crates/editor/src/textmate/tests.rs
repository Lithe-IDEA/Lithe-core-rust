//! Verify byte coordinates, lexical checkpoints and cancellation at worker boundaries.

use super::*;
use std::cell::Cell;

fn grammar() -> Arc<Grammars> {
    let mut grammars = Grammars::default();
    grammars.add(r#"{"scopeName":"source.test","patterns":[{"begin":"<([A-Z]+)>","end":"</\\1>","name":"string.$1","contentName":"meta.inside"},{"match":"\\w+","name":"word"}]}"#).unwrap();
    Arc::new(grammars)
}

#[test]
fn edit_replay_converges_after_the_dynamic_end() {
    let mut w = grammar().tokenizer("source.test").unwrap();
    let mut initial = w.initial();
    w.line("🙂<TAG>", &mut initial, None, &|| false).unwrap();
    assert_eq!(initial.scopes().last().unwrap().as_ref(), "meta.inside");
    let mut edited = initial.clone();
    let out = w.line("é</TAG> x", &mut initial, None, &|| false).unwrap();
    assert_eq!(
        out.tokens.iter().map(|t| t.start).collect::<Vec<_>>(),
        vec![0, 2, 8, 9]
    );
    w.line("changed</TAG>", &mut edited, None, &|| false)
        .unwrap();
    assert!(edited.equivalent(&initial));
}

#[test]
fn snapshot_propagates_only_through_the_reclosing_segment() {
    let mut snap = Snapshot::new(grammar().tokenizer("source.test").unwrap(), 96);
    let mut lines = vec!["plain"; 96];
    lines[40] = "</TAG>";
    while let Some(w) = snap.next_window() {
        assert!(snap
            .advance(&w, &lines[w.range()], None, &|| false)
            .unwrap()
            .is_some());
    }
    lines[1] = "<TAG>";
    assert!(snap.edit(1..2, 1));
    let stale = snap.next_window().unwrap();
    assert!(snap.edit(2..3, 1));
    assert!(snap
        .advance(&stale, &lines[stale.range()], None, &|| false)
        .unwrap()
        .is_none());
    for expected in [0..32, 32..64] {
        let w = snap.next_window().unwrap();
        assert_eq!(w.range(), expected);
        assert!(matches!(
            snap.advance(&w, &lines[w.range()], None, &|| true),
            Err(Stop::Cancelled)
        ));
        let result = snap
            .advance(&w, &lines[w.range()], None, &|| false)
            .unwrap()
            .unwrap();
        if expected.start == 32 {
            assert_eq!(
                result[0].tokens[0].scopes.last().unwrap().as_ref(),
                "meta.inside"
            );
            assert_eq!(result[9].tokens[0].scopes.last().unwrap().as_ref(), "word");
        }
    }
    assert!(snap.next_window().is_none());
    assert!(snap.edit(2..5, 1));
    assert_eq!(snap.next_window().unwrap().range(), 0..30);
}

#[test]
fn viewport_rejects_stale_updates_and_bounds_distant_recovery() {
    let mut w = grammar().tokenizer("source.test").unwrap();
    let mut view = ViewportStates::new(&w, 2);
    let mut state = w.initial();
    w.line("<TAG>", &mut state, None, &|| false).unwrap();
    let old = view.request();
    let current = view.request();
    assert!(!view.remember(old, 32, &state));
    assert!(view.remember(current, 32, &state));
    assert!(
        matches!(view.start(40),ViewportStart::Replay(r,s) if r==(32..40) && s.equivalent(&state))
    );
    assert!(matches!(view.start(10_000),ViewportStart::Estimate(r) if r==(8_000..10_000)));
    assert_eq!(
        ViewportStates::enclosing_lines(40, Some(4), &[Some(0), None, Some(2), Some(8)]),
        vec![36, 38]
    );
    view.edit(31);
    assert!(!view.remember(current, 32, &state));
    assert!(matches!(view.start(40),ViewportStart::Replay(r,_) if r==(0..40)));
}

#[test]
fn malformed_pattern_is_reported_and_other_rules_still_match() {
    let mut grammars = Grammars::default();
    grammars.add(r#"{"scopeName":"source.test","patterns":[{"match":"("},{"match":"ok","name":"word"}]}"#).unwrap();
    let mut worker = Arc::new(grammars).tokenizer("source.test").unwrap();
    let result = worker
        .line("ok", &mut worker.initial(), None, &|| false)
        .unwrap();
    assert!(result.pattern_error.is_some());
    assert_eq!(result.stopped, None);
    assert_eq!(result.tokens[0].scopes.last().unwrap().as_ref(), "word");
}

#[test]
fn cancelled_and_partial_lines_preserve_the_checkpoint() {
    let grammar = grammar();
    let mut w = grammar.tokenizer("source.test").unwrap();
    let mut state = w.initial();
    let saved = state.clone();
    let calls = Cell::new(0);
    assert!(matches!(
        w.line("<TAG> many words", &mut state, None, &|| {
            calls.set(calls.get() + 1);
            calls.get() > 10
        }),
        Err(Stop::Cancelled)
    ));
    assert!(state.equivalent(&saved));
    let result = w
        .line("<TAG>", &mut state, Some(Instant::now()), &|| false)
        .unwrap();
    assert_eq!(result.stopped, Some(Stop::TimeLimit));
    assert!(state.equivalent(&saved));
    let result = w
        .line(&"a".repeat(MAX_LINE_BYTES + 1), &mut state, None, &|| false)
        .unwrap();
    assert_eq!(result.stopped, Some(Stop::LongLine));
    assert!(state.equivalent(&saved));
    assert!(w
        .line("<TAG>", &mut state, None, &|| false)
        .unwrap()
        .stopped
        .is_none());
    assert!(!saved.equivalent(&state));
    let mut other = grammar.tokenizer("source.test").unwrap();
    assert!(matches!(
        other.line("", &mut state, None, &|| false),
        Err(Stop::ForeignState)
    ));
}

#[test]
fn one_workers_cancellation_does_not_change_another_workers_limits() {
    let grammar = grammar();
    // Interleave the second document at an explicit poll in the first
    // operation, without making the result depend on thread scheduling.
    let mut first = grammar.tokenizer("source.test").unwrap();
    let mut saved = first.initial();
    let polls = Cell::new(0);
    let cancelled = first.line("first request", &mut saved, None, &|| {
        polls.set(polls.get() + 1);
        if polls.get() != 10 {
            return false;
        }
        let mut second = grammar.tokenizer("source.test").unwrap();
        let mut state = second.initial();
        let line = second.line("text", &mut state, None, &|| false).unwrap();
        assert_eq!(line.tokens[0].scopes.last().unwrap().as_ref(), "word");
        true
    });
    assert!(matches!(cancelled, Err(Stop::Cancelled)));
    assert_eq!(polls.get(), 10);
    assert!(saved.equivalent(&first.initial()));
}
