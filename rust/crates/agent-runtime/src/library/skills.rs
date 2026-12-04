//! The library's skills as the user makes and keeps them: a new skill,
//! its `SKILL.md` read and written whole, a skill copied in from a folder
//! of this machine or from an agent, where a copied folder came from and
//! whether it changed since, installing it again, and removing a skill.
//!
//! - A skill is a directory `skills/<name>/` of the library with a regular
//!   file `SKILL.md` whose YAML front matter gives its `name` and
//!   `description`. Agents get it as a link (`agentLibrary.apply`), so a
//!   change here reaches every agent linked to it at once.
//! - A copy reads the source through directory handles that never follow a
//!   link: links are left out, a device, socket or pipe refuses the copy,
//!   and `.git` and `.DS_Store` stay behind. The copy is made in `staging/`
//!   and moved into `skills/` whole, so a skill is never there in part.
//! - The digest of a skill directory covers each file a copy takes: its
//!   path, whether it is executable, and its bytes. Two directories with the
//!   same files have the same digest, which is how Core tells that a source
//!   folder changed and that the library's copy was edited since.
//! - `sources.json` records, for each skill copied in from a folder, the
//!   folder's absolute path, when the copy was made, and the digest of what
//!   was copied. Core reads it for `agentLibrary.read`, writes it under the
//!   writing lock, and drops a skill's entry with the skill.
//! - Before `SKILL.md` is replaced its bytes are backed up like an agent's
//!   file (`backups` module), and a reinstall keeps the directory it
//!   replaces with the skill's backups; a change that cannot be backed up is
//!   not made, and one that cannot be written puts the old version back.
//!
//! Nothing here goes to the network. Logs carry counts, booleans and
//! refusal codes, never a skill's name, path or text.

use super::{
    backups, digest, ensure_directory, ensure_private_directory, front_matter_fields,
    invalid_skill_name, is_skill_name, library_skills, read_bounded, refusal, remove_leftover,
    require_user, sibling_temporary, skill_entry_names, too_large_file, unknown_item,
    unreadable_file, user_action_required, write_failed, write_owner_only, write_replacing, Config,
    Leftover, Library, LibrarySkill, ReadFailure, MAX_DESCRIPTION_CHARS, MAX_IMPORT_BYTES,
    MAX_IMPORT_DEPTH, MAX_IMPORT_FILES, MAX_LIBRARY_FILE_BYTES, MAX_SKILLS, MAX_SKILL_FILE_BYTES,
    SKILLS_DIRECTORY, SKILL_FILE, STAGING_DIRECTORY,
};
use crate::{log, Runtime};
use lithe_platform::scoped_read::{Directory, Kind};
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Where each skill copied in from a folder came from.
const SOURCES_FILE: &str = "sources.json";

/// Entries a copy leaves behind, wherever they are in the skill: version
/// control's and Finder's, never part of a skill.
const LEFT_BEHIND: [&str; 2] = [".git", ".DS_Store"];

/// Most names `agentLibrary.checkSkillSources` takes.
const MAX_CHECKED: usize = MAX_SKILLS;

// ---------------------------------------------------------------------------
// Refusals.

fn invalid_skill_file() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentLibrary.invalidSkillFile",
        "A SKILL.md is UTF-8 text without NUL that starts with YAML front matter between two --- lines.",
    )
}

fn name_mismatch() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentLibrary.skillNameMismatch",
        "The front matter's name is not the skill's name.",
    )
}

fn invalid_description() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentLibrary.invalidSkillDescription",
        "A skill's description is 1 to 1024 characters without control characters.",
    )
}

fn special_file() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentLibrary.specialFile",
        "The skill directory holds a device, socket, pipe or other entry that is not a file, directory or link.",
    )
}

fn not_skill() -> CoreError {
    refusal(
        ErrorCode::EntryNotFound,
        "agentLibrary.notSkill",
        "The directory has no SKILL.md that is a regular file.",
    )
}

fn too_large_skill() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentLibrary.skillTooLarge",
        "The skill has more files, bytes or levels than Lithe copies.",
    )
}

fn skill_exists() -> CoreError {
    refusal(
        ErrorCode::EntryExists,
        "agentLibrary.skillExists",
        "The library already has a skill of this name.",
    )
}

fn library_full() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentLibrary.libraryFull",
        "The library holds as many items of this kind as it can.",
    )
}

fn source_missing() -> CoreError {
    refusal(
        ErrorCode::EntryNotFound,
        "agentLibrary.sourceMissing",
        "The folder the skill was installed from is no longer a directory.",
    )
}

// ---------------------------------------------------------------------------
// Names and front matter.

/// Whether `name` may name a skill that enters the library: a skill name
/// that Windows also stores under exactly that name, so a library holds
/// only names every host can keep.
pub(super) fn is_new_skill_name(name: &str) -> bool {
    is_skill_name(name) && lithe_platform::names::is_portable_windows_component(name)
}

/// The library's skill names, as the directory lists them.
fn skill_names(config: &Config) -> Vec<String> {
    let Ok(entries) = fs::read_dir(config.directory.join(SKILLS_DIRECTORY)) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_skill_name(name))
        .collect()
}

