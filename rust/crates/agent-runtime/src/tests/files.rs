//! The file helpers every part of the runtime shares: bounded reads and
//! writes that replace a file whole.

use super::*;
use crate::files::{read_bounded, replace_file, ReadFailure};

/// The names in `directory`, sorted.
fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn bounded_reads_refuse_large_files_and_what_is_not_a_file() {
    let dir = TempDir::new("files read");
    let file = dir.path().join("file");
    assert_eq!(read_bounded(&file, 4), Ok(None));
    fs::write(&file, b"four").unwrap();
    assert_eq!(read_bounded(&file, 4), Ok(Some(b"four".to_vec())));
    assert_eq!(read_bounded(&file, 3), Err(ReadFailure::TooLarge));
    // Windows refuses to open a directory; elsewhere it is not a file.
    assert!(matches!(
        read_bounded(dir.path(), 4),
        Err(ReadFailure::Io(_))
    ));
    assert_eq!(
        ReadFailure::TooLarge.kind(),
        std::io::ErrorKind::FileTooLarge
    );
}

#[test]
fn replacing_a_file_leaves_only_the_new_bytes() {
    let dir = TempDir::new("files replace");
    let file = dir.path().join("settings.json");
    let mut leftovers = 0;
    replace_file(&file, b"first", |_| leftovers += 1).unwrap();
    replace_file(&file, b"second", |_| leftovers += 1).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"second");
    assert_eq!(names(dir.path()), ["settings.json"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // A write that cannot be put in place removes its new file.
    let blocked = dir.path().join("blocked");
    fs::create_dir(&blocked).unwrap();
    fs::write(
        blocked.join("inside"),
        b"keeps the directory from being replaced",
    )
    .unwrap();
    assert!(replace_file(&blocked, b"bytes", |_| leftovers += 1).is_err());
    assert_eq!(names(dir.path()), ["blocked", "settings.json"]);
    assert_eq!(leftovers, 0);
}
