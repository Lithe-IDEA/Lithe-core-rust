//! Validation of UI contributions: tool windows, web content, plugin views,
//! docks, application windows, commands, commit actions, custom editors and file
//! menus.

use super::*;

/// Most application windows one plugin may declare.
const MAX_WINDOWS: usize = 16;

/// Points a side of an application window's body may measure.
const WINDOW_SIDE: std::ops::RangeInclusive<u32> = 200..=4096;

impl DeclarativePluginManifest {
    pub(crate) fn validate_ui(&mut self) -> Validation<()> {
        let Some(ui) = &mut self.ui else {
            return Ok(());
        };
        if (ui.tool_windows.is_empty()
            && ui.windows.is_empty()
            && ui.commands.is_empty()
            && ui.commit_actions.is_empty()
            && ui.new_items.is_empty()
            && ui.custom_editors.is_empty()
            && ui.file_menus.is_empty()
            && ui.terminal_providers.is_empty())
            || ui.tool_windows.len() > 64
            || ui.windows.len() > MAX_WINDOWS
            || ui.commands.len() > 128
        {
            return Err(invalid(
                "ui",
                "UI declares a terminal provider, tool window, window, command, new item, commit action, custom editor or file menu, with at most 64 tool windows, 16 windows and 128 commands.",
            ));
        }
        let prefix = format!("{}.", self.id);
        let mut ids = BTreeSet::new();
        ui.validate_terminals(&self.id, &mut ids)?;
        let mut tool_windows = BTreeSet::new();
        let mut action_ids = BTreeSet::new();
        for (index, window) in ui.tool_windows.iter().enumerate() {
            if let Some(icon) = &window.icon {
                icon.validate()?;
            }
            validate_window_body(window, index, self.backend.is_some())?;
            if window.language_id.as_ref().is_some_and(|id| {
                !matches!(window.placement, UIDock::Project)
                    || !self
                        .language_servers
                        .iter()
                        .any(|server| &server.language_id == id)
            }) {
                return Err(invalid(format!("ui.toolWindows[{index}].languageID"),
                    "Only a Project root may request one of this plugin's declared language servers."));
            }
            if !is_plugin_id(&window.id)
                || !window.id.starts_with(&prefix)
                || window.title.trim().is_empty()
                || window.title.len() > 256
                || !ids.insert(window.id.clone())
            {
                return Err(invalid(
                    "ui.toolWindows",
                    "Invalid, duplicate or unowned tool-window ID, title or text.",
                ));
            }
            tool_windows.insert(window.id.clone());
            action_ids.insert(format!("{}.toggle", window.id));
        }
        let mut windows = BTreeSet::new();
        for (index, window) in ui.windows.iter().enumerate() {
            validate_window(window, index, self.backend.is_some())?;
            if !is_plugin_id(&window.id)
                || !window.id.starts_with(&prefix)
                || window.title.trim().is_empty()
                || window.title.len() > 256
                || !ids.insert(window.id.clone())
            {
                return Err(invalid(
                    "ui.windows",
                    "Invalid, duplicate or unowned window ID, or an invalid title.",
                ));
            }
            windows.insert(window.id.clone());
        }
        for command in &mut ui.commands {
            if let Some(icon) = &command.icon {
                icon.validate()?;
            }
            if !is_plugin_id(&command.id)
                || !command.id.starts_with(&prefix)
                || command.title.trim().is_empty()
                || command.title.len() > 256
                || !ids.insert(command.id.clone())
                || !action_ids.insert(command.id.clone())
                || match (&command.tool_window_id, &command.window_id) {
                    (Some(id), None) => !tool_windows.contains(id),
                    (None, Some(id)) => !windows.contains(id),
                    // A command without a window runs on the plugin backend.
                    (None, None) => self.backend.is_none(),
                    (Some(_), Some(_)) => true,
                }
                || command.placements.is_empty()
            {
                return Err(invalid(
                    "ui.commands",
                    "Invalid or duplicate command, placement or window reference.",
                ));
            }
            command.placements.sort();
            command.placements.dedup();
        }
        new_items::validate(
            &mut ui.new_items,
            &self.id,
            self.backend.is_some(),
            &mut ids,
        )?;
        commit_actions::validate(
            &mut ui.commit_actions,
            &self.id,
            self.backend.is_some(),
            &mut ids,
        )?;
        custom_editors::validate(
            &mut ui.custom_editors,
            &self.id,
            self.backend.is_some(),
            &mut ids,
        )?;
        file_menus::validate(
            &mut ui.file_menus,
            &self.id,
            self.backend.is_some(),
            &mut ids,
        )?;
        // Placement entries share one command action, but their contribution
        // IDs must not shadow an explicitly declared window or another action.
        for command in &ui.commands {
            for placement in &command.placements {
                let suffix = match placement {
                    UICommandPlacement::CommandPalette => "commandPalette",
                    UICommandPlacement::Toolbar => "toolbar",
                    UICommandPlacement::Menu => "menu",
                };
                if !ids.insert(format!("{}.{suffix}", command.id)) {
                    return Err(invalid(
                        "ui.commands",
                        "A command placement shadows another UI identity.",
                    ));
                }
            }
        }
        ui.tool_windows
            .sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
        ui.windows.sort_by(|a, b| a.id.cmp(&b.id));
        ui.commands
            .sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
        Ok(())
    }
}

