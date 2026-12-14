//! The provider presets a plugin offers for its CLI.
//!
//! A plugin may list, in its providers `read` answer, the providers its CLI
//! can reach that it already knows: a name, an endpoint, the wire protocol
//! as the CLI names it, a default model, where the CLI reads the key from,
//! and the optional headers the vendor documents. The host shows them and
//! adds the one the user picks with an ordinary `addProvider`, the key and
//! header values the user types going with it. Core keeps no preset of its
//! own and no record of which provider came from which preset: without a
//! list from the plugin there is none.

use super::{
    check_description, check_name, is_endpoint, is_environment_name, is_provider_id, is_token,
    Check,
};
use lithe_plugin_agents::ListKeptBy;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Most presets a plugin offers for one agent.
const MAX_PRESETS: usize = 128;
/// Most optional headers one preset names.
const MAX_PRESET_HEADERS: usize = 16;

/// How the host groups a preset in its picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum PresetKind {
    /// The models' own maker.
    Vendor,
    /// A service that resells the models of many makers.
    Relay,
    /// A server running on the user's machine.
    Local,
}

/// One provider the plugin offers to add.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Preset {
    /// Follows the provider ID rules; the host offers it as the new
    /// provider's ID.
    id: String,
    name: String,
    /// One line about the provider, as the plugin words it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<PresetKind>,
    /// Absent for a provider reached at the user's own address, which the
    /// host then asks for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base_url: Option<String>,
    /// The wire protocol, as the CLI names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    protocol: Option<String>,
    /// Which of the four Lithe base wire protocols (`chatCompletions`,
    /// `responses`, `anthropicMessages`, `geminiGenerateContent`) this preset
    /// speaks, so Core can match global providers from `aiProviders.*` to this
    /// agent without branching on agent names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wire: Option<String>,
    /// The model to use with the provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    /// The environment variable the CLI reads the key from; only where the
    /// CLI keeps the list of providers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key_variable: Option<String>,
    /// The provider takes no key, or an optional one, such as a local
    /// server.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    key_optional: bool,
    /// Optional request headers the vendor documents, by name; their values
    /// are the user's to type.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    header_names: Vec<String>,
    /// Where the user makes a key, opened in the browser on the user's
    /// click.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    keys_url: Option<String>,
}

impl Preset {
    /// Base wire protocol (`chatCompletions`, `responses`, `anthropicMessages`,
    /// `geminiGenerateContent`) declared by this preset, if any.
    pub(super) fn wire(&self) -> Option<&str> {
        self.wire.as_deref()
    }

    /// CLI-side protocol token declared by this preset, if any.
    pub(super) fn protocol(&self) -> Option<&str> {
        self.protocol.as_deref()
    }

    /// Environment variable name where the CLI reads this preset's API key, if any.
    pub(super) fn key_variable(&self) -> Option<&str> {
        self.key_variable.as_deref()
    }
}

/// The presets of a providers `read` answer: at most [`MAX_PRESETS`], IDs
/// unique, each by the snapshot's rules. Where Lithe keeps the list, a
/// provider names no key variable, so a preset names none either.
pub(super) fn check(presets: &[Preset], kept_by: ListKeptBy) -> Check {
    if presets.len() > MAX_PRESETS {
        return Err("presets".into());
    }
    let mut ids = BTreeSet::new();
    for (index, preset) in presets.iter().enumerate() {
        let field = format!("presets[{index}]");
        let invalid = |name: &str| Err(format!("{field}.{name}"));
        if !is_provider_id(&preset.id) || !ids.insert(preset.id.as_str()) {
            return invalid("id");
        }
        check_name(&preset.name, &format!("{field}.name"))?;
        check_description(
            preset.description.as_deref(),
            &format!("{field}.description"),
        )?;
        if preset
            .base_url
            .as_deref()
            .is_some_and(|url| !is_endpoint(url))
        {
            return invalid("baseUrl");
        }
        if preset.protocol.as_deref().is_some_and(|p| !is_token(p)) {
            return invalid("protocol");
        }
        if preset
            .wire
            .as_deref()
            .is_some_and(|w| !super::global::is_protocol(w))
        {
            return invalid("wire");
        }
        if let Some(model) = &preset.model {
            check_name(model, &format!("{field}.model"))?;
        }
        match (&preset.key_variable, kept_by) {
            (Some(_), ListKeptBy::Lithe) => return invalid("keyVariable"),
            (Some(name), ListKeptBy::Cli) if !is_environment_name(name) => {
                return invalid("keyVariable")
            }
            _ => {}
        }
        if preset.header_names.len() > MAX_PRESET_HEADERS {
            return invalid("headerNames");
        }
        let mut names = BTreeSet::new();
        for (header, name) in preset.header_names.iter().enumerate() {
            if !super::headers::is_header_name(name) || !names.insert(name.to_ascii_lowercase()) {
                return invalid(&format!("headerNames[{header}]"));
            }
        }
        if preset
            .keys_url
            .as_deref()
            .is_some_and(|url| !is_endpoint(url))
        {
            return invalid("keysUrl");
        }
    }
    Ok(())
}
