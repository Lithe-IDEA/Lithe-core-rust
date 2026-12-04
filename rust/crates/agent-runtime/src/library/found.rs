//! The items agents hold that the library does not hold the same: the
//! groups `agentLibrary.read` answers as `found`, so the host shows one row
//! per item, whichever agents hold it, without rules of its own.
//!
//! - MCP servers are grouped by name. Two copies are the same when they
//!   start the server the same way: transport, command, arguments, URL,
//!   variables with their values, the switch, the tools left out and the
//!   timeouts. A copy is found when no library server of its name writes
//!   exactly it into its agent.
//! - Hooks are grouped by event, matcher, command and timeout in the
//!   library's terms (`hooks::terms`): a portable event and matcher where
//!   the agent's plugin declares the CLI's names for them, so the same hook
//!   in two CLIs that name its event differently is one group, and every
//!   copy of a group is the same hook. A hook is found when no library hook
//!   is it once written into its agent.
//! - Skills are grouped by name: the agents' own skill directories and
//!   links elsewhere, then the skills their CLIs installed themselves. Two
//!   copies are the same when their `SKILL.md` bytes are; a skill a CLI
//!   installed has no file Core reads and is compared by its description.
//! - Subagents, commands and rules are grouped by name, each category
//!   apart (`documents` module); environment variables by name, told apart
//!   by their values (`environment` module).
//!
//! Each copy names its agent and its place in that agent's entry, and the
//! number of the distinct copy it is (`variant`, from 0 in the order the
//! copies come). Each group says whether the library holds an item of the
//! same key, which differs from every copy found, whether the library can
//! import one and from which agent, or why it cannot, and for a server
//! whether the copy it would import lacks a variable's value
//! (`valuesMissing`). Answers never carry a variable's value: two copies
//! that differ only in a value are two variants.

use super::documents::{self, Kind};
use super::environment;
use super::hooks;
use super::servers::{import_rank, in_library, AgentServer};
use super::skills::{is_new_skill_name, no_room, NoRoom};
use super::{AgentView, LibraryData, LibrarySkill, SkillKind, MAX_HOOKS, MAX_SERVERS};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Groups `items` by `key`, in the order the first item of each comes.
pub(super) fn grouped<K: Ord + Clone, T>(items: Vec<T>, key: impl Fn(&T) -> K) -> Vec<(K, Vec<T>)> {
    let mut groups: Vec<(K, Vec<T>)> = Vec::new();
    let mut at: BTreeMap<K, usize> = BTreeMap::new();
    for item in items {
        let key = key(&item);
        let index = *at.entry(key.clone()).or_insert_with(|| {
            groups.push((key, Vec::new()));
            groups.len() - 1
        });
        groups[index].1.push(item);
    }
    groups
}

/// The variant of each of `copies`: the index, among the distinct copies
/// in order, of the first that `same` says it is; and how many there are.
pub(super) fn variants<T>(copies: &[T], same: impl Fn(&T, &T) -> bool) -> (Vec<usize>, usize) {
    let mut firsts: Vec<&T> = Vec::new();
    let numbers = copies
        .iter()
        .map(
            |copy| match firsts.iter().position(|first| same(first, copy)) {
                Some(number) => number,
                None => {
                    firsts.push(copy);
                    firsts.len() - 1
                }
            },
        )
        .collect();
    (numbers, firsts.len())
}

/// Adds what a group says about importing: `importable`, and `importFrom`
/// or the `reason` it cannot be.
pub(super) fn import(group: &mut Value, from: Result<Option<&str>, &'static str>) {
    match from {
        Ok(agent) => {
            group["importable"] = json!(true);
            if let Some(agent) = agent {
                group["importFrom"] = json!(agent);
            }
        }
        Err(reason) => {
            group["importable"] = json!(false);
            group["reason"] = json!(reason);
        }
    }
}

