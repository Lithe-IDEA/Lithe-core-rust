//! The subagents, slash commands and rules of the agent library: documents
//! the user keeps once, each written into an agent as one file in the CLI's
//! own format.
//!
//! - A library document is `{name, description?, body, fields?}` in
//!   `library.json`. `fields` holds the further fields of its category
//!   ([`DOCUMENT_CATEGORIES`]), such as a subagent's model or a rule's
//!   paths: Core checks each field's kind and hands its value to the plugin
//!   as it is, never reading it.
//! - An agent plugin declares, per category, the directory of the CLI's
//!   documents, their files' extension and the fields its CLI keeps
//!   (`configuration.subagents`, `commands` and `rules`). Core lists the
//!   directory; the plugin's `read` says what each listed file holds and
//!   its `edit` writes one document into a staged copy of one file.
//! - Core reads no CLI's format, so it cannot compare a library document
//!   with a file. It records instead, per agent, the digest of each file it
//!   wrote and of the document it wrote there (`state.json`). A document is
//!   on for an agent while that file still holds those bytes and the
//!   library's document is still the one written. A file changed outside
//!   Lithe, or a document changed in the library since, reads as a conflict
//!   that a put resolves.
//! - A put writes the agent's own file that holds a document of the name,
//!   or `<name>.<extension>`, which must then hold nothing; the plugin's
//!   `read` of the staged copy, content included, must give the document
//!   back. Removing a document removes the agent's files that hold it. Both
//!   are backed up first (`backups` module).
//! - A field that narrows what the document does, the tools a subagent may
//!   use or the paths a rule applies to, goes only into an agent that keeps
//!   it: written without it the document would do more than the user said.
//!   Any other field an agent does not keep is left out and reported.
//!
//! Logs carry the category and refusal codes only, never a name, a file's
//! name, a body or a field's value.

use super::{
    backups, check_name, check_optional_name, digest, invalid_change, invalid_library,
    not_in_agent, read_bounded, read_failure, read_snapshot, refusal, revision_changed,
    unknown_item, write_failed, AgentPaths, AgentView, Check, Config, Library, LibraryData, Origin,
    ReadFailure, Snapshot, StateFile, MAX_DESCRIPTION_CHARS,
};
use crate::catalog::CatalogAgent;
use crate::Runtime;
use lithe_plugin_agents::{
    document_fields, ConfigurationDeclaration, DocumentsDeclaration, DOCUMENT_CATEGORIES,
};
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Most documents of one category in the library, and most document files
/// Core lists in one agent's directory, the first by name.
pub(super) const MAX_DOCUMENTS: usize = 256;
/// Most documents of one category one `read` reports, the CLI's own
/// included.
const MAX_REPORTED: usize = 2 * MAX_DOCUMENTS;
/// Longest library document name, in bytes.
const MAX_NAME_BYTES: usize = 64;
/// Longest description of a library document, or of a document `read`
/// gives with its content, in characters.
const MAX_FULL_DESCRIPTION_CHARS: usize = 8192;
/// Longest body, in bytes.
const MAX_BODY_BYTES: usize = 128 * 1024;
/// Longest text field, or entry of a list field, in characters.
const MAX_FIELD_CHARS: usize = 512;
/// Most entries of a list field.
const MAX_FIELD_ENTRIES: usize = 64;
/// Largest document file Core reads, to digest or back up.
const MAX_DOCUMENT_FILE_BYTES: u64 = 1024 * 1024;
/// Longest document file name Core lists, in bytes.
const MAX_FILE_NAME_BYTES: usize = 255;

/// The refusal and reason of a put whose `<name>.<extension>` file holds
/// something other than a document of the name.
pub(super) const FILE_TAKEN: &str = "agentLibrary.fileTaken";
/// The refusal of an import whose library holds an item of the name.
pub(super) const ITEM_EXISTS: &str = "agentLibrary.itemExists";

/// A document category of the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    Subagents,
    Commands,
    Rules,
}

impl Kind {
    /// Every category, in the contract's order.
    pub(super) const ALL: [Kind; 3] = [Kind::Subagents, Kind::Commands, Kind::Rules];

    /// The category as the contract names it.
    pub(super) fn token(self) -> &'static str {
        match self {
            Kind::Subagents => DOCUMENT_CATEGORIES[0].0,
            Kind::Commands => DOCUMENT_CATEGORIES[1].0,
            Kind::Rules => DOCUMENT_CATEGORIES[2].0,
        }
    }

    /// The key of the document in an `edit` change.
    fn singular(self) -> &'static str {
        match self {
            Kind::Subagents => "subagent",
            Kind::Commands => "command",
            Kind::Rules => "rule",
        }
    }

    /// The fields a document of the category may have.
    fn fields(self) -> &'static [&'static str] {
        document_fields(self.token()).unwrap_or_default()
    }

    /// Whether a document of the category has a description: a subagent
    /// must, since a CLI chooses one by it; a command may; a rule has none.
    fn description(self) -> Option<bool> {
        match self {
            Kind::Subagents => Some(true),
            Kind::Commands => Some(false),
            Kind::Rules => None,
        }
    }

    /// The declaration of the category in `configuration`.
    pub(super) fn declared(
        self,
        configuration: &ConfigurationDeclaration,
    ) -> Option<&DocumentsDeclaration> {
        configuration.documents(self.token())
    }
}