/// The directory of the library skill `name`: a directory of exactly that
/// name, not a link, in `skills/` (`agentLibrary.unknownItem`).
fn skill_directory(config: &Config, name: &str) -> Result<PathBuf, CoreError> {
    if !is_skill_name(name) {
        return Err(invalid_skill_name());
    }
    if !skill_names(config).iter().any(|known| known == name) {
        return Err(unknown_item());
    }
    Ok(config.directory.join(SKILLS_DIRECTORY).join(name))
}

/// Why a skill of a name cannot enter the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoRoom {
    /// A skill `agentLibrary.read` lists has the name, ignoring ASCII case.
    SkillExists,
    /// Something else in `skills/` has it: a file, a link, a directory
    /// without a `SKILL.md` Core can open, or a skill beyond the ones
    /// `read` lists.
    NameTaken,
    /// The library lists [`MAX_SKILLS`] skills.
    LibraryFull,
}

impl NoRoom {
    pub(super) fn code(self) -> &'static str {
        match self {
            NoRoom::SkillExists => "agentLibrary.skillExists",
            NoRoom::NameTaken => "agentLibrary.skillNameTaken",
            NoRoom::LibraryFull => "agentLibrary.libraryFull",
        }
    }

    fn refusal(self) -> CoreError {
        match self {
            NoRoom::SkillExists => skill_exists(),
            NoRoom::NameTaken => refusal(
                ErrorCode::EntryExists,
                "agentLibrary.skillNameTaken",
                "The library's skills folder holds an entry of this name that is not a skill.",
            ),
            NoRoom::LibraryFull => library_full(),
        }
    }
}

/// Why a skill `name` cannot enter a library that lists the skills
/// `listed` and whose `skills/` holds entries named `entries`; `None` when
/// it can. Names are compared ignoring ASCII case, so every host can hold
/// both.
pub(super) fn no_room(listed: &[LibrarySkill], entries: &[String], name: &str) -> Option<NoRoom> {
    if listed
        .iter()
        .any(|skill| skill.name.eq_ignore_ascii_case(name))
    {
        Some(NoRoom::SkillExists)
    } else if entries.iter().any(|entry| entry.eq_ignore_ascii_case(name)) {
        Some(NoRoom::NameTaken)
    } else if listed.len() >= MAX_SKILLS {
        Some(NoRoom::LibraryFull)
    } else {
        None
    }
}

/// Refuses a new skill `name` the library has no room for ([`no_room`]).
fn check_room(config: &Config, name: &str) -> Result<(), CoreError> {
    let listed = library_skills(&config.directory);
    match no_room(&listed, &skill_entry_names(&config.directory), name) {
        Some(reason) => Err(reason.refusal()),
        None => Ok(()),
    }
}

/// A description as a new skill keeps it: its lines and runs of
/// whitespace joined into single spaces.
fn normalized_description(description: &str) -> Result<String, CoreError> {
    if description
        .chars()
        .any(|c| c.is_control() && !c.is_whitespace())
    {
        return Err(invalid_description());
    }
    let joined = description.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.is_empty() || joined.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(invalid_description());
    }
    Ok(joined)
}

/// `text` as a YAML scalar of one line: plain when YAML reads it back as
/// the same string, otherwise single-quoted.
fn yaml_scalar(text: &str) -> String {
    let plain = text.starts_with(|c: char| c.is_ascii_alphabetic())
        && !text.contains(": ")
        && !text.contains(" #")
        && !text.ends_with(':')
        && !text.chars().any(char::is_control)
        && !matches!(
            text.to_ascii_lowercase().as_str(),
            "y" | "n" | "yes" | "no" | "on" | "off" | "true" | "false" | "null"
        );
    if plain {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "''"))
    }
}

/// Checks a `SKILL.md` text for the skill `name`: at most 64 KiB
/// (`agentLibrary.fileTooLarge`), without NUL and with front matter
/// (`agentLibrary.invalidSkillFile`), whose `name` is the skill's or
/// `kept`, the name the file gives now (`agentLibrary.skillNameMismatch`),
/// and whose `description` has 1 to 1024 characters
/// (`agentLibrary.invalidSkillDescription`).
fn check_skill_text(name: &str, text: &str, kept: Option<&str>) -> Result<(), CoreError> {
    if text.len() as u64 > MAX_SKILL_FILE_BYTES {
        return Err(too_large_file());
    }
    if text.contains('\0') {
        return Err(invalid_skill_file());
    }
    let fields = front_matter_fields(text).ok_or_else(invalid_skill_file)?;
    match fields.name.as_deref() {
        Some(given) if given == name || Some(given) == kept => {}
        _ => return Err(name_mismatch()),
    }
    match fields.description.as_deref() {
        Some(description)
            if !description.trim().is_empty()
                && description.chars().count() <= MAX_DESCRIPTION_CHARS
                && !description
                    .chars()
                    .any(|c| c.is_control() && !c.is_whitespace()) => {}
        _ => return Err(invalid_description()),
    }
    Ok(())
}

