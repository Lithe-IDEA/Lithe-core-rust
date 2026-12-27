//! Tests for generator option sources, version selection and dependent choices.

use crate::manifest::{validate_declarations, ProjectGeneratorDeclaration};
use serde_json::{json, Value};

fn generator() -> Value {
    json!({
        "id":"demo", "displayName":"Demo", "section":"generator",
        "fields":[
            {"id":"address", "type":"text","title":"Server","default":"https://example.org/dev"},
            {"id":"version","type":"text","title":"Release","optional":true,"pattern":"[0-9]+"},
            {"id":"features","type":"multiSelect","title":"Features","options":[{"value":"basic","title":"Basic","group":"Utilities"}]}
        ],
        "optionSource":{"urlField":"address","accept":"application/vnd.example+json","function":"demo.options","selector":"version","items":"features"},
        "steps":[{"kind":"archive","url":"${field.address}/project.zip","query":[
            {"name":"version", "value":"${field.version}"},{"name":"features","value":"${field.features}"}
        ]}]
    })
}

#[test]
fn catalog_source_is_bound_to_the_archive_and_a_specific_pair_of_inputs() {
    let parse = |raw| serde_json::from_value::<ProjectGeneratorDeclaration>(raw).unwrap();
    validate_declarations(&[parse(generator())]).unwrap();
    for (key, value) in [
        ("selector", "address"),
        ("items", "missing"),
        ("urlField", "version"),
        ("accept", "text/html\r\nX: injected"),
        ("function", "bad handler"),
    ] {
        let mut raw = generator();
        raw["optionSource"][key] = json!(value);
        assert!(validate_declarations(&[parse(raw)]).is_err(), "{key}");
    }
    for url in [
        "https://another.example/starter",
        "${field.address}.invalid/project.zip",
    ] {
        let mut raw = generator();
        raw["steps"][0]["url"] = json!(url);
        assert!(validate_declarations(&[parse(raw)]).is_err(), "{url}");
    }
}

use crate::{choices, form::FormInput, plan};
use std::path::Path;

fn snapshot() -> Value {
    json!({
        "projectName":"Demo",
        "choices":{"url":"https://example.org/dev/","catalog":{
            "default":"2",
            "selectors":[{"value":"1","title":"Previous"},{"value":"2","title":"Current"}],
            "items":[{"value":"common","title":"Shared","group":"General","description":"Both versions"},
                     {"value":"legacy","title":"Legacy","group":"General"}],
            "availableFor":{"legacy":["1"]}
        }}
    })
}

fn input(raw: Value) -> FormInput {
    serde_json::from_value(raw).unwrap()
}

#[test]
fn version_change_filters_prior_choices_and_refuses_stale_generation() {
    let declaration = serde_json::from_value(generator()).unwrap();
    let fallback = choices::evaluate(&declaration, &input(json!({"projectName":"demo"}))).unwrap();
    assert_eq!(fallback["optionURL"], "https://example.org/dev/");
    assert!(fallback.get("choiceLists").is_none());

    let mut raw = snapshot();
    let current = choices::evaluate(&declaration, &input(raw.clone())).unwrap();
    assert_eq!(current["fields"][1]["value"], "2");
    assert_eq!(
        current["choiceLists"]["features"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        current["choiceLists"]["features"][0]["description"],
        "Both versions"
    );
    raw["values"] = json!({"features":["legacy","common"]});
    let stale = input(raw.clone());
    let current = choices::evaluate(&declaration, &stale).unwrap();
    assert_eq!(current["valid"], false);
    assert_eq!(current["fields"][2]["value"], json!(["common"]));
    assert!(plan::plan(
        &choices::resolve(&declaration, &stale).unwrap(),
        Path::new("."),
        &stale
    )
    .is_err());

    raw["values"]["version"] = json!("1");
    let previous = input(raw);
    let form = choices::evaluate(&declaration, &previous).unwrap();
    assert_eq!(form["valid"], true);
    assert_eq!(form["choiceLists"]["features"].as_array().unwrap().len(), 2);
    let plan = plan::plan(
        &choices::resolve(&declaration, &previous).unwrap(),
        Path::new("."),
        &previous,
    )
    .unwrap();
    assert_eq!(
        plan["steps"][0]["url"],
        "https://example.org/dev/project.zip?version=1&features=common%2Clegacy"
    );
}

#[test]
fn no_dynamic_options_from_another_service_or_unchecked_payloads() {
    let declaration = serde_json::from_value(generator()).unwrap();
    let mut moved = snapshot();
    moved["edited"] = json!(["address"]);
    moved["values"] = json!({"address":"https://mirror.example"});
    assert!(choices::resolve(&declaration, &input(moved)).is_err());
    for (pointer, bad) in [
        ("/choices/catalog/default", json!("0")),
        ("/choices/catalog/selectors/0/value", json!("abc")),
        ("/choices/catalog/items/0/value", json!("a,b")),
        ("/choices/catalog/items/0/value", json!("legacy")),
        ("/choices/catalog/items/0/description", json!("a\nb")),
        (
            "/choices/catalog/availableFor/legacy",
            json!(["1", "2", "3"]),
        ),
        ("/choices/catalog/availableFor/legacy", json!(["1", "1"])),
        (
            "/choices/catalog/items",
            Value::Array(
                (0..513)
                    .map(|i| json!({"value":format!("opt{i}"),"title":"Name"}))
                    .collect(),
            ),
        ),
    ] {
        let mut raw = snapshot();
        *raw.pointer_mut(pointer).unwrap() = bad;
        assert!(
            choices::resolve(&declaration, &input(raw)).is_err(),
            "{pointer}"
        );
    }
    let mut raw = snapshot();
    raw["choices"]["catalog"]["items"][0]["launch"] = json!("run");
    assert!(serde_json::from_value::<FormInput>(raw).is_err());
    let mut raw = generator();
    raw.as_object_mut().unwrap().remove("optionSource");
    assert!(choices::resolve(&serde_json::from_value(raw).unwrap(), &input(snapshot())).is_err());
}

#[test]
fn generator_text_cannot_rewrite_values_or_invent_fields() {
    let declaration: ProjectGeneratorDeclaration = serde_json::from_value(generator()).unwrap();
    let raw = json!({"projectGenerators":{"demo":{
        "displayName":"示例", "fields":{"version":{"title":"版本","placeholder":"推荐版本"},
            "features":{"title":"功能","options":{"basic":{"title":"基础","group":"工具"}}}}
    }}});
    let localized =
        crate::localization::decode(&raw.to_string(), std::slice::from_ref(&declaration)).unwrap();
    let entry = &localized[0];
    assert_eq!(entry.display_name, "示例");
    assert_eq!(entry.fields[1].title, "版本");
    assert_eq!(entry.fields[2].options[0].title, "基础");
    assert_eq!(entry.fields[2].options[0].value, "basic");
    assert_eq!(declaration.fields[2].options[0].title, "Basic");
    for bad in [
        json!({"fields":{"unknown":{"title":"Title"}}}),
        json!({"fields":{"features":{"options":{"missing":{"title":"Title"}}}}}),
        json!({"fields":{"version":{"default":"1"}}}),
        json!({"fields":{"version":{"title":null}}}),
        json!({"fields":{"version":{"title":" "}}}),
        json!({"optionSource":{"function":"other"}}),
    ] {
        let file = json!({"projectGenerators":{"demo":bad}});
        assert!(
            crate::localization::decode(&file.to_string(), std::slice::from_ref(&declaration))
                .is_err(),
            "{bad}"
        );
    }
}
