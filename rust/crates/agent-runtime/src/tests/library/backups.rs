//! Backups Core keeps before the library replaces an agent's files (MCP
//! servers, hooks and the instruction file), the one baseline a file keeps
//! when providers changes reach it too, and `agentProviders.restore` for an
//! agent with or without providers.

use super::*;

/// The configuration plugin with providers on the same declared file as its
/// MCP servers and hooks, as a CLI that keeps both in one file has.
fn shared_file_manifest() -> Value {
    let mut manifest = configuration_manifest();
    manifest["agents"][0]["configuration"]["providers"] = json!({
        "read": "providers.read",
        "edit": "providers.edit",
        "operations": ["setModel"]
    });
    manifest
}

/// A minimal `providers.read`: the model kept in the `main` file, which the
/// configuration plugin's servers and hooks share.
pub(super) fn model_read(params: &Value) -> Result<Value, AgentCallFailure> {
    let file = params["files"]
        .as_array()
        .and_then(|files| files.iter().find(|file| file["id"] == "main"))
        .ok_or_else(|| failure("plugin.params.invalid"))?;
    let config = read_file(Path::new(file["path"].as_str().unwrap()));
    let model = match config["model"].as_str() {
        Some(model) => json!({ "id": model, "source": { "layer": "user", "file": "main" } }),
        None => json!({ "id": "sample-default", "source": { "layer": "default" } }),
    };
    Ok(json!({
        "format": "litheAgentProviders",
        "version": 0,
        "model": model,
        "providers": [],
        "targets": { "model": "main" }
    }))
}

/// A minimal `providers.edit` that only sets the model, keeping everything
/// else the staged copy holds.
pub(super) fn model_edit(params: &Value) -> Result<Value, AgentCallFailure> {
    if params["change"]["op"] != "setModel" {
        return Err(failure("plugin.params.invalid"));
    }
    let staging = PathBuf::from(params["file"]["staging"].as_str().unwrap());
    let mut config = read_file(&staging);
    let before = config.clone();
    config["model"] = params["change"]["model"].clone();
    let changed = config != before;
    if changed {
        fs::write(&staging, serde_json::to_vec(&config).unwrap()).unwrap();
    }
    Ok(json!({ "format": "litheAgentProvidersEdit", "version": 0, "changed": changed }))
}

/// A library with one server, one hook and one instruction set on, which
/// the agent follows.
fn full_library(rule: &str) -> Value {
    library_following(rule, true)
}

/// [`full_library`], with the agent following the instructions or not. A
/// save brings an agent that follows them up to date, so a test that must
/// see no instruction write yet saves with `following` false.
fn library_following(rule: &str, following: bool) -> Value {
    json!({
        "mcpServers": [{ "name": "docs", "transport": "stdio", "command": "docs-mcp", "args": ["--stdio"] }],
        "hooks": [{ "id": "check-on-stop", "event": "Stop", "command": "sample-check" }],
        "instructions": {
            "sets": [{ "id": "default", "name": "Default", "text": rule, "on": true }],
            "agents": { AGENT_KEY: { "enabled": following } }
        }
    })
}

/// The instruction file holding `user` and then Lithe's block of `text`.
pub(super) fn with_block(user: &str, text: &str) -> String {
    let block = format!("{BEGIN}\n{text}{END}\n");
    if user.is_empty() {
        block
    } else {
        format!("{user}\n{block}")
    }
}

/// The lines Core writes around its block.
pub(super) const BEGIN: &str = "<!-- lithe:begin (written by Lithe from the agent library) -->";
pub(super) const END: &str = "<!-- lithe:end -->";

/// The original configuration file, formatted so only a byte-for-byte
/// restore gives it back.
const ORIGINAL_CONFIG: &[u8] = b"{\"keep\": 1}\n";

impl LibraryTest {
    pub(super) fn instructions_file(&self) -> PathBuf {
        self.home.join(".sample").join("INSTRUCTIONS.md")
    }

    pub(super) fn agent(&self) -> Value {
        self.read()["agents"][0].clone()
    }

    pub(super) fn backup(&self) -> Option<Value> {
        self.agent().get("backup").cloned()
    }

