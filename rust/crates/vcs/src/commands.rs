//! The `vcs.*` commands: JSON in, outcome envelope out.
//!
//! Like `build.detect`, `vcs.detectRoots` takes the manifests of the enabled
//! plugins and validates each again, so a host never trusts its own cache of
//! a manifest. Malformed payloads fail the call; rejected manifests and
//! replies come back as `{status: "rejected", error}`.

use super::manifest::{built_in_git_markers, VcsProviderDeclaration, BUILT_IN_GIT};
use super::model::{is_root_relative, Capabilities};
use super::requests::{self, Operation};
use super::roots::{self, Mapping, MarkerSet, RootScanRequest, RootScanResult};
use super::VcsManifest;
use lithe_platform::paths::simplify_verbatim_path;
use lithe_platform::Platform;
use lithe_plugin_model::{decode_payload, is_official_namespace, outcome};
use lithe_protocol::{CoreError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DetectRootsRequest {
    /// Absolute workspace root.
    workspace_root: String,
    /// Manifests of the enabled plugins, in any order.
    #[serde(default)]
    plugins: Vec<DetectPlugin>,
    /// The user's choices for ambiguous directories.
    #[serde(default)]
    mappings: Vec<MappingInput>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DetectPlugin {
    manifest: Value,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MappingInput {
    id: String,
    vcs: String,
}

/// The declaration that answers for one VCS ID.
struct Owner<'a> {
    plugin_id: &'a str,
    declaration: &'a VcsProviderDeclaration,
}

/// Official plugins win a VCS ID, then the lower plugin ID, so the result
/// does not depend on the order a host lists plugins in.
fn precedes(candidate: &Owner<'_>, current: &Owner<'_>) -> bool {
    (
        !is_official_namespace(candidate.plugin_id),
        candidate.plugin_id,
    ) < (!is_official_namespace(current.plugin_id), current.plugin_id)
}

/// Resolves symlinks for `workspace` on `platform` and strips any safe
/// Windows verbatim prefix so detected root paths match ordinary paths.
fn resolve_workspace_root(workspace: PathBuf, platform: Platform) -> PathBuf {
    // Ancestors are read from the resolved location: a workspace opened
    // through a link sits in the link target's working copy.
    simplify_verbatim_path(workspace.canonicalize().unwrap_or(workspace), platform)
}

/// `vcs.detectRoots`: registered providers, the roots of every VCS with a
/// provider (and of the built-in Git), ambiguous directories, and which
/// mappings applied.
///
/// Manifests the plugin host's validation (`M::validate`) rejects are reported
/// in `rejected` instead of contributing providers.
pub fn vcs_detect_roots_command<M: VcsManifest>(payload: Value) -> Result<Value, CoreError> {
    vcs_detect_roots_using::<M>(payload, RootScanRequest::scan)
}

/// Selects providers locally, then sends only the filesystem scan to `scan`.
pub fn vcs_detect_roots_using<M: VcsManifest>(
    payload: Value,
    scan: impl FnOnce(RootScanRequest) -> Result<RootScanResult, CoreError>,
) -> Result<Value, CoreError> {
    let request: DetectRootsRequest = decode_payload(payload, "vcs.detectRoots")?;
    let workspace = PathBuf::from(&request.workspace_root);
    if !workspace.is_absolute() || request.workspace_root.contains('\0') {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "The workspace root must be an absolute path.",
        ));
    }
    let workspace = resolve_workspace_root(workspace, Platform::HOST);

    let mut rejected = Vec::new();
    let mut manifests = Vec::new();
    for (index, plugin) in request.plugins.into_iter().enumerate() {
        match M::validate(plugin.manifest) {
            Ok(manifest) => manifests.push(manifest),
            Err(error) => rejected.push(json!({ "index": index, "error": error })),
        }
    }
    let mut owners: BTreeMap<&str, Owner<'_>> = BTreeMap::new();
    let mut conflicts = Vec::new();
    for manifest in &manifests {
        for declaration in manifest.vcs_providers() {
            let candidate = Owner {
                plugin_id: manifest.id(),
                declaration,
            };
            let (winner, loser) = match owners.remove(declaration.id.as_str()) {
                None => {
                    owners.insert(&declaration.id, candidate);
                    continue;
                }
                Some(current) if precedes(&candidate, &current) => (candidate, current),
                Some(current) => (current, candidate),
            };
            conflicts.push(json!({
                "pluginID": loser.plugin_id,
                "vcs": declaration.id,
                "by": winner.plugin_id,
            }));
            owners.insert(&declaration.id, winner);
        }
    }
    conflicts.sort_by_key(Value::to_string);

    let git_markers = built_in_git_markers();
    let mut providers = vec![json!({
        "vcs": BUILT_IN_GIT,
        "displayName": "Git",
        "origin": { "kind": "builtIn" },
        "markers": git_markers,
    })];
    let mut sets = vec![MarkerSet {
        vcs: BUILT_IN_GIT.to_owned(),
        markers: git_markers,
    }];
    for owner in owners.values() {
        providers.push(owner.declaration.descriptor(owner.plugin_id));
        sets.push(MarkerSet {
            vcs: owner.declaration.id.clone(),
            markers: owner.declaration.detection.markers.clone(),
        });
    }
    let mappings: Vec<Mapping> = request
        .mappings
        .into_iter()
        .map(|mapping| Mapping {
            id: mapping.id,
            vcs: mapping.vcs,
        })
        .collect();
    let detection = scan(RootScanRequest {
        workspace,
        sets,
        mappings,
    })?;
    let roots: Vec<Value> = detection
        .roots
        .iter()
        .map(|root| {
            json!({
                "id": root.id,
                "vcs": root.vcs,
                "path": root.path.to_string_lossy(),
                "mapped": root.mapped,
            })
        })
        .collect();
    let ambiguous: Vec<Value> = detection
        .ambiguous
        .iter()
        .map(|directory| json!({ "id": directory.id, "vcs": directory.vcs }))
        .collect();
    let unused: Vec<Value> = detection
        .unused_mappings
        .iter()
        .map(|mapping| json!({ "id": mapping.id, "vcs": mapping.vcs }))
        .collect();
    Ok(outcome(Ok((
        "detection",
        json!({
            "providers": providers,
            "roots": roots,
            "ambiguous": ambiguous,
            "unusedMappings": unused,
            "truncated": detection.truncated,
            "rejected": rejected,
            "conflicts": conflicts,
        }),
    ))))
}

