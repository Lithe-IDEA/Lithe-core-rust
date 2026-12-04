//! One bounded Oniguruma search. All limits belong to the call, including when
//! several documents search the same compiled program concurrently.

use super::{Budget, Stop};
use ferroni::{
    encodings::utf8::ONIG_ENCODING_UTF8,
    oniguruma::*,
    regcomp::onig_new,
    regexec::{onig_new_match_param, onig_search_with_param},
    regsyntax::OnigSyntaxOniguruma,
};
use std::{
    ops::Range,
    sync::{Arc, OnceLock},
    time::Duration,
};

pub(super) type Groups = Vec<Option<Range<usize>>>;

/// Reuse capture storage and per-search limits for one line, including its
/// nested captures. No limit setter affects another worker or the process.
pub(super) struct Matcher {
    limits: ferroni::regexec::OnigMatchParam,
    region: Option<OnigRegion>,
    pub(super) capped: usize,
    pub(super) first_error: Option<Arc<str>>,
}

impl Matcher {
    pub fn new() -> Self {
        let mut limits = onig_new_match_param();
        limits.retry_limit_in_search = 1_000_000;
        limits.retry_limit_in_match = 1_000_000;
        limits.match_stack_limit = 65_536;
        Self {
            limits,
            region: Some(OnigRegion::new()),
            capped: 0,
            first_error: None,
        }
    }
}

pub(super) struct Pattern {
    pub source: String,
    pub anchor_sensitive: bool,
    pub has_backrefs: bool,
    compiled: OnceLock<Result<Box<RegexType>, Arc<str>>>,
}

impl Pattern {
    pub fn new(source: &str) -> Self {
        // TextMate appends a newline and rewrites an unescaped end-of-string
        // anchor, including when retokenizing the prefix of a capture.
        let mut iter = source.chars();
        let mut normalized = String::with_capacity(source.len());
        while let Some(ch) = iter.next() {
            if ch == '\\' {
                match iter.next() {
                    Some('z') => normalized.push_str(r"$(?!\n)(?<!\n)"),
                    Some(next) => {
                        normalized.push(ch);
                        normalized.push(next);
                    }
                    None => normalized.push(ch),
                }
            } else {
                normalized.push(ch);
            }
        }
        Self {
            anchor_sensitive: normalized.contains(r"\G"),
            has_backrefs: normalized
                .as_bytes()
                .windows(2)
                .any(|pair| pair[0] == b'\\' && pair[1].is_ascii_digit()),
            source: normalized,
            compiled: OnceLock::new(),
        }
    }

    pub fn search(
        &self,
        text: &str,
        pos: usize,
        first: bool,
        anchored: bool,
        budget: &Budget<'_>,
        matcher: &mut Matcher,
    ) -> Result<Option<Groups>, Stop> {
        budget.check()?;
        let compiled = self.compiled.get_or_init(|| {
            onig_new(
                self.source.as_bytes(),
                ONIG_OPTION_CAPTURE_GROUP,
                &ONIG_ENCODING_UTF8,
                &OnigSyntaxOniguruma,
            )
            .map(Box::new)
            .map_err(|e| Arc::from(e.to_string()))
        });
        budget.check()?;
        let regex = match compiled {
            Ok(regex) => regex,
            Err(error) => {
                matcher.first_error.get_or_insert_with(|| error.clone());
                return Ok(None);
            }
        };
        let mut options = OnigOptionType::NONE;
        if !first {
            options |= OnigOptionType::NOT_BEGIN_STRING;
        }
        if !anchored {
            options |= OnigOptionType::NOT_BEGIN_POSITION;
        }
        // An operation without a line deadline still yields control between
        // bounded searches. Ferroni checks the clock inside its backtracking VM.
        let slice = Duration::from_millis(20);
        let remaining = budget.deadline.map_or(slice, |d| {
            d.saturating_duration_since(std::time::Instant::now())
                .min(slice)
        });
        matcher.limits.time_limit = remaining.as_nanos().div_ceil(1_000_000).max(1) as u64;
        let (code, region) = onig_search_with_param(
            regex,
            text.as_bytes(),
            text.len(),
            pos,
            text.len(),
            matcher.region.take(),
            options,
            &matcher.limits,
        );
        matcher.region = region;
        budget.check()?;
        match code {
            ONIG_MISMATCH => Ok(None),
            ONIGERR_TIME_LIMIT_OVER
            | ONIGERR_RETRY_LIMIT_IN_MATCH_OVER
            | ONIGERR_RETRY_LIMIT_IN_SEARCH_OVER
            | ONIGERR_MATCH_STACK_LIMIT_OVER
            | ONIGERR_SUBEXP_CALL_LIMIT_IN_SEARCH_OVER => {
                // Give other rules a chance. The caller must not cache this as
                // evidence that the pattern cannot match from a later position.
                matcher.capped += 1;
                Err(Stop::PatternLimit)
            }
            n if n >= 0 => {
                let region = matcher.region.as_ref().expect("search requested captures");
                Ok(Some(
                    region
                        .beg
                        .iter()
                        .zip(&region.end)
                        .take(region.num_regs as usize)
                        .map(|(&start, &end)| {
                            (start >= 0 && end >= start).then_some(start as usize..end as usize)
                        })
                        .collect(),
                ))
            }
            _ => Err(Stop::MatchError(code)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_budget_exits_inside_the_match_and_is_request_local() {
        // Both alternatives are ordinary tokens. The longer ones are
        // considered after the short ones have failed to consume the line.
        let p = Pattern::new(r"^(Mon|Monday)(Mar|March)(Sun|Sunday)$");
        let text = "MondayMarchSunday\n";
        let mut small = Matcher::new();
        small.limits.retry_limit_in_search = 1;
        small.limits.retry_limit_in_match = 1;
        let budget = Budget::new(None, &|| false);
        assert_eq!(
            p.search(text, 0, true, true, &budget, &mut small),
            Err(Stop::PatternLimit)
        );
        assert_eq!(
            p.search(text, 0, true, true, &budget, &mut Matcher::new())
                .unwrap()
                .unwrap()[0],
            Some(0..17)
        );
    }
}