/// The `SKILL.md` of the library skill at `directory`: a regular file of
/// at most 64 KiB (`agentLibrary.fileTooLarge`) that is UTF-8
/// (`agentLibrary.unreadable`).
fn read_skill_text(directory: &Path) -> Result<String, CoreError> {
    let path = directory.join(SKILL_FILE);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Err(unreadable_file()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(unknown_item()),
        Err(_) => return Err(unreadable_file()),
    }
    let bytes = match read_bounded(&path, MAX_SKILL_FILE_BYTES) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Err(unknown_item()),
        Err(ReadFailure::TooLarge) => return Err(too_large_file()),
        Err(ReadFailure::Io(_)) => return Err(unreadable_file()),
    };
    String::from_utf8(bytes).map_err(|_| unreadable_file())
}

// ---------------------------------------------------------------------------
// Trees.

/// Why reading a skill directory failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TreeFailure {
    /// The directory is not there, or is not a directory.
    Missing,
    /// It has no `SKILL.md` that is a regular file.
    NotSkill,
    /// More files, bytes or levels than a copy takes.
    TooLarge,
    /// A device, socket, pipe or other special entry.
    Special,
    /// Something could not be read.
    Io,
    /// The copy could not be written.
    Write,
}

impl TreeFailure {
    fn refusal(self) -> CoreError {
        match self {
            TreeFailure::Missing => source_missing(),
            TreeFailure::NotSkill => not_skill(),
            TreeFailure::TooLarge => too_large_skill(),
            TreeFailure::Special => special_file(),
            TreeFailure::Io => unreadable_file(),
            TreeFailure::Write => write_failed(),
        }
    }
}

/// One file a copy takes.
struct TreeFile {
    /// Its place in the skill, with `/`.
    path: String,
    executable: bool,
    /// SHA-256 of its bytes.
    digest: String,
}

/// What a walk of a skill directory found.
#[derive(Default)]
struct Tree {
    files: Vec<TreeFile>,
    bytes: u64,
    /// Links and the entries a copy leaves behind.
    skipped: usize,
}

impl Tree {
    /// SHA-256 of every file's path, executable bit and digest, in path
    /// order: the same for two directories with the same files.
    fn digest(&self) -> String {
        let mut lines: Vec<String> = self
            .files
            .iter()
            .map(|file| {
                format!(
                    "{}\0{}\0{}\n",
                    file.path,
                    if file.executable { "x" } else { "-" },
                    file.digest
                )
            })
            .collect();
        lines.sort();
        digest(lines.concat().as_bytes())
    }
}

fn io_failure(error: &io::Error) -> TreeFailure {
    match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => TreeFailure::Missing,
        _ => TreeFailure::Io,
    }
}

/// Reads the skill directory `root`, and with `copy_to` copies it into
/// that new directory, within the copy bounds. Links in `root`'s own path
/// are followed; none inside it is.
fn walk(root: &Path, copy_to: Option<&Path>) -> Result<Tree, TreeFailure> {
    let directory = Directory::open_root(root).map_err(|error| io_failure(&error))?;
    let skill_file = directory
        .child_metadata(OsStr::new(SKILL_FILE))
        .map_err(|error| match io_failure(&error) {
            TreeFailure::Missing => TreeFailure::NotSkill,
            other => other,
        })?;
    if skill_file.kind != Kind::File {
        return Err(TreeFailure::NotSkill);
    }
    let mut tree = Tree::default();
    if let Some(to) = copy_to {
        fs::create_dir(to).map_err(|_| TreeFailure::Write)?;
    }
    walk_directory(&directory, root, copy_to, "", 0, &mut tree)?;
    Ok(tree)
}

fn walk_directory(
    directory: &Directory,
    path: &Path,
    copy_to: Option<&Path>,
    prefix: &str,
    depth: usize,
    tree: &mut Tree,
) -> Result<(), TreeFailure> {
    if depth > MAX_IMPORT_DEPTH {
        return Err(TreeFailure::TooLarge);
    }
    let mut entries: Vec<(OsString, Kind, u64)> = Vec::new();
    let mut crowded = false;
    directory
        .visit(|name, metadata| {
            if entries.len() >= MAX_IMPORT_FILES {
                crowded = true;
                return Err(io::Error::other("crowded"));
            }
            entries.push((name.to_os_string(), metadata.kind, metadata.size));
            Ok(())
        })
        .or_else(|error| if crowded { Ok(()) } else { Err(error) })
        .map_err(|error| io_failure(&error))?;
    if crowded {
        return Err(TreeFailure::TooLarge);
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    for (name, kind, size) in entries {
        let text = name.to_string_lossy();
        if LEFT_BEHIND.contains(&text.as_ref()) {
            tree.skipped += 1;
            continue;
        }
        let place = format!("{prefix}{text}");
        match kind {
            Kind::Symlink => tree.skipped += 1,
            Kind::Other => return Err(TreeFailure::Special),
            Kind::Directory => {
                let child = directory
                    .directory(&name)
                    .map_err(|error| io_failure(&error))?;
                let child_to = copy_to.map(|to| to.join(&name));
                if let Some(to) = &child_to {
                    fs::create_dir(to).map_err(|_| TreeFailure::Write)?;
                }
                walk_directory(
                    &child,
                    &path.join(&name),
                    child_to.as_deref(),
                    &format!("{place}/"),
                    depth + 1,
                    tree,
                )?;
            }
            Kind::File => {
                if tree.files.len() >= MAX_IMPORT_FILES {
                    return Err(TreeFailure::TooLarge);
                }
                let budget = MAX_IMPORT_BYTES - tree.bytes;
                if size > budget {
                    return Err(TreeFailure::TooLarge);
                }
                let mut bytes = Vec::new();
                directory
                    .file(&name)
                    .and_then(|file| file.take(budget + 1).read_to_end(&mut bytes))
                    .map_err(|error| io_failure(&error))?;
                if bytes.len() as u64 > budget {
                    return Err(TreeFailure::TooLarge);
                }
                tree.bytes += bytes.len() as u64;
                // The mode is read by path; the bytes come from the handle,
                // which never follows a link.
                let executable = fs::symlink_metadata(path.join(&name)).is_ok_and(|metadata| {
                    metadata.is_file() && lithe_platform::fs::has_execute_bit(&metadata)
                });
                if let Some(to) = copy_to {
                    write_copy(&to.join(&name), &bytes, executable)
                        .map_err(|_| TreeFailure::Write)?;
                }
                tree.files.push(TreeFile {
                    path: place,
                    executable,
                    digest: digest(&bytes),
                });
            }
        }
    }
    Ok(())
}

/// Writes one copied file, new, executable when the source was.
fn write_copy(target: &Path, bytes: &[u8], executable: bool) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)?;
    file.write_all(bytes)?;
    drop(file);
    if executable {
        lithe_platform::fs::add_execute_bits(target)?;
    }
    Ok(())
}