    /// The single agent directory under `backups/`.
    fn backup_directory(&self) -> PathBuf {
        let mut entries: Vec<PathBuf> = fs::read_dir(self.library.join("backups"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(entries.len(), 1, "one directory per agent");
        entries.pop().unwrap()
    }

    /// The baselines kept, sorted by content.
    pub(super) fn baselines(&self) -> Vec<Vec<u8>> {
        let mut baselines: Vec<Vec<u8>> = fs::read_dir(self.backup_directory().join("baseline"))
            .unwrap()
            .map(|entry| fs::read(entry.unwrap().path()).unwrap())
            .collect();
        baselines.sort();
        baselines
    }

    /// The digest `state.json` keeps of what Core last put in the agent's
    /// instruction block, if any.
    pub(super) fn written_instructions(&self) -> Option<Value> {
        let bytes = fs::read(self.library.join("state.json")).ok()?;
        let state: Value = serde_json::from_slice(&bytes).unwrap();
        state["instructions"].get(AGENT_KEY).cloned()
    }

    fn restore_payload(discard: Option<bool>) -> Value {
        let mut payload = json!({ "agent": AGENT_KEY });
        if let Some(discard) = discard {
            payload["discardLaterChanges"] = json!(discard);
        }
        payload
    }

    pub(super) fn restore(&self, discard: Option<bool>) -> Value {
        self.harness
            .run("agentProviders.restore", Self::restore_payload(discard))
    }

    fn restore_refused(&self, discard: Option<bool>) -> String {
        self.harness
            .refused("agentProviders.restore", Self::restore_payload(discard))
    }

    fn set_model(&self, model: &str) -> bool {
        self.harness.run(
            "agentProviders.apply",
            json!({ "agent": AGENT_KEY, "change": { "op": "setModel", "model": model } }),
        )["changed"]
            .as_bool()
            .unwrap()
    }
}

#[test]
fn retry_after_history_failure_preserves_the_completed_file() {
    let test = LibraryTest::new("retry restore history", CONFIGURATION_GRANTS);
    fs::write(test.config_file(), ORIGINAL_CONFIG).unwrap();
    fs::write(test.instructions_file(), b"original instructions").unwrap();
    test.save(full_library("shared rule"));
    test.apply(json!({"category":"mcpServers","op":"put","name":"docs"}));
    crate::tests::BACKUP_FAULT.set(Some(("history", 1)));
    assert_eq!(test.restore_refused(None), "agentProviders.restoreFailed");
    assert_eq!(
        fs::read(test.instructions_file()).unwrap(),
        b"original instructions"
    );
    fs::write(test.instructions_file(), b"user edited after interruption").unwrap();
    test.restore(None);
    assert_eq!(fs::read(test.config_file()).unwrap(), ORIGINAL_CONFIG);
    assert_eq!(
        fs::read(test.instructions_file()).unwrap(),
        b"user edited after interruption"
    );
    assert!(test.backup().is_none());
}

#[test]
fn library_changes_back_up_each_file_once_and_restore_puts_them_back() {
    let test = LibraryTest::new("library backup", CONFIGURATION_GRANTS);
    let config = test.config_file();
    fs::write(&config, ORIGINAL_CONFIG).unwrap();
    let instructions = test.instructions_file();
    fs::write(&instructions, b"My own notes\n").unwrap();
    test.save(library_following("Shared rule.", false));
    assert!(test.backup().is_none(), "no backup before a change");

    let before = crate::now_ms();
    let (_, logs) = capture::run(false, || {
        assert!(test.apply(json!({ "category": "mcpServers", "op": "put", "name": "docs" })));
        assert!(test.apply(json!({ "category": "hooks", "op": "put", "id": "check-on-stop" })));
    });
    let backup = test
        .backup()
        .expect("the first library change keeps a backup");
    assert_eq!(backup["modifiedSince"], false);
    assert_eq!(
        backup.as_object().unwrap().len(),
        3,
        "only backup status and restore capabilities"
    );
    let saved_at = backup["savedAtMs"].as_i64().unwrap();
    assert!(saved_at >= before);
    assert_eq!(
        test.baselines(),
        vec![ORIGINAL_CONFIG.to_vec()],
        "two changes to one file keep the first baseline only"
    );

    // Following the library puts the block after the user's text, and the
    // file is backed up before that first write like any other.
    let (synced, write_logs) =
        capture::run(false, || test.save_answer(full_library("Shared rule.")));
    assert_eq!(
        synced["instructions"],
        json!([{ "agent": AGENT_KEY, "result": "written" }])
    );
    assert_eq!(
        fs::read_to_string(&instructions).unwrap(),
        with_block("My own notes\n", "Shared rule.\n")
    );
    assert_eq!(test.agent()["instructions"]["state"], "current");
    assert!(test.written_instructions().is_some());
    assert_eq!(
        test.baselines(),
        vec![b"My own notes\n".to_vec(), ORIGINAL_CONFIG.to_vec()],
        "the instruction file has its own baseline"
    );
    assert_eq!(
        test.backup().unwrap()["savedAtMs"],
        json!(saved_at),
        "the oldest baseline dates the backup"
    );

    // The agent declares no providers; its backup is still restored.
    assert_eq!(
        test.harness.run("agentProviders.read", json!({}))["agents"],
        json!([])
    );
    let (restored, restore_logs) = capture::run(false, || test.restore(None));
    assert_eq!(restored, json!({ "restored": true, "unfollowed": true }));
    assert_eq!(fs::read(&config).unwrap(), ORIGINAL_CONFIG, "byte for byte");
    assert_eq!(
        fs::read(&instructions).unwrap(),
        b"My own notes\n",
        "the text the user replaced is back"
    );
    let read = test.read();
    let agent = &read["agents"][0];
    assert!(
        agent.get("backup").is_none(),
        "a restore forgets the backup"
    );
    assert_eq!(
        agent["instructions"]["state"], "noBlock",
        "the restored file has no block of Lithe's"
    );
    assert_eq!(
        read["library"]["instructions"]["agents"][AGENT_KEY]["enabled"], false,
        "the agent stops following the library, or the next save would undo the restore"
    );
    assert_eq!(read["states"]["mcpServers"]["docs"][AGENT_KEY], "off");
    assert_eq!(read["states"]["hooks"]["check-on-stop"][AGENT_KEY], "off");
    assert!(
        test.written_instructions().is_none(),
        "Core no longer claims the instruction file"
    );
    assert_eq!(
        test.refused_change(json!({ "category": "instructions", "op": "write" })),
        "agentLibrary.instructionsOff",
        "Lithe writes the restored file again only once the user follows the library again"
    );
    let revision = read["revision"].clone();
    let saved = test.harness.run(
        "agentLibrary.save",
        json!({ "revision": revision, "library": read["library"] }),
    );
    assert_eq!(saved["instructions"], json!([]));
    assert_eq!(fs::read(&instructions).unwrap(), b"My own notes\n");

    let applied = restore_logs
        .iter()
        .find(|log| log.event == "agent.providers.restore_applied")
        .expect("the restore is logged");
    assert_eq!(applied.fields["files"], json!(2));
    assert_eq!(applied.fields["unfollowed"], json!(true));
    let home = path_text(&test.home);
    for log in logs.iter().chain(&write_logs).chain(&restore_logs) {
        let text = format!("{:?}", log.fields);
        for secret in [
            "My own notes",
            "Shared rule",
            "docs-mcp",
            "sample-check",
            "backups",
        ] {
            assert!(!text.contains(secret), "{} logs {secret}", log.event);
        }
        assert!(!text.contains(&home), "{} logs a path", log.event);
    }
}

#[test]
fn a_restored_instruction_file_is_no_longer_claimed_as_lithe_text() {
    let test = LibraryTest::new("library backup absent", CONFIGURATION_GRANTS);
    let file = test.instructions_file();
    test.save(full_library("First rule."));
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        with_block("", "First rule.\n")
    );
    assert_eq!(test.backup().unwrap()["modifiedSince"], false);

    test.restore(None);
    assert!(!file.exists(), "the file Lithe created is removed");
    assert_eq!(test.agent()["instructions"]["state"], "absent");
    assert_eq!(test.restore_refused(None), "agentProviders.noBackup");

    // The text Lithe last wrote, put there by hand after the restore, is the
    // user's: a claim left from before the restore would read the file as
    // Lithe's throughout and replace it with the block.
    fs::write(&file, "First rule.\n").unwrap();
    let synced = test.save_answer(full_library("Second rule."));
    assert_eq!(
        synced["instructions"],
        json!([{ "agent": AGENT_KEY, "result": "written" }])
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        with_block("First rule.\n", "Second rule.\n"),
        "the user's text stays, the block goes after it"
    );
}

#[test]
fn restore_discards_later_changes_to_library_files_only_when_asked() {
    let test = LibraryTest::new("library backup changed", CONFIGURATION_GRANTS);
    let config = test.config_file();
    fs::write(&config, ORIGINAL_CONFIG).unwrap();
    let instructions = test.instructions_file();
    test.save(full_library("Shared rule."));
    assert!(test.apply(json!({ "category": "mcpServers", "op": "put", "name": "docs" })));
    assert!(instructions.exists(), "the save wrote the block");
    assert_eq!(test.backup().unwrap()["modifiedSince"], false);

    fs::write(&instructions, "Shared rule.\nEdited by hand.\n").unwrap();
    assert_eq!(
        test.backup().unwrap()["modifiedSince"],
        true,
        "an edit to the instruction file after Lithe's write shows"
    );
    assert_eq!(
        test.restore_refused(None),
        "agentProviders.changedSinceApply"
    );
    assert_eq!(
        test.restore_refused(Some(false)),
        "agentProviders.changedSinceApply"
    );
    assert_eq!(
        fs::read_to_string(&instructions).unwrap(),
        "Shared rule.\nEdited by hand.\n",
        "a refused restore writes nothing"
    );
    assert!(
        test.written_instructions().is_some(),
        "a refused restore keeps Core's record"
    );

    assert_eq!(
        test.restore(Some(true)),
        json!({ "restored": true, "unfollowed": true }),
        "taking out the file Lithe created puts it back too"
    );
    assert_eq!(fs::read(&config).unwrap(), ORIGINAL_CONFIG);
    assert!(!instructions.exists());
    assert!(test.backup().is_none());
}

#[test]
fn a_library_change_whose_backup_fails_is_not_written() {
    let test = LibraryTest::new("library backup fails", CONFIGURATION_GRANTS);
    let config = test.config_file();
    fs::write(&config, ORIGINAL_CONFIG).unwrap();
    let instructions = test.instructions_file();
    fs::write(&instructions, b"My own notes\n").unwrap();
    test.save(library_following("Shared rule.", false));
    // A file where the backups directory goes cannot hold one.
    fs::write(test.library.join("backups"), b"not a directory").unwrap();

    let (refused, logs) = capture::run(false, || {
        test.refused_change(json!({ "category": "mcpServers", "op": "put", "name": "docs" }))
    });
    assert_eq!(refused, "agentLibrary.backupFailed");
    assert_eq!(fs::read(&config).unwrap(), ORIGINAL_CONFIG, "untouched");
    assert_eq!(test.staged_files(), 0);
    let failed = logs
        .iter()
        .find(|log| log.event == "agent.library.change_failed")
        .expect("the refusal is logged");
    assert_eq!(failed.fields["category"], json!("mcpServers"));
    assert_eq!(failed.fields["reason"], json!("agentLibrary.backupFailed"));

    // The save itself succeeds; the agent it could not bring up to date is
    // reported with the reason, and its file is untouched.
    let (synced, sync_logs) =
        capture::run(false, || test.save_answer(full_library("Shared rule.")));
    assert_eq!(
        synced["instructions"],
        json!([{ "agent": AGENT_KEY, "result": "failed", "reason": "agentLibrary.backupFailed" }])
    );
    assert!(sync_logs
        .iter()
        .any(|log| log.event == "agent.library.change_failed"
            && log.fields["category"] == json!("instructions")
            && log.fields["reason"] == json!("agentLibrary.backupFailed")));
    assert_eq!(
        test.refused_change(json!({ "category": "instructions", "op": "write" })),
        "agentLibrary.backupFailed"
    );
    assert_eq!(fs::read(&instructions).unwrap(), b"My own notes\n");
    assert!(test.written_instructions().is_none());
    assert!(test.backup().is_none());
}

#[test]
fn a_file_the_library_and_providers_both_change_keeps_one_baseline() {
    let test = LibraryTest::with_manifest(
        "library backup shared file",
        CONFIGURATION_GRANTS,
        shared_file_manifest(),
    );
    let config = test.config_file();
    fs::write(&config, ORIGINAL_CONFIG).unwrap();
    test.save(full_library("Shared rule."));
    let providers_backup = || {
        test.harness
            .run("agentProviders.read", json!({ "agent": AGENT_KEY }))["agents"][0]["backup"]
            .clone()
    };

    // The library first, then a providers change to the same file.
    assert!(test.apply(json!({ "category": "mcpServers", "op": "put", "name": "docs" })));
    assert!(test.set_model("sample-large"));
    assert_eq!(test.baselines(), vec![ORIGINAL_CONFIG.to_vec()]);
    let backup = test.backup().unwrap();
    assert_eq!(
        providers_backup(),
        backup,
        "both reads report the one backup"
    );
    test.restore(None);
    assert_eq!(
        fs::read(&config).unwrap(),
        ORIGINAL_CONFIG,
        "the server and the model are both undone"
    );

    // Providers first, then the library.
    assert!(test.set_model("sample-large"));
    assert!(test.apply(json!({ "category": "mcpServers", "op": "put", "name": "docs" })));
    assert_eq!(test.baselines(), vec![ORIGINAL_CONFIG.to_vec()]);
    assert_eq!(providers_backup(), test.backup().unwrap());

    // The providers page sees the whole agent: a hand edit to the
    // instruction file Lithe wrote shows there too, and its restore puts
    // the instruction file back with the configuration. The first restore
    // stopped the agent following the library, so it follows again first.
    let instructions = test.instructions_file();
    assert!(
        !test.read()["library"]["instructions"]["agents"][AGENT_KEY]["enabled"]
            .as_bool()
            .unwrap()
    );
    test.save(full_library("Shared rule."));
    assert!(instructions.exists());
    assert_eq!(providers_backup()["modifiedSince"], false);
    fs::write(&instructions, "Shared rule.\nEdited by hand.\n").unwrap();
    assert_eq!(providers_backup()["modifiedSince"], true);
    assert_eq!(providers_backup(), test.backup().unwrap());
    test.restore(Some(true));
    assert_eq!(fs::read(&config).unwrap(), ORIGINAL_CONFIG);
    assert!(!instructions.exists());
    assert_eq!(test.agent()["instructions"]["state"], "absent");
    assert!(providers_backup().is_null());
}

#[test]
fn a_file_the_library_cannot_remove_is_logged_by_its_kind_alone() {
    use crate::library::remove_backup_leftover_for_test;
    let dir = TempDir::new("library leftovers");
    // Removing a file fails for a directory on every platform.
    let directory = dir.path().join("secret-name");
    fs::create_dir_all(directory.join("inside")).unwrap();
    let ((), logs) = capture::run(false, || {
        remove_backup_leftover_for_test(&directory);
        remove_backup_leftover_for_test(&dir.path().join("absent"));
    });
    let failed: Vec<_> = logs
        .iter()
        .filter(|log| log.event == "agent.library.cleanup_failed")
        .collect();
    assert_eq!(failed.len(), 1, "nothing to remove is not a failure");
    assert_eq!(failed[0].fields["target"], json!("backup"));
    assert_eq!(failed[0].fields["error_domain"], json!("io"));
    assert!(failed[0].fields["error_code"]
        .as_str()
        .is_some_and(|code| !code.is_empty()));
    let logged = serde_json::to_string(&failed[0].fields).unwrap();
    assert!(!logged.contains("secret-name"), "no path is logged");
    assert!(directory.exists(), "what Core cannot remove stays");
}

#[test]
fn unavailable_instruction_root_does_not_block_other_files_or_stop_following() {
    let test = LibraryTest::new("backup missing instruction root", CONFIGURATION_GRANTS);
    fs::write(test.config_file(), ORIGINAL_CONFIG).unwrap();
    fs::write(test.instructions_file(), b"original instruction").unwrap();
    test.save(full_library("shared rule"));
    test.apply(json!({"category":"mcpServers","op":"put","name":"docs"}));
    let before = fs::read(test.instructions_file()).unwrap();
    let mut manifest = configuration_manifest();
    manifest["agents"][0]["configuration"]["instructions"]["roots"] =
        json!(["${env:LITHE_TEST_UNSET}/instructions"]);
    test.harness.run(
        "agents.configure",
        json!({"plugins":[{"manifest":manifest,"grantedPermissions":CONFIGURATION_GRANTS}]}),
    );
    let payload = json!({"agent": AGENT_KEY, "skipUnresolved":true});
    assert_eq!(test.backup().unwrap()["modifiedSince"], false);
    fs::write(test.config_file(), b"external").unwrap();
    assert_eq!(
        test.harness
            .refused("agentProviders.restore", payload.clone()),
        "agentProviders.changedSinceApply"
    );
    assert_eq!(test.baselines().len(), 2);
    let mut confirmed = payload;
    confirmed["discardLaterChanges"] = json!(true);
    let (result, events) = capture::run(false, || {
        test.harness.run("agentProviders.restore", confirmed)
    });
    let applied = events
        .iter()
        .find(|event| event.event == "agent.providers.restore_applied")
        .unwrap();
    assert_eq!(applied.fields["files"], json!(1));
    assert_eq!(applied.fields["skipped"], json!(1));
    let fields = serde_json::to_string(&applied.fields).unwrap();
    for private in [
        "lithe:instructions",
        "original instruction",
        &path_text(&test.home),
    ] {
        assert!(!fields.contains(private));
    }
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../fixtures/agents/configuration-restore-v1.json"
    ))
    .unwrap();
    assert_eq!(result, fixture["mixed"]);
    assert_eq!(fs::read(test.config_file()).unwrap(), ORIGINAL_CONFIG);
    assert_eq!(fs::read(test.instructions_file()).unwrap(), before);
    assert!(
        test.read()["library"]["instructions"]["agents"][AGENT_KEY]["enabled"]
            .as_bool()
            .unwrap()
    );
    assert!(test.backup().is_none());
    let history = fs::read_dir(test.backup_directory().join("history")).unwrap();
    assert!(history
        .map(|e| fs::read(e.unwrap().path()).unwrap())
        .any(|bytes| bytes == b"original instruction"));
}

