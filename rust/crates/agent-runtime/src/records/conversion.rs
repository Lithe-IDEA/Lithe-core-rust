//! Authorized raw inputs and immutable JSON Lines snapshots. Only Core creates
//! cache names. The index selects the live generation, never directory contents.

use super::{backend_for, check_access, files::link_free, refusal, CatalogAgent, Config, Runtime};
use lithe_agent_sessions::{discover_inputs, SessionSource};
use lithe_platform::{
    entries::same_named_entry,
    fs::unix_mode,
    names::is_portable_windows_component,
    scoped_read::{Directory, Kind},
};
use lithe_plugin_agents::SessionSourceDeclaration;
use lithe_protocol::{cancellation, CoreError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

mod paged;

pub(super) use paged::verify_snapshot;

const MAX_INPUTS: usize = 1024;
const MAX_FILES: usize = 4096;
const MAX_FILE_BYTES: usize = 8 << 20;
const MAX_BYTES: usize = 16 << 20;
const MAX_NAME: usize = 128;
const CONVERT_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_PARAMS: usize = 1 << 20;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    files: Vec<Output>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Output {
    name: String,
    content: String,
}

fn invalid() -> CoreError {
    refusal(
        ErrorCode::ParseFailed,
        "agentSessions.invalidConversion",
        "The converter returned an invalid JSON Lines snapshot.",
    )
}

fn limit() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentSessions.conversionLimit",
        "The session conversion exceeds a file count or byte limit.",
    )
}

