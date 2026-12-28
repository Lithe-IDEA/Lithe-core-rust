//! Plans: capturing each agent's model and library switches, comparing them
//! with what the agents have now, and applying them back in one step through
//! the changes that already exist.

use super::*;
use crate::library::{item_tokens, withheld_tokens};
use std::collections::BTreeSet;

const PLAN_OPERATIONS: &[&str] = &["setModel", "setEffort", "setProfile"];

/// The configuration plugin with providers on the same declared file as its
/// MCP servers and hooks, declaring `operations`.
fn plan_manifest(operations: &[&str]) -> Value {
    let mut manifest = configuration_manifest();
    manifest["agents"][0]["configuration"]["providers"] = json!({
        "read": "providers.read",
        "edit": "providers.edit",
        "operations": operations
    });
    manifest
}

/// `providers.read` of a CLI that keeps its model, effort and profile in
/// `main` beside its MCP servers and hooks. A value in the file's `env`
/// table stands for an environment variable that sets it.
fn plan_providers_read(params: &Value) -> Result<Value, AgentCallFailure> {
    let file = params["files"]
        .as_array()
        .and_then(|files| files.iter().find(|file| file["id"] == "main"))
        .ok_or_else(|| failure("plugin.params.invalid"))?;
    let config = read_file(Path::new(file["path"].as_str().unwrap()));
    let current = |key: &str, default: Option<&str>| match (
        config["env"][key].as_str(),
        config[key].as_str(),
        default,
    ) {
        (Some(id), _, _) => json!({
            "id": id,
            "source": { "layer": "environment", "variable": format!("SAMPLE_{}", key.to_uppercase()) }
        }),
        (None, Some(id), _) => json!({ "id": id, "source": { "layer": "user", "file": "main" } }),
        (None, None, Some(id)) => json!({ "id": id, "source": { "layer": "default" } }),
        (None, None, None) => Value::Null,
    };
    let mut snapshot = json!({
        "format": "litheAgentProviders",
        "version": 0,
        "providers": [{ "id": "local", "name": "Local", "builtIn": true }],
        "profiles": [{ "name": "work" }, { "name": "home" }],
        "model": current("model", Some("alpha-large")),
        "models": [
            { "id": "alpha-large", "provider": "local", "efforts": ["low", "medium", "high"], "defaultEffort": "medium" },
            { "id": "alpha-mini", "provider": "local", "efforts": ["low", "medium"], "defaultEffort": "medium" }
        ],
        "efforts": [{ "id": "low" }, { "id": "medium" }, { "id": "high" }],
        "effort": current("effort", Some("medium")),
        "targets": { "model": "main", "profile": "main" }
    });
    let profile = current("profile", None);
    if !profile.is_null() {
        snapshot["profile"] = json!({ "name": profile["id"], "source": profile["source"] });
    }
    Ok(snapshot)
}

fn plan_providers_edit(params: &Value) -> Result<Value, AgentCallFailure> {
    let staging = PathBuf::from(params["file"]["staging"].as_str().unwrap());
    let mut config = read_file(&staging);
    let before = config.clone();
    let change = &params["change"];
    match change["op"].as_str().unwrap() {
        "setModel" => {
            config["model"] = change["model"].clone();
            if let Some(effort) = change.get("effort") {
                config["effort"] = effort.clone();
            }
        }
        "setEffort" => config["effort"] = change["effort"].clone(),
        "setProfile" => config["profile"] = change["name"].clone(),
        _ => return Err(failure("plugin.params.invalid")),
    }
    let changed = config != before;
    if changed {
        fs::write(&staging, serde_json::to_vec(&config).unwrap()).unwrap();
    }
    Ok(json!({ "format": "litheAgentProvidersEdit", "version": 0, "changed": changed }))
}

fn docs_server() -> Value {
    json!({ "name": "docs", "transport": "stdio", "command": "docs-mcp", "args": ["--stdio"] })
}

/// The library's `docs` server as the agent's file holds it.
fn docs_in_agent() -> Value {
    json!({ "transport": "stdio", "command": "docs-mcp", "args": ["--stdio"] })
}

fn stop_hook() -> Value {
    json!({ "id": "check-on-stop", "event": "Stop", "command": "sample-check" })
}

fn fixture() -> Value {
    serde_json::from_str(include_str!("../../../../../fixtures/agents/plans-v1.json")).unwrap()
}

/// A library test whose plugin also reports the model, effort and profile.
struct PlanTest {
    test: LibraryTest,
    /// Whether the plugin's `providers.edit` fails.
    failing: Arc<Mutex<bool>>,
}

impl PlanTest {
    fn new(name: &str, operations: &[&str]) -> Self {
        Self::with_manifest(name, plan_manifest(operations))
    }

