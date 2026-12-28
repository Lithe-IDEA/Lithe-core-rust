//! Backups Core keeps before `agentProviders.apply` replaces a file, and
//! `agentProviders.restore`.

use super::*;

impl ProvidersTest {
    fn backups(&self) -> PathBuf {
        self.library.join("backups")
    }

    /// The single agent directory under `backups/`.
    fn agent_backups(&self) -> PathBuf {
        let mut entries: Vec<PathBuf> = fs::read_dir(self.backups())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(entries.len(), 1, "one directory per agent");
        entries.pop().unwrap()
    }

    fn history(&self) -> Vec<Vec<u8>> {
        let mut entries: Vec<PathBuf> = fs::read_dir(self.agent_backups().join("history"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        entries.sort();
        entries.iter().map(|path| fs::read(path).unwrap()).collect()
    }

    fn restore(&self, discard: Option<bool>) -> Value {
        let mut payload = json!({ "agent": AGENT_KEY });
        if let Some(discard) = discard {
            payload["discardLaterChanges"] = json!(discard);
        }
        self.harness.run("agentProviders.restore", payload)
    }

    fn restore_refused(&self, discard: Option<bool>) -> String {
        let mut payload = json!({ "agent": AGENT_KEY });
        if let Some(discard) = discard {
            payload["discardLaterChanges"] = json!(discard);
        }
        self.harness.refused("agentProviders.restore", payload)
    }
}

#[test]
fn apply_keeps_the_original_once_and_restore_puts_it_back() {
    let test = ProvidersTest::new("providers backup", PROVIDER_GRANTS, ALL_OPERATIONS);
    test.write_config(sample_config());
    let file = test.config_file();
    let original = fs::read(&file).unwrap();
    assert!(
        test.read().get("backup").is_none(),
        "no backup before a change"
    );

    let before = crate::now_ms();
    assert!(test.apply(json!({ "op": "setModel", "model": "alpha-small" })));
    let backup = test.read()["backup"].clone();
    assert_eq!(backup["modifiedSince"], false);
    let saved_at = backup["savedAtMs"].as_i64().unwrap();
    assert!(saved_at >= before);
    assert_eq!(
        backup.as_object().unwrap().len(),
        3,
        "only backup status and restore capabilities"
    );
    let baseline_directory = test.agent_backups().join("baseline");
    let baselines: Vec<PathBuf> = fs::read_dir(&baseline_directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(baselines.len(), 1);
    assert_eq!(fs::read(&baselines[0]).unwrap(), original);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&test.backups()), 0o700);
        assert_eq!(mode(&test.agent_backups()), 0o700);
        assert_eq!(mode(&baseline_directory), 0o700);
        assert_eq!(mode(&baselines[0]), 0o600);
        assert_eq!(mode(&test.agent_backups().join("record.json")), 0o600);
    }

    let (_, logs) = capture::run(false, || {
        assert!(test.apply(json!({ "op": "setProfile", "name": "work" })));
    });
    assert_eq!(
        fs::read(&baselines[0]).unwrap(),
        original,
        "a later change keeps the first baseline"
    );
    assert_eq!(test.read()["backup"]["savedAtMs"], json!(saved_at));
    assert_eq!(
        test.history().len(),
        2,
        "each change keeps what it replaced"
    );

    let (restored, restore_logs) = capture::run(false, || test.restore(None));
    assert_eq!(restored, json!({ "restored": true, "unfollowed": false }));
    assert_eq!(fs::read(&file).unwrap(), original, "byte for byte");
    assert!(
        test.read().get("backup").is_none(),
        "a restore forgets the baseline"
    );
    assert!(fs::read_dir(&baseline_directory).unwrap().next().is_none());
    assert_eq!(test.history().len(), 3, "a restore keeps what it replaced");
    let applied = restore_logs
        .iter()
        .find(|log| log.event == "agent.providers.restore_applied")
        .expect("the restore is logged");
    assert_eq!(applied.fields["files"], json!(1));
    assert_eq!(applied.fields["discarded"], json!(false));
    assert!(applied.fields.contains_key("duration_ms"));
    for log in logs.iter().chain(restore_logs.iter()) {
        let text = format!("{:?}", log.fields);
        assert!(!text.contains("beta-secret-value"), "{}", log.event);
        assert!(!text.contains("backups"), "{}", log.event);
    }

