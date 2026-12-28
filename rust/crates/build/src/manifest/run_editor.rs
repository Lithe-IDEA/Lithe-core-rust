//! Provider-owned labels for ordinary launch options. They never carry
//! executable templates, default arguments or environment values.

use super::*;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ProviderRunEditor {
    pub(crate) display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) icon: Option<UIIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) entrypoint_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) runtime_arguments_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) options_tab: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) configuration_tab: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) configuration_options: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) hide_program_arguments: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) environment_fields: Vec<EnvironmentField>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct EnvironmentField {
    pub(crate) variable: String,
    pub(crate) display_name: String,
}

impl ProviderRunEditor {
    pub(super) fn validate(&self, field: &str, options: &BTreeSet<String>) -> Validation<()> {
        check_text(
            &self.display_name,
            &format!("{field}.displayName"),
            "display name",
        )?;
        if let Some(icon) = &self.icon {
            icon.validate_at(&format!("{field}.icon"))?;
        }
        if self.options_tab.is_some() && options.is_empty() {
            return Err(invalid(
                format!("{field}.optionsTab"),
                "An options tab needs declared build options.",
            ));
        }
        if self.options_tab.is_none()
            && (self.configuration_tab.is_some() || !self.configuration_options.is_empty())
        {
            return Err(invalid(
                format!("{field}.optionsTab"),
                "Splitting configuration and build options requires a second page.",
            ));
        }
        let mut seen = BTreeSet::new();
        for (index, id) in self.configuration_options.iter().enumerate() {
            if !options.contains(id) || !seen.insert(id) || seen.len() >= options.len() {
                return Err(invalid(
                    format!("{field}.configurationOptions[{index}]"),
                    "Use unique declared option IDs and leave an option for the second page.",
                ));
            }
        }
        for (key, title) in [
            ("configurationTab", &self.configuration_tab),
            ("entrypointTitle", &self.entrypoint_title),
            ("runtimeArgumentsTitle", &self.runtime_arguments_title),
            ("optionsTab", &self.options_tab),
        ] {
            if let Some(title) = title {
                check_text(title, &format!("{field}.{key}"), "label")?;
            }
        }
        if self.environment_fields.len() > 8 {
            return Err(invalid(
                format!("{field}.environmentFields"),
                "Declare at most eight environment fields.",
            ));
        }
        let mut variables = BTreeSet::new();
        for (index, item) in self.environment_fields.iter().enumerate() {
            let path = format!("{field}.environmentFields[{index}]");
            if !is_environment_name(&item.variable) || !variables.insert(&item.variable) {
                return Err(invalid(
                    format!("{path}.variable"),
                    "Use a unique environment variable name.",
                ));
            }
            check_text(
                &item.display_name,
                &format!("{path}.displayName"),
                "display name",
            )?;
        }
        Ok(())
    }
}
