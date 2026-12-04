//! The environment variables of the agent library: names with values the
//! user keeps once and puts into the agents whose CLI gives them to the
//! processes it starts.
//!
//! An agent's plugin says in `read` which declared file holds the CLI's
//! variables (`targets.environment`), such as a settings file's block of
//! them, and puts or removes one there through `edit`, on a staged copy
//! like an MCP server. A variable is on for an agent when the agent holds
//! it with the library's value.
//!
//! Values are secrets, kept and handled like the values of an MCP server's
//! variables (`servers` module): `library.json`, which Core writes
//! owner-only, holds them; a put hands one to the plugin's `edit` in
//! memory; the plugin's `read` reports them so Core can tell whether an
//! agent holds the library's variable and can import one. Answers carry a
//! variable's name and whether it has a value, never the value, and no
//! log, error or debug output shows one.

use super::documents::ITEM_EXISTS;
use super::servers::SecretValue;
use super::{
    check_optional_name, invalid_change, invalid_library, not_in_agent, read_snapshot, refusal,
    revision_changed, AgentPaths, Check, Config, Library, LibraryData, Origin, Snapshot,
    MAX_NAME_CHARS,
};
use crate::catalog::CatalogAgent;
use crate::Runtime;
use lithe_plugin_agents::ConfigurationDeclaration;
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Most variables in the library, and most one `read` reports.
pub(super) const MAX_VARIABLES: usize = 256;
/// Longest note, in characters.
const MAX_NOTE_CHARS: usize = 1024;
/// The refusal and reason of a variable without a value in the library.
const VALUE_MISSING: &str = "agentLibrary.valueMissing";

/// Whether `name` names an environment variable: 1 to 128 ASCII letters,
/// digits and `_`, not starting with a digit.
fn is_variable_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_CHARS
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// An environment variable of the library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "LibraryVariableIn", rename_all = "camelCase")]
pub(super) struct LibraryVariable {
    pub name: String,
    /// The value; `None` for one imported from an agent whose plugin did not
    /// report it, which goes into no agent until the user gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<SecretValue>,
    /// The user's own word on what the variable is for; never written into
    /// an agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The name the variable had in the library a save was read at, so the
    /// save keeps the value of a renamed variable. Only a save may hold it:
    /// it is never written, and `load` refuses a `library.json` that has it.
    #[serde(default, skip_serializing)]
    pub renamed_from: Option<String>,
}

/// A library variable as a save gives it. `valueSet` is what a read
/// answered and is ignored, so the host can send back what it read.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LibraryVariableIn {
    name: String,
    #[serde(default)]
    value: Option<SecretValue>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    renamed_from: Option<String>,
    #[serde(default, rename = "valueSet")]
    _value_set: Option<bool>,
}

impl From<LibraryVariableIn> for LibraryVariable {
    fn from(variable: LibraryVariableIn) -> Self {
        Self {
            name: variable.name,
            value: variable.value,
            note: variable.note,
            renamed_from: variable.renamed_from,
        }
    }
}

impl LibraryVariable {
    /// The variable as `agentLibrary.read` answers it: its name, whether it
    /// has a value and its note, never the value.
    pub(super) fn answer(&self) -> Value {
        let mut row = json!({ "name": self.name, "valueSet": self.value.is_some() });
        if let Some(note) = &self.note {
            row["note"] = json!(note);
        }
        row
    }
}

/// Checks the library's variables: at most [`MAX_VARIABLES`], names unique,
/// values and notes within bounds. The error names the field, never a
/// value.
pub(super) fn check_all(variables: &[LibraryVariable]) -> Check {
    if variables.len() > MAX_VARIABLES {
        return Err("environment".into());
    }
    let mut names = BTreeSet::new();
    for (index, variable) in variables.iter().enumerate() {
        let field = format!("environment[{index}]");
        if !is_variable_name(&variable.name) || !names.insert(variable.name.as_str()) {
            return Err(format!("{field}.name"));
        }
        if variable
            .value
            .as_ref()
            .is_some_and(|value| !value.is_valid_environment())
        {
            return Err(format!("{field}.value"));
        }
        if variable
            .note
            .as_deref()
            .is_some_and(|note| note.chars().count() > MAX_NOTE_CHARS || note.contains('\0'))
        {
            return Err(format!("{field}.note"));
        }
    }
    Ok(())
}

/// Gives each variable a save left without a value the value `kept`, the
/// library the save replaces, has under its name, or under `renamedFrom`.
/// `renamedFrom` goes.
pub(super) fn keep_values(variables: &mut [LibraryVariable], kept: &[LibraryVariable]) {
    for variable in variables {
        let from = variable
            .renamed_from
            .take()
            .unwrap_or_else(|| variable.name.clone());
        if variable.value.is_none() {
            variable.value = kept
                .iter()
                .find(|old| old.name == from)
                .and_then(|old| old.value.clone());
        }
    }
}

