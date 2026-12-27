//! One bounded sequence of converter replies describes a complete replacement.
//! No generation is staged or scanned while a continuation is outstanding.

use super::*;
use std::collections::BTreeMap;

const MAX_PAGES: usize = 256;
const MAX_CURSOR: usize = 128;

struct Known<'a> {
    path: &'a Path,
    hash: String,
    size: usize,
}

/// A generation digest binds the filename as well as the bytes. It cannot be
/// sent as the wire hash, which covers only the unmodified UTF-8 payload.
fn verified(path: &Path, name: &str) -> Option<Vec<u8>> {
    let parent = path.parent()?;
    let directory = Directory::open_strict(parent).ok()?;
    for dir in [parent, parent.parent()?] {
        if unix_mode(&dir.symlink_metadata().ok()?).is_some_and(|mode| mode & 0o077 != 0) {
            return None;
        }
    }
    let bytes = cached_bytes(path, &directory, name)?;
    let generation = lithe_agent_sessions::snapshot_digest(name, &bytes);
    (parent.file_name()?.to_str()? == generation).then_some(bytes)
}

pub(in crate::records) fn verify_snapshot(path: &Path) -> Result<(), CoreError> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(cache_error)?;
    // The exact indexed path pins the name and bytes used to compute `known`.
    // Verify that binding only after the last backend call, not per fragment.
    verified(path, name).map(|_| ()).ok_or_else(cache_error)
}

/// Only advertise indexed files in this exact plugin/agent/source subtree.
/// Limit the map itself, not just its serialization: an omitted entry must
/// never authorize an `unchanged` reply.
fn known_files<'a>(
    root: &Path,
    committed: &'a BTreeSet<PathBuf>,
    mut budget: usize,
) -> Result<BTreeMap<&'a str, Known<'a>>, CoreError> {
    let mut known = BTreeMap::new();
    let mut total = 0;
    for path in committed {
        cancellation::check()?;
        if path.parent().and_then(Path::parent) != Some(root) {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name.len() > MAX_NAME || !valid_name(name) {
            continue;
        }
        let Some(bytes) = verified(path, name) else {
            continue;
        };
        let hash = digest(&bytes);
        // The base request already includes the braces of the empty map.
        let cost = json!({(name): &hash}).to_string().len() - 2 + usize::from(!known.is_empty());
        total += bytes.len();
        if cost > budget || known.len() == MAX_FILES || total > MAX_BYTES {
            break;
        }
        budget -= cost;
        known.insert(
            name,
            Known {
                path,
                hash,
                size: bytes.len(),
            },
        );
    }
    Ok(known)
}

#[derive(Default)]
struct Assembly {
    files: Vec<Output>,
    reused: Vec<PathBuf>,
    names: BTreeSet<String>,
    partial: Option<Output>,
    bytes: usize,
}

impl Assembly {
    fn push(
        &mut self,
        mut item: Value,
        known: &BTreeMap<&str, Known<'_>>,
    ) -> Result<(), CoreError> {
        let object = item.as_object_mut().ok_or_else(invalid)?;
        let Some(Value::String(name)) = object.remove("name") else {
            return Err(invalid());
        };
        if name.len() > MAX_NAME {
            return Err(limit());
        }
        if let Some(open) = &self.partial {
            if name != open.name {
                return Err(invalid());
            }
        } else {
            if self.names.len() == MAX_FILES {
                return Err(limit());
            }
            if !valid_name(&name) || !self.names.insert(name.to_lowercase()) {
                return Err(invalid());
            }
        }
        if object.len() == 1 && object.get("unchanged") == Some(&Value::Bool(true)) {
            if self.partial.is_some() {
                return Err(invalid());
            }
            let file = known.get(name.as_str()).ok_or_else(invalid)?;
            self.bytes += file.size;
            if self.bytes > MAX_BYTES {
                return Err(limit());
            }
            self.reused.push(file.path.to_owned());
            return Ok(());
        }
        let Some(Value::String(content)) = object.remove("content") else {
            return Err(invalid());
        };
        let more = match object.remove("more") {
            None => false,
            Some(Value::Bool(true)) => true,
            _ => return Err(invalid()),
        };
        self.bytes += content.len();
        if self.bytes > MAX_BYTES
            || self.partial.as_ref().map_or(0, |file| file.content.len()) + content.len()
                > MAX_FILE_BYTES
        {
            return Err(limit());
        }
        if !object.is_empty() || !valid_lines(&content) {
            return Err(invalid());
        }
        let file = if let Some(mut file) = self.partial.take() {
            file.content.push_str(&content);
            file
        } else {
            Output { name, content }
        };
        if more {
            self.partial = Some(file);
        } else {
            self.files.push(file);
        }
        Ok(())
    }
}

pub(super) fn collect(
    base: Value,
    root: &Path,
    committed: &BTreeSet<PathBuf>,
    call: impl Fn(Value) -> Result<Value, CoreError>,
) -> Result<(Vec<Output>, Vec<PathBuf>), CoreError> {
    let mut params = base.clone();
    params["known"] = json!({});
    let budget = MAX_PARAMS
        .checked_sub(params.to_string().len())
        .ok_or_else(limit)?;
    let known = known_files(root, committed, budget)?;
    for (name, file) in &known {
        params["known"][*name] = json!(file.hash);
    }
    let mut cursors = BTreeSet::new();
    let mut result = Assembly::default();
    for _ in 0..MAX_PAGES {
        if params.to_string().len() > MAX_PARAMS {
            return Err(limit());
        }
        let answer = call(params)?;
        if answer.to_string().len() > lithe_plugin_rpc::MAX_RESULT_BYTES {
            return Err(limit());
        }
        let Value::Object(mut page) = answer else {
            return Err(invalid());
        };
        let Some(Value::Array(items)) = page.remove("files") else {
            return Err(invalid());
        };
        let next = page.remove("nextCursor");
        if !page.is_empty() {
            return Err(invalid());
        }
        for item in items {
            cancellation::check()?;
            result.push(item, &known)?;
        }
        let Some(next) = next else {
            if result.partial.is_some() {
                return Err(invalid());
            }
            return Ok((result.files, result.reused));
        };
        let cursor = next.as_str().ok_or_else(invalid)?;
        if cursor.is_empty()
            || cursor.len() > MAX_CURSOR
            || !cursor.is_ascii()
            || !cursors.insert(cursor.to_owned())
        {
            return Err(invalid());
        }
        params = base.clone();
        params["cursor"] = next;
    }
    Err(limit())
}
