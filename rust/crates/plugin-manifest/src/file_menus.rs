//! Entries a plugin adds to the context menu of files: their declaration, and
//! `plugins.fileMenus.resolve`, which tells a host whose entries a file has.
//!
//! A menu adds its entries to the host's by default. One that replaces them
//! comes first and the host moves its own entries into a submenu, so nothing
//! the user can do with a file goes away with a plugin.

use super::*;
use lithe_core_rules::file_patterns::{FilePattern, FileTarget};
use lithe_plugin_model::is_function_id;

/// Most file menus one plugin declares.
const MAX_FILE_MENUS: usize = 16;
/// Most entries of one menu, those of its submenus included.
const MAX_ITEMS: usize = 32;

/// Where the user opened the context menu of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum MenuPlace {
    /// The text of the file.
    Editor,
    /// The tab of the file.
    EditorTab,
    /// The file in the project tree.
    ProjectTree,
}

/// What a menu does with the host's own entries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum MenuMode {
    /// Keeps them and comes after them.
    #[default]
    Append,
    /// Takes their place; the host keeps them in a submenu.
    Replace,
}

impl MenuMode {
    fn is_append(&self) -> bool {
        *self == Self::Append
    }
}

/// Entries for the context menu of the files the patterns name.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UIFileMenu {
    pub(crate) id: String,
    /// File names or workspace-relative paths, with `*`, `?` and `**`.
    pub(crate) files: Vec<String>,
    pub(crate) places: Vec<MenuPlace>,
    #[serde(default, skip_serializing_if = "MenuMode::is_append")]
    pub(crate) mode: MenuMode,
    #[serde(default)]
    pub(crate) order: i32,
    pub(crate) items: Vec<UIFileMenuItem>,
}

/// An entry that calls a function of the plugin, or a submenu of such entries.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UIFileMenuItem {
    pub(crate) id: String,
    pub(crate) title: String,
    /// Plugin function the entry calls; absent for a submenu.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) function: Option<String>,
    /// Entries of a submenu, which holds no further submenu.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) items: Vec<UIFileMenuItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) icon: Option<UIIcon>,
    /// Draws a line above the entry, unless it is the first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) separator_before: bool,
}

impl UIFileMenu {
    /// The entries and those of the submenus, each submenu before its own.
    pub(crate) fn all_items(&self) -> impl Iterator<Item = &UIFileMenuItem> {
        self.items
            .iter()
            .flat_map(|item| std::iter::once(item).chain(&item.items))
    }

    /// Replaces the titles `title` knows, by entry ID.
    pub(crate) fn translate<'a>(&mut self, title: impl Fn(&str) -> Option<&'a str>) {
        fn apply<'a>(items: &mut [UIFileMenuItem], title: &impl Fn(&str) -> Option<&'a str>) {
            for item in items {
                if let Some(translated) = title(&item.id) {
                    item.title = translated.to_string();
                }
                apply(&mut item.items, title);
            }
        }
        apply(&mut self.items, &title);
    }
}