/// A variable an agent's configuration holds, as the plugin's `read`
/// reports it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct AgentVariable {
    pub name: String,
    /// The value the files hold; `None` when the plugin does not report it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<SecretValue>,
    pub origin: Origin,
    /// What set it when `origin` is `agent`, such as a CLI plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

/// Checks the variables a `read` reported.
pub(super) fn check_reported(variables: &[AgentVariable]) -> Check {
    if variables.len() > MAX_VARIABLES {
        return Err("environment".into());
    }
    for (index, variable) in variables.iter().enumerate() {
        let field = format!("environment[{index}]");
        if !is_variable_name(&variable.name) {
            return Err(format!("{field}.name"));
        }
        if variable
            .value
            .as_ref()
            .is_some_and(|value| !value.is_valid_environment())
        {
            return Err(format!("{field}.value"));
        }
        check_optional_name(variable.provider.as_deref(), &format!("{field}.provider"))?;
    }
    Ok(())
}

impl AgentVariable {
    /// Whether this copy is `variable` with its value.
    fn is(&self, variable: &LibraryVariable) -> bool {
        self.name == variable.name && variable.value.is_some() && self.value == variable.value
    }

    /// How fit a copy is for an import, lowest first: its value known and
    /// the user's own configuration, then its value known, then the
    /// user's own.
    fn import_rank(&self) -> u8 {
        match (self.value.is_some(), self.origin == Origin::User) {
            (true, true) => 0,
            (true, false) => 1,
            (false, true) => 2,
            (false, false) => 3,
        }
    }

    fn library_variable(&self) -> LibraryVariable {
        LibraryVariable {
            name: self.name.clone(),
            value: self.value.clone(),
            note: None,
            renamed_from: None,
        }
    }
}

/// Whether the library holds `copy` with its value.
fn in_library(copy: &AgentVariable, library: &[LibraryVariable]) -> bool {
    library.iter().any(|variable| copy.is(variable))
}

/// The agent's variable row of `agentLibrary.read`: its name, whether the
/// plugin reported a value, never the value, where it came from and
/// `inLibrary`.
pub(super) fn agent_row(copy: &AgentVariable, library: &[LibraryVariable]) -> Value {
    let mut row = json!({
        "name": copy.name,
        "valueSet": copy.value.is_some(),
        "origin": copy.origin,
        "inLibrary": in_library(copy, library),
    });
    if let Some(provider) = &copy.provider {
        row["provider"] = json!(provider);
    }
    row
}

/// The state of the library variable for one agent whose plugin read
/// `snapshot`, with its details when there is a reason:
///
/// - `on`: the agent holds the variable with the library's value.
/// - `conflict`: the agent holds the name with another value, or one the
///   plugin did not report; the `reason` is `agentLibrary.valueMissing` when
///   the library has no value to replace it with.
/// - `unsupported`: the agent holds none and the variable cannot be put: no
///   file for variables (`agentLibrary.noTarget`), or no value in the
///   library (`agentLibrary.valueMissing`).
/// - `off`: the agent holds none and a put would write it.
pub(super) fn state(
    variable: &LibraryVariable,
    snapshot: &Snapshot,
) -> (&'static str, Option<Value>) {
    let copies: Vec<&AgentVariable> = snapshot
        .environment
        .iter()
        .filter(|copy| copy.name == variable.name)
        .collect();
    let held = !copies.is_empty();
    let valued = variable.value.is_some();
    let (state, reason) = match () {
        _ if copies.iter().any(|copy| copy.is(variable)) => ("on", None),
        _ if held && valued => ("conflict", None),
        _ if held => ("conflict", Some(VALUE_MISSING)),
        _ if snapshot.targets.environment.is_none() => {
            ("unsupported", Some("agentLibrary.noTarget"))
        }
        _ if valued => ("off", None),
        _ => ("unsupported", Some(VALUE_MISSING)),
    };
    (state, reason.map(|reason| json!({ "reason": reason })))
}