#[test]
fn restore_retry_keeps_instructions_after_other_edits_fill_history() {
    for stage in ["history", "afterHistory"] {
        let test = LibraryTest::with_manifest(
            "retry after model changes",
            CONFIGURATION_GRANTS,
            shared_file_manifest(),
        );
        let instructions = test.instructions_file();
        fs::write(&instructions, b"original instructions").unwrap();
        test.save(full_library("Shared rule."));
        let overwritten = fs::read(&instructions).unwrap();
        crate::tests::BACKUP_FAULT.set(Some((stage, 0)));
        assert_eq!(test.restore_refused(None), "agentProviders.restoreFailed");
        assert_eq!(fs::read(&instructions).unwrap(), overwritten);

        let history = || {
            fs::read_dir(test.backup_directory().join("history"))
                .unwrap()
                .map(|entry| fs::read(entry.unwrap().path()).unwrap())
                .collect::<Vec<_>>()
        };
        for n in 0..20 {
            assert!(test.set_model(&format!("model-{n}")));
        }
        assert!(!history().contains(&overwritten));
        test.restore(None);
        assert_eq!(fs::read(&instructions).unwrap(), b"original instructions");
        let kept = history();
        assert_eq!(kept.len(), 20);
        assert!(
            kept.contains(&overwritten),
            "lost instructions after {stage}"
        );
    }
}