/// A file of a library skill other than its `SKILL.md`, as `readSkill`
/// lists it.
struct Listed {
    path: String,
    size: u64,
}

/// The regular files of the skill directory `root` other than its
/// `SKILL.md`, in path order, at most [`MAX_IMPORT_FILES`] and
/// [`MAX_IMPORT_DEPTH`] levels deep; `true` when there were more.
fn list_files(root: &Path) -> Result<(Vec<Listed>, bool), CoreError> {
    fn visit(
        directory: &Directory,
        prefix: &str,
        depth: usize,
        listed: &mut Vec<Listed>,
    ) -> io::Result<bool> {
        let mut entries: Vec<(OsString, Kind, u64)> = Vec::new();
        let mut more = false;
        directory
            .visit(|name, metadata| {
                if entries.len() > MAX_IMPORT_FILES {
                    more = true;
                    return Err(io::Error::other("crowded"));
                }
                entries.push((name.to_os_string(), metadata.kind, metadata.size));
                Ok(())
            })
            .or_else(|error| if more { Ok(()) } else { Err(error) })?;
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        for (name, kind, size) in entries {
            let text = name.to_string_lossy();
            let place = format!("{prefix}{text}");
            match kind {
                Kind::File if place != SKILL_FILE => {
                    if listed.len() == MAX_IMPORT_FILES {
                        return Ok(true);
                    }
                    listed.push(Listed { path: place, size });
                }
                Kind::Directory => {
                    if depth == MAX_IMPORT_DEPTH {
                        more = true;
                        continue;
                    }
                    let child = directory.directory(&name)?;
                    if visit(&child, &format!("{place}/"), depth + 1, listed)? {
                        return Ok(true);
                    }
                }
                _ => {}
            }
        }
        Ok(more)
    }
    let directory = Directory::open_root(root).map_err(|_| unreadable_file())?;
    let mut listed = Vec::new();
    let more = visit(&directory, "", 0, &mut listed).map_err(|_| unreadable_file())?;
    listed.sort_by(|left, right| left.path.cmp(&right.path));
    Ok((listed, more))
}

// ---------------------------------------------------------------------------
// Sources.

/// Where a skill copied in from a folder came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Source {
    /// The folder's absolute path, as the user chose it.
    path: String,
    /// When the copy was made, in milliseconds since the epoch.
    installed_at_ms: i64,
    /// The digest ([`Tree::digest`]) of what was copied.
    digest: String,
}

impl Source {
    fn valid(&self) -> bool {
        Path::new(&self.path).is_absolute()
            && self.digest.len() == 64
            && self.digest.chars().all(|c| c.is_ascii_hexdigit())
    }

    fn answer(&self) -> Value {
        json!({ "path": self.path, "installedAtMs": self.installed_at_ms })
    }
}

/// `sources.json`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SourcesFile {
    version: u32,
    #[serde(default)]
    skills: BTreeMap<String, Source>,
}

/// The recorded sources by skill name. A file Core cannot read counts as
/// none, and the next write replaces it.
fn load_sources(config: &Config) -> BTreeMap<String, Source> {
    read_bounded(&config.directory.join(SOURCES_FILE), MAX_LIBRARY_FILE_BYTES)
        .ok()
        .flatten()
        .and_then(|bytes| serde_json::from_slice::<SourcesFile>(&bytes).ok())
        .filter(|file| file.version == 0)
        .map(|file| file.skills)
        .unwrap_or_default()
        .into_iter()
        .filter(|(name, source)| is_skill_name(name) && source.valid())
        .collect()
}

/// Replaces `sources.json`, owner-only. Callers hold the writing lock.
fn store_sources(config: &Config, skills: BTreeMap<String, Source>) -> Result<(), CoreError> {
    ensure_private_directory(&config.directory)?;
    write_sources(config, skills).map_err(|_| write_failed())
}

