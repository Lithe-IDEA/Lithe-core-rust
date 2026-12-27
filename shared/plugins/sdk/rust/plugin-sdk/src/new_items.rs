//! File and directory proposals for the project tree's New menu (API-03, API-33).
//! The host validates the answer and owns creation beneath the chosen directory.

use serde::{Deserialize, Serialize};

/// Function parameters of a `ui.newItems` provider. Paths are relative to the
/// workspace in the function context. A missing source root permits inference.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct NewItemRequest {
    #[serde(rename = "actionID")]
    pub action_id: String,
    pub directory: String,
    pub source_root: Option<String>,
    #[serde(rename = "variantID")]
    pub variant_id: Option<String>,
    pub name: String,
    pub language: String,
}

/// Return one proposal as the backend function's JSON value. A path is always
/// a suffix of the chosen directory. The empty string is valid file content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum NewItemProposal {
    File { path: String, text: String },
    Directory { path: String },
    Error { error: String },
}
