//! Backend and native library declarations for the body of a tool window or
//! a settings region. The view's tree and canvas vocabulary, and the checks a
//! result passes before a host draws it, live in `lithe-plugin-ui`.

use crate::names::is_function_id;
use crate::rejection::{invalid, Validation};
use serde::{Deserialize, Serialize};

/// Most package libraries one native view may declare besides its own entry
/// library.
pub const MAX_NATIVE_DEPENDENCIES: usize = 32;

/// A package library the entry library of a native view imports, pinned by
/// digest. This declaration never authorizes a load either.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NativeDependency {
    /// Portable path relative to the installed package root.
    pub library: String,
    /// Expected SHA-256 of the library bytes, in lowercase hex.
    pub sha256: String,
}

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
    /// Package libraries the entry library imports, pinned by digest. Omission
    /// means the entry library imports nothing else from the package, so the
    /// host loads it exactly as before.
    #[serde(
        default,
        deserialize_with = "NativeView::dependencies",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub dependencies: Vec<NativeDependency>,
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

    /// Require a non-empty array of JSON objects when the key is present, so
    /// null and an empty array cannot stand in for omission and a positional
    /// array of fields cannot stand in for one entry.
    fn dependencies<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<NativeDependency>, D::Error> {
        let entries = Vec::<serde_json::Map<String, serde_json::Value>>::deserialize(deserializer)?;
        if entries.is_empty() {
            return Err(serde::de::Error::custom(
                "dependencies must list at least one library, or be omitted",
            ));
        }
        entries
            .into_iter()
            .map(|object| {
                NativeDependency::deserialize(serde_json::Value::Object(object))
                    .map_err(serde::de::Error::custom)
            })
            .collect()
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

    /// The digest of every library this view loads.
    pub fn digests(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.sha256.as_str()).chain(
            self.dependencies
                .iter()
                .map(|dependency| dependency.sha256.as_str()),
        )
    }

    /// Checks syntax only. The host must reject links and verify the actual
    /// file and user consent before each load.
    pub fn validate(&self, field: &str) -> Validation<()> {
        check_library(&self.library, &format!("{field}.library"))?;
        check_digest(&self.sha256, &format!("{field}.sha256"))?;
        if self.dependencies.len() > MAX_NATIVE_DEPENDENCIES {
            return Err(invalid(
                format!("{field}.dependencies"),
                "A native view declares at most 32 dependencies.",
            ));
        }
        for (index, dependency) in self.dependencies.iter().enumerate() {
            let entry = format!("{field}.dependencies[{index}]");
            check_library(&dependency.library, &format!("{entry}.library"))?;
            check_digest(&dependency.sha256, &format!("{entry}.sha256"))?;
            // Compare the full package-relative path with each platform's rules:
            // on Windows `Lib/Panel.dll` is the entry `lib/panel.dll` itself, while
            // a same-named file in another directory stays a distinct dependency.
            let self_reference = lithe_platform::Platform::ALL.into_iter().any(|platform| {
                lithe_platform::names::same_path(&dependency.library, &self.library, platform)
            });
            if self_reference {
                return Err(invalid(
                    format!("{entry}.library"),
                    "A dependency is another package library, not the view's own library.",
                ));
            }
            // A host stages every declared dependency beside the entry library
            // in one private directory, so two dependencies that share a file
            // name on any platform would overwrite each other there.
            let name = file_name(&dependency.library);
            let collides = self.dependencies[..index].iter().any(|earlier| {
                lithe_platform::Platform::ALL.into_iter().any(|platform| {
                    lithe_platform::names::same_file_name(
                        file_name(&earlier.library),
                        name,
                        platform,
                    )
                })
            });
            if collides {
                return Err(invalid(
                    format!("{entry}.library"),
                    "Dependency file names are distinct on every platform.",
                ));
            }
        }
        Ok(())
    }
}

/// The file name of a portable `/`-separated path.
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Checks one package-relative library path: portable characters, no
/// traversal or Windows-only spelling, and a dynamic-library suffix.
fn check_library(path: &str, field: &str) -> Validation<()> {
    if path.len() > 256
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
        || lithe_platform::Platform::ALL
            .into_iter()
            .any(|platform| lithe_platform::paths::invalid_entry_path(path, platform))
        || !file_name(path)
            .rsplit_once('.')
            .is_some_and(|(stem, suffix)| {
                !stem.is_empty() && matches!(suffix, "dylib" | "so" | "dll")
            })
    {
        return Err(invalid(
            field.to_string(),
            "A native view needs a portable package-relative .dylib, .so or .dll file.",
        ));
    }
    Ok(())
}