/// The found groups of variables, in the order their first copy comes: one
/// group per name, `{name, copies, variants, inLibrary, importable,
/// importFrom?, valuesMissing?, reason?}`. Copies are told apart by their
/// values, which no group carries; a copy without a known value is like no
/// other.
pub(super) fn found(library: &LibraryData, views: &[super::AgentView]) -> Vec<Value> {
    let mut found = Vec::new();
    for view in views {
        let Some(snapshot) = &view.snapshot else {
            continue;
        };
        for (index, copy) in snapshot.environment.iter().enumerate() {
            if !in_library(copy, &library.environment) {
                found.push((view.key.as_str(), index, copy));
            }
        }
    }
    super::found::grouped(found, |(_, _, copy)| copy.name.clone())
        .into_iter()
        .map(|(name, copies)| {
            let (numbers, count) = super::found::variants(&copies, |left, right| {
                left.2.value.is_some() && left.2.value == right.2.value
            });
            let held = library.environment.iter().any(|kept| kept.name == name);
            let mut group = json!({
                "name": name,
                "copies": copies
                    .iter()
                    .zip(&numbers)
                    .map(|((agent, index, _), variant)| {
                        let mut copy = json!({ "agent": agent, "index": index, "variant": variant });
                        if held {
                            copy["differsFromLibrary"] = json!(true);
                        }
                        copy
                    })
                    .collect::<Vec<_>>(),
                "variants": count,
                "inLibrary": held,
            });
            let best = copies
                .iter()
                .min_by_key(|(_, _, copy)| copy.import_rank())
                .expect("a group has a copy");
            let from = if held {
                Err(ITEM_EXISTS)
            } else if library.environment.len() >= MAX_VARIABLES {
                Err("agentLibrary.libraryFull")
            } else {
                Ok(Some(best.0))
            };
            if from.is_ok() && best.2.value.is_none() {
                group["valuesMissing"] = json!(true);
            }
            super::found::import(&mut group, from);
            group
        })
        .collect()
}

/// The plugin's `edit` change of a put or remove of the variable `name`,
/// and the test a staged copy read back must pass; refuses a variable the
/// library does not have, one without a value, and the removal of one the
/// user's own configuration does not hold.
pub(super) fn change(
    library: &LibraryData,
    snapshot: &Snapshot,
    put: bool,
    name: &str,
) -> Result<(Value, super::ShowsChange), CoreError> {
    if put {
        let variable = library
            .environment
            .iter()
            .find(|variable| variable.name == name)
            .cloned()
            .ok_or_else(super::unknown_item)?;
        let Some(value) = variable.value.clone() else {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                VALUE_MISSING,
                "The environment variable has no value in the library.",
            ));
        };
        let change = json!({
            "category": "environment",
            "op": "put",
            "variable": { "name": variable.name, "value": value },
        });
        return Ok((
            change,
            Box::new(move |snapshot: &Snapshot| {
                snapshot.environment.iter().any(|copy| copy.is(&variable))
            }),
        ));
    }
    let own = |snapshot: &Snapshot, name: &str| {
        snapshot
            .environment
            .iter()
            .any(|copy| copy.name == name && copy.origin == Origin::User)
    };
    if !own(snapshot, name) {
        return Err(not_in_agent());
    }
    let gone = name.to_string();
    Ok((
        json!({ "category": "environment", "op": "remove", "name": name }),
        Box::new(move |snapshot: &Snapshot| !own(snapshot, &gone)),
    ))
}

impl Library {
    /// Takes the agent's variable `name` into the library at `revision`,
    /// value included: the agent's fittest copy of the name. The agent's
    /// files are not changed.
    pub(super) fn import_variable(
        &self,
        runtime: &Runtime,
        config: &Config,
        agent: &CatalogAgent,
        configuration: &ConfigurationDeclaration,
        paths: &AgentPaths,
        change: &super::Change,
    ) -> Result<Value, CoreError> {
        let (Some(name), Some(revision)) = (change.name.as_deref(), change.revision.as_deref())
        else {
            return Err(invalid_change(
                "Importing an item names it and the library revision.",
            ));
        };
        let snapshot = read_snapshot(
            &*runtime.link,
            agent,
            configuration,
            &paths.files,
            &[],
            false,
        )?;
        let copy = snapshot
            .environment
            .iter()
            .filter(|copy| copy.name == name)
            .min_by_key(|copy| copy.import_rank())
            .ok_or_else(not_in_agent)?;
        let _writing = self.lock_writing();
        let (mut library, current) = self.load(config)?;
        if current != revision {
            return Err(revision_changed());
        }
        if library.environment.iter().any(|kept| kept.name == name) {
            return Err(refusal(
                ErrorCode::EntryExists,
                ITEM_EXISTS,
                "The library already has an item of this kind and name.",
            ));
        }
        if library.environment.len() >= MAX_VARIABLES {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentLibrary.libraryFull",
                "The library holds as many items of this kind as it can.",
            ));
        }
        library.environment.push(copy.library_variable());
        if let Err(field) = library.check() {
            return Err(invalid_library(&field));
        }
        let revision = Self::store_library(config, &library)?;
        Ok(json!({ "changed": true, "revision": revision }))
    }
}