/// One MCP server an agent holds that the library does not.
struct FoundServer<'a> {
    agent: &'a str,
    index: usize,
    copy: &'a AgentServer,
}

fn servers(library: &LibraryData, views: &[AgentView]) -> Vec<Value> {
    let mut found = Vec::new();
    for view in views {
        let Some(snapshot) = &view.snapshot else {
            continue;
        };
        for (index, copy) in snapshot.mcp_servers.iter().enumerate() {
            if !in_library(copy, &library.mcp_servers, &view.support) {
                found.push(FoundServer {
                    agent: &view.key,
                    index,
                    copy,
                });
            }
        }
    }
    grouped(found, |server| server.copy.name.clone())
        .into_iter()
        .map(|(name, copies)| {
            let (numbers, count) = variants(&copies, |left, right| left.copy.same_as(right.copy));
            let held = library.mcp_servers.iter().any(|server| server.name == name);
            let mut group = json!({
                "name": name,
                "copies": copies
                    .iter()
                    .zip(&numbers)
                    .map(|(found, variant)| {
                        let mut copy = json!({
                            "agent": found.agent,
                            "index": found.index,
                            "variant": variant,
                        });
                        if held {
                            copy["differsFromLibrary"] = json!(true);
                        }
                        copy
                    })
                    .collect::<Vec<_>>(),
                "variants": count,
                "inLibrary": held,
            });
            // The copy an import takes from its agent is that agent's best;
            // the group offers the best agent.
            let best = copies
                .iter()
                .min_by_key(|found| import_rank(found.copy))
                .expect("a group has a copy");
            let from = if held {
                Err("agentLibrary.serverExists")
            } else if library.mcp_servers.len() >= MAX_SERVERS {
                Err("agentLibrary.libraryFull")
            } else if best.copy.library_server().check("server").is_err() {
                Err("agentLibrary.invalidLibrary")
            } else {
                Ok(Some(best.agent))
            };
            if from.is_ok() && !best.copy.values_known() {
                group["valuesMissing"] = json!(true);
            }
            import(&mut group, from);
            group
        })
        .collect()
}

/// A hook as its group knows it, in the library's terms: event, matcher
/// (none when empty), command and timeout.
type HookKey = (String, Option<String>, String, Option<u32>);

fn hooks(library: &LibraryData, views: &[AgentView]) -> Vec<Value> {
    let mut found = Vec::new();
    for view in views {
        let Some(snapshot) = &view.snapshot else {
            continue;
        };
        let declared = view.hooks.as_ref();
        for (index, hook) in snapshot.hooks.iter().enumerate() {
            if !hooks::in_library(hook, &library.hooks, declared) {
                let (event, matcher) = hooks::terms(hook, declared);
                let key: HookKey = (event, matcher, hook.command.clone(), hook.timeout_seconds);
                found.push((view.key.as_str(), index, key));
            }
        }
    }
    grouped(found, |(_, _, key)| key.clone())
        .into_iter()
        .map(|((event, matcher, command, timeout), copies)| {
            let mut group = json!({
                "event": event,
                "command": command,
                "copies": copies
                    .iter()
                    .map(|(agent, index, _)| json!({ "agent": agent, "index": index }))
                    .collect::<Vec<_>>(),
            });
            if let Some(matcher) = matcher {
                group["matcher"] = json!(matcher);
            }
            if let Some(timeout) = timeout {
                group["timeoutSeconds"] = json!(timeout);
            }
            let from = if library.hooks.len() >= MAX_HOOKS {
                Err("agentLibrary.libraryFull")
            } else {
                Ok(None)
            };
            import(&mut group, from);
            group
        })
        .collect()
}

