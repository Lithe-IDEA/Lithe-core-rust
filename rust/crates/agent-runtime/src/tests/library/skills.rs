//! The library's own skills: creating one, reading and writing its
//! `SKILL.md` whole against a revision with a backup first, copying one in
//! from a folder with its source recorded, telling that the folder or the
//! library's copy changed since, installing it again, and removing it with
//! what Core keeps about it.

use super::*;

const SKILL_TEXT: &str =
    "---\nname: folder-skill\ndescription: Checks the sample project.\n---\n\nBody\n";

fn create(test: &LibraryTest, payload: Value) -> Value {
    test.harness.run("agentLibrary.createSkill", payload)
}

fn read_skill(test: &LibraryTest, name: &str) -> Value {
    test.harness
        .run("agentLibrary.readSkill", json!({ "name": name }))
}

fn write_skill(test: &LibraryTest, name: &str, revision: &Value, text: &str) -> Value {
    test.harness.run(
        "agentLibrary.writeSkill",
        json!({ "name": name, "revision": revision, "text": text }),
    )
}

fn refused_write(test: &LibraryTest, name: &str, revision: &Value, text: &str) -> String {
    test.harness.refused(
        "agentLibrary.writeSkill",
        json!({ "name": name, "revision": revision, "text": text }),
    )
}

fn check(test: &LibraryTest) -> Vec<Value> {
    test.harness
        .run("agentLibrary.checkSkillSources", json!({}))["skills"]
        .as_array()
        .unwrap()
        .clone()
}

/// The skill row `name` of `agentLibrary.read`.
fn skill_row(test: &LibraryTest, name: &str) -> Value {
    test.read()["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .cloned()
        .unwrap_or_else(|| panic!("the library lists {name}"))
}

/// The contents of every file under `root`, by path relative to it with
/// `/`, so a test can see what a directory holds.
fn contents(root: &Path) -> BTreeMap<String, String> {
    fn visit(root: &Path, directory: &Path, found: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(root, &path, found);
            } else {
                let relative = path.strip_prefix(root).unwrap();
                let key = relative
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                found.insert(key, fs::read_to_string(&path).unwrap_or_default());
            }
        }
    }
    let mut found = BTreeMap::new();
    if root.exists() {
        visit(root, root, &mut found);
    }
    found
}

/// What the library keeps in `backups/`, by path relative to it.
fn backups(test: &LibraryTest) -> BTreeMap<String, String> {
    contents(&test.library.join("backups"))
}

/// A folder with a skill in it, and what a copy leaves behind.
fn source_folder(test: &LibraryTest) -> PathBuf {
    let source = test.harness.dir.path().join("source").join("folder-skill");
    fs::create_dir_all(source.join("scripts")).unwrap();
    fs::create_dir_all(source.join(".git")).unwrap();
    fs::write(source.join("SKILL.md"), SKILL_TEXT).unwrap();
    fs::write(source.join("scripts").join("run.sh"), "echo one\n").unwrap();
    fs::write(source.join(".DS_Store"), "finder").unwrap();
    fs::write(source.join(".git").join("HEAD"), "ref: main\n").unwrap();
    source
}

