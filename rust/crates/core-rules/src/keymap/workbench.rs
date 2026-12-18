//! Bindable workbench navigation/debug defaults and IntelliJ action identities.
//! Hosts adapt these portable chords to native keys and execute existing actions.

use crate::{RuleError, RuleErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Catalog query, optionally projected against an observed debug session.
pub const WORKBENCH_ACTIONS: &str = "keymap.workbenchActions";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    platform: Platform,
    #[serde(default)]
    debug: DebugState,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Platform {
    Macos,
    Windows,
    Linux,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DebugState {
    active: bool,
    state: String,
    thread_resumed: bool,
}

/// Returns bounded static metadata and the enabled controls of the supplied session.
/// This query performs no I/O and never changes either bindings or debug state.
pub fn workbench_actions_json(payload: Value) -> Result<Value, RuleError> {
    let request: Request = serde_json::from_value(payload).map_err(|_| {
        RuleError::new(
            RuleErrorCode::InvalidRequest,
            "Invalid workbench keymap request",
        )
    })?;
    let primary = match request.platform {
        Platform::Macos => "meta",
        Platform::Windows | Platform::Linux => "ctrl",
    };
    let implementation = match request.platform {
        Platform::Macos => "alt+meta+b",
        Platform::Windows | Platform::Linux => "ctrl+alt+b",
    };
    let resume = match request.platform {
        Platform::Macos => "alt+meta+r",
        Platform::Windows | Platform::Linux => "f9",
    };
    let mut enabled = Vec::new();
    if request.debug.active {
        if request.debug.state == "paused" {
            enabled.push("debug.continue");
            if !request.debug.thread_resumed {
                enabled.extend(["debug.stepInto", "debug.stepOut", "debug.stepOver"]);
            }
        }
        if request.debug.state == "running" {
            enabled.push("debug.pause");
        }
        enabled.push("debug.stop");
    }
    let defaults = json!({
        "navigate.declaration": [format!("{primary}+b"), "f12"],
        "navigate.implementation": [implementation],
        "navigate.super": [format!("{primary}+u")],
        "navigate.references": ["shift+f12"],
        "editor.rename": ["f2", "shift+f6"],
        "editor.quickDocumentation": ["f1"],
        "navigate.back": ["ctrl+alt+left"],
        "navigate.forward": ["ctrl+alt+right"],
        "debug.stepOver": ["f8"],
        "debug.stepInto": ["f7"],
        "debug.stepOut": ["shift+f8"],
        "debug.continue": [resume],
        "debug.pause": [],
        "debug.stop": [format!("{primary}+f2")]
    });
    let idea_actions = BTreeMap::from([
        ("Back", "navigate.back"),
        ("CheckinProject", "git.commit"),
        ("CloseContent", "tab.close"),
        ("CloseProject", "project.close"),
        ("CollapseAllRegions", "editor.foldAll"),
        ("CollapseRegion", "editor.fold"),
        ("Debug", "debug.start"),
        ("EditorCloneCaretAbove", "editor.cloneCaretAbove"),
        ("EditorCloneCaretBelow", "editor.cloneCaretBelow"),
        ("ExpandAllRegions", "editor.unfoldAll"),
        ("ExpandRegion", "editor.unfold"),
        ("Find", "editor.find"),
        ("FindInPath", "search.files"),
        ("FindUsages", "navigate.references"),
        ("Forward", "navigate.forward"),
        ("Git.Fetch", "git.fetch"),
        ("Git.Pull", "git.pull"),
        ("GotoAction", "search.findAction"),
        ("GotoDeclaration", "navigate.declaration"),
        ("GotoFile", "search.everywhere"),
        ("GotoImplementation", "navigate.implementation"),
        ("GotoLine", "navigate.gotoLine"),
        ("GotoSuperMethod", "navigate.super"),
        ("OpenFile", "project.open"),
        ("Pause", "debug.pause"),
        ("QuickJavaDoc", "editor.quickDocumentation"),
        ("RecentChangedFiles", "editor.recentEdits"),
        ("RecentFiles", "editor.recentFiles"),
        ("RenameElement", "editor.rename"),
        ("Replace", "editor.replace"),
        ("ReplaceInPath", "search.replace"),
        ("Resume", "debug.continue"),
        ("Run", "run.selected"),
        ("SaveAll", "documents.saveAll"),
        ("SaveAs", "editor.saveAs"),
        ("SearchEverywhere", "search.everywhere"),
        ("SelectAllOccurrences", "editor.selectAllOccurrences"),
        ("SelectNextOccurrence", "editor.addNextOccurrence"),
        ("ShowSettings", "settings.open"),
        ("StepInto", "debug.stepInto"),
        ("StepOut", "debug.stepOut"),
        ("StepOver", "debug.stepOver"),
        ("Stop", "debug.stop"),
        ("ToggleFullScreen", "window.fullscreen"),
        ("ToggleLineBreakpoint", "debug.toggleBreakpoint"),
        ("UnselectPreviousOccurrence", "editor.unselectOccurrence"),
        ("Vcs.Push", "git.push"),
        ("Vcs.UpdateProject", "git.updateBranch"),
    ]);
    Ok(json!({
        "defaults": defaults,
        "ideaActions": idea_actions,
        "enabledDebugActions": enabled
    }))
}
