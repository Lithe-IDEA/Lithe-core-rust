//! Backend and native library declarations for the body of a tool window or
//! a settings region. The view's tree and canvas vocabulary, and the checks a
//! result passes before a host draws it, live in `lithe-plugin-ui`.

use crate::names::is_function_id;
use crate::rejection::{invalid, Validation};
use serde::{Deserialize, Serialize};

/// A package library pinned by digest. This declaration never authorizes a load.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NativeView {
    /// Portable path relative to the installed package root.
    pub library: String,
    /// Expected SHA-256 of the library bytes, in lowercase hex.
    pub sha256: String,
    /// Pending request limit. Omission preserves the host default of 64.
    #[serde(
        rename = "maxPending",
        default,
        deserialize_with = "NativeView::pending_limit",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_pending: Option<u16>,
}

impl NativeView {
    /// Decode only explicit integers, so null cannot act as omission.
    fn pending_limit<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<u16>, D::Error> {
        match u16::deserialize(deserializer)? {
            limit @ 1..=256 => Ok(Some(limit)),
            _ => Err(serde::de::Error::custom("maxPending must be in 1..=256")),
        }
    }

    /// Require a JSON object when the key is present. A derived struct
    /// deserializer alone also accepts a positional array of its fields.
    pub fn present<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Self>, D::Error> {
        let object = serde_json::Map::deserialize(deserializer)?;
        Self::deserialize(serde_json::Value::Object(object))
            .map(Some)
            .map_err(serde::de::Error::custom)
    }

    /// Checks syntax only. The host must reject links and verify the actual
    /// file and user consent before each load.
    pub fn validate(&self, field: &str) -> Validation<()> {
        let path = &self.library;
        if path.len() > 256
            || !path.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
            || lithe_platform::Platform::ALL.into_iter().any(|platform| {
                lithe_platform::paths::invalid_entry_path(path, platform)
            })
            || !path.rsplit('/').next().is_some_and(|file| {
                matches!(file.rsplit_once('.'), Some((stem, "dylib" | "so" | "dll")) if !stem.is_empty())
            })
        {
            return Err(invalid(
                format!("{field}.library"),
                "A native view needs a portable package-relative .dylib, .so or .dll file.",
            ));
        }
        if self.sha256.len() != 64
            || !self
                .sha256
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(invalid(
                format!("{field}.sha256"),
                "The library SHA-256 must be 64 lowercase hexadecimal digits.",
            ));
        }
        Ok(())
    }
}

/// Names the same-plugin function a host calls with a view event (`open`,
/// `click`, `change`, …) and draws from the tree or patches it returns. The
/// host owns layout, controls, input and Apply; the plugin only describes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ViewDeclaration {
    /// Plugin function served by the plugin's backend process.
    pub function: String,
}

impl ViewDeclaration {
    /// Checks the declaration as the manifest entry at `field`.
    pub fn validate(&self, field: &str) -> Validation<()> {
        if !is_function_id(&self.function) {
            return Err(invalid(
                format!("{field}.function"),
                "A view names a plugin function ID.",
            ));
        }
        Ok(())
    }
}