    assert!(test.apply(json!({ "op": "setModel", "model": "alpha-small" })));
    assert!(
        test.read()["backup"]["savedAtMs"].as_i64().unwrap() >= saved_at,
        "the first change after a restore keeps a new baseline"
    );
    test.restore(None);
    assert_eq!(fs::read(&file).unwrap(), original);
}

#[test]
fn restoring_a_file_that_did_not_exist_removes_it() {
    let test = ProvidersTest::new("providers backup absent", PROVIDER_GRANTS, ALL_OPERATIONS);
    let file = test.config_file();
    assert!(!file.exists());
    fs::remove_dir(file.parent().unwrap()).unwrap();
    assert!(test.apply(json!({ "op": "setModel", "model": "alpha-small" })));
    assert!(file.exists());
    assert_eq!(test.read()["backup"]["modifiedSince"], false);
    test.restore(None);
    assert!(!file.exists(), "the file Lithe created is removed");
    assert!(
        !file.parent().unwrap().exists(),
        "remove the empty directory created for this file"
    );
    assert_eq!(
        test.restore_refused(None),
        "agentProviders.noBackup",
        "nothing is left to restore"
    );
}

#[test]
fn a_removed_declaration_is_reported_without_writing_its_file() {
    let test = ProvidersTest::new("backup skip", PROVIDER_GRANTS, ALL_OPERATIONS);
    assert!(test.apply(json!({ "op": "setModel", "model": "new-model" })));
    let file = test.config_file();
    let contents = fs::read(&file).unwrap();
    let record = test.agent_backups().join("record.json");
    let mut saved = read_json(&record);
    let entry = saved["files"]
        .as_object_mut()
        .unwrap()
        .remove("main")
        .unwrap();
    saved["files"]["former"] = entry;
    fs::write(&record, serde_json::to_vec(&saved).unwrap()).unwrap();
    assert_eq!(test.restore_refused(None), "agentProviders.restoreFailed");
    assert_eq!(test.read()["backup"]["modifiedSince"], false);
    let request = json!({"agent": AGENT_KEY, "skipUnresolved": true});
    for stage in ["history", "record"] {
        crate::tests::BACKUP_FAULT.set(Some((stage, 0)));
        assert_eq!(
            test.harness
                .refused("agentProviders.restore", request.clone()),
            "agentProviders.restoreFailed"
        );
        assert!(test.read().get("backup").is_some());
    }
    let history = test.history();
    let result = test.harness.run("agentProviders.restore", request);
    assert_eq!(
        test.history(),
        history,
        "a second archive reuses the retained original"
    );
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../fixtures/agents/configuration-restore-v1.json"
    ))
    .unwrap();
    assert_eq!(result, fixture["allSkipped"]);
    assert_eq!(fs::read(file).unwrap(), contents);
    assert!(test.read().get("backup").is_none());
}

#[test]
fn restore_refuses_to_discard_later_changes_unless_asked() {
    let test = ProvidersTest::new("providers backup changed", PROVIDER_GRANTS, ALL_OPERATIONS);
    test.write_config(sample_config());
    let file = test.config_file();
    let original = fs::read(&file).unwrap();
    assert!(test.apply(json!({ "op": "setModel", "model": "alpha-small" })));

    let mut config = read_json(&file);
    config["model"] = json!("changed-elsewhere");
    test.write_config(config);
    let external = fs::read(&file).unwrap();
    assert_eq!(test.read()["backup"]["modifiedSince"], true);

    let (refused, logs) = capture::run(false, || test.restore_refused(None));
    assert_eq!(refused, "agentProviders.changedSinceApply");
    assert_eq!(fs::read(&file).unwrap(), external, "the file is untouched");
    let failed = logs
        .iter()
        .find(|log| log.event == "agent.providers.restore_failed")
        .expect("the refusal is logged");
    assert_eq!(
        failed.fields["reason"],
        json!("agentProviders.changedSinceApply")
    );
    assert_eq!(
        test.restore_refused(Some(false)),
        "agentProviders.changedSinceApply"
    );

    assert_eq!(
        test.restore(Some(true)),
        json!({ "restored": true, "unfollowed": false })
    );
    assert_eq!(fs::read(&file).unwrap(), original);
    assert!(
        test.history().contains(&external),
        "the discarded content is kept in history"
    );

    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    let background = test.restore_refused(None);
    trace::replace(previous);
    assert_eq!(background, "agentLibrary.userActionRequired");
}

