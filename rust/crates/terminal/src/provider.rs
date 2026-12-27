//! Pure, pre-authorization selection over trusted, enabled, platform-ready rows.

use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const MAX_ROWS: usize = 256;
const MAX_FEATURES: usize = 64;
const MAX_TOKEN_BYTES: usize = 128;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preference {
    #[serde(rename = "pluginID")]
    plugin: String,
    #[serde(rename = "providerID")]
    provider: String,
    #[serde(rename = "variantID")]
    variant: Option<String>,
}

/// One manifest variant. The installed package supplies both owner IDs.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderVariant {
    /// Stable identity within this provider.
    pub id: String,
    session: String,
    surface: String,
    authority: Vec<String>,
    features: Vec<String>,
}

impl ProviderVariant {
    /// Construct exactly the row the resolver accepts; never infer capabilities.
    pub fn candidate(&self, plugin: &str, provider: &str) -> Candidate {
        Candidate {
            plugin: plugin.to_owned(),
            provider: provider.to_owned(),
            variant: self.id.clone(),
            session: self.session.clone(),
            surface: self.surface.clone(),
            authority: self.authority.clone(),
            features: self.features.clone(),
        }
    }
}

/// An indivisible implementation, not a provider-wide capability union.
#[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    #[serde(rename = "pluginID")]
    plugin: String,
    #[serde(rename = "providerID")]
    provider: String,
    #[serde(rename = "variantID")]
    variant: String,
    session: String,
    surface: String,
    authority: Vec<String>,
    features: Vec<String>,
}

/// Host facts and preferences for one new terminal, independent of shell choice.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResolveProviderRequest {
    authority: String,
    session: Option<String>,
    surface: Option<String>,
    #[serde(default)]
    required_features: Vec<String>,
    candidates: Vec<Candidate>,
    explicit: Option<Preference>,
    workspace: Option<Preference>,
    user: Option<Preference>,
    distribution: Option<Preference>,
}

/// A selection still requires separate runtime and authorization checks.
#[derive(Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum Resolution {
    /// The sole remaining implementation.
    Selected { selected: Candidate },
    /// Several equally eligible implementations in identity order.
    NeedsSelection { choices: Vec<Candidate> },
    /// No allowed implementation, with a stable reason.
    Unavailable { reason: &'static str },
}

fn token(value: &str) -> bool {
    (1..=MAX_TOKEN_BYTES).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn features(values: &[String]) -> bool {
    values.len() <= MAX_FEATURES
        && values.iter().all(|v| token(v))
        && values.iter().collect::<BTreeSet<_>>().len() == values.len()
}

fn authority(value: &str) -> bool {
    matches!(value, "local" | "remote")
}
fn session(value: &str) -> bool {
    matches!(value, "stream" | "managed")
}
fn surface(value: &str) -> bool {
    matches!(value, "canvas" | "bitmap" | "texture" | "child")
}

impl Candidate {
    fn key(&self) -> (&str, &str, &str) {
        (&self.plugin, &self.provider, &self.variant)
    }

    /// Check the current workspace against this one row, not its siblings.
    pub fn supports_authority(&self, value: &str) -> bool {
        self.authority.iter().any(|a| a == value)
    }

    /// Shared by package admission and host selection.
    pub fn valid(&self) -> bool {
        token(&self.plugin)
            && token(&self.provider)
            && token(&self.variant)
            && session(&self.session)
            && surface(&self.surface)
            && (1..=2).contains(&self.authority.len())
            && self.authority.iter().all(|v| authority(v))
            && !self.authority.windows(2).any(|pair| pair[0] == pair[1])
            && features(&self.features)
    }

    fn matches(&self, p: &Preference) -> bool {
        self.plugin == p.plugin
            && self.provider == p.provider
            && p.variant.as_ref().is_none_or(|v| v == &self.variant)
    }
}

/// Filter whole rows before applying preferences. Explicit choices are binding.
pub fn resolve_provider(request: ResolveProviderRequest) -> Result<Resolution, CoreError> {
    let mut rows = request.candidates;
    let defaults = [request.workspace, request.user, request.distribution];
    let invalid = || {
        CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid terminal provider request",
        )
    };
    if rows.len() > MAX_ROWS
        || !authority(&request.authority)
        || !request.session.as_deref().is_none_or(session)
        || !request.surface.as_deref().is_none_or(surface)
        || !features(&request.required_features)
        || !rows.iter().all(Candidate::valid)
        || request
            .explicit
            .iter()
            .chain(defaults.iter().flatten())
            .any(|p| {
                !token(&p.plugin) || !token(&p.provider) || !p.variant.as_deref().is_none_or(token)
            })
    {
        return Err(invalid());
    }
    rows.sort_unstable_by(|a, b| a.key().cmp(&b.key()));
    if rows.windows(2).any(|pair| pair[0].key() == pair[1].key()) {
        return Err(invalid());
    }
    if let Some(p) = request.explicit.as_ref() {
        rows.retain(|row| row.matches(p));
        if rows.is_empty() {
            return Ok(Resolution::Unavailable {
                reason: "explicitMissing",
            });
        }
    }
    rows.retain(|row| {
        row.supports_authority(&request.authority)
            && request.session.as_ref().is_none_or(|s| s == &row.session)
            && request.surface.as_ref().is_none_or(|s| s == &row.surface)
            && request
                .required_features
                .iter()
                .all(|f| row.features.contains(f))
    });
    if request.explicit.is_none() {
        for p in defaults.iter().flatten() {
            if rows.iter().any(|row| row.matches(p)) {
                rows.retain(|row| row.matches(p));
                break;
            }
        }
    }
    Ok(match rows.len() {
        0 => Resolution::Unavailable {
            reason: if request.explicit.is_some() {
                "explicitIncompatible"
            } else {
                "noMatch"
            },
        },
        1 => Resolution::Selected {
            selected: rows.remove(0),
        },
        _ => Resolution::NeedsSelection { choices: rows },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn request() -> Value {
        let fixture: Value =
            serde_json::from_str(include_str!("../../../fixtures/terminal/provider-v1.json"))
                .unwrap();
        fixture["cases"][0]["request"].clone()
    }

    #[test]
    fn rejects_invalid_rows_even_when_not_eligible() {
        for (field, value) in [
            ("surface", json!("window")),
            ("session", json!("unknown")),
            ("authority", json!(["local", "local"])),
            ("features", json!(["x", "x"])),
            ("pluginID", json!("x".repeat(MAX_TOKEN_BYTES + 1))),
            ("variantID", json!("B")),
        ] {
            let mut input = request();
            input["candidates"][1][field] = value;
            assert!(
                resolve_provider(serde_json::from_value(input).unwrap()).is_err(),
                "{field}"
            );
        }
    }

    #[test]
    fn limits_are_inclusive() {
        let mut input = request();
        let mut row = input["candidates"][0].clone();
        row["features"] = json!((0..MAX_FEATURES).map(|i| i.to_string()).collect::<Vec<_>>());
        input["candidates"] = json!((0..MAX_ROWS)
            .map(|i| {
                row["variantID"] = json!(i.to_string());
                row.clone()
            })
            .collect::<Vec<_>>());
        assert!(resolve_provider(serde_json::from_value(input.clone()).unwrap()).is_ok());
        input["candidates"]
            .as_array_mut()
            .unwrap()
            .push(request()["candidates"][0].clone());
        assert!(resolve_provider(serde_json::from_value(input).unwrap()).is_err());
        row["features"].as_array_mut().unwrap().push(json!("extra"));
        assert!(!serde_json::from_value::<Candidate>(row).unwrap().valid());
    }
}
