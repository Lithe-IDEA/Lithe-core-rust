//! How Core tells whether an installed agent CLI is older than the newest
//! version its plugin reported.
//!
//! Both versions are read as semantic versions first: an optional `v`, one
//! to four dot-separated decimal numbers (missing ones count as 0, so `1.2`
//! is `1.2.0`), an optional `-` pre-release of dot-separated identifiers and
//! an optional `+` build, which is ignored. Precedence follows Semantic
//! Versioning 2.0.0, section 11. A version that does not read this way is
//! compared as text and only for equality, so Core never claims an order it
//! cannot know.

use serde::Serialize;
use std::cmp::Ordering;

/// Most numbers in the dotted part of a version.
const MAX_NUMBERS: usize = 4;

/// Most digits of one number, which keeps every number within `u64`.
const MAX_DIGITS: usize = 19;

/// How the installed version compares with the newest one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Comparison {
    /// The installed version precedes the newest: there is an update.
    Older,
    /// The two are the same version.
    Same,
    /// The installed version follows the newest one, such as a pre-release
    /// of the next version.
    Newer,
    /// At least one of the two is not a semantic version and the two differ
    /// as text, so their order is unknown.
    Different,
}

impl Comparison {
    /// The token the answer and the log use.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Older => "older",
            Self::Same => "same",
            Self::Newer => "newer",
            Self::Different => "different",
        }
    }
}

/// A version read as a semantic version.
struct Parsed<'a> {
    /// The dotted numbers, padded with zeros to [`MAX_NUMBERS`].
    numbers: [u64; MAX_NUMBERS],
    /// The pre-release identifiers; empty for a release.
    pre_release: Vec<&'a str>,
}

/// Compares `installed` with `latest`.
pub(crate) fn compare(installed: &str, latest: &str) -> Comparison {
    let installed = without_prefix(installed);
    let latest = without_prefix(latest);
    match (parse(installed), parse(latest)) {
        (Some(installed), Some(latest)) => match precedence(&installed, &latest) {
            Ordering::Less => Comparison::Older,
            Ordering::Equal => Comparison::Same,
            Ordering::Greater => Comparison::Newer,
        },
        _ if installed == latest => Comparison::Same,
        _ => Comparison::Different,
    }
}

/// The version without one leading `v` or `V`.
fn without_prefix(version: &str) -> &str {
    version
        .strip_prefix('v')
        .or_else(|| version.strip_prefix('V'))
        .unwrap_or(version)
}

fn parse(version: &str) -> Option<Parsed<'_>> {
    let (rest, build) = match version.split_once('+') {
        Some((rest, build)) => (rest, Some(build)),
        None => (version, None),
    };
    if build.is_some_and(|build| !identifiers(build)) {
        return None;
    }
    let (core, pre_release) = match rest.split_once('-') {
        Some((core, pre_release)) => (core, Some(pre_release)),
        None => (rest, None),
    };
    if pre_release.is_some_and(|pre_release| !identifiers(pre_release)) {
        return None;
    }
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() > MAX_NUMBERS {
        return None;
    }
    let mut numbers = [0; MAX_NUMBERS];
    for (slot, part) in numbers.iter_mut().zip(&parts) {
        if part.is_empty() || part.len() > MAX_DIGITS || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *slot = part.parse().ok()?;
    }
    Some(Parsed {
        numbers,
        pre_release: pre_release.map_or_else(Vec::new, |p| p.split('.').collect()),
    })
}

/// Whether `text` is dot-separated nonempty identifiers of ASCII letters,
/// digits and `-`.
fn identifiers(text: &str) -> bool {
    text.split('.').all(|identifier| {
        !identifier.is_empty()
            && identifier
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

/// Semantic Versioning 2.0.0, section 11, over [`Parsed`].
fn precedence(left: &Parsed<'_>, right: &Parsed<'_>) -> Ordering {
    left.numbers.cmp(&right.numbers).then_with(|| {
        match (left.pre_release.is_empty(), right.pre_release.is_empty()) {
            (true, true) => Ordering::Equal,
            // A release follows its pre-releases.
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => pre_release_precedence(&left.pre_release, &right.pre_release),
        }
    })
}

/// Identifier by identifier: numeric ones by value, others in ASCII order, a
/// numeric one before an alphanumeric one; when one list is a prefix of the
/// other, the longer one follows.
fn pre_release_precedence(left: &[&str], right: &[&str]) -> Ordering {
    for (left, right) in left.iter().zip(right) {
        let numeric = |identifier: &str| identifier.bytes().all(|b| b.is_ascii_digit());
        let order = match (numeric(left), numeric(right)) {
            (true, true) => numeric_order(left, right),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => left.cmp(right),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    left.len().cmp(&right.len())
}

/// Orders two decimal numbers of any length by value.
fn numeric_order(left: &str, right: &str) -> Ordering {
    let left = left.trim_start_matches('0');
    let right = right.trim_start_matches('0');
    left.len().cmp(&right.len()).then_with(|| left.cmp(right))
}