// ---------------------------------------------------------------------------
// Documents and their fields.

/// The value of a field: one line of text, or a list of such lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum FieldValue {
    Text(String),
    List(Vec<String>),
}

impl FieldValue {
    /// The value as two copies of it compare: a list in any order.
    fn normalized(&self) -> Vec<&str> {
        match self {
            FieldValue::Text(text) => vec![text.as_str()],
            FieldValue::List(entries) => {
                let mut entries: Vec<&str> = entries.iter().map(String::as_str).collect();
                entries.sort_unstable();
                entries
            }
        }
    }
}

/// Whether `field` takes a list, and whether it narrows what a document
/// does, so that a document using it goes into no agent that drops it.
fn field_rule(field: &str) -> (bool, bool) {
    match field {
        "tools" | "paths" => (true, true),
        "skills" | "mcpServers" => (true, false),
        _ => (false, false),
    }
}

/// One line of a field: 1 to [`MAX_FIELD_CHARS`] characters without
/// surrounding spaces or control characters.
fn is_field_line(text: &str) -> bool {
    !text.is_empty()
        && text.trim() == text
        && text.chars().count() <= MAX_FIELD_CHARS
        && !text.chars().any(char::is_control)
}

fn is_field_value(field: &str, value: &FieldValue) -> bool {
    match (field_rule(field).0, value) {
        (false, FieldValue::Text(text)) => is_field_line(text),
        (true, FieldValue::List(entries)) => {
            !entries.is_empty()
                && entries.len() <= MAX_FIELD_ENTRIES
                && entries.iter().all(|entry| is_field_line(entry))
                && entries.iter().collect::<BTreeSet<_>>().len() == entries.len()
        }
        _ => false,
    }
}

/// Checks the fields of a document of `kind` at `field`. An unknown key is
/// the user's or plugin's own text, so the field named stops before it.
fn check_fields(fields: &BTreeMap<String, FieldValue>, kind: Kind, field: &str) -> Check {
    for (key, value) in fields {
        if !kind.fields().contains(&key.as_str()) {
            return Err(format!("{field}.fields"));
        }
        if !is_field_value(key, value) {
            return Err(format!("{field}.fields.{key}"));
        }
    }
    Ok(())
}

/// A subagent, slash command or rule of the library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Document {
    /// The document's name, which also names its file in an agent.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The prompt, command text or rule, as the user wrote it.
    pub body: String,
    /// Further fields of the category by name ([`DOCUMENT_CATEGORIES`]);
    /// Core passes their values to the plugin as they are.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, FieldValue>,
}

/// Whether `name` may name a library document: 1 to 64 bytes of lowercase
/// ASCII letters, digits, `-` and `_`, starting and ending with a letter or
/// digit, and no Windows device name, so it names the same file on every
/// host whatever its file system's case rules.
pub(super) fn is_document_name(name: &str) -> bool {
    let edge = |c: Option<char>| c.is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && edge(name.chars().next())
        && edge(name.chars().last())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && lithe_platform::names::is_portable_windows_component(name)
}

/// A description: nonblank, at most `max` characters, without NUL.
fn is_description(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= max && !text.contains('\0')
}

/// A body: nonblank, at most [`MAX_BODY_BYTES`], without NUL.
fn is_body(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= MAX_BODY_BYTES && !text.contains('\0')
}

impl Document {
    /// Checks the description, body and fields at `field` as `kind` takes
    /// them; the name is the caller's to check.
    fn check_content(&self, kind: Kind, field: &str) -> Check {
        let described = match (&self.description, kind.description()) {
            (None, Some(true)) | (Some(_), None) => false,
            (Some(text), _) => is_description(text, MAX_FULL_DESCRIPTION_CHARS),
            (None, _) => true,
        };
        if !described {
            return Err(format!("{field}.description"));
        }
        if !is_body(&self.body) {
            return Err(format!("{field}.body"));
        }
        check_fields(&self.fields, kind, field)
    }

    /// The fields the document uses that an agent keeping `declared` does
    /// not, in the contract's order.
    fn unkept(&self, kind: Kind, declared: &DocumentsDeclaration) -> Vec<&'static str> {
        kind.fields()
            .iter()
            .filter(|field| self.fields.contains_key(**field) && !declared.keeps(field))
            .copied()
            .collect()
    }
}

/// Checks the library's documents of `kind`: at most [`MAX_DOCUMENTS`],
/// names unique, each as [`Document::check_content`] says.
pub(super) fn check_all(documents: &[Document], kind: Kind) -> Check {
    let category = kind.token();
    if documents.len() > MAX_DOCUMENTS {
        return Err(category.into());
    }
    let mut names = BTreeSet::new();
    for (index, document) in documents.iter().enumerate() {
        let field = format!("{category}[{index}]");
        if !is_document_name(&document.name) || !names.insert(document.name.as_str()) {
            return Err(format!("{field}.name"));
        }
        document.check_content(kind, &field)?;
    }
    Ok(())
}

