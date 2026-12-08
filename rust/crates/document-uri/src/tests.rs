use super::*;
use serde_json::json;

#[test]
fn document_paths_resolve_inside_lsp_requests_without_changing_virtual_uris() {
    let mut request = json!({"uri":{"path":"C:\\work\\A#B.txt","platform":"auto"},
        "virtualUri":"untitled://contents/A#B", "text":"unchanged",
        "diagnostics":[{"relatedInformation":[{"location":{"uri":{"path":"/work/A#B.txt","platform":"posix"}}},
            {"location":{"uri":"untitled://contents/A#B"}}]}]});
    resolve_request_paths("lsp.request", &mut request).unwrap();
    assert_eq!(request["uri"], "file:///C:/work/A%23B.txt");
    assert_eq!(request["virtualUri"], "untitled://contents/A#B");
    assert_eq!(
        request["diagnostics"][0]["relatedInformation"][0]["location"]["uri"],
        "file:///work/A%23B.txt"
    );
    assert_eq!(
        request["diagnostics"][0]["relatedInformation"][1]["location"]["uri"],
        "untitled://contents/A#B"
    );
    let mut changes = json!({"changes":[
        {"uri":{"path":"/work/A?.txt","platform":"posix"},"kind":"changed"},
        {"uri":"file:///already%20encoded","kind":"deleted"}
    ]});
    resolve_request_paths("lsp.workspaceFilesChanged", &mut changes).unwrap();
    assert_eq!(changes["changes"][0]["uri"], "file:///work/A%3F.txt");
    assert_eq!(changes["changes"][1]["uri"], "file:///already%20encoded");
    let mut invalid = json!({"uri":{"path":"relative","platform":"posix"}});
    assert!(resolve_request_paths("lsp.syncDocument", &mut invalid).is_err());
}

/// `canonicalize` returns verbatim paths on Windows. The URI is the one of the
/// ordinary form, whether the platform is given or detected, with the prefix in
/// either case and either separator.
#[test]
fn verbatim_windows_paths_give_the_uri_of_their_ordinary_form() {
    for (path, uri) in [
        (r"\\?\C:\work\A#B.txt", "file:///C:/work/A%23B.txt"),
        ("//?/C:/work/repo", "file:///C:/work/repo"),
        (
            r"\\?\UNC\server\share\repo\a.txt",
            "file://server/share/repo/a.txt",
        ),
        (r"\\?\unc\server\share\a.txt", "file://server/share/a.txt"),
    ] {
        for platform in [DocumentPathPlatform::Windows, DocumentPathPlatform::Auto] {
            assert_eq!(
                platform.document_uri(path).unwrap(),
                uri,
                "{platform:?}: {path}"
            );
        }
    }
}

/// A path that needs verbatim semantics keeps its prefix, which is neither a
/// drive nor a share host, so it has no URI. Dropping the prefix would name
/// another entry: `..` is a literal name under `\\?\`, and a name ending in a
/// dot or a space is not the same file in ordinary form.
#[test]
fn a_windows_path_that_needs_verbatim_semantics_has_no_uri() {
    for path in [
        r"\\?\C:\work\repo.",
        r"\\?\C:\work\repo ",
        r"\\?\C:\work\CON",
        r"\\?\C:\work\..\repo",
        r"\\?\Volume{fixture}\repo",
        r"\\?\UNC\server",
    ] {
        assert!(
            DocumentPathPlatform::Windows.document_uri(path).is_err(),
            "{path}"
        );
    }
}