/// What a found skill is compared by.
#[derive(Clone, PartialEq, Eq)]
enum SkillContent<'a> {
    /// The digest of a skill directory's `SKILL.md`; `None` when Core could
    /// not read it, and then the copy is like no other.
    File(Option<&'a str>),
    /// The description of a skill the CLI installed itself.
    Provided(Option<&'a str>),
}

impl SkillContent<'_> {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (SkillContent::File(Some(left)), SkillContent::File(Some(right))) => left == right,
            (SkillContent::Provided(left), SkillContent::Provided(right)) => left == right,
            _ => false,
        }
    }
}

/// One skill an agent has outside the library.
struct FoundSkill<'a> {
    agent: &'a str,
    /// `skills` for the agent's skills directory, `providedSkills` for what
    /// its CLI installed.
    source: &'static str,
    index: usize,
    name: &'a str,
    content: SkillContent<'a>,
    own: bool,
}

/// The skill groups; `entries` names everything in the library's
/// `skills/`, which a skill imported must not take the name of.
fn skills(library: &[LibrarySkill], entries: &[String], views: &[AgentView]) -> Vec<Value> {
    let mut found = Vec::new();
    for view in views {
        for (index, skill) in view.skills.iter().flatten().enumerate() {
            if skill.kind != SkillKind::Library {
                found.push(FoundSkill {
                    agent: &view.key,
                    source: "skills",
                    index,
                    name: &skill.name,
                    content: SkillContent::File(skill.digest.as_deref()),
                    own: skill.kind == SkillKind::Own,
                });
            }
        }
    }
    for view in views {
        for (index, skill) in view.snapshot.iter().flat_map(|s| &s.skills).enumerate() {
            found.push(FoundSkill {
                agent: &view.key,
                source: "providedSkills",
                index,
                name: &skill.name,
                content: SkillContent::Provided(skill.description.as_deref()),
                own: false,
            });
        }
    }
    grouped(found, |skill| skill.name.to_string())
        .into_iter()
        .map(|(name, copies)| {
            let (numbers, count) =
                variants(&copies, |left, right| left.content.same(&right.content));
            let kept = library.iter().find(|skill| skill.name == name);
            let mut group = json!({
                "name": name,
                "copies": copies
                    .iter()
                    .zip(&numbers)
                    .map(|(found, variant)| {
                        let mut copy = json!({
                            "agent": found.agent,
                            "source": found.source,
                            "index": found.index,
                            "variant": variant,
                        });
                        if let Some(kept) = kept {
                            let same = kept.digest.as_deref().is_some_and(|digest| {
                                found.content.same(&SkillContent::File(Some(digest)))
                            });
                            copy["differsFromLibrary"] = json!(!same);
                        }
                        copy
                    })
                    .collect::<Vec<_>>(),
                "variants": count,
                "inLibrary": kept.is_some(),
            });
            // The refusals `importSkill` gives, as far as the groups tell.
            let from = match (
                copies.iter().find(|found| found.own),
                no_room(library, entries, &name),
            ) {
                (_, Some(held @ (NoRoom::SkillExists | NoRoom::NameTaken))) => Err(held.code()),
                (None, _) => Err("agentLibrary.notOwnSkill"),
                (Some(_), _) if !is_new_skill_name(&name) => Err("agentLibrary.invalidSkillName"),
                (Some(_), Some(full)) => Err(full.code()),
                (Some(own), None) => Ok(Some(own.agent)),
            };
            import(&mut group, from);
            group
        })
        .collect()
}

/// `found` of `agentLibrary.read`: `{mcpServers, hooks, skills,
/// subagents, commands, rules, environment}`, the groups of each category
/// in the order their first copy comes.
pub(super) fn found(
    library: &LibraryData,
    skills_kept: &[LibrarySkill],
    skill_entries: &[String],
    views: &[AgentView],
) -> Value {
    let mut found = json!({
        "mcpServers": servers(library, views),
        "hooks": hooks(library, views),
        "skills": skills(skills_kept, skill_entries, views),
        "environment": environment::found(library, views),
    });
    for kind in Kind::ALL {
        found[kind.token()] = json!(documents::found(library, kind, views));
    }
    found
}
