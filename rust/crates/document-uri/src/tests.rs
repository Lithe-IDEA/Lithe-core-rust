use super::*;
use lithe_platform::Platform;
use serde_json::json;

/// The host opens, reveals and searches what a server names, so each platform
/// reads the same URI with its own path syntax.
#[test]
fn file_uris_resolve_to_the_native_path_of_each_platform() {
    for (uri, windows, posix) in [
        (
            "file:///D:/work/demo-app/UserMapper.xml",
            Some(r"D:\work\demo-app\UserMapper.xml"),
            Some("/D:/work/demo-app/UserMapper.xml"),
        ),
        (
            "file:///d:/work/UserMapper.xml",
            Some(r"d:\work\UserMapper.xml"),
            Some("/d:/work/UserMapper.xml"),
        ),
        ("file:///D:/", Some(r"D:\"), Some("/D:/")),
        (
            "file:///D%3A/work/my%20app/%E4%B8%AD%E6%96%87/UserMapper.xml",
            Some(r"D:\work\my app\中文\UserMapper.xml"),
            Some("/D:/work/my app/中文/UserMapper.xml"),
        ),
        (
            "FILE:///D:/work/Upper.xml",
            Some(r"D:\work\Upper.xml"),
            Some("/D:/work/Upper.xml"),
        ),
        (
            "file://localhost/D:/work/Bar.xml",
            Some(r"D:\work\Bar.xml"),
            Some("/D:/work/Bar.xml"),
        ),
        (
            "file://LOCALHOST/D:/work/Bar.xml",
            Some(r"D:\work\Bar.xml"),
            Some("/D:/work/Bar.xml"),
        ),
        (
            "file://fileserver/share/Baz.xml",
            Some(r"\\fileserver\share\Baz.xml"),
            None,
        ),
        (
            "file:////fileserver/share/Baz.xml",
            Some(r"\\fileserver\share\Baz.xml"),
            Some("//fileserver/share/Baz.xml"),
        ),
        ("file://fileserver/share", Some(r"\\fileserver\share"), None),
        (
            "file:///Users/dev/Foo.xml",
            None,
            Some("/Users/dev/Foo.xml"),
        ),
        (
            "file:///tmp/my%20app/%E4%B8%AD%E6%96%87.xml",
            None,
            Some("/tmp/my app/中文.xml"),
        ),
        // A query or fragment is not part of a path; the link names the file
        // before it.
        (
            "file:///D:/work/A.xml?plain=1#L3",
            Some(r"D:\work\A.xml"),
            Some("/D:/work/A.xml"),
        ),
    ] {
        assert_eq!(
            native_path_for_uri(uri, Platform::Windows).as_deref(),
            windows,
            "windows: {uri}"
        );
        assert_eq!(
            native_path_for_uri(uri, Platform::Unix).as_deref(),
            posix,
            "posix: {uri}"
        );
    }
}

/// Every refusal here is a URI that names no file the host may open, on either
/// platform; a wrong answer would open or reveal an entry the server never
/// named.
#[test]
fn a_uri_that_names_no_local_file_resolves_to_nothing() {
    for uri in [
        "file:relative/a.xml",
        "file://",
        "file://fileserver",
        "file://fileserver/",
        "file://fileserver//share/a.xml",
        "file://fileserver/../a.xml",
        "file://fileserver/C:/a.xml",
        "file://C:/work/bad.xml",
        "file://user@localhost/D:/a.xml",
        "file://user@localhost/Users/dev/Foo.xml",
        "jar:file:///lib/rt.jar!/java/lang/String.class",
        "https://example.com/a",
        "untitled://contents/A",
        "/D:/work/A.xml",
        "D:/work/A.xml",
        "file:///a%zz/b",
        "file:///a%2",
        "file:///a/%FF%FE/b",
        "file:///a%00b",
        "file://fileserver%00/share/a.xml",
        "file:///a\nb",
    ] {
        for platform in Platform::ALL {
            assert_eq!(
                native_path_for_uri(uri, platform),
                None,
                "{platform:?}: {uri}"
            );
        }
    }
}

/// A Windows path that is not a drive and not a share depends on a current
/// drive or directory, so it names no file the host may open.
#[test]
fn windows_refuses_paths_without_a_drive_or_share() {
    for uri in [
        "file:///relative/no-drive.xml",
        "file:///D:",
        "file:///1:/bad.xml",
        "file:///D:work/A.xml",
    ] {
        assert_eq!(native_path_for_uri(uri, Platform::Windows), None, "{uri}");
    }
}

#[test]
fn document_path_command_answers_one_entry_per_uri() {
    let answer = document_path_command(json!({
        "uris": ["file:///D:/work/A.xml", "https://example.com/a", "file:///tmp/b"],
        "platform": "windows",
    }))
    .unwrap();
    assert_eq!(answer, json!({"paths": [r"D:\work\A.xml", null, null]}));
    assert_eq!(
        document_path_command(json!({"uris": [], "platform": "posix"})).unwrap(),
        json!({"paths": []})
    );
    let uris = vec!["file:///tmp/a"; MAX_DOCUMENT_PATH_URIS + 1];
    assert!(document_path_command(json!({"uris": uris, "platform": "posix"})).is_err());
    assert!(document_path_command(json!({"uris": [], "platform": "auto"})).is_err());
    assert!(document_path_command(json!({"uris": []})).is_err());
    assert!(document_path_command(json!({"uris": [], "platform": "posix", "extra": 1})).is_err());
}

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