/// A document an agent holds, as the plugin's `read` reports it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct AgentDocument {
    /// The listed file that holds it, for the user's own; none for one the
    /// CLI installed itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Only when `read` was asked for the content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Only when `read` was asked for the content.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, FieldValue>,
    pub origin: Origin,
    /// What installed it when `origin` is `agent`, such as a CLI plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

impl AgentDocument {
    /// The user's own file that holds the document.
    fn own_file(&self) -> Option<&str> {
        self.file.as_deref().filter(|_| self.origin == Origin::User)
    }

    /// Whether this copy, read with its content, is `written` for an agent
    /// keeping `declared`: the same name, description and body (each
    /// without surrounding whitespace), and the same value, or none, of
    /// every field the agent keeps; a list's entries in any order.
    fn is(&self, written: &Document, declared: &DocumentsDeclaration) -> bool {
        let text = |text: Option<&str>| text.map(str::trim).unwrap_or_default().to_string();
        self.name == written.name
            && text(self.description.as_deref()) == text(written.description.as_deref())
            && text(self.body.as_deref()) == written.body.trim()
            && declared.fields.iter().all(|field| {
                self.fields.get(field).map(FieldValue::normalized)
                    == written.fields.get(field).map(FieldValue::normalized)
            })
    }

    /// The library document an import of this copy, read with its content,
    /// makes; the library's checks decide whether it can be one.
    fn library_document(&self) -> Document {
        Document {
            name: self.name.clone(),
            description: self.description.clone(),
            body: self.body.clone().unwrap_or_default(),
            fields: self.fields.clone(),
        }
    }
}

/// Checks the documents of `kind` a `read` reported. A user's own document
/// names a file `listed` gave for the category; one the CLI installed names
/// none. With `content`, each of the user's own gives its body and fields;
/// without, none gives either and a description is cut to 1024 characters.
pub(super) fn check_reported(
    documents: &[AgentDocument],
    kind: Kind,
    listed: &[DocumentParam],
    content: bool,
) -> Check {
    let category = kind.token();
    if documents.len() > MAX_REPORTED {
        return Err(category.into());
    }
    let files: BTreeSet<&str> = listed
        .iter()
        .filter(|param| param.kind == kind)
        .map(|param| param.file.as_str())
        .collect();
    let longest = if content {
        MAX_FULL_DESCRIPTION_CHARS
    } else {
        MAX_DESCRIPTION_CHARS
    };
    for (index, document) in documents.iter().enumerate() {
        let field = format!("{category}[{index}]");
        check_name(&document.name, &format!("{field}.name"))?;
        if document
            .description
            .as_deref()
            .is_some_and(|text| text.chars().count() > longest || text.contains('\0'))
        {
            return Err(format!("{field}.description"));
        }
        check_optional_name(document.provider.as_deref(), &format!("{field}.provider"))?;
        let filed = match (document.origin, document.file.as_deref()) {
            (Origin::User, Some(file)) => files.contains(file),
            (Origin::Agent, None) => true,
            _ => false,
        };
        if !filed {
            return Err(format!("{field}.file"));
        }
        let full = content && document.origin == Origin::User;
        match &document.body {
            Some(body) if full && body.len() <= MAX_BODY_BYTES && !body.contains('\0') => {}
            None if !full => {}
            _ => return Err(format!("{field}.body")),
        }
        if !full && !document.fields.is_empty() {
            return Err(format!("{field}.fields"));
        }
        check_fields(&document.fields, kind, &field)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Directories and records.

/// One file `read` is given for a document category: its name in the
/// category's directory and where to read it, a staged copy or the file.
#[derive(Debug, Clone)]
pub(super) struct DocumentParam {
    pub kind: Kind,
    pub file: String,
    pub path: PathBuf,
}

impl DocumentParam {
    pub(super) fn answer(&self) -> Value {
        json!({
            "category": self.kind.token(),
            "file": self.file,
            "path": super::path_text(&self.path),
        })
    }
}

/// A document file Core listed, with the SHA-256 of its bytes; `None` when
/// it is larger than Core reads or could not be read.
#[derive(Debug, Clone)]
pub(super) struct Listed {
    pub name: String,
    pub digest: Option<String>,
}

/// One agent's directory of one document category.
pub(super) struct Directory {
    pub kind: Kind,
    pub path: PathBuf,
    pub declared: DocumentsDeclaration,
    /// The files Core listed, by name; `None` when the directory could not
    /// be read.
    pub files: Option<Vec<Listed>>,
}

impl Directory {
    fn digest_of(&self, file: &str) -> Option<&str> {
        self.files
            .as_ref()?
            .iter()
            .find(|listed| listed.name == file)?
            .digest
            .as_deref()
    }

    /// The file a document of `name` goes into when the agent holds none.
    fn default_file(&self, name: &str) -> String {
        format!("{name}.{}", self.declared.extension)
    }

    /// Whether anything is at the directory's `file`, whatever its case
    /// rules.
    fn holds(&self, file: &str) -> bool {
        fs::symlink_metadata(self.path.join(file)).is_ok()
    }

    /// The files of the directory as `read` receives them.
    pub(super) fn params(&self) -> Vec<DocumentParam> {
        self.files
            .iter()
            .flatten()
            .map(|listed| DocumentParam {
                kind: self.kind,
                file: listed.name.clone(),
                path: self.path.join(&listed.name),
            })
            .collect()
    }
}

/// The SHA-256 of the bytes at `path`, through links; `None` when there
/// is no file there Core reads whole.
fn file_digest(path: &Path) -> Option<String> {
    match read_bounded(path, MAX_DOCUMENT_FILE_BYTES) {
        Ok(Some(bytes)) => Some(digest(&bytes)),
        // A file Core cannot digest is like no other and is never on.
        Ok(None) | Err(_) => None,
    }
}

/// Lists the document files of the directory at `path`: each entry whose
/// UTF-8 name ends in `.<extension>` after at least one character, does
/// not start with `.`, and is a regular file or a link to one. Of more than
/// [`MAX_DOCUMENTS`], the first by name, so every read lists the same ones.
/// A directory that does not exist lists none.
fn list(path: &Path, extension: &str) -> Result<Vec<Listed>, ReadFailure> {
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(ReadFailure::Io(error.kind())),
    };
    let suffix = format!(".{extension}");
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| {
            name.len() > suffix.len()
                && name.len() <= MAX_FILE_NAME_BYTES
                && name.ends_with(&suffix)
                && !name.starts_with('.')
                && !name.chars().any(char::is_control)
        })
        .filter(|name| fs::metadata(path.join(name)).is_ok_and(|metadata| metadata.is_file()))
        .collect();
    names.sort();
    names.truncate(MAX_DOCUMENTS);
    Ok(names
        .into_iter()
        .map(|name| Listed {
            digest: file_digest(&path.join(&name)),
            name,
        })
        .collect())
}

