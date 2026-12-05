//! Ordered rule selection, capture retokenization, and multiline transitions.
//! Scanner caches never outlive their input line. A budget-limited attempt
//! cannot establish a negative cache entry for later candidate positions.

use super::{
    grammar::Id,
    matcher::{Groups, Matcher, Pattern},
    Budget, Frame, Stop, Token, Tokenizer,
};
use regex::{Captures, Regex};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock},
};

struct Hit {
    rule: Id,
    end: bool,
    groups: Groups,
}

// Capture retokenization searches a prefix ending at a different byte. Its
// misses must not be reused by the outer line or a different anchor context.
#[derive(Hash, PartialEq, Eq)]
struct SearchContext {
    prefix_len: usize,
    first: bool,
    anchored: bool,
}

struct CachedSearch {
    context: SearchContext,
    from: usize,
    groups: Option<Groups>,
}

impl Hit {
    fn span(&self) -> &std::ops::Range<usize> {
        self.groups[0].as_ref().expect("whole match")
    }
}

pub(super) struct Pass<'a> {
    worker: &'a mut Tokenizer,
    budget: Budget<'a>,
    pub tokens: Vec<Token>,
    last: usize,
    cache: HashMap<Id, CachedSearch>,
    pub(super) matcher: Matcher,
}