fn write_sources(config: &Config, skills: BTreeMap<String, Source>) -> io::Result<()> {
    let bytes =
        serde_json::to_vec_pretty(&SourcesFile { version: 0, skills }).map_err(io::Error::other)?;
    write_owner_only(&config.directory.join(SOURCES_FILE), &bytes)
}

/// Forgets the source of the removed skill `name`. One that cannot be
/// forgotten is logged and harms nothing: a source of no skill is never
/// read, and the next skill of the name replaces it. Callers hold the
/// writing lock.
fn forget_source(config: &Config, name: &str) {
    let mut skills = load_sources(config);
    if skills.remove(name).is_none() {
        return;
    }
    if let Err(error) = write_sources(config, skills) {
        super::leftover_kept(Leftover::SkillSource, &error);
    }
}

/// Sets or forgets the source of the skill `name`, writing only when that
/// changes the record. Callers hold the writing lock.
fn record_source(config: &Config, name: &str, source: Option<Source>) -> Result<(), CoreError> {
    let mut skills = load_sources(config);
    let changed = match source {
        Some(source) => skills.insert(name.to_string(), source.clone()) != Some(source),
        None => skills.remove(name).is_some(),
    };
    if changed {
        store_sources(config, skills)?;
    }
    Ok(())
}

/// The `source` of each library skill copied in from a folder, by name,
/// for `agentLibrary.read`.
pub(super) fn source_answers(config: &Config) -> BTreeMap<String, Value> {
    load_sources(config)
        .into_iter()
        .map(|(name, source)| (name, source.answer()))
        .collect()
}

// ---------------------------------------------------------------------------
// Copies.

/// A finished copy into `staging/`, waiting to be moved into place.
struct Staged {
    path: PathBuf,
    tree: Tree,
}

impl Staged {
    fn discard(self) {
        remove_leftover(&self.path, Leftover::SkillImport);
    }
}

/// Copies the skill directory `source` into a new directory of `staging/`.
fn stage_copy(config: &Config, source: &Path, name: &str) -> Result<Staged, CoreError> {
    let staging = config.directory.join(STAGING_DIRECTORY);
    ensure_private_directory(&config.directory)?;
    ensure_private_directory(&staging)?;
    let path = sibling_temporary(&staging.join(name), "import").ok_or_else(write_failed)?;
    match walk(source, Some(&path)) {
        Ok(tree) => Ok(Staged { path, tree }),
        Err(failure) => {
            remove_leftover(&path, Leftover::SkillImport);
            Err(failure.refusal())
        }
    }
}

/// The digest of the library skill at `directory`; `None` when it cannot
/// be read in full, which counts as edited.
fn library_digest(directory: &Path) -> Option<String> {
    walk(directory, None).ok().map(|tree| tree.digest())
}

// ---------------------------------------------------------------------------
// Commands.

/// The `change` a failed skill command logs.
#[derive(Debug, Clone, Copy)]
enum SkillChange {
    Create,
    Write,
    Import,
    Reinstall,
    Remove,
}

impl SkillChange {
    fn token(self) -> &'static str {
        match self {
            SkillChange::Create => "create",
            SkillChange::Write => "write",
            SkillChange::Import => "import",
            SkillChange::Reinstall => "reinstall",
            SkillChange::Remove => "remove",
        }
    }
}

/// Logs a refused skill command with its code, and passes the outcome on.
fn logged(change: SkillChange, outcome: Result<Value, CoreError>) -> Result<Value, CoreError> {
    if let Err(error) = &outcome {
        log(
            "agent.library.skill_change_failed",
            [
                ("change", json!(change.token())),
                (
                    "reason",
                    json!(error
                        .details
                        .as_deref()
                        .unwrap_or("agentLibrary.writeFailed")),
                ),
            ],
        );
    }
    outcome
}

/// Where `agentLibrary.importSkill` copies from.
enum ImportFrom {
    /// An agent's own skill directory; no source is recorded.
    Agent(PathBuf),
    /// A folder the user chose, recorded as the skill's source.
    Folder(PathBuf),
}

impl Library {
    /// `agentLibrary.createSkill`: a new library skill whose `SKILL.md`
    /// holds front matter with `name` and `description`, then `body`, or a
    /// heading of the name without one.
    pub fn create_skill(&self, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct CreateRequest {
            name: String,
            description: String,
            #[serde(default)]
            body: Option<String>,
        }
        require_user(user_action_required)?;
        let request: CreateRequest = crate::decode(payload)?;
        let outcome = self.create_checked(request.name, &request.description, request.body);
        logged(SkillChange::Create, outcome)
    }

