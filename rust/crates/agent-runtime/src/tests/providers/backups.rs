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
        2,
        "only a time and a boolean"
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
    assert_eq!(restored, json!({ "restored": true }));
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
    assert!(test.apply(json!({ "op": "setModel", "model": "alpha-small" })));
    assert!(file.exists());
    assert_eq!(test.read()["backup"]["modifiedSince"], false);
    test.restore(None);
    assert!(!file.exists(), "the file Lithe created is removed");
    assert_eq!(
        test.restore_refused(None),
        "agentProviders.noBackup",
        "nothing is left to restore"
    );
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

    assert_eq!(test.restore(Some(true)), json!({ "restored": true }));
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
