//! A provider's request headers: names a plugin reports, values only a
//! change or a probe carries.
//!
//! A header value is a secret, like a key. A plugin reports each header of
//! a provider by name, with whether the configuration holds its value
//! (`valueSet`) and the environment variable the CLI reads it from
//! (`variable`), never the value. A change of an agent whose plugin
//! declares `editsHeaders`, and a probe, carry the provider's whole list of
//! headers as `{name, value?}`, the same shape the library takes for an MCP
//! server's variables: a header with `value` takes it, one without keeps the
//! value the provider has for that name (ASCII case ignored), and a header
//! left out is dropped. Core hands values to the plugin in memory and to
//! nothing else; no answer, refusal, log or debug output carries one.

use super::{is_environment_name, is_parameter_name, refusal, Check, Provider, Secret};
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Most headers one provider has.
const MAX_HEADERS: usize = 64;
/// Longest header value, in bytes, as HTTP clients commonly take one.
const MAX_HEADER_VALUE_BYTES: usize = 8192;

/// Header names a CLI's HTTP client sets itself; a provider never carries
/// them. Lowercase.
const RESERVED_HEADERS: [&str; 9] = [
    "host",
    "connection",
    "content-length",
    "transfer-encoding",
    "proxy-authorization",
    "proxy-connection",
    "upgrade",
    "trailer",
    "te",
];

/// One header of a provider as a plugin reports it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ReportedHeader {
    pub name: String,
    /// Whether the configuration holds a value for the header.
    #[serde(default)]
    pub value_set: bool,
    /// The environment variable the CLI reads the value from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variable: Option<String>,
}

/// One header as a change or a probe gives it. `valueSet` is what a read
/// answered and is ignored, so the host can send back what it read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct HeaderInput {
    pub name: String,
    /// The new value; none keeps the provider's value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Secret>,
    #[serde(default, rename = "valueSet", skip_serializing)]
    value_set: Option<bool>,
}

/// A header name a provider may carry: a header name of the snapshot rules,
/// not one the HTTP client sets itself.
pub(super) fn is_header_name(name: &str) -> bool {
    is_parameter_name(name) && !RESERVED_HEADERS.contains(&name.to_ascii_lowercase().as_str())
}

/// The names of `names`, lowercased, each once; `None` when two differ only
/// in ASCII case.
fn folded<'a>(names: impl Iterator<Item = &'a str>) -> Option<BTreeSet<String>> {
    let mut seen = BTreeSet::new();
    for name in names {
        if !seen.insert(name.to_ascii_lowercase()) {
            return None;
        }
    }
    Some(seen)
}

/// The headers a plugin reports for one provider.
pub(super) fn check_reported(headers: &[ReportedHeader], field: &str) -> Check {
    if headers.len() > MAX_HEADERS {
        return Err(field.to_string());
    }
    for (index, header) in headers.iter().enumerate() {
        if !is_header_name(&header.name) {
            return Err(format!("{field}[{index}].name"));
        }
        if header
            .variable
            .as_deref()
            .is_some_and(|name| !is_environment_name(name))
        {
            return Err(format!("{field}[{index}].variable"));
        }
    }
    folded(headers.iter().map(|header| header.name.as_str()))
        .map(|_| ())
        .ok_or_else(|| field.to_string())
}

pub(super) fn invalid_headers() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentProviders.invalidHeaders",
        "Headers are at most 64 {name, value?}: names of ASCII letters, digits, '-', '_' and '.', unique ignoring case and not set by the HTTP client; values 1 to 8192 bytes without control characters.",
    )
}

fn unknown_header() -> CoreError {
    refusal(
        ErrorCode::EntryNotFound,
        "agentProviders.unknownHeader",
        "A header without a value keeps the provider's value, but the provider has no header of this name.",
    )
}

/// The headers a change or a probe carries, by their own rules. A value is
/// checked without being shown in the refusal.
pub(super) fn check_inputs(headers: &[HeaderInput]) -> Result<(), CoreError> {
    let valid = headers.len() <= MAX_HEADERS
        && headers.iter().all(|header| {
            is_header_name(&header.name)
                && header.value.as_ref().is_none_or(|value| {
                    !value.0.is_empty()
                        && value.0.len() <= MAX_HEADER_VALUE_BYTES
                        && !value.0.chars().any(char::is_control)
                })
        })
        && folded(headers.iter().map(|header| header.name.as_str())).is_some();
    if valid {
        Ok(())
    } else {
        Err(invalid_headers())
    }
}

/// Refuses a header without a value whose name `kept` (the provider's
/// header names, none for a new provider) does not hold.
pub(super) fn check_kept<'a>(
    headers: &[HeaderInput],
    kept: impl Iterator<Item = &'a str>,
) -> Result<(), CoreError> {
    let kept: BTreeSet<String> = kept.map(str::to_ascii_lowercase).collect();
    if headers
        .iter()
        .any(|header| header.value.is_none() && !kept.contains(&header.name.to_ascii_lowercase()))
    {
        return Err(unknown_header());
    }
    Ok(())
}

/// The header names of a reported provider, from `headers` or, for a
/// plugin that reports names only, `headerNames`.
pub(super) fn names(provider: &Provider) -> impl Iterator<Item = &str> {
    provider
        .headers
        .iter()
        .map(|header| header.name.as_str())
        .chain(provider.header_names.iter().map(String::as_str))
}

/// Whether a re-read provider holds the headers a change gave: the same
/// names, ASCII case ignored, and a set value for each header given one,
/// where the plugin reports values.
pub(super) fn show_in(headers: &[HeaderInput], provider: &Provider) -> bool {
    let wanted = folded(headers.iter().map(|header| header.name.as_str()));
    let found = folded(names(provider));
    if wanted.is_none() || wanted != found {
        return false;
    }
    headers
        .iter()
        .filter(|header| header.value.is_some())
        .all(|header| {
            provider.headers.is_empty()
                || provider
                    .headers
                    .iter()
                    .any(|found| found.name.eq_ignore_ascii_case(&header.name) && found.value_set)
        })
}