#[test]
fn restore_without_a_backup_is_refused() {
    let test = ProvidersTest::new("providers backup none", PROVIDER_GRANTS, ALL_OPERATIONS);
    test.write_config(sample_config());
    assert_eq!(test.restore_refused(None), "agentProviders.noBackup");
    assert_eq!(
        test.harness.refused(
            "agentProviders.restore",
            json!({ "agent": AGENT_KEY, "extra": true })
        ),
        "agents.invalidPayload"
    );
}

#[test]
fn a_change_whose_backup_fails_is_not_written() {
    let test = ProvidersTest::new("providers backup fails", PROVIDER_GRANTS, ALL_OPERATIONS);
    test.write_config(sample_config());
    let file = test.config_file();
    let original = fs::read(&file).unwrap();
    fs::create_dir_all(&test.library).unwrap();
    // A file where the backups directory goes cannot hold one.
    fs::write(test.backups(), b"not a directory").unwrap();
    assert_eq!(
        test.refused(json!({ "op": "setModel", "model": "alpha-small" })),
        "agentProviders.backupFailed"
    );
    assert_eq!(fs::read(&file).unwrap(), original, "the file is untouched");
    assert_eq!(test.staged_files(), 0);
    assert!(test.read().get("backup").is_none());
}

#[test]
fn history_keeps_only_the_newest_entries() {
    let test = ProvidersTest::new("providers backup history", PROVIDER_GRANTS, ALL_OPERATIONS);
    test.write_config(sample_config());
    for index in 0..25 {
        assert!(test.apply(json!({ "op": "setModel", "model": format!("model-{index}") })));
    }
    let history = test.history();
    assert_eq!(history.len(), 20);
    assert!(
        String::from_utf8_lossy(history.last().unwrap()).contains("model-23"),
        "the newest entry is what the last change replaced"
    );
    assert!(history
        .iter()
        .all(|entry| !String::from_utf8_lossy(entry).contains("\"model-0\"")));
}

