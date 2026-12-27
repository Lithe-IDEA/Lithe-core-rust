//! A starter service can offer a changing list of versions and compatible
//! features. The plugin interprets service metadata. Core accepts only data,
//! and applies the same restrictions when displaying and submitting the form.

use super::form::{self, FormInput, FormState};
use super::manifest::{
    is_option_value, FieldOption, GeneratorField, GeneratorStep, ProjectGeneratorDeclaration,
    FIELD_ENUM, FIELD_MULTI_SELECT, FIELD_TEXT, MAX_ENUM_OPTIONS,
};
use super::plan::archive_url;
use lithe_plugin_model::{invalid, is_function_id, Validation};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

const MAX_ITEMS: usize = 512;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OptionSource {
    url_field: String,
    accept: String,
    function: String,
    selector: String,
    items: String,
}

impl OptionSource {
    pub(crate) fn validate(
        &self,
        generator: &ProjectGeneratorDeclaration,
        field: &str,
    ) -> Validation<()> {
        let bad = || {
            invalid(field, "An option source needs a server field, a final text and multiSelect pair, and one archive from that server.")
        };
        let [leading @ .., selector, items] = generator.fields.as_slice() else {
            return Err(bad());
        };
        let [GeneratorStep::Archive {
            url, when: None, ..
        }] = generator.steps.as_slice()
        else {
            return Err(bad());
        };
        let server = leading
            .iter()
            .find(|f| f.id == self.url_field)
            .ok_or_else(bad)?;
        if !server.is(FIELD_TEXT)
            || server.optional
            || server.visible_when.is_some()
            || selector.id != self.selector
            || !selector.is(FIELD_TEXT)
            || selector.visible_when.is_some()
            || selector.advanced
            || items.id != self.items
            || !items.is(FIELD_MULTI_SELECT)
            || items.visible_when.is_some()
            || items.advanced
            || items.default.is_some()
            || !url.starts_with(&format!("${{field.{}}}/", self.url_field))
        {
            return Err(bad());
        }
        let valid_type = |part: &str| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".+-_".contains(&b))
        };
        if !is_function_id(&self.function)
            || self.accept.len() > 128
            || !self
                .accept
                .split_once('/')
                .is_some_and(|(t, sub)| valid_type(t) && valid_type(sub))
        {
            return Err(invalid(
                field,
                "Invalid option source function or media type.",
            ));
        }
        Ok(())
    }

    fn url(&self, state: &FormState) -> Option<String> {
        let server = state
            .fields
            .iter()
            .find(|f| f.id == self.url_field && f.visible && f.problem.is_none())?;
        let base = server.value.as_str()?;
        let url = archive_url(base, "optionSource.urlField").ok()?;
        // Request the service root, including any configured path prefix.
        Some(format!("{}/", url.as_str().trim_end_matches('/')))
    }
}

/// Only the host attaches the URL to a decoded catalog.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Snapshot {
    url: String,
    catalog: Catalog,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Catalog {
    default: String,
    selectors: Vec<FieldOption>,
    items: Vec<FieldOption>,
    /// Absent entries are available for every choice of the selector.
    #[serde(default)]
    available_for: BTreeMap<String, Vec<String>>,
}

fn validate_options(options: &[FieldOption], max: usize) -> Validation<BTreeSet<&str>> {
    let mut seen = BTreeSet::new();
    if options.is_empty() || options.len() > max {
        return Err(invalid("choices.catalog", "Invalid number of options."));
    }
    for opt in options {
        if !is_option_value(&opt.value)
            || !seen.insert(opt.value.as_str())
            || opt
                .description
                .as_deref()
                .is_some_and(|d| d.chars().any(char::is_control))
        {
            return Err(invalid("choices.catalog", "Invalid or duplicate option."));
        }
        opt.check_labels("choices.catalog")?;
    }
    Ok(seen)
}

impl Catalog {
    fn apply(
        &self,
        selector: &mut GeneratorField,
        items: &mut GeneratorField,
        input: &FormInput,
    ) -> Validation<()> {
        let choices = validate_options(&self.selectors, MAX_ENUM_OPTIONS)?;
        let ids = validate_options(&self.items, MAX_ITEMS)?;
        if !choices.contains(self.default.as_str())
            || choices
                .iter()
                .any(|v| form::text_problem(selector, v).is_some())
        {
            return Err(invalid(
                "choices.catalog.selectors",
                "Unsupported selector or default.",
            ));
        }
        for (id, values) in &self.available_for {
            let mut seen = BTreeSet::new();
            if !ids.contains(id.as_str())
                || values.is_empty()
                || values.len() > choices.len()
                || values
                    .iter()
                    .any(|v| !choices.contains(v.as_str()) || !seen.insert(v))
            {
                return Err(invalid(
                    "choices.catalog.availableFor",
                    "Unknown or duplicate option constraint.",
                ));
            }
        }
        let selected = input
            .values
            .get(&selector.id)
            .and_then(Value::as_str)
            .filter(|value| choices.contains(value))
            .unwrap_or(&self.default);
        selector.kind = FIELD_ENUM.to_owned();
        selector.options.clone_from(&self.selectors);
        selector.default = Some(json!(self.default));
        items.options = self
            .items
            .iter()
            .filter(|opt| {
                self.available_for
                    .get(&opt.value)
                    .is_none_or(|allowed| allowed.iter().any(|v| v == selected))
            })
            .cloned()
            .collect();
        Ok(())
    }
}

/// The absence of metadata keeps the packaged form usable.
pub(crate) fn resolve<'a>(
    generator: &'a ProjectGeneratorDeclaration,
    input: &FormInput,
) -> Validation<Cow<'a, ProjectGeneratorDeclaration>> {
    let Some(snapshot) = input.choices.as_ref() else {
        return Ok(Cow::Borrowed(generator));
    };
    let source = generator
        .option_source
        .as_ref()
        .ok_or_else(|| invalid("choices", "Unexpected option source."))?;
    if source.url(&form::evaluate(generator, input)).as_deref() != Some(snapshot.url.as_str()) {
        return Err(invalid(
            "choices.url",
            "The option list belongs to a different service.",
        ));
    }
    let mut resolved = generator.clone();
    let [.., selector, items] = resolved.fields.as_mut_slice() else {
        return Err(invalid("choices", "Missing selector or items field."));
    };
    snapshot.catalog.apply(selector, items, input)?;
    Ok(Cow::Owned(resolved))
}

pub(crate) fn evaluate(
    generator: &ProjectGeneratorDeclaration,
    input: &FormInput,
) -> Validation<Value> {
    let resolved = resolve(generator, input)?;
    let state = form::evaluate(&resolved, input);
    let mut value = state.to_json();
    if let Some(source) = &resolved.option_source {
        if let Some(url) = source.url(&state) {
            value["optionURL"] = json!(url);
        }
        if input.choices.is_some() {
            for field in &resolved.fields {
                if field.id == source.selector || field.id == source.items {
                    value["choiceLists"][&field.id] = json!(field.options);
                }
            }
        }
    }
    Ok(value)
}
