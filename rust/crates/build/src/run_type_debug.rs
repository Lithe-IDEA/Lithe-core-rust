//! The DAP launch arguments of a debugged run configuration: the template a
//! type declares (`RunTypeDebug::configuration`) filled with one
//! configuration's values.

use crate::template::{self, BuildArgument, Values, Variable};
use lithe_debug::adapters::DebugAdapterDeclaration;
use lithe_execution::DeclaredValue;
use lithe_plugin_model::{TemplatePart, Validation};
use serde_json::{json, Map, Value};

/// DAP launch arguments every adapter spells alike.
const WORKING_DIRECTORY_KEY: &str = "cwd";
const ENVIRONMENT_KEY: &str = "env";

/// What one configuration fills the template with.
pub(crate) struct RunTypeLaunchArguments<'a> {
    /// Absolute working directory of the run.
    pub(crate) working_directory: &'a str,
    /// The values of the shown, filled-in fields.
    pub(crate) values: &'a [(String, DeclaredValue)],
    /// The argument lists of the same fields, the options and the user.
    pub(crate) expansion: &'a Values<'a>,
}

impl RunTypeLaunchArguments<'_> {
    /// Fills `configuration`, and adds the working directory unless it names
    /// one and the environment: the adapter's own default, then the
    /// declaration's, then the run's.
    pub(crate) fn expand(
        &self,
        configuration: &Map<String, Value>,
        adapter: Option<&DebugAdapterDeclaration>,
        environment: &Value,
    ) -> Validation<Value> {
        let mut filled = self.object(configuration)?;
        filled
            .entry(WORKING_DIRECTORY_KEY)
            .or_insert_with(|| json!(self.working_directory));
        let mut merged = Map::new();
        let defaults = adapter
            .and_then(|adapter| adapter.configurations.as_ref())
            .and_then(|configurations| configurations.launch.as_ref())
            .and_then(|launch| launch.arguments.as_ref())
            .and_then(|arguments| arguments.get(ENVIRONMENT_KEY));
        for source in [defaults, filled.get(ENVIRONMENT_KEY), Some(environment)] {
            if let Some(Value::Object(variables)) = source {
                merged.extend(variables.clone());
            }
        }
        if !merged.is_empty() {
            filled.insert(ENVIRONMENT_KEY.into(), Value::Object(merged));
        }
        Ok(Value::Object(filled))
    }

    fn object(&self, entries: &Map<String, Value>) -> Validation<Map<String, Value>> {
        let mut filled = Map::new();
        for (key, value) in entries {
            if let Some(value) = self.value(value)? {
                filled.insert(key.clone(), value);
            }
        }
        Ok(filled)
    }

    /// `None` for a string whose variables are all empty, which leaves the
    /// argument out as an empty field leaves out its command line arguments.
    fn value(&self, value: &Value) -> Validation<Option<Value>> {
        Ok(match value {
            Value::Object(entries) => Some(Value::Object(self.object(entries)?)),
            Value::Array(items) => {
                let mut filled = Vec::new();
                for item in items {
                    match item {
                        Value::String(text) if stands_for_arguments(text) => {
                            let argument = BuildArgument::Literal(text.clone());
                            let arguments = template::expand(&[argument], self.expansion)?;
                            filled.extend(arguments.into_iter().map(Value::String));
                        }
                        item => filled.extend(self.value(item)?),
                    }
                }
                Some(Value::Array(filled))
            }
            Value::String(text) => self.text(text),
            value => Some(value.clone()),
        })
    }

    fn text(&self, text: &str) -> Option<Value> {
        let parts = template::parse(text).unwrap_or_default();
        let field = |id: &str| {
            self.values
                .iter()
                .find(|(field, _)| field == id)
                .map(|(_, value)| value)
        };
        let mut filled = String::new();
        for part in &parts {
            match part {
                TemplatePart::Text(text) => filled.push_str(text),
                TemplatePart::Variable(Variable::WorkingDirectory) => {
                    filled.push_str(self.working_directory)
                }
                TemplatePart::Variable(Variable::Field(id)) => match field(id) {
                    Some(DeclaredValue::Text(text)) => filled.push_str(text),
                    Some(DeclaredValue::Checked) => return Some(Value::Bool(true)),
                    _ => {}
                },
                TemplatePart::Variable(_) => {}
            }
        }
        let templated = parts
            .iter()
            .any(|part| matches!(part, TemplatePart::Variable(_)));
        (!filled.is_empty() || !templated).then_some(Value::String(filled))
    }
}

/// Whether a list item is one variable that expands to any number of items.
fn stands_for_arguments(text: &str) -> bool {
    matches!(
        template::parse(text).unwrap_or_default().as_slice(),
        [TemplatePart::Variable(
            Variable::Field(_) | Variable::UserArguments | Variable::OptionArguments(_)
        )]
    )
}