/// Checks and orders the menus. `ids` holds the plugin's other UI identities,
/// which neither a menu nor an entry may repeat.
pub(crate) fn validate(
    menus: &mut [UIFileMenu],
    plugin_id: &str,
    has_backend: bool,
    ids: &mut BTreeSet<String>,
) -> Validation<()> {
    if menus.len() > MAX_FILE_MENUS {
        return Err(invalid(
            "ui.fileMenus",
            "A plugin declares at most 16 file menus.",
        ));
    }
    let prefix = format!("{plugin_id}.");
    let mut own = |id: &str| is_plugin_id(id) && id.starts_with(&prefix) && ids.insert(id.into());
    for (index, menu) in menus.iter_mut().enumerate() {
        let field = format!("ui.fileMenus[{index}]");
        custom_editors::validate_files(&menu.files, &field)?;
        if !has_backend {
            return Err(invalid(
                field,
                "The entries of a file menu run on the plugin backend; declare one.",
            ));
        }
        if menu.places.is_empty() {
            return Err(invalid(
                format!("{field}.places"),
                "A file menu names where it is shown.",
            ));
        }
        menu.places.sort();
        menu.places.dedup();
        if menu.items.is_empty() || menu.all_items().count() > MAX_ITEMS {
            return Err(invalid(
                format!("{field}.items"),
                "A file menu has 1 to 32 entries, those of its submenus included.",
            ));
        }
        if !own(&menu.id) {
            return Err(invalid(
                "ui.fileMenus",
                "Invalid, duplicate or unowned file-menu ID.",
            ));
        }
        for (position, item) in menu.items.iter().enumerate() {
            let field = format!("{field}.items[{position}]");
            validate_item(item, &field, &mut own)?;
            for (position, item) in item.items.iter().enumerate() {
                let field = format!("{field}.items[{position}]");
                if !item.items.is_empty() {
                    return Err(invalid(field, "A submenu holds no further submenu."));
                }
                validate_item(item, &field, &mut own)?;
            }
        }
    }
    menus.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
    Ok(())
}

fn validate_item(
    item: &UIFileMenuItem,
    field: &str,
    own: &mut impl FnMut(&str) -> bool,
) -> Validation<()> {
    if let Some(icon) = &item.icon {
        icon.validate()?;
    }
    match &item.function {
        Some(function) if item.items.is_empty() => {
            if !is_function_id(function) {
                return Err(invalid(
                    format!("{field}.function"),
                    "A menu entry names a plugin function ID.",
                ));
            }
        }
        None if !item.items.is_empty() => {}
        _ => {
            return Err(invalid(
                field,
                "A menu entry has exactly one of function and items.",
            ))
        }
    }
    if item.title.trim().is_empty()
        || item.title.len() > 256
        || item.title.chars().any(char::is_control)
        || !own(&item.id)
    {
        return Err(invalid(
            field,
            "Invalid, duplicate or unowned menu-entry ID, or an invalid title.",
        ));
    }
    Ok(())
}

/// A declared menu as the host has it from the contribution catalog.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Offer {
    id: String,
    files: Vec<String>,
    places: Vec<MenuPlace>,
    #[serde(default)]
    mode: MenuMode,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResolvePayload {
    path: String,
    place: MenuPlace,
    menus: Vec<Offer>,
}

/// `plugins.fileMenus.resolve`: the menus a file has where the user opened its
/// context menu, and whether the first one replaces the host's entries. Of
/// several that would, the one with the closest pattern does and the others
/// are added after it, so no plugin hides another's entries.
pub fn file_menus_resolve_command(payload: Value) -> Result<Value, CoreError> {
    let payload: ResolvePayload = decode_payload(payload, "plugins.fileMenus.resolve")?;
    let Some(target) = FileTarget::parse(&payload.path) else {
        return Ok(json!({ "menuIDs": [], "replaces": false }));
    };
    let mut menus: Vec<&str> = Vec::new();
    let mut replacing = None;
    for menu in &payload.menus {
        if !menu.places.contains(&payload.place) {
            continue;
        }
        let closest = menu
            .files
            .iter()
            .filter_map(|file| FilePattern::parse(file))
            .filter(|pattern| pattern.matches(&target))
            .map(|pattern| pattern.specificity())
            .max();
        let Some(closest) = closest else { continue };
        if menu.mode == MenuMode::Replace && replacing.is_none_or(|(best, _)| closest > best) {
            replacing = Some((closest, menus.len()));
        }
        menus.push(&menu.id);
    }
    if let Some((_, position)) = replacing {
        menus[..=position].rotate_right(1);
    }
    Ok(json!({ "menuIDs": menus, "replaces": replacing.is_some() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menus_resolve_as_the_shared_cases_say() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../../fixtures/plugins/file-menus.json"))
                .unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            let payload = json!({
                "path": case["path"], "place": case["place"], "menus": fixture["menus"]
            });
            let result = file_menus_resolve_command(payload).unwrap();
            assert_eq!(result, case["result"], "{}", case["name"]);
        }
    }
}