/// Most paths one `vcs.ownerOf` call may ask about.
const MAX_OWNER_PATHS: usize = 100_000;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OwnerOfRequest {
    /// Root IDs of one `vcs.detectRoots` result.
    roots: Vec<String>,
    /// Its unmapped ambiguous directories.
    #[serde(default)]
    ambiguous: Vec<String>,
    /// Workspace-relative paths with `/` separators; `""` is the workspace.
    paths: Vec<String>,
}

/// `vcs.ownerOf`: the root that owns each path under the rule of
/// `vcs.detectRoots`, so every host assigns files the same way.
pub fn vcs_owner_of_command(payload: Value) -> Result<Value, CoreError> {
    let request: OwnerOfRequest = decode_payload(payload, "vcs.ownerOf")?;
    if request.paths.len() > MAX_OWNER_PATHS {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            format!("One call asks about at most {MAX_OWNER_PATHS} paths."),
        ));
    }
    if let Some(id) = request
        .roots
        .iter()
        .chain(&request.ambiguous)
        .find(|id| !roots::is_directory_id(id))
    {
        return Err(
            CoreError::new(ErrorCode::InvalidRequest, "Malformed root ID").with_details(id.clone()),
        );
    }
    if let Some(path) = request
        .paths
        .iter()
        .find(|path| !path.is_empty() && !is_root_relative(path))
    {
        return Err(
            CoreError::new(ErrorCode::InvalidRequest, "Malformed workspace path")
                .with_details(path.clone()),
        );
    }
    let owners: Vec<Value> = request
        .paths
        .iter()
        .map(|path| {
            json!({
                "path": path,
                "root": roots::owner(&request.roots, &request.ambiguous, path),
            })
        })
        .collect();
    Ok(outcome(Ok(("owners", json!(owners)))))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DecodeReplyRequest {
    operation: String,
    /// Capabilities the session negotiated, as Core reported them.
    capabilities: Capabilities,
    /// The arguments the host sent with the request.
    #[serde(default)]
    request: Value,
    /// The provider's result, unwrapped from the session's `value`.
    reply: Value,
}

