//! Plans (plan API-45): each agent's model and library switches, kept under
//! a name and applied in one step (`agentPlans.*`).
//!
//! A plan covers the agents that declare configuration and whose plugins
//! are granted `agents.configuration`. For each it keeps only what the
//! plugin lets Lithe change and the user set ([`AgentPlan`]): the profile,
//! provider, model, reasoning effort and speed whose changes the manifest
//! declares, when the user's own configuration sets them; the models
//! Lithe's pickers hide, when the plugin lists models; which of the
//! library's MCP servers, hooks and skills are on, for what the plugin can
//! change; and whether the instruction file follows the library, for an
//! agent that keeps one. Which instruction sets are on, and for which
//! agents, is the library's own and is kept once per plan. What a plan
//! leaves out stays as it is when the plan is applied. A plan keeps no text,
//! no key, and no value the shared redaction rules would change: such a
//! value is left out and reported.
//!
//! Plans live in `plans.json` in the library directory, owner-only, with a
//! revision as `library.json` has; there is none until the user captures
//! one, and the file lives as long as the library directory. A value in the
//! file that looks like a key, put there outside Lithe or by rules that
//! changed since, is set aside when the file is read rather than making the
//! file unreadable: the plan answers it in `withheld`, never uses it, and
//! the next write leaves it out.
//!
//! A plan is applied through the changes that already exist, one agent
//! after another: `setProfile`, `setProvider` and the model group of
//! `agentProviders.*`, then MCP servers, hooks and skills as
//! `agentLibrary.apply` changes them, through the plugin's staged copy and
//! the backups, then the library's instruction switches and a sync of the
//! instruction files. One failure never stops the others, and the answer
//! reports each item. `agentPlans.preview` answers what applying would
//! change and a token; `agentPlans.apply` refuses, changing nothing, when
//! the agents no longer read as the token says.
//!
//! Logs carry counts, change kinds and codes, never plan names, model names
//! or any other value a plan keeps.

use super::providers::{
    check_model_ids, log_change as log_provider_change, ModelGroup, Named, PlanOrigin,
    PlanProviders, PlanSetting, MAX_HIDDEN,
};
use super::{
    agent_paths, agent_skills, check_name, configurable_agent, digest, ensure_private_directory,
    invalid_library, is_agent_key, is_item_id, is_skill_name, library_skills,
    log_change as log_library_change, read_bounded, read_failure, read_snapshot, refusal,
    require_user, too_large_file, user_action_required, write_failed, write_replacing, AgentSkill,
    Category, Change, Config, Library, LibraryData, Operation, Server, SkillKind, Snapshot,
    EMPTY_REVISION, MAX_AGENT_ENTRIES, MAX_HOOKS, MAX_LIBRARY_FILE_BYTES, MAX_SERVERS, MAX_SETS,
    MAX_SKILLS,
};
use super::{hooks, servers};
use crate::catalog::CatalogAgent;
use crate::{log, Runtime};
use lithe_diagnostics::redaction::{redact_text, RedactTextRequest};
use lithe_plugin_agents::{HooksDeclaration, McpServerSupport};
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

const PLANS_FILE: &str = "plans.json";
/// Most plans the user keeps.
const MAX_PLANS: usize = 64;
/// Longest icon token, in characters.
const MAX_ICON_CHARS: usize = 64;
/// The reason an item is left out when the agent's own item of the same
/// name is in the way: a plan never replaces or removes it.
const OWN_ITEM: &str = "agentPlans.ownItem";
/// The reason a value is left out of a plan when it is captured, or set
/// aside when the plan is read, because it looks like a key.
const SECRET_LIKE: &str = "agentPlans.secretLike";
/// The reason an item's change failed when the refusal carries no code.
const APPLY_FAILED: &str = "agentLibrary.applyFailed";

// ---------------------------------------------------------------------------
// The file.

/// What a plan keeps of one agent. A field left out, or an empty table, is
/// something the plan leaves as it is; `hiddenModels: []` is a value, the
/// pickers hiding no model.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AgentPlan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
    /// The provider as `setProvider` takes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    speed: Option<String>,
    /// Every model record Lithe's pickers hide, also of models no longer
    /// listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hidden_models: Option<Vec<String>>,
    /// Library MCP servers by name: on or off.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    mcp_servers: BTreeMap<String, bool>,
    /// Library hooks by ID: on or off.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    hooks: BTreeMap<String, bool>,
    /// Library skills by name: on or off.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    skills: BTreeMap<String, bool>,
    /// Whether the instruction file follows the library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    instructions: Option<bool>,
}

impl AgentPlan {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Sets aside every value of the plan that looks like a key, as if the
    /// plan did not keep it, and records each in `withheld`. The hidden
    /// models are one value: without one of them the list would show that
    /// model, so a list with one such ID is set aside whole.
    fn withhold(&mut self, agent: &str, withheld: &mut Vec<Withheld>) {
        for (value, item) in [
            (&mut self.profile, Item::Profile),
            (&mut self.provider, Item::Provider),
            (&mut self.model, Item::Model),
            (&mut self.effort, Item::Effort),
            (&mut self.speed, Item::Speed),
        ] {
            if value.as_deref().is_some_and(looks_secret) {
                *value = None;
                withheld.push(Withheld::new(Some(agent), item.token(), None));
            }
        }
        if self
            .hidden_models
            .as_ref()
            .is_some_and(|hidden| hidden.iter().any(|id| looks_secret(id)))
        {
            self.hidden_models = None;
            withheld.push(Withheld::new(Some(agent), Item::ModelShown.token(), None));
        }
        for (switches, item) in [
            (&mut self.mcp_servers, Item::McpServer),
            (&mut self.hooks, Item::Hook),
            (&mut self.skills, Item::Skill),
        ] {
            switches.retain(|name, _| {
                let kept = !looks_secret(name);
                if !kept {
                    withheld.push(Withheld::new(Some(agent), item.token(), None));
                }
                kept
            });
        }
    }

    fn check(&self) -> Result<(), String> {
        for (value, field) in [
            (&self.profile, "profile"),
            (&self.provider, "provider"),
            (&self.model, "model"),
            (&self.effort, "effort"),
            (&self.speed, "speed"),
        ] {
            if let Some(value) = value {
                check_name(value, field)?;
            }
        }
        if let Some(hidden) = &self.hidden_models {
            check_model_ids(hidden, "hiddenModels", MAX_HIDDEN)?;
        }
        if self.mcp_servers.len() > MAX_SERVERS
            || !self
                .mcp_servers
                .keys()
                .all(|name| check_name(name, "").is_ok())
        {
            return Err("mcpServers".into());
        }
        if self.hooks.len() > MAX_HOOKS || !self.hooks.keys().all(|id| is_item_id(id)) {
            return Err("hooks".into());
        }
        if self.skills.len() > MAX_SKILLS || !self.skills.keys().all(|name| is_skill_name(name)) {
            return Err("skills".into());
        }
        Ok(())
    }
}

/// An instruction set's switch as a plan keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SetSwitch {
    on: bool,
    /// The agent keys the set gives its text to; empty is every agent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    agents: Vec<String>,
}