    fn create_checked(
        &self,
        name: String,
        description: &str,
        body: Option<String>,
    ) -> Result<Value, CoreError> {
        let config = self.config()?;
        if !is_new_skill_name(&name) {
            return Err(invalid_skill_name());
        }
        let description = normalized_description(description)?;
        let mut text = format!(
            "---\nname: {}\ndescription: {}\n---\n\n",
            yaml_scalar(&name),
            yaml_scalar(&description)
        );
        match body {
            Some(body) => {
                text.push_str(&body);
                if !body.is_empty() && !body.ends_with('\n') {
                    text.push('\n');
                }
            }
            None => text.push_str(&format!("# {name}\n")),
        }
        check_skill_text(&name, &text, None)?;

        let skills = config.directory.join(SKILLS_DIRECTORY);
        let staging = config.directory.join(STAGING_DIRECTORY);
        ensure_private_directory(&config.directory)?;
        ensure_private_directory(&staging)?;
        ensure_directory(&skills)?;
        let partial = sibling_temporary(&staging.join(&name), "create").ok_or_else(write_failed)?;
        let made = fs::create_dir(&partial).and_then(|()| {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(partial.join(SKILL_FILE))?;
            file.write_all(text.as_bytes())?;
            file.sync_all()
        });
        if made.is_err() {
            remove_leftover(&partial, Leftover::SkillImport);
            return Err(write_failed());
        }
        let placed = {
            let _writing = self.lock_writing();
            // A source left by a skill of the name removed outside Lithe
            // goes first, so the new skill never reads as installed.
            check_room(&config, &name)
                .and_then(|()| record_source(&config, &name, None))
                .and_then(|()| move_into_library(&config, &partial, &name))
        };
        if let Err(error) = placed {
            remove_leftover(&partial, Leftover::SkillImport);
            return Err(error);
        }
        log(
            "agent.library.skill_create_finished",
            [("bytes", json!(text.len()))],
        );
        Ok(json!({ "name": name, "revision": digest(text.as_bytes()) }))
    }

    /// `agentLibrary.readSkill`: the `SKILL.md` of a library skill, whole,
    /// with its revision, and the skill's other files by path and size.
    pub fn read_skill(&self, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ReadRequest {
            name: String,
        }
        let request: ReadRequest = crate::decode(payload)?;
        let config = self.config()?;
        let directory = skill_directory(&config, &request.name)?;
        let text = read_skill_text(&directory)?;
        let (files, more) = list_files(&directory)?;
        let mut answer = json!({
            "name": request.name,
            "text": text,
            "revision": digest(text.as_bytes()),
            "files": files
                .iter()
                .map(|file| json!({ "path": file.path, "size": file.size }))
                .collect::<Vec<_>>(),
        });
        if more {
            answer["truncated"] = json!(true);
        }
        Ok(answer)
    }

    /// `agentLibrary.writeSkill`: replaces the `SKILL.md` of a library skill
    /// with `text` if it is still at `revision`, backing the file up first.
    pub fn write_skill(&self, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct WriteRequest {
            name: String,
            revision: String,
            text: String,
        }
        require_user(user_action_required)?;
        let request: WriteRequest = crate::decode(payload)?;
        let outcome = (|| {
            let config = self.config()?;
            let directory = skill_directory(&config, &request.name)?;
            let _writing = self.lock_writing();
            let current = read_skill_text(&directory)?;
            if digest(current.as_bytes()) != request.revision {
                return Err(super::revision_changed());
            }
            let kept = super::front_matter(&current).0;
            check_skill_text(&request.name, &request.text, kept.as_deref())?;
            if request.text == current {
                return Ok((false, request.revision.clone()));
            }
            let taken = backups::take(
                &config,
                &backups::skill_key(&request.name),
                SKILL_FILE,
                Some(current.as_bytes()),
                Some(request.text.as_bytes()),
            )
            .map_err(backups::BackupFailed::library)?;
            if write_replacing(&directory.join(SKILL_FILE), request.text.as_bytes()).is_err() {
                backups::undo(taken);
                return Err(write_failed());
            }
            Ok((true, digest(request.text.as_bytes())))
        })();
        let outcome = outcome.map(|(changed, revision)| {
            log(
                "agent.library.skill_write_finished",
                [
                    ("changed", json!(changed)),
                    ("bytes", json!(request.text.len())),
                ],
            );
            json!({ "changed": changed, "revision": revision })
        });
        logged(SkillChange::Write, outcome)
    }

    /// `agentLibrary.importSkill`: copies a skill into the library, from an
    /// agent's skills directory or from a folder the user chose, which is
    /// then recorded as the skill's source.
    pub fn import_skill(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct ImportRequest {
            #[serde(default)]
            agent: Option<String>,
            #[serde(default)]
            name: Option<String>,
            #[serde(default)]
            directory: Option<String>,
        }
        require_user(user_action_required)?;
        let request: ImportRequest = crate::decode(payload)?;
        let outcome = (|| {
            let config = self.config()?;
            let from = match (&request.agent, &request.name, &request.directory) {
                (Some(agent), Some(name), None) => {
                    let agent = super::configurable_agent(runtime, agent)?;
                    let configuration = agent
                        .agent
                        .configuration
                        .as_ref()
                        .expect("configurable agents declare configuration");
                    let root = super::agent_paths(&config, configuration)
                        .skills
                        .ok_or_else(super::no_skills)?;
                    if !is_skill_name(name) {
                        return Err(invalid_skill_name());
                    }
                    let source = root.join(name);
                    if fs::symlink_metadata(&source).is_ok_and(|m| m.file_type().is_symlink()) {
                        return Err(refusal(
                            ErrorCode::InvalidRequest,
                            "agentLibrary.notOwnSkill",
                            "Only a skill directory of the agent's own is imported.",
                        ));
                    }
                    ImportFrom::Agent(source)
                }
                (None, None, Some(directory)) => {
                    let directory = PathBuf::from(directory);
                    if !directory.is_absolute() {
                        return Err(refusal(
                            ErrorCode::InvalidRequest,
                            "agentLibrary.invalidSkillDirectory",
                            "The skill directory must be an absolute path.",
                        ));
                    }
                    ImportFrom::Folder(directory)
                }
                _ => {
                    return Err(refusal(
                        ErrorCode::InvalidRequest,
                        "agentLibrary.invalidImport",
                        "A skill is imported from an agent and a name, or from a directory.",
                    ))
                }
            };
            self.import_checked(&config, from, request.name.clone())
        })();
        logged(SkillChange::Import, outcome)
    }

