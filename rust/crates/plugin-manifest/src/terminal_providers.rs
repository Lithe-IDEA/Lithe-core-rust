//! Native terminal declarations and the host-only, per-load approval check.

use super::*;
use lithe_terminal::{Candidate, ProviderVariant};

const MAX_PROVIDERS: usize = 16;
const MAX_VARIANTS: usize = 16;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TerminalProvider {
    pub(crate) id: String,
    pub(crate) title: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    icon: Option<UIIcon>,
    native_view: NativeView,
    variants: Vec<ProviderVariant>,
}

impl TerminalProvider {
    pub(crate) fn native_view(&self) -> &NativeView {
        &self.native_view
    }

    pub(crate) fn activation(&self) -> String {
        format!("onTerminalProvider:{}", self.id)
    }

    fn candidates<'a>(&'a self, plugin: &'a str) -> impl Iterator<Item = Candidate> + 'a {
        self.variants.iter().map(|v| v.candidate(plugin, &self.id))
    }

    pub(crate) fn presentation(&self, plugin: &str) -> Value {
        let mut entry = json!({
            "id": self.id, "title": self.title, "nativeView": self.native_view,
            "candidates": self.candidates(plugin).collect::<Vec<_>>()
        });
        if let Some(icon) = &self.icon {
            entry["icon"] = json!(icon);
        }
        entry
    }
}

impl UIContributions {
    pub(crate) fn validate_terminals(
        &self,
        plugin: &str,
        ids: &mut BTreeSet<String>,
    ) -> Validation<()> {
        let prefix = format!("{plugin}.");
        if self.terminal_providers.len() > MAX_PROVIDERS {
            return Err(invalid(
                "ui.terminalProviders",
                "At most 16 terminal providers are allowed.",
            ));
        }
        for (index, provider) in self.terminal_providers.iter().enumerate() {
            let field = format!("ui.terminalProviders[{index}]");
            if !is_plugin_id(&provider.id)
                || !provider.id.starts_with(&prefix)
                || provider.id.len() == prefix.len()
                || !ids.insert(provider.id.clone())
                || provider.title.trim().is_empty()
                || provider.title.len() > 256
            {
                return Err(invalid(
                    field,
                    "Invalid or unowned terminal provider ID or title.",
                ));
            }
            if let Some(icon) = &provider.icon {
                icon.validate_at(&format!("{field}.icon"))?;
            }
            provider
                .native_view
                .validate(&format!("{field}.nativeView"))?;
            if !provider.native_view.dependencies.is_empty() {
                return Err(invalid(
                    format!("{field}.nativeView.dependencies"),
                    "A terminal provider declares no native dependencies.",
                ));
            }
            let mut variants = BTreeSet::new();
            if !(1..=MAX_VARIANTS).contains(&provider.variants.len()) {
                return Err(invalid(
                    format!("{field}.variants"),
                    "Declare 1 to 16 variants.",
                ));
            }
            for (i, variant) in provider.variants.iter().enumerate() {
                if !variants.insert(&variant.id) || !variant.candidate(plugin, &provider.id).valid()
                {
                    return Err(invalid(
                        format!("{field}.variants[{i}]"),
                        "Invalid or duplicate terminal variant.",
                    ));
                }
            }
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Authorization {
    manifest: Value,
    host_capabilities: HostCapabilities,
    #[serde(rename = "pluginID")]
    plugin_id: String,
    version: String,
    enabled: bool,
    granted_permissions: Vec<String>,
    authority: String,
    selected: Candidate,
    native_view: NativeView,
    load_consent: bool,
}

/// Recheck a selected row against the current installed manifest and trusted
/// host facts. This does not verify files, approve a process or mint a lease.
pub fn authorize_terminal_provider_command(payload: Value) -> Result<Value, CoreError> {
    let request: Authorization = decode_payload(payload, "terminal.authorizeProvider")?;
    if !request.selected.valid() || !matches!(request.authority.as_str(), "local" | "remote") {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid terminal selection",
        ));
    }
    Ok(outcome(authorize(request).map(|plan| ("plan", plan))))
}

fn authorize(request: Authorization) -> Validation<Value> {
    let manifest = validate_manifest_value(request.manifest)?;
    capabilities::check_hosted(manifest.requires(), &request.host_capabilities)?;
    let denied = |field| {
        PluginRejection::at(
            lithe_plugin_rpc::codes::HOST_PERMISSION_DENIED,
            field,
            "Terminal provider not authorized.",
        )
    };
    if !request.enabled {
        return Err(denied("enabled"));
    }
    if manifest.id != request.plugin_id {
        return Err(denied("pluginID"));
    }
    if manifest.version != request.version {
        return Err(denied("version"));
    }
    if ![PERMISSION_UI, PERMISSION_TERMINAL_PROVIDE]
        .iter()
        .all(|grant| {
            request
                .granted_permissions
                .iter()
                .any(|value| value == grant)
        })
    {
        return Err(denied("grantedPermissions"));
    }
    let provider = manifest
        .ui
        .iter()
        .flat_map(|ui| &ui.terminal_providers)
        .find(|provider| {
            provider
                .candidates(&manifest.id)
                .any(|row| row == request.selected)
        })
        .ok_or_else(|| denied("selected"))?;
    if !request.selected.supports_authority(&request.authority) {
        return Err(denied("authority"));
    }
    if provider.native_view != request.native_view {
        return Err(denied("nativeView"));
    }
    if !request.load_consent {
        return Err(denied("loadConsent"));
    }
    Ok(json!({
        "activationEvent": provider.activation(),
        "nativeView": provider.native_view,
        "selected": request.selected
    }))
}
