//! Project generators declared by plugins that list `projectGenerators` in
//! `requires`: the entries of the New Project window and the deterministic
//! half of creating a project.
//!
//! A plugin describes a way to start a project as data (`projectGenerators`
//! in `plugin.json`): where it is listed, which fields the user fills in,
//! which plugins the result needs, and the steps that produce it — template
//! files from the package, a scaffolding command the plugin names, or a zip
//! archive downloaded from a project starter service. Core
//! validates the declaration, evaluates the form (derived defaults,
//! visibility, errors), and turns a filled form into a plan: expanded files,
//! argv, and URLs. Hosts own the window, resolve executables, download, run
//! processes in a staging directory, and move the finished project into
//! place.
//!
//! A generator picks tool installations with `tool` fields. The
//! host lists the installations of the tool a field names (through the same
//! tool definitions and discovery the settings use); Core chooses among them
//! (the newest that meets `minimumVersion`), reports the choice in the form,
//! and puts the pins the host saves after creation in the plan.
//!
//! Core reads template files from the plugin package and extracts archives
//! into a staging directory the host created; it never writes anywhere else.
//!
//! Note: the decision is recorded in .agents/notes/implemented/feature/2026-10-23-plugin-project-generators.md

mod archive;
#[cfg(test)]
mod choice_tests;
mod choices;
mod commands;
mod form;
mod localization;
mod manifest;
mod plan;
mod template;

pub use commands::{
    project_check_name_command, project_extract_archive_command, project_generation_plan_command,
    project_generator_catalog_command, project_generator_form_command,
};
pub use manifest::{programs, validate_declarations, ProjectGeneratorDeclaration};

use lithe_plugin_model::capabilities::Requires;
use lithe_plugin_model::PluginManifest;

/// What the `project.*` commands read from one plugin manifest that the
/// plugin host validated; the host's manifest type implements it.
pub trait GeneratorManifest: PluginManifest {
    /// The name shown to the user.
    fn display_name(&self) -> &str;
    /// Capability versions the manifest requires.
    fn requires(&self) -> &Requires;
    /// The validated `projectGenerators`, in declaration order.
    fn project_generators(&self) -> &[ProjectGeneratorDeclaration];
    /// Whether the plugin declares the language `language_id`.
    fn declares_language(&self, language_id: &str) -> bool;
    /// Whether the plugin declares the build system `build_system_id`.
    fn declares_build_system(&self, build_system_id: &str) -> bool;
    /// Whether the plugin declares a definition of the tool `tool` names.
    fn declares_tool(&self, tool: &str) -> bool;
}
