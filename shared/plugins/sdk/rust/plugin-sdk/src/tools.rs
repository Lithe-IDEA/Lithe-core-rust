//! Where the host finds a tool this plugin requires (plan API-23), for a
//! backend that starts the tool itself.
//!
//! Contract: `contract/v1/README.md`, "Resolving a tool".

use crate::error::SdkError;
use crate::host::{Host, WorkspaceContext};
use crate::protocol::methods;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The tools the manifest lists in `requiresTools`, from [`Host::tools`].
#[derive(Clone)]
pub struct Tools {
    host: Host,
}

/// The installation of a tool the host would run.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResolvedTool {
    /// Absolute path of the program to start.
    pub executable: PathBuf,
    /// The installation's root directory, when it has one.
    pub home: Option<PathBuf>,
    /// The version, when the host knows it.
    pub version: Option<String>,
    /// What the tool needs on top of this backend's own environment. It may
    /// replace `PATH`.
    pub environment: BTreeMap<String, String>,
}

impl Tools {
    pub(crate) fn new(host: Host) -> Self {
        Self { host }
    }

    /// The installation of a required tool: the one the user chose for the
    /// workspace of `context`, or for this machine without one. It fails with
    /// `plugin.host.toolUnresolved` when the tool is not installed. The answer
    /// holds for one start; resolve again before the next.
    pub fn resolve(
        &self,
        tool: &str,
        context: Option<&WorkspaceContext>,
    ) -> Result<ResolvedTool, SdkError> {
        let mut params = json!({ "tool": tool });
        if let Some(context) = context {
            params["context"] = context.to_value();
        }
        let result = self.host.request(methods::TOOLS_RESOLVE, params)?;
        let text = |key: &str| {
            result[key]
                .as_str()
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        let executable = text("executable").ok_or_else(|| {
            SdkError::new(
                "sdk.host.invalidResult",
                "The host answered tools/resolve without an executable.",
            )
        })?;
        Ok(ResolvedTool {
            executable: executable.into(),
            home: text("home").map(PathBuf::from),
            version: text("version"),
            environment: result["environment"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(name, value)| Some((name.clone(), Value::as_str(value)?.to_string())))
                .collect(),
        })
    }
}