// Capture text can appear more than once in a name or a dynamic end rule.
// Check each substitution before appending so a bounded source line cannot
// expand into an unbounded compiled pattern.
fn expand(
    template: &str,
    references: &Regex,
    replacement: impl Fn(&Captures<'_>) -> String,
) -> Result<Option<String>, Stop> {
    let mut output = String::new();
    let mut pos = 0;
    for captures in references.captures_iter(template) {
        let m = captures.get(0).expect("whole reference");
        let value = replacement(&captures);
        if output.len() + m.start() - pos + value.len() > super::MAX_PATTERN_BYTES {
            return Err(Stop::WorkLimit);
        }
        output.push_str(&template[pos..m.start()]);
        output.push_str(&value);
        pos = m.end();
    }
    if pos == 0 {
        return Ok(None);
    }
    if output.len() + template.len() - pos > super::MAX_PATTERN_BYTES {
        return Err(Stop::WorkLimit);
    }
    output.push_str(&template[pos..]);
    Ok(Some(output))
}

fn scoped(
    base: &Arc<[Arc<str>]>,
    name: &str,
    text: &str,
    caps: &Groups,
) -> Result<Arc<[Arc<str>]>, Stop> {
    if name.is_empty() {
        return Ok(base.clone());
    }
    let mut scopes = base.to_vec();
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\$(\d+)|\$\{(\d+):/(downcase|upcase)\}").unwrap());
    let expanded = if name.contains('$') {
        expand(name, &NAME, |matched| {
            let i = matched
                .get(1)
                .or_else(|| matched.get(2))
                .and_then(|n| n.as_str().parse::<usize>().ok());
            let Some(group) = i.and_then(|i| caps.get(i)) else {
                return matched[0].to_owned();
            };
            let value = group
                .as_ref()
                .map_or("", |r| &text[r.clone()])
                .trim_start_matches('.');
            match matched.get(3).map(|m| m.as_str()) {
                Some("upcase") => value.to_uppercase(),
                Some("downcase") => value.to_lowercase(),
                _ => value.to_owned(),
            }
        })?
    } else {
        None
    };
    let name = expanded.as_deref().unwrap_or(name);
    if name.contains(' ') {
        scopes.extend(name.split_whitespace().map(Arc::from));
    } else if !name.is_empty() {
        scopes.push(Arc::from(name));
    }
    if scopes.len() > 256 {
        return Err(Stop::WorkLimit);
    }
    Ok(scopes.into())
}

fn resolve(pattern: &Pattern, text: &str, groups: &Groups) -> Result<Option<String>, Stop> {
    static REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\([0-9]+)").unwrap());
    if !pattern.has_backrefs {
        return Ok(None);
    }
    expand(&pattern.source, &REF, |c| {
        c[1].parse::<usize>()
            .ok()
            .and_then(|i| groups.get(i))
            .and_then(Option::as_ref)
            .map_or_else(String::new, |r| {
                let mut literal = String::new();
                for ch in text[r.clone()].chars() {
                    if ch.is_whitespace() || r"-\{}*+?|^$.,[]()#".contains(ch) {
                        literal.push('\\');
                    }
                    literal.push(ch);
                }
                literal
            })
    })
}

impl<'a> Pass<'a> {
    pub fn new(worker: &'a mut Tokenizer, budget: Budget<'a>) -> Self {
        Self {
            worker,
            budget,
            tokens: Vec::new(),
            last: 0,
            cache: HashMap::new(),
            matcher: Matcher::new(),
        }
    }

    fn emit(&mut self, scopes: &Arc<[Arc<str>]>, end: usize) {
        if end > self.last {
            self.tokens.push(Token {
                start: self.last,
                scopes: scopes.clone(),
            });
            self.last = end;
        }
    }

    fn pattern(
        &mut self,
        id: Id,
        text: &str,
        pos: usize,
        first: bool,
        anchor: bool,
    ) -> Result<Option<Hit>, Stop> {
        self.budget.check()?;
        let p = self.worker.grammars.rules[id]
            .start
            .as_ref()
            .expect("scanner pattern");
        let context = SearchContext {
            prefix_len: text.len(),
            first,
            anchored: anchor,
        };
        let reusable = !anchor || !p.anchor_sensitive;
        if let Some(cached) = self.cache.get(&id) {
            if reusable
                && context == cached.context
                && cached.from <= pos
                && cached
                    .groups
                    .as_ref()
                    .is_none_or(|g| g[0].as_ref().is_some_and(|r| r.start >= pos))
            {
                return Ok(cached.groups.clone().map(|groups| Hit {
                    rule: id,
                    end: false,
                    groups,
                }));
            }
        }
        let caps = match p.search(text, pos, first, anchor, &self.budget, &mut self.matcher) {
            Err(Stop::PatternLimit) => return Ok(None),
            other => other?,
        };
        if reusable {
            self.cache.insert(
                id,
                CachedSearch {
                    context,
                    from: pos,
                    groups: caps.clone(),
                },
            );
        }
        Ok(caps.map(|groups| Hit {
            rule: id,
            end: false,
            groups,
        }))
    }

    fn follow(
        &mut self,
        f: &Frame,
        text: &str,
        pos: usize,
        first: bool,
        anchor: bool,
    ) -> Result<Option<Hit>, Stop> {
        let set = self.worker.grammars.clone();
        let Some(base) = &set.rules[f.rule].end else {
            return Ok(None);
        };
        let pattern = if let Some(source) = &f.follow {
            if self.worker.resolved.len() >= 256 && !self.worker.resolved.contains_key(source) {
                self.worker.resolved.clear();
            }
            self.worker
                .resolved
                .entry(source.clone())
                .or_insert_with(|| Pattern::new(source))
        } else {
            base
        };
        match pattern.search(text, pos, first, anchor, &self.budget, &mut self.matcher) {
            Ok(caps) => Ok(caps.map(|groups| Hit {
                rule: f.rule,
                end: true,
                groups,
            })),
            Err(Stop::PatternLimit) => Ok(None),
            Err(reason) => Err(reason),
        }
    }

    fn best(
        &mut self,
        id: Id,
        text: &str,
        pos: usize,
        first: bool,
        anchored: bool,
        mut best: Option<Hit>,
    ) -> Result<Option<Hit>, Stop> {
        let rules = self.worker.scanner(id, &self.budget)?;
        for &candidate in rules.iter() {
            if best.as_ref().is_some_and(|h| h.span().start == pos) {
                break;
            }
            if let Some(hit) = self.pattern(candidate, text, pos, first, anchored)? {
                if best
                    .as_ref()
                    .is_none_or(|h| hit.span().start < h.span().start)
                {
                    best = Some(hit);
                }
            }
        }
        Ok(best)
    }

    fn select(
        &mut self,
        f: &Frame,
        text: &str,
        pos: usize,
        first: bool,
        anchored: bool,
    ) -> Result<Option<Hit>, Stop> {
        let set = self.worker.grammars.clone();
        let rule = &set.rules[f.rule];
        let mut best = None;
        if !rule.is_while && !rule.end_last {
            best = self.follow(f, text, pos, first, anchored)?;
        }
        best = self.best(f.rule, text, pos, first, anchored, best)?;
        if rule.end_last && !rule.is_while && best.as_ref().is_none_or(|h| h.span().start > pos) {
            if let Some(end) = self.follow(f, text, pos, first, anchored)? {
                if best
                    .as_ref()
                    .is_none_or(|b| end.span().start < b.span().start)
                {
                    best = Some(end);
                }
            }
        }
        let mut injected: Option<(i8, Hit)> = None;
        for (priority, selector, id) in &set.injections[&self.worker.root] {
            if !selector.applies(&f.content) {
                continue;
            }
            let hit = if set.rules[*id].is_match {
                self.pattern(*id, text, pos, first, anchored)?
            } else {
                self.best(*id, text, pos, first, anchored, None)?
            };
            if let Some(hit) = hit {
                if injected
                    .as_ref()
                    .is_none_or(|(_, b)| hit.span().start < b.span().start)
                {
                    let immediate = hit.span().start == pos;
                    injected = Some((*priority, hit));
                    if immediate {
                        break;
                    }
                }
            }
        }
        if let Some((priority, hit)) = injected {
            if best.as_ref().is_none_or(|b| {
                hit.span().start < b.span().start
                    || priority < 0 && hit.span().start == b.span().start
            }) {
                return Ok(Some(hit));
            }
        }
        Ok(best)
    }

    fn captures(
        &mut self,
        text: &str,
        first: bool,
        frame: &Frame,
        defs: &[(usize, Id)],
        groups: &Groups,
        depth: usize,
    ) -> Result<(), Stop> {
        let set = self.worker.grammars.clone();
        let mut opened: Vec<(usize, Arc<[Arc<str>]>)> = Vec::new();
        let end = groups[0].as_ref().expect("whole match").end;
        for &(index, id) in defs {
            self.budget.check()?;
            let Some(Some(span)) = groups.get(index) else {
                continue;
            };
            if span.is_empty() {
                continue;
            }
            if span.start > end {
                break;
            }
            while opened.last().is_some_and(|s| s.0 <= span.start) {
                let (at, scope) = opened.pop().unwrap();
                self.emit(&scope, at);
            }
            let base = opened.last().map_or(&frame.content, |s| &s.1);
            self.emit(base, span.start);
            let r = &set.rules[id];
            if r.retokenize {
                let names = scoped(&frame.content, &r.name, text, groups)?;
                let content = scoped(&names, &r.content, text, groups)?;
                let mut nested = vec![Frame {
                    rule: id,
                    names,
                    content,
                    follow: None,
                    captured_eol: false,
                    enter: Some(span.start),
                    anchor: None,
                }];
                self.run(
                    &text[..span.end],
                    span.start,
                    first && span.start == 0,
                    &mut nested,
                    false,
                    depth + 1,
                )?;
            } else if !r.name.is_empty() {
                opened.push((span.end, scoped(base, &r.name, text, groups)?));
            }
        }
        while let Some((end, scope)) = opened.pop() {
            self.emit(&scope, end);
        }
        Ok(())
    }

    pub fn run(
        &mut self,
        text: &str,
        mut pos: usize,
        mut first: bool,
        stack: &mut Vec<Frame>,
        check_while: bool,
        depth: usize,
    ) -> Result<(), Stop> {
        if depth > 32 {
            return Err(Stop::WorkLimit);
        }
        let set = self.worker.grammars.clone();
        let mut anchor = if check_while && stack.last().unwrap().captured_eol {
            Some(0)
        } else {
            None
        };
        if check_while {
            for i in 1..stack.len() {
                let f = &stack[i];
                let r = &set.rules[f.rule];
                if !r.is_while {
                    continue;
                }
                let Some(hit) = self.follow(f, text, pos, first, anchor == Some(pos))? else {
                    stack.truncate(i);
                    break;
                };
                let span = hit.span().clone();
                self.emit(&f.content, span.start);
                self.captures(
                    text,
                    first,
                    f,
                    r.while_caps.as_deref().unwrap_or(&r.matches),
                    &hit.groups,
                    depth,
                )?;
                self.emit(&f.content, span.end);
                anchor = Some(span.end);
                if span.end > pos {
                    pos = span.end;
                    first = false;
                }
            }
        }
        loop {
            self.budget.check()?;
            if stack.len() > 256 {
                return Err(Stop::WorkLimit);
            }
            let frame = stack.last().expect("root frame");
            let Some(hit) = self.select(frame, text, pos, first, anchor == Some(pos))? else {
                self.emit(&frame.content, text.len());
                return Ok(());
            };
            let span = hit.span().clone();
            let advanced = span.end > pos;
            let r = &set.rules[hit.rule];
            self.emit(&frame.content, span.start);
            if hit.end {
                let mut popped = stack.last().unwrap().clone();
                anchor = popped.anchor;
                popped.content = popped.names.clone();
                self.captures(
                    text,
                    first,
                    &popped,
                    r.end_caps.as_deref().unwrap_or(&r.matches),
                    &hit.groups,
                    depth,
                )?;
                self.emit(&popped.names, span.end);
                if !advanced && popped.enter == Some(pos) {
                    self.emit(&popped.names, text.len());
                    return Ok(());
                }
                if stack.len() > 1 {
                    stack.pop();
                } else {
                    return Ok(());
                }
            } else {
                let names = scoped(&frame.content, &r.name, text, &hit.groups)?;
                let mut child = Frame {
                    rule: hit.rule,
                    names: names.clone(),
                    content: names,
                    follow: None,
                    captured_eol: span.end == text.len(),
                    enter: Some(pos),
                    anchor,
                };
                let defs = if r.is_match {
                    &r.matches[..]
                } else {
                    r.begin_caps.as_deref().unwrap_or(&r.matches)
                };
                self.captures(text, first, &child, defs, &hit.groups, depth)?;
                self.emit(&child.names, span.end);
                if r.is_match {
                    if !advanced {
                        if stack.len() > 1 {
                            stack.pop();
                        }
                        self.emit(&stack.last().unwrap().content, text.len());
                        return Ok(());
                    }
                } else {
                    if !advanced
                        && stack
                            .iter()
                            .rev()
                            .take_while(|f| f.enter == Some(pos))
                            .any(|f| f.rule == hit.rule)
                    {
                        self.emit(&frame.content, text.len());
                        return Ok(());
                    }
                    child.content = scoped(&child.names, &r.content, text, &hit.groups)?;
                    child.follow = r
                        .end
                        .as_ref()
                        .map(|p| resolve(p, text, &hit.groups))
                        .transpose()?
                        .flatten();
                    stack.push(child);
                    anchor = Some(span.end);
                }
            }
            if advanced {
                pos = span.end;
                first = false;
            }
        }
    }
}