/// The directory of each document category the agent declares whose root
/// resolves, listed. `paths` gives the resolved directories.
pub(super) fn directories(
    configuration: &ConfigurationDeclaration,
    paths: &AgentPaths,
) -> Vec<Directory> {
    Kind::ALL
        .into_iter()
        .filter_map(|kind| {
            let declared = kind.declared(configuration)?.clone();
            let path = paths.document_directory(kind)?.clone();
            let files = list(&path, &declared.extension).ok();
            Some(Directory {
                kind,
                path,
                declared,
                files,
            })
        })
        .collect()
}

/// What Core last wrote of one library document into one agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct DocumentRecord {
    /// The file in the category's directory.
    file: String,
    /// SHA-256 of the bytes Core wrote there.
    written: String,
    /// SHA-256 of the document as the plugin's `edit` received it.
    document: String,
}

/// The record key of the document `name` of `kind`.
fn record_key(kind: Kind, name: &str) -> String {
    format!("{}/{name}", kind.token())
}

/// The digest of a document as written for an agent, which a record keeps.
fn document_digest(written: &Document) -> String {
    digest(&serde_json::to_vec(written).unwrap_or_default())
}

/// Records, or forgets with `None`, what Core wrote of the document `name`
/// of `kind` into the agent `key`. The caller holds the writing lock.
fn store_record(
    config: &Config,
    key: &str,
    kind: Kind,
    name: &str,
    record: Option<DocumentRecord>,
) -> Result<(), CoreError> {
    let mut state = Library::load_state(config);
    let agent = state.documents.entry(key.to_string()).or_default();
    let changed = match record {
        Some(record) => agent.insert(record_key(kind, name), record.clone()) != Some(record),
        None => agent.remove(&record_key(kind, name)).is_some(),
    };
    if agent.is_empty() {
        state.documents.remove(key);
    }
    if changed {
        Library::store_state(config, &state)?;
    }
    Ok(())
}

/// The agent `key`'s records.
pub(super) fn records_of(state: &StateFile, key: &str) -> BTreeMap<String, DocumentRecord> {
    state.documents.get(key).cloned().unwrap_or_default()
}

// ---------------------------------------------------------------------------
// States.

/// Why a library document cannot be written into an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Blocked {
    /// The agent's plugin declares no directory for the category, or its
    /// directory does not resolve on this machine.
    NoDirectory,
    /// The document uses a field that narrows what it does, which the
    /// agent's CLI does not keep.
    Field,
}

impl Blocked {
    pub(super) fn code(self) -> &'static str {
        match self {
            Blocked::NoDirectory => "agentLibrary.noTarget",
            Blocked::Field => "agentLibrary.fieldUnsupported",
        }
    }

    fn refusal(self) -> CoreError {
        let message = match self {
            Blocked::NoDirectory => "The agent keeps no editable file for this kind of item.",
            Blocked::Field => "The agent does not keep a field the item needs.",
        };
        refusal(ErrorCode::NotSupported, self.code(), message)
    }
}

