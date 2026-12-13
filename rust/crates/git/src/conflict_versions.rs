//! `git.conflictVersions`: the three index versions of one conflicted file.
//!
//! While a merge, rebase, cherry-pick or stash restore is stopped on a
//! conflict, the index holds the common ancestor at stage 1, the current side
//! at stage 2 and the incoming side at stage 3. A side is absent when that side
//! deleted the file, and the ancestor is absent when both sides added it.

use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};

/// Largest blob returned for one stage, the same bound `diff.mergeLayout` accepts.
const MAX_STAGE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    root: String,
    /// Path relative to the repository root, with `/` separators.
    path: String,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct ConflictVersions {
    #[serde(skip_serializing_if = "Option::is_none")]
    base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ours: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    theirs: Option<String>,
}

/// Returns the stage texts of one conflicted path.
pub fn command(payload: serde_json::Value) -> Result<serde_json::Value, CoreError> {
    let request: Request = serde_json::from_value(payload).map_err(|error| {
        CoreError::new(ErrorCode::InvalidRequest, "Invalid Git conflict request")
            .with_details(error.to_string())
    })?;
    let root = super::validate_root(&request.root)?;
    if !super::is_safe_pathspec(&request.path) {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Git operation contains an invalid path",
        ));
    }
    // `top` anchors the path at the repository root whatever directory `root`
    // names, and `literal` keeps wildcard characters in file names literal.
    let pathspec = format!(":(top,literal){}", request.path);
    let entries = git(
        &root,
        &[
            "ls-files",
            "--unmerged",
            "--full-name",
            "-z",
            "--",
            &pathspec,
        ],
    )?;
    let mut versions = ConflictVersions::default();
    let mut found = false;
    for entry in entries
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        // `<mode> <object> <stage>\t<path>`
        let entry = std::str::from_utf8(entry).map_err(|_| invalid_output())?;
        let (info, path) = entry.split_once('\t').ok_or_else(invalid_output)?;
        if path != request.path {
            continue;
        }
        let mut info = info.split(' ');
        let (Some(_mode), Some(object), Some(stage)) = (info.next(), info.next(), info.next())
        else {
            return Err(invalid_output());
        };
        let slot = match stage {
            "1" => &mut versions.base,
            "2" => &mut versions.ours,
            "3" => &mut versions.theirs,
            _ => continue,
        };
        let object_type = git(&root, &["cat-file", "-t", object])?;
        if String::from_utf8_lossy(&object_type).trim() != "blob" {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Conflicted entry is not a text file",
            ));
        }
        let object_size = git(&root, &["cat-file", "-s", object])?;
        let size: usize = String::from_utf8_lossy(&object_size)
            .trim()
            .parse()
            .map_err(|_| invalid_output())?;
        if size > MAX_STAGE_BYTES {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Conflicted file is too large to compare",
            ));
        }
        let blob = git(&root, &["cat-file", "blob", object])?;
        if blob.len() > MAX_STAGE_BYTES {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Conflicted file is too large to compare",
            ));
        }
        let text = String::from_utf8(blob).map_err(|_| {
            CoreError::new(
                ErrorCode::InvalidRequest,
                "Conflicted file is not UTF-8 text",
            )
        })?;
        *slot = Some(text);
        found = true;
    }
    if !found {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "The file has no unresolved conflict",
        ));
    }
    Ok(serde_json::to_value(versions).expect("conflict versions should encode"))
}

fn git(root: &str, arguments: &[&str]) -> Result<Vec<u8>, CoreError> {
    let arguments: Vec<String> = arguments
        .iter()
        .map(|argument| (*argument).to_owned())
        .collect();
    let output = super::capture_git_with_options(root, &arguments, None, true)?;
    if output.exit_code != 0 {
        return Err(CoreError::new(
            ErrorCode::ProcessFailed,
            "Could not read conflicted file versions",
        )
        .with_details(String::from_utf8_lossy(&output.stderr).to_string()));
    }
    Ok(output.stdout)
}

fn invalid_output() -> CoreError {
    CoreError::new(ErrorCode::ParseFailed, "Invalid Git index output")
}
