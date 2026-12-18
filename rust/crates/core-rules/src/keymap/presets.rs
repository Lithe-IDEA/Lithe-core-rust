//! Single-stroke differences from the native workbench catalog.
//! A missing action inherits its normal keys. An empty list frees a conflicting key.

use super::{schemes::Bindings, workbench::Platform};

pub(super) const PRESETS: [(&str, &str); 2] =
    [("builtin:idea", "IDEA"), ("builtin:vscode", "VS Code")];

pub(super) fn defaults(id: &str, platform: &Platform) -> Bindings {
    let mac = matches!(platform, Platform::Macos);
    let mut keys = Bindings::new();
    let mut bind = |action: &str, macos: &str, other: &str| {
        let shortcuts = if mac { macos } else { other };
        keys.insert(
            action.into(),
            shortcuts.split_whitespace().map(String::from).collect(),
        );
    };
    match id {
        "builtin:idea" => {
            bind("settings.open", "meta+,", "ctrl+alt+s");
            bind("documents.saveAll", "meta+s", "ctrl+s");
            bind("tab.close", "meta+w", "ctrl+f4");
            bind("search.everywhere", "shift+meta+o", "ctrl+shift+n");
            bind("search.replace", "shift+meta+r", "ctrl+shift+r");
            bind("editor.newScratch", "shift+meta+n", "ctrl+alt+shift+insert");
            bind("editor.recentEdits", "shift+meta+e", "ctrl+shift+e");
            bind("navigate.declaration", "meta+b", "ctrl+b");
            bind("navigate.references", "alt+f7", "alt+f7");
            bind("navigate.back", "meta+[", "ctrl+alt+left");
            bind("navigate.forward", "meta+]", "ctrl+alt+right");
            bind("editor.rename", "shift+f6", "shift+f6");
            bind("editor.quickDocumentation", "f1", "ctrl+q");
            bind("editor.inlineEdit", "", "");
            bind("git.commit", "meta+k", "ctrl+k");
            bind("run.selected", "ctrl+r", "shift+f10");
            bind("debug.start", "ctrl+d", "shift+f9");
            bind("debug.toggleBreakpoint", "meta+f8", "ctrl+f8");
            bind("debug.stop", "meta+f2", "ctrl+f2");
        }
        "builtin:vscode" => {
            bind("documents.saveAll", "alt+meta+s", "");
            bind("plugins.open", "shift+meta+x", "ctrl+shift+x");
            bind("tab.close", "meta+w", "ctrl+w");
            bind("search.everywhere", "meta+p", "ctrl+p");
            bind("search.findAction", "shift+meta+p f1", "ctrl+shift+p f1");
            bind("search.replace", "shift+meta+h", "ctrl+shift+h");
            bind("editor.replace", "alt+meta+f", "ctrl+h");
            bind("editor.recentFiles", "ctrl+r", "ctrl+r");
            bind("editor.fold", "alt+meta+[", "ctrl+shift+[");
            bind("editor.unfold", "alt+meta+]", "ctrl+shift+]");
            bind("editor.foldAll", "", "");
            bind("editor.unfoldAll", "", "");
            bind("editor.addNextOccurrence", "meta+d", "ctrl+d");
            bind("editor.unselectOccurrence", "meta+u", "ctrl+u");
            bind("logs.open", "", "");
            bind(
                "editor.selectAllOccurrences",
                "shift+meta+l",
                "ctrl+shift+l",
            );
            bind(
                "editor.cloneCaretAbove",
                "alt+meta+up",
                if matches!(platform, Platform::Linux) {
                    "alt+shift+up"
                } else {
                    "ctrl+alt+up"
                },
            );
            bind(
                "editor.cloneCaretBelow",
                "alt+meta+down",
                if matches!(platform, Platform::Linux) {
                    "alt+shift+down"
                } else {
                    "ctrl+alt+down"
                },
            );
            bind("navigate.gotoLine", "ctrl+g", "ctrl+g");
            bind("navigate.declaration", "f12", "f12");
            bind("navigate.implementation", "meta+f12", "ctrl+f12");
            bind("navigate.super", "", "");
            bind(
                "navigate.back",
                "ctrl+-",
                if matches!(platform, Platform::Linux) {
                    "ctrl+alt+-"
                } else {
                    "alt+left"
                },
            );
            bind(
                "navigate.forward",
                "ctrl+shift+-",
                if matches!(platform, Platform::Linux) {
                    "ctrl+shift+-"
                } else {
                    "alt+right"
                },
            );
            bind("editor.rename", "f2", "f2");
            bind("editor.quickDocumentation", "", "");
            // VS Code uses these native Git chords for deleting a line and symbol search.
            bind("git.push", "", "");
            bind("git.updateBranch", "", "");
            bind("git.gutter.next", "alt+f5", "alt+f5");
            bind("git.gutter.previous", "alt+shift+f5", "alt+shift+f5");
            bind("window.fullscreen", "ctrl+meta+f", "");
            bind("run.selected", "ctrl+f5", "ctrl+f5");
            bind("debug.startOrContinue", "f5", "f5");
            bind("debug.toggleBreakpoint", "f9", "f9");
            bind("debug.continue", "", "");
            bind("debug.stepOver", "f10", "f10");
            bind("debug.stepInto", "f11", "f11");
            bind("debug.stepOut", "shift+f11", "shift+f11");
            bind("debug.pause", "f6", "f6");
            bind("debug.stop", "shift+f5", "shift+f5");
            bind("terminal.new", "ctrl+shift+`", "ctrl+shift+`");
        }
        _ => {}
    }
    keys
}
