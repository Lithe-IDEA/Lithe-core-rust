use super::*;
use serde_json::{json, Value};

fn section(value: Value) -> PluginExtensionsDeclaration {
    serde_json::from_value(value).expect("the section decodes")
}

fn offers(id: &str, version: u32) -> PluginExtensionsDeclaration {
    section(json!({ "points": [{ "id": id, "version": version }] }))
}

fn extends(point: &str, version: u32) -> PluginExtensionsDeclaration {
    section(json!({ "extensions": [{
        "point": point,
        "version": version,
        "provider": { "id": "dev.lithe.fixture.charts", "name": "Charts" },
    }] }))
}

/// Codes of every plugin's unmet dependencies; `false` marks a plugin that is
/// switched off.
fn codes(plugins: &[(&PluginExtensionsDeclaration, bool)]) -> Vec<Vec<&'static str>> {
    let installed: Vec<_> = plugins
        .iter()
        .map(|(section, enabled)| InstalledDeclaration {
            section: Some(section),
            enabled: *enabled,
        })
        .collect();
    unmet_dependencies(&installed)
        .into_iter()
        .map(|unmet| unmet.into_iter().map(|entry| entry.code).collect())
        .collect()
}

/// Whether every plugin has what it depends on.
fn all_run(plugins: &[(&PluginExtensionsDeclaration, bool)]) -> bool {
    codes(plugins).iter().all(Vec::is_empty)
}

#[test]
fn a_valid_section_is_sorted_by_point() {
    let mut value = section(json!({
        "points": [{ "id": "zeta.views", "version": 1 }, { "id": "charts.themes", "version": 2 }, { "id": "charts.themes", "version": 1 }],
        "extensions": [{
            "point": "tables.sources", "version": 1,
            "provider": { "id": "dev.lithe.fixture.tables", "name": "Tables" },
        }],
    }));
    validate(&mut value).expect("the section is valid");
    let points: Vec<_> = value
        .points
        .iter()
        .map(|point| (point.id.as_str(), point.version))
        .collect();
    assert_eq!(
        points,
        [
            ("charts.themes", 1),
            ("charts.themes", 2),
            ("zeta.views", 1)
        ]
    );
}

#[test]
fn a_section_that_breaks_a_rule_names_the_field() {
    let provider = json!({ "id": "dev.lithe.fixture.charts", "name": "Charts" });
    let extension = |change: Value| {
        let mut entry =
            json!({ "point": "charts.themes", "version": 1, "provider": provider.clone() });
        for (key, value) in change.as_object().expect("an object") {
            entry[key] = value.clone();
        }
        json!({ "extensions": [entry] })
    };
    let many: Vec<_> = (0..=MAX_ENTRIES)
        .map(|index| json!({ "id": format!("charts.point{index}"), "version": 1 }))
        .collect();
    for (value, field) in [
        (json!({}), "pluginExtensions"),
        (json!({ "points": many }), "pluginExtensions.points"),
        (
            json!({ "points": [{ "id": "Charts", "version": 1 }] }),
            "pluginExtensions.points[0].id",
        ),
        (
            json!({ "points": [{ "id": "charts.themes", "version": 0 }] }),
            "pluginExtensions.points[0].version",
        ),
        (
            json!({ "points": [{ "id": "charts.themes", "version": 1 }, { "id": "charts.themes", "version": 1 }] }),
            "pluginExtensions.points[1].id",
        ),
        (
            json!({
                "points": [{ "id": "charts.themes", "version": 1 }],
                "extensions": extension(json!({}))["extensions"],
            }),
            "pluginExtensions.extensions[0].point",
        ),
        (
            extension(json!({ "version": MAX_CONTRACT_VERSION + 1 })),
            "pluginExtensions.extensions[0].version",
        ),
        (
            extension(json!({ "provider": { "id": "Not An ID", "name": "Charts" } })),
            "pluginExtensions.extensions[0].provider.id",
        ),
        (
            extension(json!({ "provider": { "id": "dev.lithe.fixture.charts", "name": "  " } })),
            "pluginExtensions.extensions[0].provider.name",
        ),
        (
            extension(json!({ "data": { "text": "x".repeat(MAX_DATA_BYTES) } })),
            "pluginExtensions.extensions[0].data",
        ),
    ] {
        let rejection = validate(&mut section(value)).expect_err(field);
        assert_eq!(rejection.code, "plugin.manifest.invalid");
        assert_eq!(rejection.field.as_deref(), Some(field));
    }
}

#[test]
fn any_enabled_plugin_that_offers_the_point_meets_the_dependency() {
    let (one, other) = (offers("charts.themes", 1), offers("charts.themes", 1));
    let theme = extends("charts.themes", 1);
    assert!(all_run(&[(&one, true), (&theme, true)]));
    // The extension names one provider; another one that offers the same point
    // replaces it.
    assert!(all_run(&[(&one, false), (&other, true), (&theme, true)]));
}

#[test]
fn an_unmet_dependency_says_why() {
    let theme = extends("charts.themes", 1);
    assert_eq!(
        codes(&[(&theme, true)]),
        [vec!["plugin.dependency.missing"]]
    );
    assert_eq!(
        codes(&[(&offers("charts.themes", 1), false), (&theme, true)]),
        [vec![], vec!["plugin.dependency.disabled"]]
    );
    assert_eq!(
        codes(&[(&offers("charts.themes", 2), true), (&theme, true)]),
        [vec![], vec!["plugin.dependency.versionMismatch"]]
    );
    // Nobody asks about a plugin that is switched off.
    assert!(all_run(&[(&theme, false)]));
}

#[test]
fn a_plugin_without_its_dependency_meets_no_other_dependency() {
    let mut middle = extends("tables.sources", 1);
    middle.points = offers("charts.themes", 1).points;
    let theme = extends("charts.themes", 1);
    assert_eq!(
        codes(&[(&theme, true), (&middle, true)]),
        [
            vec!["plugin.dependency.blocked"],
            vec!["plugin.dependency.missing"]
        ]
    );
    let tables = offers("tables.sources", 1);
    assert!(all_run(&[(&theme, true), (&middle, true), (&tables, true)]));
}

#[test]
fn plugins_that_extend_each_other_run_together() {
    let mut charts = extends("tables.sources", 1);
    charts.points = offers("charts.themes", 1).points;
    let mut tables = extends("charts.themes", 1);
    tables.points = offers("tables.sources", 1).points;
    assert!(all_run(&[(&charts, true), (&tables, true)]));
    assert_eq!(
        codes(&[(&charts, true), (&tables, false)]),
        [vec!["plugin.dependency.disabled"], vec![]]
    );
}