#[test]
fn late_edit_after_first_restore_keeps_the_remaining_file_for_confirmation() {
    let test = LibraryTest::new("late restore edit", CONFIGURATION_GRANTS);
    fs::write(test.config_file(), ORIGINAL_CONFIG).unwrap();
    fs::write(test.instructions_file(), b"original instructions").unwrap();
    test.save(full_library("shared rule"));
    test.apply(json!({"category":"mcpServers","op":"put","name":"docs"}));

    // The CLI edits the second target while Core commits the first one.
    let path = test.config_file();
    let external = br#"{"keep":2}"#;
    crate::tests::ON_RECORD_STORE.set(Some(Box::new(move || fs::write(path, external).unwrap())));
    let (reason, events) = capture::run(false, || test.restore_refused(None));
    assert_eq!(reason, "agentProviders.restoreFailed");
    let failure = events
        .iter()
        .find(|event| event.event == "agent.providers.restore_failed")
        .unwrap();
    assert_eq!(failure.fields["stage"], "targetChanged");
    assert_eq!(
        fs::read(test.instructions_file()).unwrap(),
        b"original instructions"
    );
    assert_eq!(fs::read(test.config_file()).unwrap(), external);
    assert_eq!(test.backup().unwrap()["modifiedSince"], true);
    fs::write(test.instructions_file(), b"new notes").unwrap();
    assert_eq!(
        test.restore_refused(None),
        "agentProviders.changedSinceApply"
    );
    test.restore(Some(true));
    assert_eq!(fs::read(test.instructions_file()).unwrap(), b"new notes");
    assert_eq!(fs::read(test.config_file()).unwrap(), ORIGINAL_CONFIG);
}