/// The document `edit` receives for an agent keeping `declared`: only the
/// fields the agent keeps; or why the document cannot go there.
fn written(
    document: &Document,
    declared: Option<&DocumentsDeclaration>,
) -> Result<Document, Blocked> {
    let declared = declared.ok_or(Blocked::NoDirectory)?;
    let mut fields = BTreeMap::new();
    for (field, value) in &document.fields {
        if declared.keeps(field) {
            fields.insert(field.clone(), value.clone());
        } else if field_rule(field).1 {
            return Err(Blocked::Field);
        }
    }
    Ok(Document {
        fields,
        ..document.clone()
    })
}

/// Whether `copy` is the library's document `written` as Core wrote it into
/// the agent of `directory` and `records`: a file of the user's own whose
/// record says Core wrote its bytes there for exactly this document.
fn is_written(
    copy: &AgentDocument,
    written: &Document,
    directory: &Directory,
    records: &BTreeMap<String, DocumentRecord>,
) -> bool {
    let Some(file) = copy.own_file() else {
        return false;
    };
    copy.name == written.name
        && records
            .get(&record_key(directory.kind, &written.name))
            .is_some_and(|record| {
                record.file == file
                    && directory.digest_of(file) == Some(record.written.as_str())
                    && record.document == document_digest(written)
            })
}

impl AgentView {
    /// The agent's listed directory of `kind`; `None` when it declares
    /// none, the directory does not resolve or could not be read.
    pub(super) fn listed(&self, kind: Kind) -> Option<&Directory> {
        self.directories
            .iter()
            .find(|directory| directory.kind == kind && directory.files.is_some())
    }

    /// The agent's documents of `kind`, when its directory of them was
    /// listed and its plugin read them.
    pub(super) fn documents(&self, kind: Kind) -> Option<(&Directory, &[AgentDocument])> {
        Some((self.listed(kind)?, self.snapshot.as_ref()?.documents(kind)))
    }
}

/// Whether the library holds `copy`: a library document of its name that
/// Core wrote into the agent as it is now.
fn in_library(
    copy: &AgentDocument,
    library: &[Document],
    view: &AgentView,
    directory: &Directory,
) -> bool {
    library
        .iter()
        .filter(|document| document.name == copy.name)
        .any(|document| {
            written(document, Some(&directory.declared))
                .is_ok_and(|written| is_written(copy, &written, directory, &view.records))
        })
}

/// The state of the library document `document` for one agent, with its
/// details when there is something to say (`{reason?, unsupportedFields?}`);
/// `None` when the agent has no state for the category: its plugin did
/// not read its configuration, or its directory could not be read.
///
/// - `on`: Core wrote the document as it is now into a file that still
///   holds it.
/// - `conflict`: the agent holds a document of the name that is not that;
///   the `reason` says why the library's cannot replace it, when it cannot.
/// - `unsupported`: the agent holds none and the library's cannot be put:
///   no directory (`agentLibrary.noTarget`), a narrowing field the agent
///   does not keep (`agentLibrary.fieldUnsupported`), or a file of its name
///   that holds something else (`agentLibrary.fileTaken`).
/// - `off`: the agent holds none and a put would write it.
pub(super) fn state(
    document: &Document,
    kind: Kind,
    view: &AgentView,
) -> Option<(&'static str, Option<Value>)> {
    let snapshot = view.snapshot.as_ref()?;
    let directory = view
        .directories
        .iter()
        .find(|directory| directory.kind == kind);
    if directory.is_some_and(|directory| directory.files.is_none()) {
        return None;
    }
    let plan = written(document, directory.map(|directory| &directory.declared));
    let copies: Vec<&AgentDocument> = snapshot
        .documents(kind)
        .iter()
        .filter(|copy| copy.name == document.name)
        .collect();
    let holds = match (&plan, directory) {
        (Ok(written), Some(directory)) => copies
            .iter()
            .any(|copy| is_written(copy, written, directory, &view.records)),
        _ => false,
    };
    let held = !copies.is_empty();
    let (state, reason) = match (&plan, directory) {
        (Ok(_), _) if holds => ("on", None),
        (Ok(_), _) if held => ("conflict", None),
        (Err(blocked), _) if held => ("conflict", Some(blocked.code())),
        (Err(blocked), _) => ("unsupported", Some(blocked.code())),
        (Ok(_), Some(directory)) if directory.holds(&directory.default_file(&document.name)) => {
            ("unsupported", Some(FILE_TAKEN))
        }
        (Ok(_), _) => ("off", None),
    };
    let mut details = serde_json::Map::new();
    if let Some(reason) = reason {
        details.insert("reason".into(), json!(reason));
    }
    if let Some(directory) = directory {
        let unkept = document.unkept(kind, &directory.declared);
        if !unkept.is_empty() {
            details.insert("unsupportedFields".into(), json!(unkept));
        }
    }
    Some((state, (!details.is_empty()).then(|| Value::Object(details))))
}