/// `vcs.decodeReply`: a provider's reply as the normalized result, or
/// `plugin.vcs.invalidOutput`.
pub fn vcs_decode_reply_command(payload: Value) -> Result<Value, CoreError> {
    let request: DecodeReplyRequest = decode_payload(payload, "vcs.decodeReply")?;
    let operation = Operation::parse(&request.operation).ok_or_else(|| {
        CoreError::new(ErrorCode::InvalidRequest, "Unknown VCS operation")
            .with_details(request.operation.clone())
    })?;
    Ok(outcome(
        requests::decode(
            operation,
            &request.request,
            &request.reply,
            &request.capabilities,
        )
        .map(|result| ("result", result)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::VcsProviderDeclaration;
    use lithe_plugin_model::PluginManifest;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SANDBOX_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    struct EmptyManifest;

    impl PluginManifest for EmptyManifest {
        fn validate(_value: Value) -> Result<Self, lithe_plugin_model::PluginRejection> {
            unreachable!("test passes no plugins")
        }

        fn id(&self) -> &str {
            unreachable!("test passes no plugins")
        }
    }

    impl VcsManifest for EmptyManifest {
        fn vcs_providers(&self) -> &[VcsProviderDeclaration] {
            unreachable!("test passes no plugins")
        }
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let sequence = SANDBOX_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "lithe-vcs-{label}-{}-{sequence}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn resolve_workspace_root_strips_safe_windows_verbatim_prefixes() {
        for (input, expected) in [
            (r"\\?\C:\Users\alice\workspace", r"C:\Users\alice\workspace"),
            (r"\\?\c:\Users\alice\workspace", r"c:\Users\alice\workspace"),
            (r"\\?\C:\", r"C:\"),
            (
                r"\\?\UNC\server\share\workspace",
                r"\\server\share\workspace",
            ),
            (
                r"\\?\unc\server\share\workspace",
                r"\\server\share\workspace",
            ),
            (
                r"\\?\UNC\server.example.\share\workspace",
                r"\\server.example.\share\workspace",
            ),
            ("//?/C:/Users/alice/workspace", "C:/Users/alice/workspace"),
            (r"C:\Users\alice\workspace", r"C:\Users\alice\workspace"),
            (r"\\server\share\workspace", r"\\server\share\workspace"),
            ("/work/workspace", "/work/workspace"),
        ] {
            assert_eq!(
                resolve_workspace_root(PathBuf::from(input), Platform::Windows),
                PathBuf::from(expected),
                "Windows resolution for {input}"
            );
            assert_eq!(
                resolve_workspace_root(PathBuf::from(input), Platform::Unix),
                PathBuf::from(input),
                "Unix resolution for {input}"
            );
        }
    }

    #[test]
    fn resolve_workspace_root_preserves_unsafe_windows_verbatim_paths() {
        for unsafe_path in [
            r"\\?\C:\work\repo.",
            r"\\?\C:\work\repo ",
            r"\\?\C:\work.\repo",
            r"\\?\UNC\server\share\repo.\src",
            r"\\?\C:\work\CON",
            r"\\?\C:\work\NUL.txt",
            r"\\?\C:\work\COM1",
            r"\\?\C:\work\..\repo",
            r"\\?\C:\work\.",
            r"\\?\Volume{fixture}\repo",
            r"\\?\UNC\server",
            r"\\?\UNC\\server\share",
            "//?/UNC//server/share",
            r"\\?\UNC\server\\share",
            r"\\.\C:\work\repo",
        ] {
            for platform in Platform::ALL {
                assert_eq!(
                    resolve_workspace_root(PathBuf::from(unsafe_path), platform),
                    PathBuf::from(unsafe_path),
                    "{platform:?}: {unsafe_path}"
                );
            }
        }
    }

    #[test]
    fn vcs_detect_roots_command_reports_roots_without_verbatim_prefix() {
        let workspace = TempDir::new("detect-roots");
        fs::create_dir_all(workspace.0.join(".git")).unwrap();

        let outcome = vcs_detect_roots_command::<EmptyManifest>(json!({
            "workspaceRoot": workspace.0.to_string_lossy(),
        }))
        .unwrap();
        assert_eq!(outcome["status"], "ok", "{outcome}");

        let roots = outcome["detection"]["roots"].as_array().unwrap();
        let workspace_root = roots
            .iter()
            .find(|root| root["id"] == "")
            .expect("workspace git root should be detected");
        let reported = workspace_root["path"].as_str().unwrap();
        assert!(
            !reported.starts_with(r"\\?\"),
            "reported root path must not carry verbatim prefix: {reported}"
        );
        assert_eq!(
            PathBuf::from(reported),
            resolve_workspace_root(workspace.0.clone(), Platform::HOST)
        );
    }
}