    fn with_manifest(name: &str, manifest: Value) -> Self {
        let test = LibraryTest::with_manifest(name, CONFIGURATION_GRANTS, manifest);
        let failing = Arc::new(Mutex::new(false));
        let fails = failing.clone();
        test.harness
            .link
            .set_answer(move |function, params| match function {
                "configuration.read" => configuration_read(params),
                "configuration.edit" => configuration_edit(params, &Edit::Apply),
                "providers.read" => plan_providers_read(params),
                "providers.edit" if *fails.lock().unwrap() => Err(failure("plugin.failed")),
                "providers.edit" => plan_providers_edit(params),
                other => sample_backend(other, params),
            });
        fs::create_dir_all(&test.library).unwrap();
        Self { test, failing }
    }

    fn run(&self, command: &str, payload: Value) -> Value {
        self.test.harness.run(command, payload)
    }

    fn refused(&self, command: &str, payload: Value) -> String {
        self.test.harness.refused(command, payload)
    }

    fn revision(&self) -> Value {
        self.run("agentPlans.list", json!({}))["revision"].clone()
    }

    fn capture(&self, name: &str) -> Value {
        self.run(
            "agentPlans.capture",
            json!({ "revision": self.revision(), "name": name }),
        )
    }

    fn preview(&self, id: &str) -> Value {
        self.run("agentPlans.preview", json!({ "plan": id }))
    }

    fn apply_previewed(&self, id: &str, token: &Value) -> Value {
        self.run("agentPlans.apply", json!({ "plan": id, "token": token }))
    }

    fn apply(&self, id: &str) -> Value {
        let token = self.preview(id)["token"].clone();
        self.apply_previewed(id, &token)
    }

    fn in_use(&self) -> Vec<String> {
        self.run("agentPlans.current", json!({}))["inUse"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_str().unwrap().to_string())
            .collect()
    }

    fn write_config(&self, config: Value) {
        fs::write(
            self.test.config_file(),
            serde_json::to_vec(&config).unwrap(),
        )
        .unwrap();
    }

    fn config(&self) -> Value {
        read_file(&self.test.config_file())
    }

    fn add_library_skill(&self, name: &str) {
        let directory = self.test.library.join("skills").join(name);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: A skill.\n---\nBody.\n"),
        )
        .unwrap();
    }

    fn show(&self, show: &[&str], hide: &[&str]) {
        self.run(
            "agentProviders.showModels",
            json!({ "agent": AGENT_KEY, "show": show, "hide": hide }),
        );
    }

    fn plans_file(&self) -> PathBuf {
        self.test.library.join("plans.json")
    }
}

/// Each change of a preview's agent entry as `(item, key, from, to)`.
fn changes(entry: &Value) -> BTreeSet<(String, String, String, String)> {
    entry["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| {
            (
                change["item"].as_str().unwrap().to_string(),
                change["key"].as_str().unwrap_or_default().to_string(),
                change["from"].to_string(),
                change["to"].to_string(),
            )
        })
        .collect()
}

fn change(item: &str, key: &str, from: Value, to: Value) -> (String, String, String, String) {
    (
        item.to_string(),
        key.to_string(),
        from.to_string(),
        to.to_string(),
    )
}

#[test]
fn there_are_no_plans_until_one_is_captured_and_nothing_to_capture_without_agents() {
    let plans = PlanTest::new("plans empty", PLAN_OPERATIONS);
    plans.run("agents.configure", json!({ "plugins": [] }));

    assert_eq!(
        plans.run("agentPlans.list", json!({})),
        json!({ "revision": "empty", "plans": [] })
    );
    assert_eq!(
        plans.run("agentPlans.current", json!({})),
        json!({ "revision": "empty", "inUse": [], "unread": [] })
    );
    assert_eq!(
        plans.refused(
            "agentPlans.capture",
            json!({ "revision": "empty", "name": "Focus" })
        ),
        "agentPlans.nothingToCapture"
    );
    assert!(
        !plans.plans_file().exists(),
        "a refused capture writes no file"
    );
}