/// The agent entry's `<category>` for each declared directory that
/// resolves: `{path, fields, items}` with what `read` reported, each item
/// with `inLibrary`; `{path, fields, error}` when the directory could not be
/// read; no `items` when the plugin's `read` failed.
pub(super) fn agent_entries(view: &AgentView, library: &LibraryData) -> Vec<(&'static str, Value)> {
    view.directories
        .iter()
        .map(|directory| {
            let kind = directory.kind;
            let mut entry = json!({
                "path": super::path_text(&directory.path),
                "fields": directory.declared.fields,
            });
            if directory.files.is_none() {
                entry["error"] = json!("agentLibrary.unreadable");
            } else if let Some(snapshot) = &view.snapshot {
                let documents = library.documents(kind);
                entry["items"] = json!(snapshot
                    .documents(kind)
                    .iter()
                    .map(|copy| {
                        let mut item = json!({ "name": copy.name, "origin": copy.origin });
                        if let Some(file) = &copy.file {
                            item["file"] = json!(file);
                        }
                        if let Some(description) = &copy.description {
                            item["description"] = json!(description);
                        }
                        if let Some(provider) = &copy.provider {
                            item["provider"] = json!(provider);
                        }
                        item["inLibrary"] = json!(in_library(copy, documents, view, directory));
                        item
                    })
                    .collect::<Vec<_>>());
            }
            (kind.token(), entry)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Found documents.

/// One document an agent holds outside the library.
struct Found<'a> {
    agent: &'a str,
    index: usize,
    copy: &'a AgentDocument,
    /// The digest of the user's own file; `None` for one the CLI installed
    /// or a file Core could not digest.
    digest: Option<&'a str>,
}

impl Found<'_> {
    /// Whether two copies are the same document: the same file bytes for
    /// the user's own, the same description for what CLIs installed.
    fn same(&self, other: &Self) -> bool {
        match (self.copy.origin, other.copy.origin) {
            (Origin::User, Origin::User) => self.digest.is_some() && self.digest == other.digest,
            (Origin::Agent, Origin::Agent) => self.copy.description == other.copy.description,
            _ => false,
        }
    }
}

/// The found groups of `kind`, in the order their first copy comes: one
/// group per name, `{name, copies, variants, inLibrary, importable,
/// importFrom?, reason?}`.
pub(super) fn found(library: &LibraryData, kind: Kind, views: &[AgentView]) -> Vec<Value> {
    let documents = library.documents(kind);
    let mut found = Vec::new();
    for view in views {
        let Some((directory, copies)) = view.documents(kind) else {
            continue;
        };
        for (index, copy) in copies.iter().enumerate() {
            if !in_library(copy, documents, view, directory) {
                found.push(Found {
                    agent: &view.key,
                    index,
                    copy,
                    digest: copy.own_file().and_then(|file| directory.digest_of(file)),
                });
            }
        }
    }
    super::found::grouped(found, |found| found.copy.name.clone())
        .into_iter()
        .map(|(name, copies)| {
            let (numbers, count) = super::found::variants(&copies, Found::same);
            let held = documents.iter().any(|document| document.name == name);
            let mut group = json!({
                "name": name,
                "copies": copies
                    .iter()
                    .zip(&numbers)
                    .map(|(found, variant)| {
                        json!({ "agent": found.agent, "index": found.index, "variant": variant })
                    })
                    .collect::<Vec<_>>(),
                "variants": count,
                "inLibrary": held,
            });
            let own = copies.iter().find(|found| found.copy.own_file().is_some());
            let from = match own {
                _ if held => Err(ITEM_EXISTS),
                None => Err("agentLibrary.notInAgent"),
                Some(_) if !is_document_name(&name) => Err("agentLibrary.invalidLibrary"),
                Some(_) if documents.len() >= MAX_DOCUMENTS => Err("agentLibrary.libraryFull"),
                Some(own) => Ok(Some(own.agent)),
            };
            super::found::import(&mut group, from);
            group
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Changes.

fn file_taken() -> CoreError {
    refusal(
        ErrorCode::EntryExists,
        FILE_TAKEN,
        "The agent's file for this item holds something else.",
    )
}

/// The library item a change names, or a refusal.
fn named(change_name: Option<&str>) -> Result<&str, CoreError> {
    change_name
        .filter(|name| !name.is_empty())
        .ok_or_else(|| invalid_change("A subagent, command or rule change names the item."))
}

/// What `apply` needs of an agent to change its documents of one kind.
struct Target<'a> {
    agent: &'a CatalogAgent,
    configuration: &'a ConfigurationDeclaration,
    paths: &'a AgentPaths,
    kind: Kind,
}

impl Target<'_> {
    /// The agent's listed directory of the kind, `agentLibrary.noTarget`
    /// without one.
    fn directory(&self) -> Result<Directory, CoreError> {
        let declared = self
            .kind
            .declared(self.configuration)
            .ok_or_else(|| Blocked::NoDirectory.refusal())?;
        let path = self
            .paths
            .document_directory(self.kind)
            .ok_or_else(|| Blocked::NoDirectory.refusal())?
            .clone();
        let files = list(&path, &declared.extension).map_err(read_failure)?;
        Ok(Directory {
            kind: self.kind,
            path,
            declared: declared.clone(),
            files: Some(files),
        })
    }

    /// What the plugin's `read` reports with every listed file.
    fn snapshot(&self, runtime: &Runtime, directory: &Directory) -> Result<Snapshot, CoreError> {
        read_snapshot(
            &*runtime.link,
            self.agent,
            self.configuration,
            &self.paths.files,
            &directory.params(),
            false,
        )
    }

    /// The user's own document of `name` in `file`, read with its content
    /// from `path`, the file itself or a staged copy of it; `None` when the
    /// plugin reports none there.
    fn content(
        &self,
        runtime: &Runtime,
        file: &str,
        path: &Path,
        name: &str,
    ) -> Result<Option<AgentDocument>, CoreError> {
        let param = DocumentParam {
            kind: self.kind,
            file: file.to_string(),
            path: path.to_path_buf(),
        };
        let snapshot = read_snapshot(
            &*runtime.link,
            self.agent,
            self.configuration,
            &self.paths.files,
            &[param],
            true,
        )?;
        Ok(snapshot
            .documents(self.kind)
            .iter()
            .find(|copy| copy.own_file() == Some(file) && copy.name == name)
            .cloned())
    }

    fn backup_id(&self, directory: &Directory, file: &str) -> String {
        self.paths.backup_id(
            &directory.path.join(file),
            &format!("{}:{file}", self.kind.token()),
        )
    }
}

impl Library {
    /// One change to the documents of one kind of one agent: `put`,
    /// `remove` or `import`. Answers as `apply` does.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_document(
        &self,
        runtime: &Runtime,
        config: &Config,
        agent: &CatalogAgent,
        configuration: &ConfigurationDeclaration,
        paths: &AgentPaths,
        kind: Kind,
        change: &super::Change,
    ) -> Result<Value, CoreError> {
        let target = Target {
            agent,
            configuration,
            paths,
            kind,
        };
        let name = named(change.name.as_deref())?;
        match change.op {
            super::Operation::Import => {
                let revision = change.revision.as_deref().ok_or_else(|| {
                    invalid_change("Importing an item names it and the library revision.")
                })?;
                self.import_document(runtime, config, &target, name, revision)
            }
            op => {
                if configuration.edit.is_none() {
                    return Err(super::not_editable());
                }
                let changed = match op {
                    super::Operation::Put => self.put_document(runtime, config, &target, name)?,
                    _ => self.remove_document(runtime, config, &target, name)?,
                };
                Ok(json!({ "changed": changed }))
            }
        }
    }

    /// Writes the library document `name` into the agent, through a staged
    /// copy of its file the plugin edits and reads back.
    fn put_document(
        &self,
        runtime: &Runtime,
        config: &Config,
        target: &Target<'_>,
        name: &str,
    ) -> Result<bool, CoreError> {
        let kind = target.kind;
        let directory = target.directory()?;
        let (library, _) = self.load(config)?;
        let document = library
            .documents(kind)
            .iter()
            .find(|document| document.name == name)
            .ok_or_else(unknown_item)?;
        let written = written(document, Some(&directory.declared)).map_err(Blocked::refusal)?;
        let snapshot = target.snapshot(runtime, &directory)?;
        // The agent's own document of the name is replaced in its file;
        // without one, the document gets a file of its own name, which must
        // hold nothing yet.
        let file = match snapshot
            .documents(kind)
            .iter()
            .find(|copy| copy.name == name && copy.own_file().is_some())
        {
            Some(copy) => copy.own_file().unwrap_or_default().to_string(),
            None => {
                let file = directory.default_file(name);
                if directory.holds(&file) {
                    return Err(file_taken());
                }
                file
            }
        };
        let path = directory.path.join(&file);
        // Core reads no more of a document file than it compares or backs up.
        read_bounded(&super::real_file(&path)?, MAX_DOCUMENT_FILE_BYTES).map_err(read_failure)?;
        let key = target.agent.record_key();
        let record = |bytes_digest: String| DocumentRecord {
            file: file.clone(),
            written: bytes_digest,
            document: document_digest(&written),
        };
        let mut change = json!({ "category": kind.token(), "op": "put" });
        change[kind.singular()] = json!(written);
        let link = &*runtime.link;
        let edit = target.configuration.edit.as_deref().unwrap_or_default();
        let edit_file = |staging: &Path, exists: bool| -> Result<bool, CoreError> {
            let params = json!({
                "agentID": target.agent.agent.id,
                "document": {
                    "category": kind.token(),
                    "file": file,
                    "staging": super::path_text(staging),
                    "exists": exists,
                },
                "change": change,
            });
            super::call_edit(link, target.agent, edit, params)
        };
        let shows_change = |staging: &Path| -> Result<(), CoreError> {
            match target.content(runtime, &file, staging, name)? {
                Some(copy) if copy.is(&written, &directory.declared) => Ok(()),
                _ => Err(super::edit_not_applied()),
            }
        };
        let backup_id = target.backup_id(&directory, &file);
        let outcome = self.edit_staged(
            config,
            &path,
            super::StagedBackup {
                agent: &key,
                file: &backup_id,
                failed: backups::BackupFailed::library,
            },
            edit_file,
            shows_change,
        )?;
        // A record that cannot be stored fails the change, as an
        // instructions write does: the file reads as a conflict until a
        // later put, which finds it already written, records it.
        match outcome {
            Some(bytes) => {
                let _writing = self.lock_writing();
                store_record(config, &key, kind, name, Some(record(bytes)))?;
                Ok(true)
            }
            None => {
                // The file already holds what a put writes, made outside
                // Lithe or before a record was lost: it is the library's
                // document once the plugin reads it back as that.
                let real = super::real_file(&path)?;
                let held = target
                    .content(runtime, &file, &real, name)?
                    .is_some_and(|copy| copy.is(&written, &directory.declared));
                if let (true, Some(bytes)) = (held, file_digest(&real)) {
                    let _writing = self.lock_writing();
                    store_record(config, &key, kind, name, Some(record(bytes)))?;
                }
                Ok(false)
            }
        }
    }

    /// Removes the user's own files that hold a document of `name`, each
    /// backed up first; refuses when one changed since the plugin read it.
    fn remove_document(
        &self,
        runtime: &Runtime,
        config: &Config,
        target: &Target<'_>,
        name: &str,
    ) -> Result<bool, CoreError> {
        let kind = target.kind;
        let directory = target.directory()?;
        let snapshot = target.snapshot(runtime, &directory)?;
        let files: BTreeSet<&str> = snapshot
            .documents(kind)
            .iter()
            .filter(|copy| copy.name == name)
            .filter_map(AgentDocument::own_file)
            .collect();
        if files.is_empty() {
            return Err(not_in_agent());
        }
        let key = target.agent.record_key();
        let _writing = self.lock_writing();
        for file in files {
            let path = directory.path.join(file);
            let bytes = read_bounded(&path, MAX_DOCUMENT_FILE_BYTES)
                .map_err(read_failure)?
                .ok_or_else(super::file_changed)?;
            if directory.digest_of(file) != Some(digest(&bytes).as_str()) {
                return Err(super::file_changed());
            }
            let backup_id = target.backup_id(&directory, file);
            let taken = backups::take(config, &key, &backup_id, Some(&bytes), None)
                .map_err(backups::BackupFailed::library)?;
            // A link is removed itself; the file it leads to stays.
            if fs::remove_file(&path).is_err() {
                backups::undo(taken);
                return Err(write_failed());
            }
        }
        // The files are gone; a record that cannot be dropped matches no
        // file and so never reads as on.
        store_record(config, &key, kind, name, None)?;
        Ok(true)
    }

    /// Copies the agent's own document `name` into the library at
    /// `revision`, read whole from its file, and records that file as the
    /// library's document in that agent. The agent's files stay as they are.
    fn import_document(
        &self,
        runtime: &Runtime,
        config: &Config,
        target: &Target<'_>,
        name: &str,
        revision: &str,
    ) -> Result<Value, CoreError> {
        let kind = target.kind;
        let directory = target.directory()?;
        let snapshot = target.snapshot(runtime, &directory)?;
        let file = snapshot
            .documents(kind)
            .iter()
            .filter(|copy| copy.name == name)
            .find_map(AgentDocument::own_file)
            .ok_or_else(not_in_agent)?
            .to_string();
        let path = super::real_file(&directory.path.join(&file))?;
        let copy = target
            .content(runtime, &file, &path, name)?
            .ok_or_else(not_in_agent)?;
        let document = copy.library_document();
        let _writing = self.lock_writing();
        let (mut library, current) = self.load(config)?;
        if current != revision {
            return Err(revision_changed());
        }
        let documents = library.documents_mut(kind);
        if documents.iter().any(|kept| kept.name == document.name) {
            return Err(refusal(
                ErrorCode::EntryExists,
                ITEM_EXISTS,
                "The library already has an item of this kind and name.",
            ));
        }
        if documents.len() >= MAX_DOCUMENTS {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentLibrary.libraryFull",
                "The library holds as many items of this kind as it can.",
            ));
        }
        documents.push(document.clone());
        if let Err(field) = library.check() {
            return Err(invalid_library(&field));
        }
        let revision = Self::store_library(config, &library)?;
        // The file holds the document the library now has: as long as
        // neither changes, the document is on for this agent.
        if let (Ok(written), Some(bytes)) = (
            written(&document, Some(&directory.declared)),
            file_digest(&path),
        ) {
            let record = DocumentRecord {
                file,
                written: bytes,
                document: document_digest(&written),
            };
            // The library has the document either way; without its record
            // the agent's file reads as a conflict a put resolves.
            store_record(config, &target.agent.record_key(), kind, name, Some(record))?;
        }
        Ok(json!({ "changed": true, "revision": revision }))
    }
}