    fn import_checked(
        &self,
        config: &Config,
        from: ImportFrom,
        name: Option<String>,
    ) -> Result<Value, CoreError> {
        let source = match &from {
            ImportFrom::Agent(path) | ImportFrom::Folder(path) => path.clone(),
        };
        let skill_file = source.join(SKILL_FILE);
        if !fs::metadata(&source).is_ok_and(|metadata| metadata.is_dir())
            || !fs::symlink_metadata(&skill_file).is_ok_and(|metadata| metadata.is_file())
        {
            return Err(not_skill());
        }
        let name = match name {
            Some(name) => name,
            None => {
                let bytes = read_bounded(&skill_file, MAX_SKILL_FILE_BYTES)
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                super::front_matter(&String::from_utf8_lossy(&bytes))
                    .0
                    .or_else(|| {
                        source
                            .file_name()
                            .and_then(|name| name.to_str())
                            .map(str::to_string)
                    })
                    .unwrap_or_default()
            }
        };
        if !is_new_skill_name(&name) {
            return Err(invalid_skill_name());
        }
        {
            let _writing = self.lock_writing();
            check_room(config, &name)?;
        }
        ensure_directory(&config.directory.join(SKILLS_DIRECTORY))?;
        let staged = stage_copy(config, &source, &name)?;
        let recorded = match &from {
            ImportFrom::Folder(path) => Some(Source {
                path: path.to_string_lossy().into_owned(),
                installed_at_ms: crate::now_ms(),
                digest: staged.tree.digest(),
            }),
            ImportFrom::Agent(_) => None,
        };
        let placed = {
            let _writing = self.lock_writing();
            // The source is recorded first, so the skill is never there
            // without it; a record whose skill did not arrive is never read,
            // and the next skill of the name replaces it.
            check_room(config, &name)
                .and_then(|()| record_source(config, &name, recorded))
                .and_then(|()| move_into_library(config, &staged.path, &name))
        };
        let (files, skipped) = (staged.tree.files.len(), staged.tree.skipped);
        if let Err(error) = placed {
            staged.discard();
            return Err(error);
        }
        log(
            "agent.library.skill_import_finished",
            [("files", json!(files)), ("skipped", json!(skipped))],
        );
        Ok(json!({ "name": name, "files": files, "skipped": skipped }))
    }