/// A tool window declares exactly one body. Core validates package paths
/// without reading any file or loading native code.
fn validate_window_body(window: &UIToolWindow, index: usize, has_backend: bool) -> Validation<()> {
    let field = format!("ui.toolWindows[{index}]");
    if matches!(window.placement, UIDock::Project) && window.view.is_none() {
        return Err(invalid(
            format!("{field}.placement"),
            "A Project root requires a backend tree view.",
        ));
    }
    if window.header == ToolWindowHeader::Plugin && window.process_view.is_none() {
        return Err(invalid(
            format!("{field}.header"),
            "Only a process view can draw the tool window header.",
        ));
    }
    match (
        &window.text,
        &window.web,
        &window.view,
        &window.native_view,
        &window.process_view,
    ) {
        (Some(text), None, None, None, None) if text.len() <= 65536 => Ok(()),
        (Some(_), None, None, None, None) => Err(invalid(
            format!("{field}.text"),
            "The window text is too long.",
        )),
        (None, None, Some(view), None, None) => {
            view.validate(&format!("{field}.view"))?;
            if !has_backend {
                return Err(invalid(
                    format!("{field}.view"),
                    "A view is drawn by the plugin backend; declare one.",
                ));
            }
            Ok(())
        }
        (None, Some(web), None, None, None) => {
            let entry = &web.entry;
            let valid = is_safe_relative_path(entry)
                && entry.len() <= 256
                && !entry.contains(':')
                && !entry.chars().any(char::is_control)
                && entry.split('/').all(|part| !part.is_empty() && part != ".")
                && entry.ends_with(".html");
            if valid {
                Ok(())
            } else {
                Err(invalid(
                    format!("{field}.web.entry"),
                    "The web entry must be a package-relative .html file.",
                ))
            }
        }
        (None, None, None, Some(native), None) => native.validate(&format!("{field}.nativeView")),
        (None, None, None, None, Some(process)) => {
            validate_process_view(process, &format!("{field}.processView"), has_backend)
        }
        _ => Err(invalid(
            field,
            "A tool window shows exactly one of text, web, view, nativeView and processView.",
        )),
    }
}

/// An application window has a body its plugin draws, and a minimum size no
/// larger than the size it first opens with.
fn validate_window(window: &UIWindow, index: usize, has_backend: bool) -> Validation<()> {
    let field = format!("ui.windows[{index}]");
    validate_process_view(
        &window.process_view,
        &format!("{field}.processView"),
        has_backend,
    )?;
    for (name, size) in [("size", window.size), ("minimumSize", window.minimum_size)] {
        if size.is_some_and(|size| {
            !WINDOW_SIDE.contains(&size.width) || !WINDOW_SIDE.contains(&size.height)
        }) {
            return Err(invalid(
                format!("{field}.{name}"),
                "A window side measures 200 to 4096 points.",
            ));
        }
    }
    if let (Some(size), Some(minimum)) = (window.size, window.minimum_size) {
        if minimum.width > size.width || minimum.height > size.height {
            return Err(invalid(
                format!("{field}.minimumSize"),
                "The minimum size is not larger than the size.",
            ));
        }
    }
    Ok(())
}

/// The backend is the process that draws, so a process view needs one.
fn validate_process_view(view: &ProcessView, field: &str, has_backend: bool) -> Validation<()> {
    view.validate(field)?;
    if !has_backend {
        return Err(invalid(
            field,
            "A process view is drawn by the plugin backend; declare one.",
        ));
    }
    Ok(())
}