/// Checks one library digest: exactly 64 lowercase hexadecimal digits.
fn check_digest(digest: &str, field: &str) -> Validation<()> {
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(invalid(
            field.to_string(),
            "The library SHA-256 must be 64 lowercase hexadecimal digits.",
        ));
    }
    Ok(())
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

/// A window body the plugin's own process draws. The host calls the function
/// with the address of a local socket when the window opens, and the backend
/// answers there with pictures and receives input. Core neither opens the
/// socket nor reads what crosses it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessView {
    /// Plugin function served by the plugin's backend process.
    pub function: String,
    /// Version of the picture protocol the backend speaks, from 1. Only the
    /// host, which speaks it too, can tell which versions it supports.
    pub protocol: u32,
}

impl ProcessView {
    /// Checks the declaration as the manifest entry at `field`.
    pub fn validate(&self, field: &str) -> Validation<()> {
        if !is_function_id(&self.function) {
            return Err(invalid(
                format!("{field}.function"),
                "A process view names a plugin function ID.",
            ));
        }
        if self.protocol == 0 {
            return Err(invalid(
                format!("{field}.protocol"),
                "The protocol of a process view is a version from 1.",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn declaration(value: serde_json::Value) -> Result<NativeView, serde_json::Error> {
        serde_json::from_value(value)
    }

    fn valid() -> serde_json::Value {
        json!({
            "library": "lib/panel.dll",
            "sha256": "0".repeat(64),
            "dependencies": [
                {"library": "lib/helper.dll", "sha256": "1".repeat(64)},
                {"library": "vendor/runtime.dll", "sha256": "2".repeat(64)}
            ]
        })
    }

    #[test]
    fn omission_keeps_the_previous_declaration() {
        let plain = declaration(json!({
            "library": "lib/panel.dll",
            "sha256": "0".repeat(64)
        }))
        .expect("declaration");
        assert!(plain.dependencies.is_empty());
        plain
            .validate("ui.toolWindows[0].nativeView")
            .expect("valid");
        assert_eq!(
            serde_json::to_value(&plain).expect("projection"),
            json!({"library": "lib/panel.dll", "sha256": "0".repeat(64)})
        );
    }

    #[test]
    fn declared_dependencies_keep_their_order() {
        let view = declaration(valid()).expect("declaration");
        view.validate("ui.toolWindows[0].nativeView")
            .expect("valid");
        assert_eq!(
            serde_json::to_value(&view).expect("projection"),
            valid(),
            "the projection repeats the declaration"
        );
    }

    #[test]
    fn dependencies_need_objects_and_at_least_one_entry() {
        for dependencies in [
            json!(null),
            json!([]),
            json!([["lib/helper.dll", "1".repeat(64)]]),
            json!([{"library": "lib/helper.dll"}]),
            json!([{"library": "lib/helper.dll", "sha256": "1".repeat(64), "entry": "other"}]),
        ] {
            let mut value = valid();
            value["dependencies"] = dependencies.clone();
            assert!(declaration(value).is_err(), "accepted {dependencies}");
        }
    }

    #[test]
    fn dependencies_are_bounded_distinct_and_not_the_entry_library() {
        let field = "ui.toolWindows[0].nativeView";
        let mut many = valid();
        let libraries: Vec<serde_json::Value> = (0..=MAX_NATIVE_DEPENDENCIES)
            .map(|index| {
                json!({
                    "library": format!("lib/helper{index:02}.dll"),
                    "sha256": "1".repeat(64)
                })
            })
            .collect();
        many["dependencies"] = json!(libraries);
        let refusal = declaration(many)
            .expect("declaration")
            .validate(field)
            .expect_err("more than 32");
        assert_eq!(
            refusal.field.as_deref(),
            Some(&*format!("{field}.dependencies"))
        );

        for (index, library) in [
            (0, "lib/panel.dll"),
            (1, "lib/helper.dll"),
            (1, "vendor/Helper.dll"),
            (0, "Lib/Panel.dll"),
            (0, "lib/PANEL.dll"),
            (0, "LIB/panel.dll"),
        ] {
            let mut invalid = valid();
            invalid["dependencies"][index]["library"] = json!(library);
            let refusal = declaration(invalid)
                .expect("declaration")
                .validate(field)
                .expect_err(library);
            assert_eq!(
                refusal.field.as_deref(),
                Some(&*format!("{field}.dependencies[{index}].library")),
                "{library}"
            );
        }
    }

    #[test]
    fn same_file_name_in_another_directory_is_not_the_entry_library() {
        let field = "ui.toolWindows[0].nativeView";
        let mut value = valid();
        value["dependencies"][0]["library"] = json!("other/panel.dll");
        declaration(value)
            .expect("declaration")
            .validate(field)
            .expect("a same-named file in another directory is a distinct dependency");
    }
}