    /// `agentLibrary.checkSkillSources`: for each library skill copied in
    /// from a folder, whether that folder changed since, and whether the
    /// library's copy was edited since.
    pub fn check_skill_sources(&self, payload: Value) -> Result<Value, CoreError> {
        #[derive(Default, Deserialize)]
        #[serde(deny_unknown_fields)]
        struct CheckRequest {
            #[serde(default)]
            names: Option<Vec<String>>,
        }
        let request: CheckRequest = crate::decode(payload)?;
        if let Some(names) = &request.names {
            if names.len() > MAX_CHECKED {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "agentLibrary.invalidFilter",
                    "At most 512 skills are checked at once.",
                ));
            }
            if !names.iter().all(|name| is_skill_name(name)) {
                return Err(invalid_skill_name());
            }
        }
        let started = Instant::now();
        let config = self.config()?;
        let names = skill_names(&config);
        let mut changed = 0u64;
        let mut unavailable = 0u64;
        let rows: Vec<Value> = load_sources(&config)
            .into_iter()
            .filter(|(name, _)| names.contains(name))
            .filter(|(name, _)| {
                request
                    .names
                    .as_ref()
                    .is_none_or(|wanted| wanted.contains(name))
            })
            .map(|(name, source)| {
                let directory = config.directory.join(SKILLS_DIRECTORY).join(&name);
                let edited = library_digest(&directory).as_deref() != Some(source.digest.as_str());
                let mut row = json!({
                    "name": name,
                    "path": source.path,
                    "installedAtMs": source.installed_at_ms,
                    "edited": edited,
                });
                match walk(Path::new(&source.path), None) {
                    Ok(tree) if tree.digest() == source.digest => {
                        row["state"] = json!("unchanged");
                    }
                    Ok(_) => {
                        changed += 1;
                        row["state"] = json!("changed");
                    }
                    Err(failure) => {
                        unavailable += 1;
                        row["state"] = json!("unavailable");
                        row["reason"] = json!(failure.refusal().details);
                    }
                }
                row
            })
            .collect();
        log(
            "agent.library.skill_sources_inspected",
            [
                ("skills", json!(rows.len())),
                ("changed", json!(changed)),
                ("unavailable", json!(unavailable)),
                (
                    "duration_ms",
                    json!(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)),
                ),
            ],
        );
        Ok(json!({ "skills": rows }))
    }

    /// `agentLibrary.reinstallSkill`: copies a library skill again from the
    /// folder it was copied in from, in place of the library's copy, which
    /// is kept with the skill's backups. A copy edited since it was
    /// installed is replaced only with `discardEdits`.
    pub fn reinstall_skill(&self, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct ReinstallRequest {
            name: String,
            #[serde(default)]
            discard_edits: bool,
        }
        require_user(user_action_required)?;
        let request: ReinstallRequest = crate::decode(payload)?;
        let outcome = self.reinstall_checked(&request.name, request.discard_edits);
        logged(SkillChange::Reinstall, outcome)
    }

    fn reinstall_checked(&self, name: &str, discard_edits: bool) -> Result<Value, CoreError> {
        let no_source = || {
            refusal(
                ErrorCode::InvalidRequest,
                "agentLibrary.noSource",
                "The skill was not installed from a folder.",
            )
        };
        let config = self.config()?;
        let directory = skill_directory(&config, name)?;
        let source = load_sources(&config).remove(name).ok_or_else(no_source)?;
        let staged = stage_copy(&config, Path::new(&source.path), name)?;
        let fresh = staged.tree.digest();
        let (files, skipped) = (staged.tree.files.len(), staged.tree.skipped);
        let outcome = (|| {
            let _writing = self.lock_writing();
            // What another change did while the folder was copied counts.
            if !directory.is_dir() {
                return Err(unknown_item());
            }
            let installed = load_sources(&config).remove(name).ok_or_else(no_source)?;
            let current = library_digest(&directory);
            if current.as_deref() == Some(fresh.as_str()) {
                // The library already holds what the folder holds.
                record_source(
                    &config,
                    name,
                    Some(Source {
                        digest: fresh.clone(),
                        ..installed
                    }),
                )?;
                return Ok((false, false));
            }
            let edited = current.as_deref() != Some(installed.digest.as_str());
            if edited && !discard_edits {
                return Err(refusal(
                    ErrorCode::InvalidRequest,
                    "agentLibrary.skillEdited",
                    "The library's copy of the skill changed since it was installed.",
                ));
            }
            backups::replace_skill(&config, name, &directory, &staged.path)?;
            let record = Source {
                path: installed.path,
                installed_at_ms: crate::now_ms(),
                digest: fresh.clone(),
            };
            if let Err(error) = record_source(&config, name, Some(record)) {
                backups::put_back_skill(&config, name, &directory, &staged.path);
                return Err(error);
            }
            Ok((true, edited))
        })();
        staged.discard();
        let (changed, discarded) = outcome?;
        log(
            "agent.library.skill_reinstall_finished",
            [
                ("files", json!(files)),
                ("skipped", json!(skipped)),
                ("changed", json!(changed)),
                ("discarded", json!(discarded)),
            ],
        );
        Ok(json!({ "name": name, "files": files, "skipped": skipped, "changed": changed }))
    }

    /// `agentLibrary.removeSkill`: removes a library skill and every link to
    /// it in the agents' skills directories, with its source record and its
    /// backups.
    pub fn remove_skill(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct RemoveRequest {
            name: String,
        }
        require_user(user_action_required)?;
        let request: RemoveRequest = crate::decode(payload)?;
        let outcome = (|| {
            let config = self.config()?;
            let skill = skill_directory(&config, &request.name)?;
            let mut unlinked = 0u64;
            let _writing = self.lock_writing();
            for agent in runtime.catalog.configurable() {
                if !agent.may_configure {
                    continue;
                }
                let configuration = agent
                    .agent
                    .configuration
                    .as_ref()
                    .expect("configurable agents declare configuration");
                let Some(root) = super::agent_paths(&config, configuration).skills else {
                    continue;
                };
                let link = root.join(&request.name);
                if fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink())
                    && super::links_into(&link, &skill)
                {
                    super::remove_link(&link).map_err(|_| write_failed())?;
                    unlinked += 1;
                }
            }
            fs::remove_dir_all(&skill).map_err(|_| write_failed())?;
            forget_source(&config, &request.name);
            backups::forget_skill(&config, &request.name);
            log(
                "agent.library.skill_removed",
                [("unlinked", json!(unlinked))],
            );
            Ok(json!({ "unlinked": unlinked }))
        })();
        logged(SkillChange::Remove, outcome)
    }
}

/// Moves the finished copy `partial` into `skills/` as `name`, never over
/// anything already there, which refuses as [`check_room`] tells it.
fn move_into_library(config: &Config, partial: &Path, name: &str) -> Result<(), CoreError> {
    let destination = config.directory.join(SKILLS_DIRECTORY).join(name);
    lithe_platform::entries::rename_no_replace(partial, &destination).map_err(|error| {
        if error.kind() != io::ErrorKind::AlreadyExists {
            return write_failed();
        }
        // Something came in its place after the check, outside Lithe.
        match check_room(config, name) {
            Err(refused) => refused,
            Ok(()) => NoRoom::NameTaken.refusal(),
        }
    })
}

#[cfg(test)]
pub(crate) fn yaml_scalar_for_test(text: &str) -> String {
    yaml_scalar(text)
}
