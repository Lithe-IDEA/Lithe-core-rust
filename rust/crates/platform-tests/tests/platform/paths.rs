//! Canonical path simplification through `lithe_platform::paths` on the
//! host's file system.

use crate::support::TempDir;
use lithe_platform::paths::simplify_verbatim_path;
use lithe_platform::Platform;

#[test]
fn canonicalizing_an_ordinary_directory_simplifies_to_an_ordinary_path() {
    let directory = TempDir::new("lithe canonical path");
    let canonical = directory.path().canonicalize().expect("canonicalize");
    let simplified = simplify_verbatim_path(canonical, Platform::HOST);
    let text = simplified.to_string_lossy();
    assert!(
        !text.starts_with(r"\\?\"),
        "simplified path must not keep a Windows verbatim prefix: {text}"
    );
    assert!(
        simplified.exists(),
        "simplified path must still address the directory: {text}"
    );
}