impl SetSwitch {
    fn same(&self, other: &SetSwitch) -> bool {
        self.on == other.on
            && self.agents.iter().collect::<BTreeSet<_>>()
                == other.agents.iter().collect::<BTreeSet<_>>()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Plan {
    id: String,
    name: String,
    /// A token the host chose to draw the plan with, opaque to Core.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    created_at_ms: i64,
    /// When the agents' state was last captured into the plan.
    captured_at_ms: i64,
    /// By agent key, `<pluginID>/<agentID>`.
    agents: BTreeMap<String, AgentPlan>,
    /// The library's instruction sets by ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    instruction_sets: BTreeMap<String, SetSwitch>,
    /// What Core set aside when it read the plan because it looked like a
    /// key. Kept until the user captures the plan again, or, for the name
    /// and icon, updates them, so the host can ask for that.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    withheld: Vec<Withheld>,
}

/// One thing a plan no longer holds because it looked like a key: never
/// used, and not written back. Neither `agent` nor `key` is ever a value
/// that looks like a key; one that would is left out.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Withheld {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
    item: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    /// Always `agentPlans.secretLike`.
    reason: String,
}

impl Withheld {
    fn new(agent: Option<&str>, item: &str, key: Option<&str>) -> Self {
        Self {
            agent: agent
                .filter(|agent| !looks_secret(agent))
                .map(str::to_string),
            item: item.to_string(),
            key: key.filter(|key| !looks_secret(key)).map(str::to_string),
            reason: SECRET_LIKE.to_string(),
        }
    }

    fn check(&self) -> bool {
        is_withheld_item(&self.item)
            && self.reason == SECRET_LIKE
            && self.agent.as_deref().is_none_or(is_agent_key)
            && self
                .key
                .as_deref()
                .is_none_or(|key| check_name(key, "").is_ok())
    }

    /// Whether this is the plan's own name or icon, which an update
    /// replaces; anything else a capture replaces.
    fn is_label(&self) -> bool {
        matches!(self.item.as_str(), "name" | "icon")
    }
}

impl Plan {
    fn check(&self) -> Result<(), String> {
        if !is_item_id(&self.id) {
            return Err("id".into());
        }
        check_name(&self.name, "name")?;
        if let Some(icon) = &self.icon {
            check_icon(icon).map_err(|()| "icon".to_string())?;
        }
        if self.agents.len() > MAX_AGENT_ENTRIES {
            return Err("agents".into());
        }
        for (key, agent) in &self.agents {
            if !is_agent_key(key) {
                return Err(format!("agents[{key}]"));
            }
            agent
                .check()
                .map_err(|field| format!("agents[{key}].{field}"))?;
        }
        if self.instruction_sets.len() > MAX_SETS {
            return Err("instructionSets".into());
        }
        for (id, set) in &self.instruction_sets {
            let mut agents = BTreeSet::new();
            if !is_item_id(id)
                || set.agents.len() > MAX_AGENT_ENTRIES
                || !set
                    .agents
                    .iter()
                    .all(|key| is_agent_key(key) && agents.insert(key.as_str()))
            {
                return Err(format!("instructionSets[{id}]"));
            }
        }
        if !self.withheld.iter().all(Withheld::check) {
            return Err("withheld".into());
        }
        Ok(())
    }

    /// Sets aside every value of the plan, other than its name, that looks
    /// like a key; see [`PlansFile::withhold`]. An instruction set's switch
    /// is one value: without one of its agents it could reach every agent.
    fn withhold_values(&mut self) {
        let mut withheld = Vec::new();
        if self.icon.as_deref().is_some_and(looks_secret) {
            self.icon = None;
            withheld.push(Withheld::new(None, "icon", None));
        }
        self.agents.retain(|key, _| {
            let kept = !looks_secret(key);
            if !kept {
                withheld.push(Withheld::new(None, "agent", None));
            }
            kept
        });
        for (key, agent) in &mut self.agents {
            agent.withhold(key, &mut withheld);
        }
        self.instruction_sets.retain(|id, set| {
            let kept = !looks_secret(id) && !set.agents.iter().any(|key| looks_secret(key));
            if !kept {
                withheld.push(Withheld::new(None, Item::InstructionSet.token(), Some(id)));
            }
            kept
        });
        // A record kept from before whose agent or key now looks like a key
        // loses it.
        for entry in &mut self.withheld {
            *entry = Withheld::new(entry.agent.as_deref(), &entry.item, entry.key.as_deref());
        }
        self.withheld.extend(withheld);
        self.withheld.sort();
        self.withheld.dedup();
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlansFile {
    version: u32,
    plans: Vec<Plan>,
}

impl PlansFile {
    fn check(&self) -> Result<(), String> {
        if self.version != 0 {
            return Err("version".into());
        }
        if self.plans.len() > MAX_PLANS {
            return Err("plans".into());
        }
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        for plan in &self.plans {
            plan.check()?;
            if !ids.insert(plan.id.as_str()) || !names.insert(plan.name.as_str()) {
                return Err("plans".into());
            }
        }
        Ok(())
    }

    /// Sets aside, in memory, every value of the plans that looks like a
    /// key, so one such value never makes the whole file unreadable: it is
    /// not previewed, applied or compared, and the next write leaves it
    /// out. A name that looks like a key becomes the plan's ID, made unique
    /// among the names, since a plan always has one. The file is never
    /// written for this alone.
    fn withhold(&mut self) {
        let mut names: BTreeSet<String> = self
            .plans
            .iter()
            .filter(|plan| !looks_secret(&plan.name))
            .map(|plan| plan.name.clone())
            .collect();
        for plan in &mut self.plans {
            plan.withhold_values();
            if looks_secret(&plan.name) {
                let mut name = plan.id.clone();
                let mut suffix = 2;
                while names.contains(&name) {
                    name = format!("{} {suffix}", plan.id);
                    suffix += 1;
                }
                names.insert(name.clone());
                plan.name = name;
                plan.withheld.push(Withheld::new(None, "name", None));
                plan.withheld.sort();
                plan.withheld.dedup();
            }
        }
    }

    fn find(&self, id: &str) -> Result<&Plan, CoreError> {
        self.plans
            .iter()
            .find(|plan| plan.id == id)
            .ok_or_else(unknown_plan)
    }

    fn find_mut(&mut self, id: &str) -> Result<&mut Plan, CoreError> {
        self.plans
            .iter_mut()
            .find(|plan| plan.id == id)
            .ok_or_else(unknown_plan)
    }

    /// Refuses `name` when a plan other than `except` has it.
    fn check_free(&self, name: &str, except: Option<&str>) -> Result<(), CoreError> {
        if self
            .plans
            .iter()
            .any(|plan| plan.name == name && Some(plan.id.as_str()) != except)
        {
            return Err(refusal(
                ErrorCode::EntryExists,
                "agentPlans.nameExists",
                "Another plan has this name.",
            ));
        }
        Ok(())
    }

    /// A new plan ID no plan has.
    fn new_id(&self) -> String {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let seed = format!(
                "{}-{}-{}",
                crate::now_ms(),
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let id = format!("plan-{}", &digest(seed.as_bytes())[..16]);
            if self.plans.iter().all(|plan| plan.id != id) {
                return id;
            }
        }
    }
}

/// Whether the shared redaction rules would change `value`, so it may be a
/// key, a token or another secret.
fn looks_secret(value: &str) -> bool {
    redact_text(RedactTextRequest {
        text: value.to_string(),
    })
    .redacted
        != value
}

fn check_icon(icon: &str) -> Result<(), ()> {
    let count = icon.chars().count();
    if count == 0
        || count > MAX_ICON_CHARS
        || icon.trim() != icon
        || icon.chars().any(char::is_control)
    {
        return Err(());
    }
    Ok(())
}

/// Checks the name and icon a request gives a plan: first their rules, then
/// that neither looks like a key.
fn check_label(name: &str, icon: Option<&str>) -> Result<(), CoreError> {
    check_name(name, "").map_err(|_| invalid_name())?;
    if looks_secret(name) {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agentPlans.secretLikeName",
            "A plan name must not look like a key or a token.",
        ));
    }
    if let Some(icon) = icon {
        check_icon(icon).map_err(|()| invalid_icon())?;
        if looks_secret(icon) {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentPlans.secretLikeIcon",
                "A plan icon must not look like a key or a token.",
            ));
        }
    }
    Ok(())
}