#[test]
fn a_new_skill_gets_front_matter_and_refuses_bad_names_descriptions_and_duplicates() {
    use crate::library::{front_matter_for_test, yaml_scalar_for_test};
    let test = LibraryTest::new("library skill create", CONFIGURATION_GRANTS);
    let created = create(
        &test,
        json!({ "name": "pdf-tools", "description": "Use when:  the user's PDF\n  has #tags" }),
    );
    assert_eq!(created["name"], "pdf-tools");
    let read = read_skill(&test, "pdf-tools");
    assert_eq!(read["revision"], created["revision"]);
    let text = read["text"].as_str().unwrap();
    assert_eq!(
        text,
        "---\nname: pdf-tools\ndescription: 'Use when: the user''s PDF has #tags'\n---\n\n# pdf-tools\n"
    );
    assert_eq!(
        front_matter_for_test(text),
        (
            Some("pdf-tools".into()),
            Some("Use when: the user's PDF has #tags".into())
        )
    );
    assert_eq!(
        skill_row(&test, "pdf-tools")["description"],
        "Use when: the user's PDF has #tags"
    );
    assert!(skill_row(&test, "pdf-tools").get("source").is_none());
    assert_eq!(read["files"], json!([]));

    let with_body = create(
        &test,
        json!({ "name": "notes", "description": "Takes notes.", "body": "Write notes." }),
    );
    assert_eq!(
        read_skill(&test, "notes")["text"],
        "---\nname: notes\ndescription: Takes notes.\n---\n\nWrite notes.\n"
    );
    assert_eq!(with_body["name"], "notes");
    assert_eq!(yaml_scalar_for_test("yes"), "'yes'");
    assert_eq!(yaml_scalar_for_test("1password"), "'1password'");
    assert_eq!(yaml_scalar_for_test("Plain text."), "Plain text.");

    let refused = |payload: Value| test.harness.refused("agentLibrary.createSkill", payload);
    let description = "Checks.";
    assert_eq!(
        refused(json!({ "name": "pdf-tools", "description": description })),
        "agentLibrary.skillExists"
    );
    assert_eq!(
        refused(json!({ "name": "PDF-Tools", "description": description })),
        "agentLibrary.skillExists",
        "a name differing only in case is the same skill on every host"
    );
    for name in [".hidden", "con", "trail.", "two words", "", &"a".repeat(65)] {
        assert_eq!(
            refused(json!({ "name": name, "description": description })),
            "agentLibrary.invalidSkillName",
            "{name:?}"
        );
    }
    for description in [
        " \n ".to_string(),
        "x".repeat(1025),
        "bell\u{7}".to_string(),
    ] {
        assert_eq!(
            refused(json!({ "name": "fresh", "description": description })),
            "agentLibrary.invalidSkillDescription"
        );
    }
    assert_eq!(
        refused(
            json!({ "name": "fresh", "description": description, "body": "x".repeat(70 * 1024) })
        ),
        "agentLibrary.fileTooLarge"
    );
    assert_eq!(
        refused(json!({ "name": "fresh", "description": description, "body": "nul\u{0}" })),
        "agentLibrary.invalidSkillFile"
    );
    assert_eq!(
        refused(json!({ "name": "fresh", "description": description, "extra": true })),
        "agents.invalidPayload"
    );
    assert!(!test.library.join("skills").join("fresh").exists());
    assert_eq!(
        fs::read_dir(test.library.join("staging")).unwrap().count(),
        0,
        "a refused skill leaves nothing in staging"
    );

    // An entry of `skills/` that is not a skill keeps its name, in any case.
    let skills = test.library.join("skills");
    fs::create_dir(skills.join("stray")).unwrap();
    fs::write(skills.join("loose.md"), "not a skill").unwrap();
    for name in ["stray", "STRAY", "loose.md"] {
        assert_eq!(
            refused(json!({ "name": name, "description": description })),
            "agentLibrary.skillNameTaken",
            "{name}"
        );
    }
    assert!(
        test.read()["skills"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["name"] != "stray"),
        "read lists skills only"
    );
    let own = test.home.join(".sample").join("skills").join("stray");
    fs::create_dir_all(&own).unwrap();
    fs::write(own.join("SKILL.md"), "---\nname: stray\n---\n").unwrap();
    let found = test.read()["found"]["skills"].clone();
    let group = found
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "stray")
        .expect("the agent's own skill is found");
    assert_eq!(
        (group["importable"].clone(), group["reason"].clone()),
        (json!(false), json!("agentLibrary.skillNameTaken"))
    );
    assert_eq!(
        test.harness.refused(
            "agentLibrary.importSkill",
            json!({ "agent": AGENT_KEY, "name": "stray" })
        ),
        "agentLibrary.skillNameTaken"
    );
}