#[test]
fn a_captured_plan_applies_back_whole_and_reads_as_current() {
    let plans = PlanTest::new("plans round trip", PLAN_OPERATIONS);
    let fixture = fixture();
    plans.add_library_skill("review");
    plans.test.save(json!({
        "mcpServers": [docs_server()],
        "hooks": [stop_hook()],
        "instructions": {
            "sets": [{ "id": "default", "name": "Default", "text": "Be brief.", "on": true }],
            "agents": { AGENT_KEY: { "enabled": true } }
        }
    }));
    plans.write_config(json!({
        "model": "alpha-mini", "effort": "low", "profile": "work",
        "servers": { "docs": docs_in_agent() },
        "hooks": [{ "event": "Stop", "command": "sample-check" }]
    }));
    assert!(plans
        .test
        .apply(json!({ "category": "skills", "op": "link", "name": "review" })));
    plans.show(&[], &["alpha-large"]);

    let (captured, logs) = capture::run(false, || plans.capture("Focus"));
    let plan = &captured["plan"];
    let id = plan["id"].as_str().unwrap().to_string();
    assert_eq!(plan["name"], "Focus");
    assert_eq!(
        plan["agents"][AGENT_KEY],
        json!({
            "profile": "work", "model": "alpha-mini", "effort": "low",
            "hiddenModels": ["alpha-large"],
            "mcpServers": { "docs": true },
            "hooks": { "check-on-stop": true },
            "skills": { "review": true },
            "instructions": true
        })
    );
    assert_eq!(
        plan["instructionSets"],
        json!({ "default": { "on": true } })
    );
    assert_eq!(captured["skipped"], json!([]));
    let updated = logs
        .iter()
        .find(|log| log.event == "agent.plans.updated")
        .expect("the capture is logged");
    assert_eq!(updated.fields["change"], json!("capture"));
    assert_eq!(updated.fields["plans"], json!(1));
    let logged = format!("{:?}", updated.fields);
    assert!(!logged.contains("Focus") && !logged.contains("alpha-mini"));
    assert_eq!(plans.in_use(), vec![id.clone()]);

    // Everything moves away from the plan.
    plans.write_config(json!({ "model": "alpha-large", "effort": "high", "profile": "home" }));
    assert!(plans
        .test
        .apply(json!({ "category": "skills", "op": "unlink", "name": "review" })));
    plans.show(&["alpha-large"], &[]);
    plans.test.save(json!({
        "mcpServers": [docs_server()],
        "hooks": [stop_hook()],
        "instructions": {
            "sets": [{ "id": "default", "name": "Default", "text": "Be brief.", "on": false }],
            "agents": { AGENT_KEY: { "enabled": false } }
        }
    }));
    fs::write(plans.test.instructions_file(), "My own notes.\n").unwrap();
    assert!(plans.in_use().is_empty());

    let preview = plans.preview(&id);
    assert_eq!(preview["inUse"], false);
    let agent = &preview["agents"][0];
    assert_eq!(agent["agent"], AGENT_KEY);
    assert_eq!(agent["displayName"], "Sample Agent");
    assert_eq!(agent["state"], "changes");
    assert_eq!(agent["skipped"], json!([]));
    assert_eq!(
        changes(agent),
        BTreeSet::from([
            change("profile", "", json!("home"), json!("work")),
            change("model", "", json!("alpha-large"), json!("alpha-mini")),
            change("effort", "", json!("high"), json!("low")),
            change("modelShown", "alpha-large", json!(true), json!(false)),
            change("mcpServer", "docs", json!(false), json!(true)),
            change("hook", "check-on-stop", json!(false), json!(true)),
            change("skill", "review", json!(false), json!(true)),
            change("instructions", "", json!(false), json!(true)),
        ])
    );
    assert_eq!(
        changes(&preview["library"]),
        BTreeSet::from([change(
            "instructionSet",
            "default",
            json!({ "on": false }),
            json!({ "on": true })
        )])
    );

    let (applied, logs) = capture::run(false, || plans.apply_previewed(&id, &preview["token"]));
    let agent = &applied["agents"][0];
    assert_eq!(agent["result"], "applied");
    let items = agent["items"].as_array().unwrap();
    assert_eq!(items.len(), 8);
    assert!(
        items.iter().all(|item| item["result"] == "changed"),
        "{items:?}"
    );
    assert_eq!(applied["library"][0]["result"], "changed");
    assert_eq!(
        applied["instructions"],
        json!([{ "agent": AGENT_KEY, "result": "written" }])
    );
    let listed = |list: &str, value: &Value| fixture[list].as_array().unwrap().contains(value);
    assert!(listed("previewStates", &preview["agents"][0]["state"]));
    assert!(listed("agentResults", &agent["result"]));
    assert!(items
        .iter()
        .all(|item| listed("itemResults", &item["result"])));
    let config = plans.config();
    assert_eq!(config["model"], "alpha-mini");
    assert_eq!(config["effort"], "low");
    assert_eq!(config["profile"], "work");
    assert_eq!(config["servers"]["docs"], docs_in_agent());
    assert_eq!(config["hooks"][0]["command"], "sample-check");
    let instructions = fs::read_to_string(plans.test.instructions_file()).unwrap();
    assert!(instructions.starts_with("My own notes.\n") && instructions.contains("Be brief."));
    let applied_log = logs
        .iter()
        .find(|log| log.event == "agent.plans.applied")
        .expect("the apply is logged");
    assert_eq!(applied_log.fields["agents"], json!(1));
    assert_eq!(applied_log.fields["changed"], json!(1));
    assert_eq!(applied_log.fields["failed"], json!(0));
    assert!(logs
        .iter()
        .any(|log| log.event == "agent.providers.change_applied"));
    assert!(logs
        .iter()
        .any(|log| log.event == "agent.library.change_applied"));
    assert!(!format!("{logs:?}").contains("alpha-mini"));
    assert_eq!(plans.in_use(), vec![id.clone()]);

    let again = plans.apply(&id);
    assert_eq!(again["agents"][0]["result"], "unchanged");
    assert_eq!(again["agents"][0]["items"], json!([]));
}