/// The plans and their revision: the SHA-256 of the file, or `empty`.
/// Values that look like keys are set aside in memory, never in the file.
fn load_plans(config: &Config) -> Result<(PlansFile, String), CoreError> {
    let path = config.directory.join(PLANS_FILE);
    let Some(bytes) = read_bounded(&path, MAX_LIBRARY_FILE_BYTES).map_err(read_failure)? else {
        return Ok((PlansFile::default(), EMPTY_REVISION.to_string()));
    };
    let mut file = serde_json::from_slice::<PlansFile>(&bytes)
        .ok()
        .filter(|file| file.check().is_ok())
        .ok_or_else(|| {
            refusal(
                ErrorCode::ParseFailed,
                "agentPlans.invalidPlansFile",
                "The plans file is not one Lithe reads.",
            )
        })?;
    file.withhold();
    Ok((file, digest(&bytes)))
}

/// Replaces `plans.json` and answers its new revision; plans larger than
/// Core reads back are refused unwritten, as a file too large to read.
/// Callers hold the writing lock.
fn store_plans(config: &Config, file: &PlansFile) -> Result<String, CoreError> {
    let bytes = serde_json::to_vec_pretty(file).map_err(|_| write_failed())?;
    if bytes.len() as u64 > MAX_LIBRARY_FILE_BYTES {
        return Err(too_large_file());
    }
    ensure_private_directory(&config.directory)?;
    write_replacing(&config.directory.join(PLANS_FILE), &bytes).map_err(|_| write_failed())?;
    Ok(digest(&bytes))
}

fn unknown_plan() -> CoreError {
    refusal(
        ErrorCode::EntryNotFound,
        "agentPlans.unknownPlan",
        "No plan has this ID.",
    )
}

fn revision_changed() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentPlans.revisionChanged",
        "The plans changed since they were read.",
    )
}

fn invalid_name() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentPlans.invalidName",
        "A plan name is 1–128 characters without leading or trailing spaces or control characters.",
    )
}

fn invalid_icon() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentPlans.invalidIcon",
        "A plan icon is 1–64 characters without leading or trailing spaces or control characters.",
    )
}

/// A capture whose plan would hold more at `field` than a plan keeps.
fn plan_too_large(field: &str) -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentPlans.planTooLarge",
        &format!("What the agents have now is more than a plan keeps at {field}."),
    )
}

fn invalid_request(message: &str) -> CoreError {
    refusal(ErrorCode::InvalidRequest, "agents.invalidPayload", message)
}

// ---------------------------------------------------------------------------
// What an agent has now.

/// The library as a plan compares with it: `library.json`, and the skills in
/// `skills/`, by name.
struct LibraryView {
    data: LibraryData,
    skills: BTreeSet<String>,
}

impl LibraryView {
    fn new(data: LibraryData, config: &Config) -> Self {
        let skills = library_skills(&config.directory)
            .into_iter()
            .map(|skill| skill.name)
            .collect();
        Self { data, skills }
    }
}

/// What an agent has now, as a plan keeps and compares it.
struct Observed {
    agent: CatalogAgent,
    /// None when the plugin does not report models and providers.
    providers: Option<PlanProviders>,
    /// What the agent's files hold; none when the plugin cannot change MCP
    /// servers and hooks.
    snapshot: Option<Snapshot>,
    /// What the agent's MCP servers take, as its plugin declares.
    support: McpServerSupport,
    /// What the agent's CLI calls the portable hook events, as its plugin
    /// declares; `None` when it declares none.
    hooks: Option<HooksDeclaration>,
    /// None when the agent keeps no skills directory.
    skills: Option<Vec<AgentSkill>>,
    /// Whether the instruction file follows the library; none when the
    /// agent keeps no instruction file.
    follows: Option<bool>,
}

/// One agent as a plan reaches it.
enum Reach {
    Observed(Box<Observed>),
    /// Not installed, or its plugin not granted `agents.configuration`:
    /// the refusal code.
    Skipped(String),
    /// Reading it failed: the refusal code.
    Unreadable(String),
}

fn reason(error: &CoreError, fallback: &str) -> String {
    error
        .details
        .clone()
        .unwrap_or_else(|| fallback.to_string())
}

/// Whether the library's server is on for the agent, as the library reads
/// it; none when the agent's own server of the same name is in the way.
fn server_state(snapshot: &Snapshot, server: &Server, support: &McpServerSupport) -> Option<bool> {
    match servers::state(server, support, snapshot).0 {
        "on" => Some(true),
        "conflict" => None,
        _ => Some(false),
    }
}

/// Whether the library's skill is linked into the agent; none when the
/// agent's own skill of the same name is in the way.
fn skill_state(skills: &[AgentSkill], name: &str) -> Option<bool> {
    match skills.iter().find(|skill| skill.name == name) {
        Some(skill) if skill.kind == SkillKind::Library => Some(true),
        Some(_) => None,
        None => Some(false),
    }
}

impl Library {
    /// The agent `key` as a plan reaches it.
    fn reach(&self, runtime: &Runtime, config: &Config, library: &LibraryData, key: &str) -> Reach {
        let agent = match configurable_agent(runtime, key) {
            Ok(agent) => agent,
            Err(error) => return Reach::Skipped(reason(&error, "agentLibrary.unknownAgent")),
        };
        match self.observe(runtime, config, library, agent) {
            Ok(observed) => Reach::Observed(Box::new(observed)),
            Err(error) => Reach::Unreadable(reason(&error, "agentLibrary.readFailed")),
        }
    }

    /// Reads what the agent has now through its plugin and from its files.
    fn observe(
        &self,
        runtime: &Runtime,
        config: &Config,
        library: &LibraryData,
        agent: CatalogAgent,
    ) -> Result<Observed, CoreError> {
        let configuration = agent
            .agent
            .configuration
            .clone()
            .expect("configurable agents declare configuration");
        let paths = agent_paths(config, &configuration);
        let providers = self.plan_providers(runtime, config, &agent, &paths)?;
        let snapshot = if configuration.read.is_some() && configuration.edit.is_some() {
            Some(read_snapshot(
                &*runtime.link,
                &agent,
                &configuration,
                &paths.files,
                &[],
                false,
            )?)
        } else {
            None
        };
        let skills = match &paths.skills {
            Some(root) => Some(agent_skills(root, &config.directory).map_err(read_failure)?),
            None => None,
        };
        let follows = paths
            .instructions
            .as_ref()
            .map(|_| library.instructions.follows(&agent.record_key()));
        Ok(Observed {
            agent,
            providers,
            snapshot,
            support: configuration.mcp_server_support(),
            hooks: configuration.hooks.clone(),
            skills,
            follows,
        })
    }
}

// ---------------------------------------------------------------------------
// Items.

/// One thing a plan sets for an agent, as answers name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Item {
    Profile,
    Provider,
    Model,
    Effort,
    Speed,
    /// Whether Lithe's pickers show a model, by model ID.
    ModelShown,
    McpServer,
    Hook,
    Skill,
    /// Whether the instruction file follows the library.
    Instructions,
    /// An instruction set's switch, by set ID.
    InstructionSet,
}

impl Item {
    #[cfg(test)]
    const ALL: [Item; 11] = [
        Item::Profile,
        Item::Provider,
        Item::Model,
        Item::Effort,
        Item::Speed,
        Item::ModelShown,
        Item::McpServer,
        Item::Hook,
        Item::Skill,
        Item::Instructions,
        Item::InstructionSet,
    ];