#[test]
fn front_matter_comments_are_read_as_yaml_reads_them() {
    use crate::library::front_matter_for_test;
    let read = |fields: &str| front_matter_for_test(&format!("---\n{fields}\n---\n"));
    assert_eq!(
        read("name: lint # the linter\ndescription: Checks code. # short"),
        (Some("lint".into()), Some("Checks code.".into()))
    );
    let description = |value: &str| read(&format!("name: lint\ndescription: {value}")).1;
    assert_eq!(
        description("Issue#12 stays\t# after a tab"),
        Some("Issue#12 stays".into()),
        "a # without a blank before it is text"
    );
    assert_eq!(description("# only a comment"), None);
    assert_eq!(
        description("'Use # inside' # after"),
        Some("Use # inside".into())
    );
    assert_eq!(description("'it''s # kept'"), Some("it's # kept".into()));
    assert_eq!(
        description(r##""Say \"#1\" \\ done" # after"##),
        Some(r##"Say "#1" \ done"##.into())
    );
    assert_eq!(
        description("'not closed # here"),
        Some("'not closed # here".into()),
        "quotes that do not close leave the value as written"
    );
    assert_eq!(
        description("|\n  # a line, not a comment\n  more"),
        Some("# a line, not a comment\nmore".into())
    );

    // A write reads the front matter the same way.
    let test = LibraryTest::new("library skill comments", CONFIGURATION_GRANTS);
    let created = create(
        &test,
        json!({ "name": "notes", "description": "Takes notes." }),
    );
    let written = write_skill(
        &test,
        "notes",
        &created["revision"],
        "---\nname: notes # mine\ndescription: Takes notes. # short\n---\n\nBody\n",
    );
    assert_eq!(written["changed"], true);
    assert_eq!(skill_row(&test, "notes")["description"], "Takes notes.");
}

#[test]
fn more_skills_than_a_read_lists_are_cut_by_name_every_time() {
    let test = LibraryTest::new("library skill limit", CONFIGURATION_GRANTS);
    let skills = test.library.join("skills");
    let own = test.home.join(".sample").join("skills");
    // Made last first, so the order they were made in is not the answer.
    for index in (0..514).rev() {
        let name = format!("skill-{index:03}");
        for root in [&skills, &own] {
            fs::create_dir_all(root.join(&name)).unwrap();
            fs::write(
                root.join(&name).join("SKILL.md"),
                format!("---\nname: {name}\n---\n"),
            )
            .unwrap();
        }
    }
    let expected: Vec<String> = (0..512).map(|index| format!("skill-{index:03}")).collect();
    let listed = |read: &Value| -> (Vec<String>, Vec<String>) {
        let names = |rows: &Value| {
            rows.as_array()
                .unwrap()
                .iter()
                .map(|row| row["name"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        (
            names(&read["skills"]),
            names(&read["agents"][0]["skills"]["items"]),
        )
    };
    let first = listed(&test.read());
    assert_eq!(first.0, expected, "the library's first 512 by name");
    assert_eq!(first.1, expected, "the agent's first 512 by name");
    assert_eq!(listed(&test.read()), first, "every read lists the same");

    let refused = |name: &str| {
        test.harness.refused(
            "agentLibrary.createSkill",
            json!({ "name": name, "description": "More." }),
        )
    };
    assert_eq!(refused("skill-600"), "agentLibrary.libraryFull");
    assert_eq!(
        refused("skill-513"),
        "agentLibrary.skillNameTaken",
        "a skill beyond the listed ones still has its name"
    );
}

#[test]
fn a_skill_change_whose_backup_fails_is_refused_by_the_library() {
    let test = LibraryTest::new("library skill backup fails", CONFIGURATION_GRANTS);
    let created = create(
        &test,
        json!({ "name": "notes", "description": "Takes notes." }),
    );
    let source = source_folder(&test);
    test.harness.run(
        "agentLibrary.importSkill",
        json!({ "directory": path_text(&source) }),
    );
    fs::write(source.join("scripts").join("run.sh"), "echo two\n").unwrap();
    // A file where the backups directory goes cannot hold one.
    fs::write(test.library.join("backups"), "not a directory").unwrap();

    let text = "---\nname: notes\ndescription: Takes more notes.\n---\n";
    assert_eq!(
        refused_write(&test, "notes", &created["revision"], text),
        "agentLibrary.backupFailed"
    );
    assert_eq!(read_skill(&test, "notes")["revision"], created["revision"]);
    assert_eq!(
        test.harness.refused(
            "agentLibrary.reinstallSkill",
            json!({ "name": "folder-skill" })
        ),
        "agentLibrary.backupFailed"
    );
    assert_eq!(
        fs::read_to_string(
            test.library
                .join("skills")
                .join("folder-skill")
                .join("scripts")
                .join("run.sh")
        )
        .unwrap(),
        "echo one\n",
        "the library's copy stays"
    );
}

#[test]
fn a_skill_file_is_written_whole_only_at_its_revision_and_backed_up_first() {
    let test = LibraryTest::new("library skill write", CONFIGURATION_GRANTS);
    let created = create(
        &test,
        json!({ "name": "review", "description": "Reviews changes." }),
    );
    let skill = test.library.join("skills").join("review");
    fs::create_dir_all(skill.join("references")).unwrap();
    fs::write(skill.join("references").join("guide.md"), "12345").unwrap();
    fs::write(skill.join("helper.py"), "print()\n").unwrap();
    let read = read_skill(&test, "review");
    assert_eq!(
        read["files"],
        json!([
            { "path": "helper.py", "size": 8 },
            { "path": "references/guide.md", "size": 5 }
        ]),
        "other files are listed by path and size, never read"
    );
    let revision = read["revision"].clone();
    assert_eq!(revision, created["revision"]);

    let edited = "---\nname: review\ndescription: |\n  Reviews changes\n  before a merge.\n---\n\nRead the diff.\n";
    let written = write_skill(&test, "review", &revision, edited);
    assert_eq!(written["changed"], true);
    assert_ne!(written["revision"], revision);
    assert_eq!(read_skill(&test, "review")["text"], edited);
    assert_eq!(
        skill_row(&test, "review")["description"],
        "Reviews changes\nbefore a merge."
    );
    let kept = backups(&test);
    assert!(
        kept.iter()
            .any(|(path, text)| path.contains("/baseline/") && text.contains("# review")),
        "the file as it was is backed up: {kept:?}"
    );
    assert!(test.library.join("backups").read_dir().unwrap().count() == 1);

    assert_eq!(
        refused_write(&test, "review", &revision, edited),
        "agentLibrary.revisionChanged",
        "a write over a file read before the last write is refused"
    );
    let unchanged = write_skill(&test, "review", &written["revision"], edited);
    assert_eq!(
        unchanged,
        json!({ "changed": false, "revision": written["revision"] })
    );

    let current = written["revision"].clone();
    for (text, code) in [
        ("No front matter.\n", "agentLibrary.invalidSkillFile"),
        (
            "---\nname: review\ndescription: Open\n",
            "agentLibrary.invalidSkillFile",
        ),
        (
            "---\nname: review\ndescription: x\n---\nnul\u{0}",
            "agentLibrary.invalidSkillFile",
        ),
        (
            "---\nname: other\ndescription: Renamed.\n---\n",
            "agentLibrary.skillNameMismatch",
        ),
        (
            "---\ndescription: No name.\n---\n",
            "agentLibrary.skillNameMismatch",
        ),
        (
            "---\nname: review\n---\n",
            "agentLibrary.invalidSkillDescription",
        ),
        (
            "---\nname: review\ndescription: \"\"\n---\n",
            "agentLibrary.invalidSkillDescription",
        ),
    ] {
        assert_eq!(
            refused_write(&test, "review", &current, text),
            code,
            "{text:?}"
        );
    }
    let long = format!(
        "---\nname: review\ndescription: {}\n---\n",
        "x".repeat(1025)
    );
    assert_eq!(
        refused_write(&test, "review", &current, &long),
        "agentLibrary.invalidSkillDescription"
    );
    let large = format!(
        "---\nname: review\ndescription: Big.\n---\n{}",
        "x".repeat(64 * 1024)
    );
    assert_eq!(
        refused_write(&test, "review", &current, &large),
        "agentLibrary.fileTooLarge"
    );
    assert_eq!(read_skill(&test, "review")["text"], edited);

    // A file whose name is not the directory's keeps it.
    fs::write(
        skill.join("SKILL.md"),
        "---\nname: Code Review\ndescription: Old style.\n---\n",
    )
    .unwrap();
    let renamed = read_skill(&test, "review")["revision"].clone();
    let kept_name = "---\nname: Code Review\ndescription: Still old style.\n---\n";
    assert_eq!(
        write_skill(&test, "review", &renamed, kept_name)["changed"],
        true
    );

    assert_eq!(
        test.harness
            .refused("agentLibrary.readSkill", json!({ "name": "absent" })),
        "agentLibrary.unknownItem"
    );
    assert_eq!(
        refused_write(&test, "absent", &current, edited),
        "agentLibrary.unknownItem"
    );
    fs::write(skill.join("SKILL.md"), [0xff, 0xfe, b'\n']).unwrap();
    assert_eq!(
        test.harness
            .refused("agentLibrary.readSkill", json!({ "name": "review" })),
        "agentLibrary.unreadable",
        "a SKILL.md that is not UTF-8 is never read for editing"
    );

    let (refused, logs) = capture::run(false, || refused_write(&test, "absent", &current, edited));
    assert_eq!(refused, "agentLibrary.unknownItem");
    let failed = logs
        .iter()
        .find(|log| log.event == "agent.library.skill_change_failed")
        .expect("a refused skill change is logged");
    assert_eq!(failed.fields["change"], "write");
    assert_eq!(failed.fields["reason"], "agentLibrary.unknownItem");

    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    let create = test.harness.refused(
        "agentLibrary.createSkill",
        json!({ "name": "late", "description": "Late." }),
    );
    let write = refused_write(&test, "review", &current, edited);
    let reinstall = test
        .harness
        .refused("agentLibrary.reinstallSkill", json!({ "name": "review" }));
    trace::replace(previous);
    assert_eq!(create, "agentLibrary.userActionRequired");
    assert_eq!(write, "agentLibrary.userActionRequired");
    assert_eq!(reinstall, "agentLibrary.userActionRequired");
}

#[test]
fn a_skill_from_a_folder_records_its_source_and_is_installed_again_from_it() {
    let test = LibraryTest::new("library skill source", CONFIGURATION_GRANTS);
    let source = source_folder(&test);
    let imported = test.harness.run(
        "agentLibrary.importSkill",
        json!({ "directory": path_text(&source) }),
    );
    assert_eq!(
        imported,
        json!({ "name": "folder-skill", "files": 2, "skipped": 2 }),
        "`.git` and `.DS_Store` stay behind"
    );
    let library_copy = test.library.join("skills").join("folder-skill");
    assert_eq!(
        contents(&library_copy).keys().collect::<Vec<_>>(),
        ["SKILL.md", "scripts/run.sh"]
    );
    let row = skill_row(&test, "folder-skill");
    assert_eq!(row["source"]["path"], path_text(&source));
    let installed_at = row["source"]["installedAtMs"].as_i64().unwrap();
    assert!(installed_at > 0);
    assert_eq!(
        check(&test),
        vec![json!({
            "name": "folder-skill",
            "path": path_text(&source),
            "installedAtMs": installed_at,
            "edited": false,
            "state": "unchanged",
        })]
    );
    // What a copy leaves behind is no change.
    fs::write(source.join(".DS_Store"), "finder moved a window").unwrap();
    assert_eq!(check(&test)[0]["state"], "unchanged");

    fs::write(source.join("scripts").join("run.sh"), "echo two\n").unwrap();
    assert_eq!(check(&test)[0]["state"], "changed");
    let (reinstalled, logs) = capture::run(false, || {
        test.harness.run(
            "agentLibrary.reinstallSkill",
            json!({ "name": "folder-skill" }),
        )
    });
    let finished = logs
        .iter()
        .find(|log| log.event == "agent.library.skill_reinstall_finished")
        .expect("a reinstall is logged");
    assert_eq!(finished.fields["changed"], true);
    assert_eq!(finished.fields["discarded"], false);
    for log in &logs {
        let fields = serde_json::to_string(&log.fields).unwrap();
        assert!(
            !fields.contains("folder-skill") && !fields.contains("echo"),
            "logs carry no name, path or content: {fields}"
        );
    }
    assert_eq!(
        reinstalled,
        json!({ "name": "folder-skill", "files": 2, "skipped": 2, "changed": true })
    );
    assert_eq!(
        fs::read_to_string(library_copy.join("scripts").join("run.sh")).unwrap(),
        "echo two\n"
    );
    assert!(
        backups(&test)
            .iter()
            .any(|(path, text)| path.ends_with("/replaced/scripts/run.sh") && text == "echo one\n"),
        "the version a reinstall replaced is kept with the skill's backups"
    );
    assert_eq!(check(&test)[0]["state"], "unchanged");
    let again = test.harness.run(
        "agentLibrary.reinstallSkill",
        json!({ "name": "folder-skill" }),
    );
    assert_eq!(
        again["changed"], false,
        "an unchanged source changes nothing"
    );

    // An edit in the library is replaced only when the user says so.
    let revision = read_skill(&test, "folder-skill")["revision"].clone();
    let edited = SKILL_TEXT.replace("Body", "Edited body");
    write_skill(&test, "folder-skill", &revision, &edited);
    let row = &check(&test)[0];
    assert_eq!(row["edited"], true);
    assert_eq!(row["state"], "unchanged");
    assert_eq!(
        test.harness.refused(
            "agentLibrary.reinstallSkill",
            json!({ "name": "folder-skill" }),
        ),
        "agentLibrary.skillEdited"
    );
    assert_eq!(read_skill(&test, "folder-skill")["text"], edited);
    let discarded = test.harness.run(
        "agentLibrary.reinstallSkill",
        json!({ "name": "folder-skill", "discardEdits": true }),
    );
    assert_eq!(discarded["changed"], true);
    assert_eq!(read_skill(&test, "folder-skill")["text"], SKILL_TEXT);
    assert!(
        backups(&test)
            .iter()
            .any(|(path, text)| path.ends_with("/replaced/SKILL.md") && *text == edited),
        "the edited version is kept"
    );
    assert_eq!(check(&test)[0]["edited"], false);

    // A source that is gone, or no longer a skill, cannot be installed from.
    fs::remove_file(source.join("SKILL.md")).unwrap();
    let row = &check(&test)[0];
    assert_eq!(row["state"], "unavailable");
    assert_eq!(row["reason"], "agentLibrary.notSkill");
    fs::remove_dir_all(&source).unwrap();
    let row = &check(&test)[0];
    assert_eq!(row["reason"], "agentLibrary.sourceMissing");
    assert_eq!(
        test.harness.refused(
            "agentLibrary.reinstallSkill",
            json!({ "name": "folder-skill" }),
        ),
        "agentLibrary.sourceMissing"
    );
    assert!(
        library_copy.join("SKILL.md").is_file(),
        "the library's copy stays"
    );

    create(&test, json!({ "name": "own", "description": "Mine." }));
    assert_eq!(
        test.harness
            .refused("agentLibrary.reinstallSkill", json!({ "name": "own" })),
        "agentLibrary.noSource"
    );
    assert_eq!(
        test.harness.run(
            "agentLibrary.checkSkillSources",
            json!({ "names": ["own"] })
        )["skills"],
        json!([]),
        "only skills copied in from a folder have a source"
    );
    assert_eq!(
        test.harness.refused(
            "agentLibrary.checkSkillSources",
            json!({ "names": ["bad name"] }),
        ),
        "agentLibrary.invalidSkillName"
    );

    test.harness.run(
        "agentLibrary.removeSkill",
        json!({ "name": "folder-skill" }),
    );
    assert!(!library_copy.exists());
    assert!(check(&test).is_empty());
    let sources = fs::read_to_string(test.library.join("sources.json")).unwrap();
    assert!(!sources.contains("folder-skill"), "{sources}");
    assert!(
        !backups(&test)
            .keys()
            .any(|path| path.contains("/replaced/")),
        "a removed skill's backups go with it"
    );
}

#[test]
fn a_copy_refuses_too_deep_a_folder_and_leaves_nothing_behind() {
    let test = LibraryTest::new("library skill bounds", CONFIGURATION_GRANTS);
    let source = test.harness.dir.path().join("deep");
    let mut directory = source.clone();
    for level in 0..18 {
        directory = directory.join(format!("level-{level}"));
    }
    fs::create_dir_all(&directory).unwrap();
    fs::write(source.join("SKILL.md"), SKILL_TEXT).unwrap();
    fs::write(directory.join("deepest.md"), "deep").unwrap();
    assert_eq!(
        test.harness.refused(
            "agentLibrary.importSkill",
            json!({ "directory": path_text(&source) }),
        ),
        "agentLibrary.skillTooLarge"
    );
    assert_eq!(
        test.harness.refused(
            "agentLibrary.importSkill",
            json!({ "directory": path_text(&test.harness.dir.path().join("absent")) }),
        ),
        "agentLibrary.notSkill"
    );
    assert!(!test.library.join("skills").join("folder-skill").exists());
    assert_eq!(
        fs::read_dir(test.library.join("staging")).unwrap().count(),
        0
    );
}

#[cfg(unix)]
#[test]
fn a_copy_never_follows_links_refuses_special_files_and_keeps_executable_bits() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    // A short name: a socket's path has at most about 100 bytes.
    let test = LibraryTest::new("sk", CONFIGURATION_GRANTS);
    let source = source_folder(&test);
    let outside = test.harness.dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.txt"), "secret").unwrap();
    symlink(&outside, source.join("outside")).unwrap();
    symlink(
        source.join("scripts").join("run.sh"),
        source.join("run-link.sh"),
    )
    .unwrap();
    let script = source.join("scripts").join("run.sh");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

    let imported = test.harness.run(
        "agentLibrary.importSkill",
        json!({ "directory": path_text(&source) }),
    );
    assert_eq!(
        imported["skipped"], 4,
        "both links and what a copy leaves behind"
    );
    let library_copy = test.library.join("skills").join("folder-skill");
    assert!(!library_copy.join("outside").exists());
    assert!(fs::symlink_metadata(library_copy.join("run-link.sh")).is_err());
    let mode = fs::metadata(library_copy.join("scripts").join("run.sh"))
        .unwrap()
        .permissions()
        .mode();
    assert_ne!(mode & 0o111, 0, "an executable script stays executable");
    let sources = fs::metadata(test.library.join("sources.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(sources & 0o077, 0, "the source record is the owner's only");

    // The executable bit is part of what a source holds.
    fs::set_permissions(&script, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(check(&test)[0]["state"], "changed");

    let special = test.harness.dir.path().join("s");
    fs::create_dir_all(&special).unwrap();
    fs::write(
        special.join("SKILL.md"),
        SKILL_TEXT.replace("folder-skill", "special"),
    )
    .unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(special.join("a.sock")).unwrap();
    assert_eq!(
        test.harness.refused(
            "agentLibrary.importSkill",
            json!({ "directory": path_text(&special) }),
        ),
        "agentLibrary.specialFile"
    );
    assert!(!test.library.join("skills").join("special").exists());

    let linked = test.harness.dir.path().join("linked-skill-file");
    fs::create_dir_all(&linked).unwrap();
    symlink(source.join("SKILL.md"), linked.join("SKILL.md")).unwrap();
    assert_eq!(
        test.harness.refused(
            "agentLibrary.importSkill",
            json!({ "directory": path_text(&linked) }),
        ),
        "agentLibrary.notSkill",
        "a SKILL.md that is a link is not copied"
    );
}