#[test]
fn one_failing_item_leaves_the_others_applied_and_is_reported() {
    let plans = PlanTest::new("plans partial", PLAN_OPERATIONS);
    plans.test.save(json!({ "mcpServers": [docs_server()] }));
    plans.write_config(json!({ "model": "alpha-mini", "servers": { "docs": docs_in_agent() } }));
    let id = plans.capture("Mini")["plan"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    plans.write_config(json!({ "model": "alpha-large" }));
    let preview = plans.preview(&id);
    *plans.failing.lock().unwrap() = true;
    let applied = plans.apply_previewed(&id, &preview["token"]);
    let agent = &applied["agents"][0];
    assert_eq!(agent["result"], "partial");
    let items = agent["items"].as_array().unwrap();
    let item = |name: &str| {
        items
            .iter()
            .find(|item| item["item"] == name)
            .unwrap_or_else(|| panic!("{name} in {items:?}"))
            .clone()
    };
    assert_eq!(
        item("model"),
        json!({ "item": "model", "result": "failed", "reason": "agentProviders.editFailed" })
    );
    assert_eq!(
        item("mcpServer"),
        json!({ "item": "mcpServer", "key": "docs", "result": "changed" })
    );
    let config = plans.config();
    assert_eq!(
        config["model"], "alpha-large",
        "the failed change wrote nothing"
    );
    assert_eq!(config["servers"]["docs"], docs_in_agent());
    assert!(plans.in_use().is_empty());

    *plans.failing.lock().unwrap() = false;
    assert_eq!(plans.apply(&id)["agents"][0]["result"], "applied");
    assert_eq!(plans.in_use(), vec![id]);
}

#[test]
fn applying_a_plan_backs_up_each_file_it_replaces() {
    let plans = PlanTest::new("plans backup", PLAN_OPERATIONS);
    plans.test.save(json!({ "mcpServers": [docs_server()] }));
    plans.write_config(json!({ "servers": { "docs": docs_in_agent() } }));
    let id = plans.capture("Docs")["plan"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        plans.test.backup().is_none(),
        "capturing writes no agent file"
    );

    let original: &[u8] = b"{\"keep\": 1}\n";
    fs::write(plans.test.config_file(), original).unwrap();
    let applied = plans.apply(&id);
    assert_eq!(applied["agents"][0]["result"], "applied");
    assert!(
        plans.test.backup().is_some(),
        "the file was backed up first"
    );
    assert_eq!(plans.test.baselines(), vec![original.to_vec()]);
    assert_eq!(plans.config()["keep"], 1, "the plugin kept the rest");
}

#[test]
fn a_plan_keeps_only_declared_values_the_user_set_and_nothing_that_looks_like_a_key() {
    let mut manifest = plan_manifest(&["setModel", "setEffort"]);
    let configuration = manifest["agents"][0]["configuration"]
        .as_object_mut()
        .unwrap();
    configuration.remove("skills");
    configuration.remove("instructions");
    let plans = PlanTest::with_manifest("plans kept", manifest);
    let secret = "sk-plansecret1234567890";
    plans.test.save(json!({ "mcpServers": [
        docs_server(),
        { "name": secret, "transport": "stdio", "command": "secret-mcp" }
    ] }));
    plans.write_config(json!({
        "model": "alpha-mini", "profile": "work",
        "env": { "effort": "high" },
        "servers": { "docs": docs_in_agent() }
    }));

    let captured = plans.capture("Kept");
    // No profile (its change is not declared), no effort (an environment
    // variable sets it), no skills or instructions (none declared).
    assert_eq!(
        captured["plan"]["agents"][AGENT_KEY],
        json!({ "model": "alpha-mini", "hiddenModels": [], "mcpServers": { "docs": true } })
    );
    assert_eq!(captured["plan"].get("instructionSets"), None);
    let skipped = captured["skipped"].as_array().unwrap();
    assert!(skipped.contains(
        &json!({ "agent": AGENT_KEY, "item": "effort", "reason": "agentProviders.overridden" })
    ));
    assert!(skipped.contains(
        &json!({ "agent": AGENT_KEY, "item": "mcpServer", "reason": "agentPlans.secretLike" })
    ));
    assert!(!captured.to_string().contains(secret));
    let written = fs::read_to_string(plans.plans_file()).unwrap();
    assert!(!written.contains(secret) && !written.contains("work"));

    // A name or icon that breaks its rules and one that looks like a key
    // are refused with codes of their own.
    let revision = plans.revision();
    let id = captured["plan"]["id"].clone();
    for (command, payload, code) in [
        (
            "agentPlans.capture",
            json!({ "revision": revision, "name": " Padded" }),
            "agentPlans.invalidName",
        ),
        (
            "agentPlans.capture",
            json!({ "revision": revision, "name": secret }),
            "agentPlans.secretLikeName",
        ),
        (
            "agentPlans.update",
            json!({ "revision": revision, "plan": id, "name": "Kept", "icon": "" }),
            "agentPlans.invalidIcon",
        ),
        (
            "agentPlans.update",
            json!({ "revision": revision, "plan": id, "name": "Kept", "icon": "token=abc123" }),
            "agentPlans.secretLikeIcon",
        ),
    ] {
        assert_eq!(plans.refused(command, payload), code, "{command}");
    }
}

#[test]
fn a_value_in_the_plans_file_that_looks_like_a_key_is_set_aside_not_the_file() {
    let plans = PlanTest::new("plans withheld", PLAN_OPERATIONS);
    let secret = "sk-plansecret1234567890";
    let reason = "agentPlans.secretLike";
    plans.test.save(json!({ "mcpServers": [docs_server()] }));
    plans.write_config(json!({
        "model": "alpha-mini", "effort": "low", "profile": "work",
        "servers": { "docs": docs_in_agent() }
    }));
    let focus = plans.capture("Focus")["plan"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let other = plans.capture("Other")["plan"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Outside Lithe, the model and icon of one plan, and the name, a hidden
    // model and a server of the other, become values that look like keys.
    let mut file = read_file(&plans.plans_file());
    file["plans"][0]["agents"][AGENT_KEY]["model"] = json!(secret);
    file["plans"][0]["icon"] = json!("token=abc123");
    file["plans"][1]["name"] = json!(secret);
    file["plans"][1]["agents"][AGENT_KEY]["hiddenModels"] = json!(["alpha-large", secret]);
    file["plans"][1]["agents"][AGENT_KEY]["mcpServers"][secret] = json!(true);
    fs::write(plans.plans_file(), serde_json::to_vec(&file).unwrap()).unwrap();
    let edited = fs::read(plans.plans_file()).unwrap();

    // The rest of that plan and the other plan stay usable; `withheld`
    // names what was set aside, and no answer carries it.
    let listed = plans.run("agentPlans.list", json!({}));
    assert!(!listed.to_string().contains(secret) && !listed.to_string().contains("abc123"));
    let (first, second) = (&listed["plans"][0], &listed["plans"][1]);
    assert_eq!(first["id"], focus.as_str());
    assert_eq!(first["name"], "Focus");
    assert_eq!(first.get("icon"), None);
    assert_eq!(first["agents"][AGENT_KEY].get("model"), None);
    assert_eq!(first["agents"][AGENT_KEY]["effort"], "low");
    assert_eq!(first["agents"][AGENT_KEY]["profile"], "work");
    assert_eq!(
        first["withheld"],
        json!([
            { "item": "icon", "reason": reason },
            { "agent": AGENT_KEY, "item": "model", "reason": reason }
        ])
    );
    // A plan always has a name: the one set aside becomes its ID. The
    // hidden models are one value, set aside whole, since without one ID
    // the list would show that model; a server is set aside alone.
    assert_eq!(second["id"], other.as_str());
    assert_eq!(second["name"], other.as_str());
    assert_eq!(second["agents"][AGENT_KEY]["model"], "alpha-mini");
    assert_eq!(second["agents"][AGENT_KEY].get("hiddenModels"), None);
    assert_eq!(
        second["agents"][AGENT_KEY]["mcpServers"],
        json!({ "docs": true })
    );
    let values_withheld = json!([
        { "agent": AGENT_KEY, "item": "mcpServer", "reason": reason },
        { "agent": AGENT_KEY, "item": "modelShown", "reason": reason }
    ]);
    let mut all_withheld = vec![json!({ "item": "name", "reason": reason })];
    all_withheld.extend(values_withheld.as_array().unwrap().iter().cloned());
    assert_eq!(second["withheld"], json!(all_withheld));

    // What was set aside is neither previewed, compared nor applied; the
    // rest is.
    plans.write_config(json!({
        "model": "alpha-large", "effort": "high", "profile": "work",
        "servers": { "docs": docs_in_agent() }
    }));
    let preview = plans.preview(&focus);
    let agent = &preview["agents"][0];
    let items: Vec<&str> = agent["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| change["item"].as_str().unwrap())
        .collect();
    assert_eq!(items, ["effort"]);
    assert!(agent["skipped"]
        .as_array()
        .is_none_or(|skipped| skipped.iter().all(|entry| entry["item"] != "model")));
    assert!(!plans.in_use().contains(&focus));
    plans.apply(&focus);
    let config = plans.config();
    assert_eq!(config["model"], "alpha-large");
    assert_eq!(config["effort"], "low");
    assert!(plans.in_use().contains(&focus));
    // Reading, previewing, comparing and applying never write the plans.
    assert_eq!(fs::read(plans.plans_file()).unwrap(), edited);

    // The next write leaves what was set aside out of the file, and keeps
    // the records until the user replaces what they name.
    let revision = plans.revision();
    let updated = plans.run(
        "agentPlans.update",
        json!({ "revision": revision, "plan": other, "name": "Other" }),
    );
    assert_eq!(updated["plans"][1]["withheld"], values_withheld);
    assert_eq!(updated["plans"][0]["withheld"], first["withheld"]);
    let written = fs::read_to_string(plans.plans_file()).unwrap();
    assert!(!written.contains(secret) && !written.contains("abc123"));
    let listed = plans.run("agentPlans.list", json!({}));
    assert_eq!(listed["plans"][0]["withheld"], first["withheld"]);
    assert_eq!(listed["plans"][1]["name"], "Other");

    // Capturing the plan again replaces its values, so only the icon's
    // record stays.
    let captured = plans.run(
        "agentPlans.capture",
        json!({ "revision": listed["revision"], "plan": focus }),
    );
    assert_eq!(
        captured["plan"]["agents"][AGENT_KEY]["model"],
        "alpha-large"
    );
    assert_eq!(
        captured["plan"]["withheld"],
        json!([{ "item": "icon", "reason": reason }])
    );
}

#[test]
fn items_a_plan_cannot_set_are_skipped_and_never_overwrite_the_agents_own() {
    let plans = PlanTest::new("plans skipped", PLAN_OPERATIONS);
    let search =
        json!({ "name": "search", "transport": "http", "url": "https://search.example.test/mcp" });
    plans
        .test
        .save(json!({ "mcpServers": [docs_server(), search] }));
    plans.write_config(json!({
        "model": "alpha-mini",
        "servers": {
            "docs": docs_in_agent(),
            "search": { "transport": "http", "url": "https://search.example.test/mcp" }
        }
    }));
    let id = plans.capture("Both")["plan"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    // The library loses `search`, gains `extra`, and the agent's own `docs`
    // now differs from the library's.
    let extra = json!({ "name": "extra", "transport": "stdio", "command": "extra-mcp" });
    plans
        .test
        .save(json!({ "mcpServers": [docs_server(), extra] }));
    let own = json!({ "transport": "stdio", "command": "my-docs" });
    plans.write_config(json!({ "model": "alpha-mini", "servers": { "docs": own } }));

    let preview = plans.preview(&id);
    let agent = &preview["agents"][0];
    assert_eq!(agent["state"], "unchanged");
    assert_eq!(
        agent["skipped"],
        json!([
            { "item": "mcpServer", "key": "docs", "reason": "agentPlans.ownItem" },
            { "item": "mcpServer", "key": "search", "reason": "agentLibrary.unknownItem" }
        ])
    );
    let applied = plans.apply_previewed(&id, &preview["token"]);
    assert_eq!(applied["agents"][0]["result"], "unchanged");
    assert!(applied["agents"][0]["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item["result"] == "skipped"));
    assert_eq!(
        plans.config()["servers"]["docs"],
        own,
        "the agent's own server stays"
    );
    assert!(plans.config()["servers"].get("extra").is_none());

    // An agent whose plugin is gone is skipped.
    plans.run("agents.configure", json!({ "plugins": [] }));
    let preview = plans.preview(&id);
    assert_eq!(
        preview["agents"][0],
        json!({ "agent": AGENT_KEY, "state": "skipped", "reason": "agentLibrary.unknownAgent" })
    );
    assert_eq!(preview["inUse"], false, "nothing was compared");
    let applied = plans.apply_previewed(&id, &preview["token"]);
    assert_eq!(
        applied["agents"][0],
        json!({ "agent": AGENT_KEY, "result": "skipped", "reason": "agentLibrary.unknownAgent" })
    );
}

#[test]
fn plans_change_only_at_their_revision_and_apply_only_as_previewed() {
    let plans = PlanTest::new("plans revisions", PLAN_OPERATIONS);
    plans.write_config(json!({ "model": "alpha-mini" }));
    let first = plans.capture("First");
    let id = first["plan"]["id"].as_str().unwrap().to_string();
    let stale = first["revision"].clone();
    plans.capture("Second");

    for (command, payload) in [
        (
            "agentPlans.capture",
            json!({ "revision": stale, "name": "Third" }),
        ),
        (
            "agentPlans.capture",
            json!({ "revision": stale, "plan": id }),
        ),
        (
            "agentPlans.update",
            json!({ "revision": stale, "plan": id, "name": "Renamed" }),
        ),
        (
            "agentPlans.delete",
            json!({ "revision": stale, "plan": id }),
        ),
    ] {
        assert_eq!(
            plans.refused(command, payload),
            "agentPlans.revisionChanged",
            "{command}"
        );
    }
    let revision = plans.revision();
    assert_eq!(
        plans.refused(
            "agentPlans.update",
            json!({ "revision": revision, "plan": id, "name": "Second" })
        ),
        "agentPlans.nameExists"
    );
    assert_eq!(
        plans.refused(
            "agentPlans.capture",
            json!({ "revision": revision, "name": "First" })
        ),
        "agentPlans.nameExists"
    );
    assert_eq!(
        plans.refused(
            "agentPlans.capture",
            json!({ "revision": revision, "name": "Both", "plan": id })
        ),
        "agents.invalidPayload"
    );
    assert_eq!(
        plans.refused("agentPlans.preview", json!({ "plan": "plan-missing" })),
        "agentPlans.unknownPlan"
    );

    let renamed = plans.run(
        "agentPlans.update",
        json!({ "revision": revision, "plan": id, "name": "Renamed", "icon": "bolt" }),
    );
    let plan = renamed["plans"]
        .as_array()
        .unwrap()
        .iter()
        .find(|plan| plan["id"] == id.as_str())
        .unwrap()
        .clone();
    assert_eq!(
        (plan["name"].clone(), plan["icon"].clone()),
        (json!("Renamed"), json!("bolt"))
    );
    // Capturing again keeps the name and icon.
    plans.write_config(json!({ "model": "alpha-large", "effort": "high" }));
    let recaptured = plans.run(
        "agentPlans.capture",
        json!({ "revision": renamed["revision"], "plan": id }),
    );
    assert_eq!(recaptured["plan"]["name"], "Renamed");
    assert_eq!(recaptured["plan"]["icon"], "bolt");
    assert_eq!(
        recaptured["plan"]["agents"][AGENT_KEY]["model"],
        "alpha-large"
    );

    // What the agent has changes after the preview: the apply is refused and
    // changes nothing.
    plans.write_config(json!({ "model": "alpha-mini", "effort": "low" }));
    let preview = plans.preview(&id);
    plans.show(&[], &["alpha-mini"]);
    let edits = plans.test.harness.link.calls_of("providers.edit").len();
    assert_eq!(
        plans.refused(
            "agentPlans.apply",
            json!({ "plan": id, "token": preview["token"] })
        ),
        "agentPlans.stateChanged"
    );
    assert_eq!(
        plans.test.harness.link.calls_of("providers.edit").len(),
        edits
    );
    assert_eq!(plans.config()["model"], "alpha-mini");

    // Only a request the user started changes plans or applies one.
    let revision = plans.revision();
    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    for (command, payload) in [
        (
            "agentPlans.capture",
            json!({ "revision": revision, "name": "Third" }),
        ),
        (
            "agentPlans.update",
            json!({ "revision": revision, "plan": id, "name": "Other" }),
        ),
        (
            "agentPlans.delete",
            json!({ "revision": revision, "plan": id }),
        ),
        ("agentPlans.apply", json!({ "plan": id, "token": "x" })),
    ] {
        assert_eq!(
            plans.refused(command, payload),
            "agentLibrary.userActionRequired",
            "{command}"
        );
    }
    trace::replace(previous);

    let deleted = plans.run(
        "agentPlans.delete",
        json!({ "revision": revision, "plan": id }),
    );
    assert!(deleted["plans"]
        .as_array()
        .unwrap()
        .iter()
        .all(|plan| plan["id"] != id.as_str()));

    fs::write(plans.plans_file(), b"{ not json").unwrap();
    assert_eq!(
        plans.refused("agentPlans.list", json!({})),
        "agentPlans.invalidPlansFile"
    );
}

#[test]
fn plans_follow_the_shared_fixture() {
    let fixture = fixture();
    assert_eq!(fixture["items"], json!(item_tokens()));
    assert_eq!(fixture["withheldItems"], json!(withheld_tokens()));
    let plans = PlanTest::new("plans fixture", PLAN_OPERATIONS);
    fs::write(
        plans.plans_file(),
        serde_json::to_vec_pretty(&fixture["file"]).unwrap(),
    )
    .unwrap();
    let listed = plans.run("agentPlans.list", json!({}));
    assert_eq!(listed["plans"], fixture["file"]["plans"]);
    assert_ne!(listed["revision"], "empty");
}

const GLOBAL_PLAN_OPERATIONS: &[&str] = &[
    "addProvider",
    "updateProvider",
    "setProvider",
    "setModel",
    "setEffort",
    "setProfile",
];

/// `providers.read` of a CLI that keeps its providers in `main` beside its
/// model and offers a preset over the wire a global provider is served on.
fn plan_global_read(params: &Value) -> Result<Value, AgentCallFailure> {
    let mut snapshot = plan_providers_read(params)?;
    let file = params["files"]
        .as_array()
        .and_then(|files| files.iter().find(|file| file["id"] == "main"))
        .ok_or_else(|| failure("plugin.params.invalid"))?;
    let config = read_file(Path::new(file["path"].as_str().unwrap()));
    let user = json!({ "layer": "user", "file": "main" });
    let mut providers = vec![json!({ "id": "local", "name": "Local", "builtIn": true })];
    if let Some(table) = config["providers"].as_object() {
        for (id, provider) in table {
            let mut row = provider.clone();
            row["id"] = json!(id);
            row["keySet"] = json!(row.as_object_mut().unwrap().remove("key").is_some());
            row["source"] = user.clone();
            providers.push(row);
        }
    }
    snapshot["providers"] = json!(providers);
    snapshot["targets"]["providers"] = json!("main");
    snapshot["targets"]["provider"] = json!("main");
    if let Some(provider) = config["provider"].as_str() {
        snapshot["provider"] = json!({ "id": provider, "source": user });
    }
    snapshot["presets"] = json!([{
        "id": "custom-chat",
        "name": "Chat Completions",
        "protocol": "openai-completions",
        "wire": "chatCompletions",
        "keyVariable": "SAMPLE_TOKEN"
    }]);
    Ok(snapshot)
}

fn plan_global_edit(params: &Value) -> Result<Value, AgentCallFailure> {
    let staging = PathBuf::from(params["file"]["staging"].as_str().unwrap());
    let change = &params["change"];
    let write = |config: Value| {
        fs::write(&staging, serde_json::to_vec(&config).unwrap()).unwrap();
        Ok(json!({ "format": "litheAgentProvidersEdit", "version": 0, "changed": true }))
    };
    match change["op"].as_str().unwrap() {
        "addProvider" | "updateProvider" => {
            let mut config = read_file(&staging);
            let mut provider = change["provider"].clone();
            let id = provider["id"].as_str().unwrap().to_string();
            provider.as_object_mut().unwrap().remove("id");
            config["providers"][id.as_str()] = provider;
            write(config)
        }
        "setProvider" => {
            let mut config = read_file(&staging);
            config["provider"] = change["id"].clone();
            write(config)
        }
        _ => plan_providers_edit(params),
    }
}

#[test]
fn a_plan_restores_a_global_model_the_plugin_does_not_list() {
    let plans =
        PlanTest::with_manifest("plans global model", plan_manifest(GLOBAL_PLAN_OPERATIONS));
    plans
        .test
        .harness
        .link
        .set_answer(move |function, params| match function {
            "configuration.read" => configuration_read(params),
            "configuration.edit" => configuration_edit(params, &Edit::Apply),
            "providers.read" => plan_global_read(params),
            "providers.edit" => plan_global_edit(params),
            other => sample_backend(other, params),
        });
    plans.test.harness.run(
        "aiProviders.save",
        json!({
            "provider": {
                "id": "relay",
                "name": "Relay",
                "baseUrl": "https://chat.relay.example.com/v1",
                "protocol": "chatCompletions",
                "models": [{ "id": "relay-deep" }]
            }
        }),
    );

    // The user picks a model of a global provider: Lithe writes it into the
    // agent, which does not list it, and activates it.
    plans.run(
        "agentProviders.useGlobalModel",
        json!({ "agent": AGENT_KEY, "providerId": "relay", "modelId": "relay-deep" }),
    );
    assert_eq!(plans.config()["model"], json!("relay-deep"));

    // The plan keeps the model and the provider it came from.
    let captured = plans.capture("global model");
    let id = captured["plan"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        captured["plan"]["agents"][AGENT_KEY]["model"],
        json!("relay-deep")
    );
    assert_eq!(
        captured["plan"]["agents"][AGENT_KEY]["provider"],
        json!("relay")
    );

    // The user switches to a model the plugin lists; applying the plan puts
    // the global model back, which only the global selection path writes.
    plans.test.harness.run(
        "agentProviders.apply",
        json!({ "agent": AGENT_KEY, "change": { "op": "setModel", "model": "alpha-large" } }),
    );
    assert_eq!(plans.config()["model"], json!("alpha-large"));
    let preview = plans.preview(&id);
    assert_eq!(
        preview["agents"][0]["changes"],
        json!([{ "item": "model", "from": "alpha-large", "to": "relay-deep" }])
    );
    let applied = plans.apply(&id);
    assert_eq!(applied["agents"][0]["result"], json!("applied"));
    assert_eq!(plans.config()["model"], json!("relay-deep"));
    assert_eq!(plans.config()["provider"], json!("relay"));

    // A manually configured provider with the same model is not the relay.
    let mut local = plans.config();
    local["provider"] = json!("local");
    local["effort"] = json!("high");
    plans.write_config(local.clone());
    let own = plans.capture("local model");
    local["effort"] = json!("low");
    plans.write_config(local);
    plans.apply(own["plan"]["id"].as_str().unwrap());
    assert_eq!(plans.config()["provider"], "local");
    assert_eq!(plans.config()["effort"], "high");
    plans.run(
        "agentProviders.apply",
        json!({"agent": AGENT_KEY, "change": {"op": "setProvider", "id": "relay"}}),
    );

    // A model neither the plugin nor the global list has stays refused.
    plans.test.harness.run(
        "agentProviders.apply",
        json!({ "agent": AGENT_KEY, "change": { "op": "setModel", "model": "alpha-large" } }),
    );
    let mut relay = plans.run("aiProviders.list", json!({}))["providers"][0].clone();
    relay["models"] = json!([]);
    plans.run("aiProviders.save", json!({"provider": relay}));
    assert_eq!(plans.apply(&id)["agents"][0]["result"], "failed");
    assert_eq!(plans.config()["model"], "alpha-large");
    plans
        .test
        .harness
        .run("aiProviders.remove", json!({ "id": "relay" }));
    let applied = plans.apply(&id);
    assert_eq!(applied["agents"][0]["result"], json!("failed"));
    assert_eq!(
        applied["agents"][0]["items"][0]["reason"],
        json!("agentProviders.unknownModel")
    );
    assert_eq!(plans.config()["model"], json!("alpha-large"));
}