fn cache_error() -> CoreError {
    refusal(
        ErrorCode::PermissionDenied,
        "agentSessions.conversionCacheFailed",
        "The private session snapshot cache is unavailable or unsafe.",
    )
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn agent_root(config: &Config, key: &str) -> PathBuf {
    config
        .cache_directory
        .join(lithe_agent_sessions::SNAPSHOT_DIRECTORY)
        .join(digest(key.as_bytes()))
}

pub(super) fn source_root(
    config: &Config,
    agent: &CatalogAgent,
    source: &SessionSourceDeclaration,
) -> PathBuf {
    agent_root(config, &agent.record_key()).join(digest(source.id.as_bytes()))
}

fn valid_name(name: &str) -> bool {
    name.ends_with(".jsonl")
        && !name.starts_with('.')
        && !name.contains(['/', '\\'])
        && is_portable_windows_component(name)
}

fn valid_lines(content: &str) -> bool {
    content.ends_with('\n')
        && content
            .lines()
            .all(|line| serde_json::from_str::<serde::de::IgnoredAny>(line).is_ok())
}

fn decode(answer: Value) -> Result<Vec<Output>, CoreError> {
    let Snapshot { mut files } = serde_json::from_value(answer).map_err(|_| invalid())?;
    if files.len() > MAX_FILES {
        return Err(limit());
    }
    let mut seen = BTreeSet::new();
    let mut total = 0;
    for Output { name, content } in &files {
        cancellation::check()?;
        total += content.len();
        if name.len() > MAX_NAME || content.len() > MAX_FILE_BYTES || total > MAX_BYTES {
            return Err(limit());
        }
        if !valid_name(name) || !seen.insert(name.to_lowercase()) || !valid_lines(content) {
            return Err(invalid());
        }
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(files)
}

fn private_directory(path: &Path) -> Result<Directory, CoreError> {
    let parent = path.parent().ok_or_else(cache_error)?;
    let directory = Directory::open_strict(parent).map_err(|_| cache_error())?;
    directory
        .private_child(path.file_name().ok_or_else(cache_error)?)
        .map_err(|_| cache_error())
}

/// Serializes processes sharing the same cache, including forget and pruning.
/// The in-process writer already serializes syncs of the same runtime.
pub(super) struct Cache {
    root: PathBuf,
    directory: Directory,
    _lock: File,
}

impl Cache {
    pub(super) fn open(
        config: &Config,
        key: &str,
        create: bool,
    ) -> Result<Option<Self>, CoreError> {
        let root = agent_root(config, key);
        let parent = root.parent().ok_or_else(cache_error)?;
        if !create && !root.try_exists().map_err(|_| cache_error())? {
            return Ok(None);
        }
        private_directory(parent)?;
        let directory = private_directory(&root)?;
        let path = root.join(".lock");
        if path.symlink_metadata().is_ok()
            && (!link_free(&path) || !same_named_entry(&path, &path).unwrap_or(false))
        {
            return Err(cache_error());
        }
        let lock = directory
            .private_file(".lock".as_ref(), true)
            .map_err(|_| cache_error())?;
        lock.try_lock().map_err(|_| {
            refusal(
                ErrorCode::ProcessFailed,
                "agentSessions.conversionBusy",
                "Another session conversion is in progress.",
            )
        })?;
        Ok(Some(Self {
            root,
            directory,
            _lock: lock,
        }))
    }

    /// Only remove files below a Core-generated pair of hashes. Never recurse
    /// through a link or use an index path or a plugin ID as a deletion target.
    pub(super) fn prune(&self, keep: &BTreeSet<PathBuf>) -> Result<(), CoreError> {
        fn dirs(parent: &Directory) -> io::Result<Vec<std::ffi::OsString>> {
            let mut names = vec![];
            parent.visit(|name, meta| {
                if name
                    .to_str()
                    .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    if meta.kind != Kind::Directory {
                        return Err(io::ErrorKind::PermissionDenied.into());
                    }
                    names.push(name.to_owned());
                }
                Ok(())
            })?;
            Ok(names)
        }
        // Compare ASCII generation hashes rather than filesystem-normalized names.
        let live: BTreeSet<_> = keep.iter().filter_map(|path| path.parent()).collect();
        let prune = || -> io::Result<()> {
            for name in dirs(&self.directory)? {
                let source = self.directory.directory(&name)?;
                for hash in dirs(&source)? {
                    if live.contains(self.root.join(&name).join(&hash).as_path()) {
                        continue;
                    }
                    let generation = source.directory(&hash)?;
                    let mut file = None;
                    generation.visit(|name, meta| {
                        if file.is_some()
                            || meta.kind != Kind::File
                            || Path::new(name).extension().is_none_or(|ext| ext != "jsonl")
                        {
                            return Err(io::ErrorKind::PermissionDenied.into());
                        }
                        file = Some(name.to_owned());
                        Ok(())
                    })?;
                    if let Some(file) = file {
                        generation.remove_child(&file, Kind::File)?;
                    }
                    drop(generation);
                    source.remove_child(&hash, Kind::Directory)?;
                }
            }
            Ok(())
        };
        prune().map_err(|_| cache_error())
    }
}

fn timeout() -> CoreError {
    refusal(
        ErrorCode::ProcessFailed,
        "agentSessions.conversionTimeout",
        "The agent session converter timed out.",
    )
}

pub(super) fn convert(
    runtime: &Runtime,
    agent: &CatalogAgent,
    source: &SessionSourceDeclaration,
    input: SessionSource,
    root: &Path,
    cache: &Path,
    committed: &BTreeSet<PathBuf>,
) -> Result<Vec<PathBuf>, CoreError> {
    let paths = discover_inputs(&input, cache, MAX_INPUTS)?;
    if paths.is_empty() {
        return Ok(vec![]);
    }
    let params = json!({"agentID":agent.agent.id, "sourceID":source.id, "paths":paths});
    if params.to_string().len() > MAX_PARAMS {
        return Err(limit());
    }
    let function = source.convert.as_deref().ok_or_else(invalid)?;
    let backend = backend_for(&*runtime.link, &agent.plugin_id, function)?;
    let deadline = (source.paged == Some(true)).then(|| Instant::now() + CONVERT_TIMEOUT);
    let call = |params: Value| {
        check_access(runtime, agent)?;
        cancellation::check()?;
        // Paged calls use the ordinary 1 MiB RPC channel. Only legacy converters
        // need the private channel's larger one-shot response allowance.
        let result = if let Some(end) = deadline {
            let remaining = end
                .checked_duration_since(Instant::now())
                .ok_or_else(timeout)?;
            runtime
                .link
                .call(&backend, &agent.plugin_id, function, params, remaining)
        } else {
            runtime.link.convert(
                &backend,
                &agent.plugin_id,
                function,
                params,
                CONVERT_TIMEOUT,
            )
        };
        cancellation::check()?;
        check_access(runtime, agent)?;
        if deadline.is_some_and(|end| Instant::now() >= end) {
            return Err(timeout());
        }
        result.map_err(|failure| match failure.code.as_str() {
            lithe_plugin_rpc::codes::INVALID_RESULT => limit(),
            "plugin.function.timeout" | "requestTimeout" => timeout(),
            _ => refusal(
                ErrorCode::ProcessFailed,
                "agentSessions.convertFailed",
                "The agent plugin could not convert its session files.",
            ),
        })
    };
    let (files, mut output) = if deadline.is_some() {
        check_access(runtime, agent)?;
        paged::collect(params, root, committed, call)?
    } else {
        (decode(call(params)?)?, Vec::new())
    };
    private_directory(root)?;
    for file in files {
        cancellation::check()?;
        let generation = root.join(lithe_agent_sessions::snapshot_digest(
            &file.name,
            file.content.as_bytes(),
        ));
        let directory = private_directory(&generation)?;
        let path = generation.join(&file.name);
        match directory.private_file(file.name.as_ref(), false) {
            Ok(mut handle) => handle
                .write_all(file.content.as_bytes())
                .and_then(|()| handle.sync_all())
                .map_err(|_| cache_error())?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if cached_bytes(&path, &directory, &file.name).as_deref()
                    != Some(file.content.as_bytes())
                {
                    return Err(cache_error());
                }
            }
            Err(_) => return Err(cache_error()),
        }
        output.push(path);
    }
    if deadline.is_some_and(|end| Instant::now() >= end) {
        return Err(timeout());
    }
    Ok(output)
}

/// A missing or unsafe copy is never a cache hit. A caller expecting that exact
/// generation must refuse the sync rather than replace it or follow an alias.
fn cached_bytes(path: &Path, directory: &Directory, name: &str) -> Option<Vec<u8>> {
    if !link_free(path) || !same_named_entry(path, path).unwrap_or(false) {
        return None;
    }
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.len() > MAX_FILE_BYTES as u64 || unix_mode(&meta).is_some_and(|mode| mode & 0o077 != 0)
    {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    directory
        .file(name.as_ref())
        .ok()?
        .take(meta.len() + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 == meta.len()).then_some(bytes)
}