    fn token(self) -> &'static str {
        match self {
            Item::Profile => "profile",
            Item::Provider => "provider",
            Item::Model => "model",
            Item::Effort => "effort",
            Item::Speed => "speed",
            Item::ModelShown => "modelShown",
            Item::McpServer => "mcpServer",
            Item::Hook => "hook",
            Item::Skill => "skill",
            Item::Instructions => "instructions",
            Item::InstructionSet => "instructionSet",
        }
    }
}

/// The tokens of `item` in the plan answers.
#[cfg(test)]
pub(crate) fn item_tokens() -> Vec<&'static str> {
    Item::ALL.iter().map(|item| item.token()).collect()
}

/// What a plan's `withheld` names besides the items whose value or key may
/// look like a key: the plan's name and icon, and an agent whose key does.
const WITHHELD_LABELS: [&str; 3] = ["name", "icon", "agent"];

/// The items whose value or key may look like a key; `instructions` is a
/// switch alone.
const WITHHELD_ITEMS: [Item; 10] = [
    Item::Profile,
    Item::Provider,
    Item::Model,
    Item::Effort,
    Item::Speed,
    Item::ModelShown,
    Item::McpServer,
    Item::Hook,
    Item::Skill,
    Item::InstructionSet,
];

fn is_withheld_item(token: &str) -> bool {
    WITHHELD_LABELS.contains(&token) || WITHHELD_ITEMS.iter().any(|item| item.token() == token)
}

/// The tokens of `item` in a plan's `withheld`.
#[cfg(test)]
pub(crate) fn withheld_tokens() -> Vec<&'static str> {
    WITHHELD_LABELS
        .into_iter()
        .chain(WITHHELD_ITEMS.iter().map(|item| item.token()))
        .collect()
}

/// One item applying a plan would change: from what is in use to what the
/// plan keeps.
#[derive(Debug, Clone)]
struct ItemChange {
    item: Item,
    key: Option<String>,
    from: Value,
    to: Value,
}

impl ItemChange {
    fn answer(&self) -> Value {
        let mut entry = json!({ "item": self.item.token(), "from": self.from, "to": self.to });
        if let Some(key) = &self.key {
            entry["key"] = json!(key);
        }
        entry
    }

    fn to_text(&self) -> String {
        self.to.as_str().unwrap_or_default().to_string()
    }
}

/// One item a plan keeps that is left as it is, and why.
#[derive(Debug, Clone)]
struct Skipped {
    item: Item,
    key: Option<String>,
    reason: String,
}

impl Skipped {
    fn answer(&self) -> Value {
        let mut entry = json!({ "item": self.item.token(), "reason": self.reason });
        if let Some(key) = &self.key {
            entry["key"] = json!(key);
        }
        entry
    }
}

/// What applying a plan would do to one agent, or to the library's own
/// switches.
#[derive(Debug, Default)]
struct Diff {
    changes: Vec<ItemChange>,
    skipped: Vec<Skipped>,
    /// Items compared with what is in use, changed or not.
    compared: usize,
}

impl Diff {
    fn skip(&mut self, item: Item, key: Option<&str>, reason: &str) {
        self.skipped.push(Skipped {
            item,
            key: key.map(str::to_string),
            reason: reason.to_string(),
        });
    }

    fn compare(&mut self, item: Item, key: Option<&str>, from: Value, to: Value) {
        self.compared += 1;
        if from != to {
            self.changes.push(ItemChange {
                item,
                key: key.map(str::to_string),
                from,
                to,
            });
        }
    }

    fn skips(&self, item: Item) -> bool {
        self.skipped.iter().any(|skipped| skipped.item == item)
    }
}

// ---------------------------------------------------------------------------
// Capturing.

/// What a capture left out of one agent.
struct Left<'a> {
    agent: &'a str,
    entries: &'a mut Vec<Value>,
}

impl Left<'_> {
    /// Reports `item` left out for `reason`, by its key unless the key looks
    /// like a key itself.
    fn out(&mut self, item: Item, key: Option<&str>, reason: &str) {
        let mut entry = json!({ "agent": self.agent, "item": item.token(), "reason": reason });
        if let Some(key) = key.filter(|key| !looks_secret(key)) {
            entry["key"] = json!(key);
        }
        self.entries.push(entry);
    }

    /// Whether `value` may be kept; a value that looks like a key is left
    /// out and reported by its kind alone, since the item's key may be the
    /// value itself.
    fn keeps(&mut self, item: Item, value: &str) -> bool {
        if looks_secret(value) {
            self.out(item, None, SECRET_LIKE);
            return false;
        }
        true
    }
}

/// The value of a setting the plan keeps: the user's own, when the plugin
/// declares the change that sets it.
fn kept_setting(setting: Option<&PlanSetting>, item: Item, left: &mut Left) -> Option<String> {
    let setting = setting?;
    let value = setting.current.as_deref()?;
    match setting.origin {
        PlanOrigin::Own => left.keeps(item, value).then(|| value.to_string()),
        PlanOrigin::Environment => {
            left.out(item, None, "agentProviders.overridden");
            None
        }
        PlanOrigin::Follows => None,
    }
}

/// What a plan keeps of `observed`, given the library; what it leaves out
/// for a reason the user should know goes to `left`.
fn capture_agent(observed: &Observed, library: &LibraryView, left: &mut Left) -> AgentPlan {
    let mut plan = AgentPlan::default();
    if let Some(providers) = &observed.providers {
        plan.profile = kept_setting(providers.profile.as_ref(), Item::Profile, left);
        plan.provider = kept_setting(providers.provider.as_ref(), Item::Provider, left);
        plan.model = kept_setting(providers.model.as_ref(), Item::Model, left);
        plan.effort = kept_setting(providers.effort.as_ref(), Item::Effort, left);
        plan.speed = kept_setting(providers.speed.as_ref(), Item::Speed, left);
        if providers.lists_models {
            let hidden: Vec<String> = providers
                .hidden
                .iter()
                .filter(|id| left.keeps(Item::ModelShown, id))
                .cloned()
                .collect();
            plan.hidden_models = Some(hidden);
        }
    }
    if let Some(snapshot) = &observed.snapshot {
        if snapshot.targets.mcp_servers.is_some() {
            for server in &library.data.mcp_servers {
                let name = server.name.as_str();
                match server_state(snapshot, server, &observed.support) {
                    None => left.out(Item::McpServer, Some(name), OWN_ITEM),
                    Some(on) => {
                        if left.keeps(Item::McpServer, name) {
                            plan.mcp_servers.insert(name.to_string(), on);
                        }
                    }
                }
            }
        }
        if snapshot.targets.hooks.is_some() {
            for hook in &library.data.hooks {
                let (state, _) = hooks::state(hook, observed.hooks.as_ref(), snapshot);
                if state == "unsupported" {
                    continue;
                }
                if left.keeps(Item::Hook, &hook.id) {
                    plan.hooks.insert(hook.id.clone(), state == "on");
                }
            }
        }
    }
    if let Some(skills) = &observed.skills {
        for name in &library.skills {
            match skill_state(skills, name) {
                None => left.out(Item::Skill, Some(name), OWN_ITEM),
                Some(on) => {
                    if left.keeps(Item::Skill, name) {
                        plan.skills.insert(name.to_string(), on);
                    }
                }
            }
        }
    }
    plan.instructions = observed.follows;
    plan
}

// ---------------------------------------------------------------------------
// Comparing.

/// Compares a setting the plan keeps with the one in use.
fn compare_setting(
    diff: &mut Diff,
    item: Item,
    wanted: Option<&String>,
    setting: Option<&PlanSetting>,
) {
    let Some(wanted) = wanted else {
        return;
    };
    match setting {
        None => diff.skip(item, None, "agentProviders.unsupportedOperation"),
        Some(setting) if setting.origin == PlanOrigin::Environment => {
            diff.skip(item, None, "agentProviders.overridden");
        }
        Some(setting) => diff.compare(item, None, json!(setting.current), json!(wanted)),
    }
}