#[test]
fn retry_after_record_commit_failure_reuses_saved_history_and_checks_external_edits() {
    for external in [false, true] {
        let test = ProvidersTest::new("backup retry after commit", PROVIDER_GRANTS, ALL_OPERATIONS);
        test.write_config(sample_config());
        let original = fs::read(test.config_file()).unwrap();
        assert!(test.apply(json!({"op":"setModel","model":"changed"})));
        crate::tests::BACKUP_FAULT.set(Some(("record", 0)));
        assert_eq!(test.restore_refused(None), "agentProviders.restoreFailed");
        assert_eq!(fs::read(test.config_file()).unwrap(), original);
        let history = test.history();
        // A fresh runtime opens the original on-disk record and progress cursor.
        let next = ProvidersTest::new("backup reopened", PROVIDER_GRANTS, ALL_OPERATIONS);
        next.harness.run(
            "agentLibrary.configure",
            json!({"directory":path_text(&test.library), "userHome":path_text(&test.home)}),
        );
        assert_eq!(next.read()["backup"]["modifiedSince"], false);
        if external {
            fs::write(test.config_file(), br#"{"model":"edited while closed"}"#).unwrap();
            assert_eq!(next.read()["backup"]["modifiedSince"], true);
            assert_eq!(
                next.restore_refused(None),
                "agentProviders.changedSinceApply"
            );
            next.restore(Some(true));
            assert!(test
                .history()
                .contains(&br#"{"model":"edited while closed"}"#.to_vec()));
        } else {
            next.restore(None);
            assert_eq!(history, test.history());
        }
        assert_eq!(fs::read(test.config_file()).unwrap(), original);
        assert!(next.read().get("backup").is_none());
    }
}

#[test]
fn restoring_an_absent_file_keeps_an_existing_or_newly_populated_parent() {
    for existing in [true, false] {
        let test = ProvidersTest::new("backup keep directory", PROVIDER_GRANTS, ALL_OPERATIONS);
        let file = test.config_file();
        let parent = file.parent().unwrap();
        if !existing {
            fs::remove_dir(parent).unwrap();
        }
        assert!(test.apply(json!({"op":"setModel","model":"new"})));
        if !existing {
            fs::write(parent.join("user.txt"), b"mine").unwrap();
        }
        test.restore(None);
        assert!(parent.is_dir());
        assert!(!file.exists());
        if !existing {
            assert_eq!(fs::read(parent.join("user.txt")).unwrap(), b"mine");
        }
    }
}

#[test]
fn restore_preserves_a_replacement_directory_at_the_same_path() {
    let test = ProvidersTest::new("replaced directory", PROVIDER_GRANTS, ALL_OPERATIONS);
    let file = test.config_file();
    let parent = file.parent().unwrap();
    fs::remove_dir(parent).unwrap();
    assert!(test.apply(json!({"op":"setModel","model":"changed"})));
    fs::rename(parent, test.home.join("moved")).unwrap();
    fs::create_dir(parent).unwrap();
    test.restore(Some(true));
    assert!(parent.is_dir());
    assert!(test.home.join("moved/config.json").is_file());
}

#[test]
fn restore_and_subsequent_edits_keep_history_after_clock_rollback() {
    let test = ProvidersTest::new(
        "restore after clock rollback",
        PROVIDER_GRANTS,
        ALL_OPERATIONS,
    );
    test.write_config(sample_config());
    let original = fs::read(test.config_file()).unwrap();
    for n in 0..20 {
        assert!(test.apply(json!({"op":"setModel", "model":format!("record-{n}")})));
    }
    let overwritten = fs::read(test.config_file()).unwrap();
    let before = test.history();

    // Move the existing entries one day ahead without changing the host clock or their order.
    let history = test.agent_backups().join("history");
    let mut names: Vec<_> = fs::read_dir(&history)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    let tomorrow = crate::now_ms() + 86_400_000;
    for (n, name) in names.iter().enumerate() {
        let (_, suffix) = name.to_str().unwrap().split_once('-').unwrap();
        let millis = tomorrow + n as i64;
        fs::rename(
            history.join(name),
            history.join(format!("{millis:016}-{suffix}")),
        )
        .unwrap();
    }

    test.restore(None);
    assert_eq!(fs::read(test.config_file()).unwrap(), original);
    assert_eq!(
        test.history(),
        [&before[1..], std::slice::from_ref(&overwritten)].concat()
    );
    assert!(test.apply(json!({"op":"setModel", "model":"after-restore"})));
    assert_eq!(
        test.history(),
        [&before[2..], &[overwritten, original]].concat()
    );
}

#[test]
fn retry_after_cursor_failure_consumes_one_history_slot() {
    let test = ProvidersTest::new("retry full history", PROVIDER_GRANTS, ALL_OPERATIONS);
    test.write_config(sample_config());
    for n in 0..20 {
        assert!(test.apply(json!({"op":"setModel", "model":format!("record-{n}")})));
    }
    let before = test.history();
    let current = fs::read(test.config_file()).unwrap();
    assert_eq!(before.len(), 20);
    for stage in ["cursor", "history"] {
        crate::tests::BACKUP_FAULT.set(Some((stage, 0)));
        assert_eq!(test.restore_refused(None), "agentProviders.restoreFailed");
        assert_eq!(test.history(), before, "no eviction before publication");
    }
    crate::tests::BACKUP_FAULT.set(Some(("afterHistory", 0)));
    assert_eq!(test.restore_refused(None), "agentProviders.restoreFailed");
    assert_eq!(fs::read(test.config_file()).unwrap(), current);
    let expected = [&before[1..], &[current][..]].concat();
    assert_eq!(test.history(), expected);
    // An incomplete entry must be repaired under its reserved name.
    let published = fs::read_dir(test.agent_backups().join("history"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .max()
        .unwrap();
    fs::write(&published, b"partial").unwrap();
    test.restore(None);
    assert_eq!(test.history(), expected);
    assert_eq!(fs::read(published).unwrap(), *expected.last().unwrap());
}