/// What applying `plan` would change in `observed`.
fn diff_agent(plan: &AgentPlan, observed: &Observed, library: &LibraryView) -> Diff {
    let mut diff = Diff::default();
    let settings = [
        (Item::Profile, &plan.profile),
        (Item::Provider, &plan.provider),
        (Item::Model, &plan.model),
        (Item::Effort, &plan.effort),
        (Item::Speed, &plan.speed),
    ];
    match &observed.providers {
        Some(providers) => {
            let current = [
                &providers.profile,
                &providers.provider,
                &providers.model,
                &providers.effort,
                &providers.speed,
            ];
            for ((item, wanted), setting) in settings.into_iter().zip(current) {
                compare_setting(&mut diff, item, wanted.as_ref(), setting.as_ref());
            }
            if let Some(wanted) = &plan.hidden_models {
                let now: BTreeSet<&String> = providers.hidden.iter().collect();
                let wanted: BTreeSet<&String> = wanted.iter().collect();
                diff.compared += 1;
                for id in wanted.union(&now) {
                    let (hidden_now, hidden_then) = (now.contains(id), wanted.contains(id));
                    if hidden_now != hidden_then {
                        diff.changes.push(ItemChange {
                            item: Item::ModelShown,
                            key: Some((*id).clone()),
                            from: json!(!hidden_now),
                            to: json!(!hidden_then),
                        });
                    }
                }
            }
        }
        None => {
            for (item, wanted) in settings {
                if wanted.is_some() {
                    diff.skip(item, None, "agentProviders.notDeclared");
                }
            }
            if plan.hidden_models.is_some() {
                diff.skip(Item::ModelShown, None, "agentProviders.notDeclared");
            }
        }
    }

    for (name, &on) in &plan.mcp_servers {
        let key = Some(name.as_str());
        let Some(server) = library.data.mcp_servers.iter().find(|s| s.name == *name) else {
            diff.skip(Item::McpServer, key, "agentLibrary.unknownItem");
            continue;
        };
        let Some(snapshot) = &observed.snapshot else {
            diff.skip(Item::McpServer, key, "agentLibrary.notEditable");
            continue;
        };
        if snapshot.targets.mcp_servers.is_none() {
            diff.skip(Item::McpServer, key, "agentLibrary.noTarget");
            continue;
        }
        match server_state(snapshot, server, &observed.support) {
            None => diff.skip(Item::McpServer, key, OWN_ITEM),
            Some(now) => diff.compare(Item::McpServer, key, json!(now), json!(on)),
        }
    }
    for (id, &on) in &plan.hooks {
        let key = Some(id.as_str());
        let Some(hook) = library.data.hooks.iter().find(|hook| hook.id == *id) else {
            diff.skip(Item::Hook, key, "agentLibrary.unknownItem");
            continue;
        };
        let Some(snapshot) = &observed.snapshot else {
            diff.skip(Item::Hook, key, "agentLibrary.notEditable");
            continue;
        };
        if snapshot.targets.hooks.is_none() {
            diff.skip(Item::Hook, key, "agentLibrary.noTarget");
            continue;
        }
        match hooks::state(hook, observed.hooks.as_ref(), snapshot) {
            ("unsupported", reason) => diff.skip(
                Item::Hook,
                key,
                reason.unwrap_or("agentLibrary.unsupportedEvent"),
            ),
            (state, _) => diff.compare(Item::Hook, key, json!(state == "on"), json!(on)),
        }
    }
    for (name, &on) in &plan.skills {
        let key = Some(name.as_str());
        if !library.skills.contains(name) {
            diff.skip(Item::Skill, key, "agentLibrary.unknownItem");
            continue;
        }
        let Some(skills) = &observed.skills else {
            diff.skip(Item::Skill, key, "agentLibrary.noSkills");
            continue;
        };
        match skill_state(skills, name) {
            None => diff.skip(Item::Skill, key, OWN_ITEM),
            Some(now) => diff.compare(Item::Skill, key, json!(now), json!(on)),
        }
    }
    if let Some(on) = plan.instructions {
        match observed.follows {
            None => diff.skip(Item::Instructions, None, "agentLibrary.noInstructions"),
            Some(now) => diff.compare(Item::Instructions, None, json!(now), json!(on)),
        }
    }
    diff
}

/// What applying `plan` would change in the library's instruction sets.
fn diff_sets(plan: &Plan, library: &LibraryData) -> Diff {
    let mut diff = Diff::default();
    for (id, wanted) in &plan.instruction_sets {
        let key = Some(id.as_str());
        let Some(set) = library.instructions.sets.iter().find(|set| set.id == *id) else {
            diff.skip(Item::InstructionSet, key, "agentLibrary.unknownItem");
            continue;
        };
        let now = SetSwitch {
            on: set.on,
            agents: set.agents.clone(),
        };
        let to = if now.same(wanted) { &now } else { wanted };
        diff.compare(Item::InstructionSet, key, json!(now), json!(to));
    }
    diff
}

/// One agent of a plan, as applying the plan would find it.
enum AgentDiff {
    Ready(Diff),
    Skipped(String),
    Unreadable(String),
}

/// What applying a plan would do: per agent, in key order, and to the
/// library's instruction sets.
struct PlanDiff {
    agents: Vec<(String, AgentDiff)>,
    sets: Diff,
}

impl PlanDiff {
    /// Whether the agents and the library are as the plan keeps them: at
    /// least one item of an agent compared, nothing to change, every agent
    /// the plan covers read unless it is not installed or not granted. The
    /// instruction sets alone never make a plan whose agents are all gone
    /// read as in use.
    fn in_use(&self) -> bool {
        let mut compared = 0;
        for (_, agent) in &self.agents {
            match agent {
                AgentDiff::Ready(diff) if diff.changes.is_empty() => compared += diff.compared,
                AgentDiff::Ready(_) | AgentDiff::Unreadable(_) => return false,
                AgentDiff::Skipped(_) => {}
            }
        }
        compared > 0 && self.sets.changes.is_empty()
    }
}

/// The agents a comparison has reached, by key, so each is read once.
type Reached = BTreeMap<String, Reach>;

impl Library {
    fn diff_plan(
        &self,
        runtime: &Runtime,
        config: &Config,
        library: &LibraryView,
        plan: &Plan,
        reached: &mut Reached,
    ) -> PlanDiff {
        let agents = plan
            .agents
            .iter()
            .map(|(key, agent_plan)| {
                let reach = reached
                    .entry(key.clone())
                    .or_insert_with(|| self.reach(runtime, config, &library.data, key));
                let diff = match reach {
                    Reach::Observed(observed) => {
                        AgentDiff::Ready(diff_agent(agent_plan, observed, library))
                    }
                    Reach::Skipped(reason) => AgentDiff::Skipped(reason.clone()),
                    Reach::Unreadable(reason) => AgentDiff::Unreadable(reason.clone()),
                };
                (key.clone(), diff)
            })
            .collect();
        PlanDiff {
            agents,
            sets: diff_sets(plan, &library.data),
        }
    }
}

/// The preview of `diff` and its token: the SHA-256 of what the preview
/// shows, with the plan's ID and when it was captured.
fn preview_answer(plan: &Plan, diff: &PlanDiff, reached: &Reached) -> (Value, String) {
    let agents: Vec<Value> = diff
        .agents
        .iter()
        .map(|(key, agent)| {
            let mut entry = json!({ "agent": key });
            if let Some(Reach::Observed(observed)) = reached.get(key) {
                entry["displayName"] = json!(observed.agent.agent.display_name);
                if let Some(icon) = &observed.agent.agent.icon {
                    entry["icon"] = json!(icon);
                }
            }
            match agent {
                AgentDiff::Ready(diff) => {
                    entry["state"] = json!(if diff.changes.is_empty() {
                        "unchanged"
                    } else {
                        "changes"
                    });
                    entry["changes"] = json!(diff
                        .changes
                        .iter()
                        .map(ItemChange::answer)
                        .collect::<Vec<_>>());
                    entry["skipped"] =
                        json!(diff.skipped.iter().map(Skipped::answer).collect::<Vec<_>>());
                }
                AgentDiff::Skipped(reason) => {
                    entry["state"] = json!("skipped");
                    entry["reason"] = json!(reason);
                }
                AgentDiff::Unreadable(reason) => {
                    entry["state"] = json!("unreadable");
                    entry["reason"] = json!(reason);
                }
            }
            entry
        })
        .collect();
    let library = json!({
        "changes": diff.sets.changes.iter().map(ItemChange::answer).collect::<Vec<_>>(),
        "skipped": diff.sets.skipped.iter().map(Skipped::answer).collect::<Vec<_>>(),
    });
    let seen = json!({
        "plan": plan.id,
        "capturedAtMs": plan.captured_at_ms,
        "agents": agents,
        "library": library,
    });
    let token = digest(&serde_json::to_vec(&seen).unwrap_or_default());
    let answer = json!({
        "plan": plan.id,
        "token": token,
        "inUse": diff.in_use(),
        "agents": seen["agents"],
        "library": seen["library"],
    });
    (answer, token)
}

// ---------------------------------------------------------------------------
// Applying.

/// One item's result in an apply answer.
fn item_result(item: Item, key: Option<&str>, outcome: &Result<Value, CoreError>) -> Value {
    let mut entry = json!({ "item": item.token() });
    if let Some(key) = key {
        entry["key"] = json!(key);
    }
    match outcome {
        Ok(answer) => {
            let changed = answer["changed"].as_bool().unwrap_or(false);
            entry["result"] = json!(if changed { "changed" } else { "unchanged" });
            if let Some(replaced) = answer.get("replaced") {
                entry["replaced"] = replaced.clone();
            }
        }
        Err(error) => {
            entry["result"] = json!("failed");
            entry["reason"] = json!(reason(error, APPLY_FAILED));
        }
    }
    entry
}

fn skipped_result(skipped: &Skipped) -> Value {
    let mut entry = skipped.answer();
    entry["result"] = json!("skipped");
    entry
}

/// An agent's result from its items' results.
fn agent_result(items: &[Value]) -> &'static str {
    let count = |result: &str| items.iter().filter(|item| item["result"] == result).count();
    match (count("changed") > 0, count("failed") > 0) {
        (true, false) => "applied",
        (true, true) => "partial",
        (false, true) => "failed",
        (false, false) => "unchanged",
    }
}

impl Library {
    /// Makes the changes `diff` lists for the agent, except whether its
    /// instruction file follows the library, in order: profile, provider,
    /// model, effort and speed as one group, the models the pickers show,
    /// MCP servers, hooks and skills. Answers each item's result.
    fn apply_agent(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        plan: &AgentPlan,
        diff: &Diff,
    ) -> Vec<Value> {
        let mut results = Vec::new();
        let changes_of = |items: &[Item]| -> Vec<&ItemChange> {
            diff.changes
                .iter()
                .filter(|change| items.contains(&change.item))
                .collect()
        };

        for (item, op, field) in [
            (Item::Profile, "setProfile", "name"),
            (Item::Provider, "setProvider", "id"),
        ] {
            for change in changes_of(&[item]) {
                let started = Instant::now();
                let body = json!({ "op": op, field: change.to_text() });
                let outcome =
                    self.apply_providers_checked(runtime, agent, op, body, Named::default());
                log_provider_change(agent, op, started, &outcome);
                results.push(item_result(
                    item,
                    None,
                    &outcome.map(|applied| applied.answer()),
                ));
            }
        }

        // The model, effort and speed go as one group, which checks every
        // change before it makes the first; a value an item leaves out (it
        // is overridden, or its change no longer declared) is not given.
        let selection = changes_of(&[Item::Model, Item::Effort, Item::Speed]);
        if !selection.is_empty() {
            let given =
                |item: Item, value: &Option<String>| value.clone().filter(|_| !diff.skips(item));
            let group = ModelGroup {
                hidden: None,
                model: given(Item::Model, &plan.model),
                effort: given(Item::Effort, &plan.effort),
                speed: given(Item::Speed, &plan.speed),
                // The provider the plan keeps beside the model, which says
                // which global provider a global model came from.
                global_provider: given(Item::Provider, &plan.provider),
            };
            let started = Instant::now();
            let outcome = self.apply_model_group(runtime, agent, group);
            log_provider_change(agent, "applyModelSettings", started, &outcome);
            let outcome = outcome.map(|applied| applied.answer());
            for change in selection {
                let mut entry = item_result(change.item, None, &outcome);
                if change.item != Item::Model {
                    if let Some(fields) = entry.as_object_mut() {
                        fields.remove("replaced");
                    }
                }
                results.push(entry);
            }
        }

        let shown = changes_of(&[Item::ModelShown]);
        if !shown.is_empty() {
            let group = ModelGroup {
                hidden: plan.hidden_models.clone(),
                ..ModelGroup::default()
            };
            let started = Instant::now();
            let outcome = self.apply_model_group(runtime, agent, group);
            log_provider_change(agent, "applyModelSettings", started, &outcome);
            let outcome = outcome.map(|applied| applied.answer());
            for change in shown {
                results.push(item_result(
                    Item::ModelShown,
                    change.key.as_deref(),
                    &outcome,
                ));
            }
        }

        for change in changes_of(&[Item::McpServer, Item::Hook, Item::Skill]) {
            let on = change.to.as_bool().unwrap_or(false);
            let key = change.key.clone().unwrap_or_default();
            let (category, op) = match (change.item, on) {
                (Item::McpServer, true) => (Category::McpServers, Operation::Put),
                (Item::McpServer, false) => (Category::McpServers, Operation::Remove),
                (Item::Hook, true) => (Category::Hooks, Operation::Put),
                (Item::Hook, false) => (Category::Hooks, Operation::Remove),
                (_, true) => (Category::Skills, Operation::Link),
                (_, false) => (Category::Skills, Operation::Unlink),
            };
            let library_change = Change {
                category,
                op,
                name: (change.item != Item::Hook).then(|| key.clone()),
                // A library hook is put and removed by its ID: Core writes and
                // finds it in the agent's own terms.
                id: (change.item == Item::Hook).then(|| key.clone()),
                hook: None,
                replace: false,
                revision: None,
            };
            let started = Instant::now();
            let outcome = self.apply_checked(runtime, agent, &library_change);
            log_library_change(agent, &library_change, started, &outcome);
            results.push(item_result(change.item, Some(&key), &outcome));
        }
        results
    }

    /// Sets the library's instruction switches: whether each agent in
    /// `follows` follows the library, and each set in `sets` that the library
    /// still has. Reads the library under the writing lock, so a save that
    /// landed meanwhile keeps everything else it changed. Answers the library
    /// when it changed.
    fn apply_switches(
        &self,
        config: &Config,
        follows: &[(String, bool)],
        sets: &BTreeMap<&str, &SetSwitch>,
    ) -> Result<Option<LibraryData>, CoreError> {
        let _writing = self.lock_writing();
        let (mut library, _) = self.load(config)?;
        let before = library.clone();
        for (key, on) in follows {
            if *on || library.instructions.agents.contains_key(key) {
                library
                    .instructions
                    .agents
                    .entry(key.clone())
                    .or_default()
                    .enabled = *on;
            }
        }
        for set in &mut library.instructions.sets {
            if let Some(wanted) = sets.get(set.id.as_str()) {
                set.on = wanted.on;
                set.agents.clone_from(&wanted.agents);
            }
        }
        if library == before {
            return Ok(None);
        }
        library.check().map_err(|field| invalid_library(&field))?;
        Self::store_library(config, &library)?;
        log(
            "agent.library.updated",
            [
                ("servers", json!(library.mcp_servers.len())),
                ("hooks", json!(library.hooks.len())),
                ("sets", json!(library.instructions.sets.len())),
            ],
        );
        Ok(Some(library))
    }
}

// ---------------------------------------------------------------------------
// Commands.

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CaptureRequest {
    revision: String,
    /// The name of a new plan.
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    /// The plan to capture again, keeping its name and icon.
    #[serde(default)]
    plan: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateRequest {
    revision: String,
    plan: String,
    name: String,
    #[serde(default)]
    icon: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DeleteRequest {
    revision: String,
    plan: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PreviewRequest {
    plan: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ApplyRequest {
    plan: String,
    token: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EmptyRequest {}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Logs a refused or failed change to the plans, or apply.
fn log_failed(change: &str, error: &CoreError) {
    log(
        "agent.plans.change_failed",
        [
            ("change", json!(change)),
            ("reason", json!(reason(error, "agentPlans.changeFailed"))),
        ],
    );
}

fn log_updated(change: &str, plans: usize, agents: usize) {
    log(
        "agent.plans.updated",
        [
            ("change", json!(change)),
            ("plans", json!(plans)),
            ("agents", json!(agents)),
        ],
    );
}

impl Library {
    /// `agentPlans.list`: the plans and their revision.
    pub fn list_plans(&self, payload: Value) -> Result<Value, CoreError> {
        let EmptyRequest {} = crate::decode(payload)?;
        let config = self.config()?;
        let (file, revision) = load_plans(&config)?;
        Ok(json!({ "revision": revision, "plans": file.plans }))
    }

    /// `agentPlans.capture`: keeps what every configurable agent has now
    /// as a new plan named `name`, or as the plan `plan`, if the plans are
    /// still at `revision`.
    pub fn capture_plan(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        let outcome = require_user(user_action_required)
            .and_then(|()| crate::decode(payload))
            .and_then(|request| self.capture_checked(runtime, request));
        match &outcome {
            Ok((_, plans, agents)) => log_updated("capture", *plans, *agents),
            Err(error) => log_failed("capture", error),
        }
        outcome.map(|(answer, _, _)| answer)
    }

    fn capture_checked(
        &self,
        runtime: &Runtime,
        request: CaptureRequest,
    ) -> Result<(Value, usize, usize), CoreError> {
        match (&request.name, &request.plan, &request.icon) {
            (Some(name), None, icon) => check_label(name, icon.as_deref())?,
            (None, Some(_), None) => {}
            _ => return Err(invalid_request(
                "A capture names a new plan, with an optional icon, or the plan to capture again.",
            )),
        }
        let config = self.config()?;
        let library = LibraryView::new(self.load(&config)?.0, &config);
        let mut skipped = Vec::new();
        let mut agents = BTreeMap::new();
        for agent in runtime.catalog.configurable() {
            let key = agent.record_key();
            if !agent.may_configure {
                skipped.push(json!({ "agent": key, "reason": "agentLibrary.notGranted" }));
                continue;
            }
            match self.observe(runtime, &config, &library.data, agent) {
                Ok(observed) => {
                    let mut left = Left {
                        agent: &key,
                        entries: &mut skipped,
                    };
                    let plan = capture_agent(&observed, &library, &mut left);
                    if !plan.is_empty() {
                        agents.insert(key, plan);
                    }
                }
                Err(error) => skipped.push(json!({
                    "agent": key,
                    "reason": reason(&error, "agentLibrary.readFailed"),
                })),
            }
        }
        if agents.is_empty() {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentPlans.nothingToCapture",
                "No agent has anything a plan keeps.",
            ));
        }
        // The library's instruction sets matter only to an agent whose
        // instruction file a plan follows.
        let mut instruction_sets = BTreeMap::new();
        if agents.values().any(|agent| agent.instructions.is_some()) {
            for set in &library.data.instructions.sets {
                if looks_secret(&set.id) || set.agents.iter().any(|key| looks_secret(key)) {
                    skipped.push(json!({
                        "item": Item::InstructionSet.token(),
                        "reason": SECRET_LIKE,
                    }));
                    continue;
                }
                instruction_sets.insert(
                    set.id.clone(),
                    SetSwitch {
                        on: set.on,
                        agents: set.agents.clone(),
                    },
                );
            }
        }
        let agent_count = agents.len();

        let _writing = self.lock_writing();
        let (mut file, revision) = load_plans(&config)?;
        if revision != request.revision {
            return Err(revision_changed());
        }
        let now = crate::now_ms();
        let id = match &request.plan {
            Some(id) => {
                let plan = file.find_mut(id)?;
                plan.agents = agents;
                plan.instruction_sets = instruction_sets;
                plan.captured_at_ms = now;
                plan.withheld.retain(Withheld::is_label);
                id.clone()
            }
            None => {
                let name = request.name.clone().unwrap_or_default();
                file.check_free(&name, None)?;
                if file.plans.len() >= MAX_PLANS {
                    return Err(refusal(
                        ErrorCode::InvalidRequest,
                        "agentPlans.tooManyPlans",
                        "Lithe keeps at most 64 plans.",
                    ));
                }
                let id = file.new_id();
                file.plans.push(Plan {
                    id: id.clone(),
                    name,
                    icon: request.icon.clone(),
                    created_at_ms: now,
                    captured_at_ms: now,
                    agents,
                    instruction_sets,
                    withheld: Vec::new(),
                });
                id
            }
        };
        file.version = 0;
        // Every value was checked as it was read, and the plans file before
        // the capture; only counts beyond a plan's limits, such as more
        // agents than a plan covers, are left.
        if let Err(field) = file.check() {
            return Err(plan_too_large(&field));
        }
        let revision = store_plans(&config, &file)?;
        let plan = file.find(&id)?;
        Ok((
            json!({ "revision": revision, "plan": plan, "skipped": skipped }),
            file.plans.len(),
            agent_count,
        ))
    }

    /// `agentPlans.update`: renames a plan and replaces its icon.
    pub fn update_plan(&self, payload: Value) -> Result<Value, CoreError> {
        let outcome = require_user(user_action_required)
            .and_then(|()| crate::decode(payload))
            .and_then(|request: UpdateRequest| {
                check_label(&request.name, request.icon.as_deref())?;
                self.change_plans(&request.revision, |file| {
                    file.check_free(&request.name, Some(&request.plan))?;
                    let plan = file.find_mut(&request.plan)?;
                    plan.name = request.name;
                    plan.icon = request.icon;
                    plan.withheld.retain(|entry| !entry.is_label());
                    Ok(plan.agents.len())
                })
            });
        match &outcome {
            Ok((_, plans, agents)) => log_updated("update", *plans, *agents),
            Err(error) => log_failed("update", error),
        }
        outcome.map(|(answer, _, _)| answer)
    }

    /// `agentPlans.delete`.
    pub fn delete_plan(&self, payload: Value) -> Result<Value, CoreError> {
        let outcome = require_user(user_action_required)
            .and_then(|()| crate::decode(payload))
            .and_then(|request: DeleteRequest| {
                self.change_plans(&request.revision, |file| {
                    file.find(&request.plan)?;
                    file.plans.retain(|plan| plan.id != request.plan);
                    Ok(0)
                })
            });
        match &outcome {
            Ok((_, plans, _)) => log_updated("delete", *plans, 0),
            Err(error) => log_failed("delete", error),
        }
        outcome.map(|(answer, _, _)| answer)
    }

    /// Changes the plans with `change` if they are still at `revision`.
    /// Answers `{revision, plans}`, how many plans there are, and what
    /// `change` answered.
    fn change_plans(
        &self,
        revision: &str,
        change: impl FnOnce(&mut PlansFile) -> Result<usize, CoreError>,
    ) -> Result<(Value, usize, usize), CoreError> {
        let config = self.config()?;
        let _writing = self.lock_writing();
        let (mut file, current) = load_plans(&config)?;
        if current != revision {
            return Err(revision_changed());
        }
        let counted = change(&mut file)?;
        let revision = store_plans(&config, &file)?;
        Ok((
            json!({ "revision": revision, "plans": file.plans }),
            file.plans.len(),
            counted,
        ))
    }

    /// `agentPlans.preview`: what applying the plan would change, per agent
    /// and in the library, without values that look like keys, and the
    /// token `agentPlans.apply` takes.
    pub fn preview_plan(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        let request: PreviewRequest = crate::decode(payload)?;
        let started = Instant::now();
        let config = self.config()?;
        let (file, _) = load_plans(&config)?;
        let plan = file.find(&request.plan)?;
        let library = LibraryView::new(self.load(&config)?.0, &config);
        let mut reached = Reached::new();
        let diff = self.diff_plan(runtime, &config, &library, plan, &mut reached);
        log_compared(1, &reached, started);
        Ok(preview_answer(plan, &diff, &reached).0)
    }

    /// `agentPlans.current`: the plans the agents and the library are as
    /// now, and the agents that could not be read to tell.
    pub fn current_plans(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        let EmptyRequest {} = crate::decode(payload)?;
        let started = Instant::now();
        let config = self.config()?;
        let (file, revision) = load_plans(&config)?;
        let library = LibraryView::new(self.load(&config)?.0, &config);
        let mut reached = Reached::new();
        let in_use: Vec<&str> = file
            .plans
            .iter()
            .filter(|plan| {
                self.diff_plan(runtime, &config, &library, plan, &mut reached)
                    .in_use()
            })
            .map(|plan| plan.id.as_str())
            .collect();
        let unread: Vec<Value> = reached
            .iter()
            .filter_map(|(key, reach)| match reach {
                Reach::Unreadable(reason) => Some(json!({ "agent": key, "reason": reason })),
                _ => None,
            })
            .collect();
        log_compared(file.plans.len(), &reached, started);
        Ok(json!({ "revision": revision, "inUse": in_use, "unread": unread }))
    }

    /// `agentPlans.apply`: applies the plan as `token` previewed it.
    pub fn apply_plan(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        let started = Instant::now();
        let outcome = require_user(user_action_required)
            .and_then(|()| crate::decode(payload))
            .and_then(|request: ApplyRequest| self.apply_plan_checked(runtime, request));
        match &outcome {
            Ok(answer) => {
                let agents = answer["agents"].as_array().cloned().unwrap_or_default();
                let count = |results: &[&str]| {
                    agents
                        .iter()
                        .filter(|agent| {
                            results.contains(&agent["result"].as_str().unwrap_or_default())
                        })
                        .count()
                };
                log(
                    "agent.plans.applied",
                    [
                        ("agents", json!(agents.len())),
                        ("changed", json!(count(&["applied", "partial"]))),
                        ("failed", json!(count(&["partial", "failed"]))),
                        ("skipped", json!(count(&["skipped"]))),
                        ("duration_ms", json!(elapsed_ms(started))),
                    ],
                );
            }
            Err(error) => log_failed("apply", error),
        }
        outcome
    }

    fn apply_plan_checked(
        &self,
        runtime: &Runtime,
        request: ApplyRequest,
    ) -> Result<Value, CoreError> {
        let config = self.config()?;
        let (file, _) = load_plans(&config)?;
        let plan = file.find(&request.plan)?;
        let library = LibraryView::new(self.load(&config)?.0, &config);
        let mut reached = Reached::new();
        let diff = self.diff_plan(runtime, &config, &library, plan, &mut reached);
        let (_, token) = preview_answer(plan, &diff, &reached);
        if token != request.token {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentPlans.stateChanged",
                "The agents or the library changed since the plan was previewed.",
            ));
        }

        let mut agents = Vec::new();
        let mut follows = Vec::new();
        for (key, agent_diff) in &diff.agents {
            let entry = match (agent_diff, reached.get(key)) {
                (AgentDiff::Ready(agent_diff), Some(Reach::Observed(observed))) => {
                    let mut items =
                        self.apply_agent(runtime, &observed.agent, &plan.agents[key], agent_diff);
                    if let Some(change) = agent_diff
                        .changes
                        .iter()
                        .find(|change| change.item == Item::Instructions)
                    {
                        follows.push((key.clone(), change.to.as_bool().unwrap_or(false)));
                    }
                    items.extend(agent_diff.skipped.iter().map(skipped_result));
                    json!({ "agent": key, "items": items })
                }
                (AgentDiff::Skipped(reason), _) => {
                    json!({ "agent": key, "result": "skipped", "reason": reason })
                }
                (AgentDiff::Unreadable(reason), _) => {
                    json!({ "agent": key, "result": "failed", "reason": reason })
                }
                // A ready diff comes only from an agent that was read.
                (AgentDiff::Ready(_), _) => {
                    json!({ "agent": key, "result": "failed", "reason": "agentLibrary.readFailed" })
                }
            };
            agents.push(entry);
        }

        // The library's own switches go last, in one save, and the
        // instruction files of the agents that follow the library are then
        // brought up to date.
        let sets: BTreeMap<&str, &SetSwitch> = diff
            .sets
            .changes
            .iter()
            .filter_map(|change| {
                let id = change.key.as_deref()?;
                Some((id, plan.instruction_sets.get(id)?))
            })
            .collect();
        let switched = if follows.is_empty() && sets.is_empty() {
            Ok(None)
        } else {
            self.apply_switches(&config, &follows, &sets)
        };
        let switch_result = |item: Item, key: Option<&str>| {
            let outcome = switched
                .as_ref()
                .map(|saved| json!({ "changed": saved.is_some() }))
                .map_err(Clone::clone);
            item_result(item, key, &outcome)
        };
        for entry in &mut agents {
            let key = entry_key(entry);
            let result = entry
                .get_mut("items")
                .and_then(Value::as_array_mut)
                .map(|items| {
                    if follows.iter().any(|(agent, _)| *agent == key) {
                        items.push(switch_result(Item::Instructions, None));
                    }
                    agent_result(items)
                });
            if let Some(result) = result {
                entry["result"] = json!(result);
            }
        }
        let mut library_results: Vec<Value> = diff
            .sets
            .changes
            .iter()
            .map(|change| switch_result(Item::InstructionSet, change.key.as_deref()))
            .collect();
        library_results.extend(diff.sets.skipped.iter().map(skipped_result));
        let instructions = match &switched {
            Ok(Some(saved)) => self.sync_instructions(runtime, &config, saved, None),
            _ => Vec::new(),
        };
        Ok(json!({
            "plan": plan.id,
            "agents": agents,
            "library": library_results,
            "instructions": instructions,
        }))
    }
}

/// The agent key of an apply answer's agent entry.
fn entry_key(entry: &Value) -> String {
    entry["agent"].as_str().unwrap_or_default().to_string()
}

fn log_compared(plans: usize, reached: &Reached, started: Instant) {
    let failed = reached
        .values()
        .filter(|reach| matches!(reach, Reach::Unreadable(_)))
        .count();
    log(
        "agent.plans.inspected",
        [
            ("plans", json!(plans)),
            ("agents", json!(reached.len())),
            ("failed", json!(failed)),
            ("duration_ms", json!(elapsed_ms(started))),
        ],
    );
}
