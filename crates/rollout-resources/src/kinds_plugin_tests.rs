//! Tests for the `plugin` definition, loaded from its file until it is a built-in kind.
//!
//! Plugins are adopted by ID, without an experience parent or a documented inventory. As for
//! assets, list and suggested-label tests do not apply: the project supplies the label.

use rbx_web::lenient::Warnings;
use rbx_web::spec::{AuthSet, ParamLocation, Spec};
use serde_json::{Value, json};

use super::*;

fn plugin() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/plugin.yml")).unwrap()
}

fn context() -> ParamContext<'static> {
    ParamContext {
        id: Some("123"),
        ..ParamContext::default()
    }
}

fn item() -> Value {
    json!({
        "id": 123,
        "name": "Terrain Painter",
        "description": "Paint terrain in Studio",
        "commentsEnabled": true,
        "versionId": 456,
        "created": "2026-01-01T00:00:00Z",
        "updated": "2026-01-02T00:00:00Z"
    })
}

fn sources(body: Value) -> Sources {
    let mut sources = Sources::new();
    sources.set_item_id("123");
    sources.insert("plugins", body);
    sources
}

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

#[test]
fn it_matches_the_pinned_spec_including_required_fields() {
    assert_eq!(validate(&plugin(), &Spec::embedded().unwrap()), []);
}

#[test]
fn it_is_adopted_by_id_without_a_parent_list_label_create_or_delete() {
    let d = plugin();
    assert_eq!(d.kind, "plugin");
    assert_eq!(d.section.as_deref(), Some("plugins"));
    assert!(!d.singleton);
    assert!(d.parent.is_none());
    assert!(d.list.is_none());
    assert!(d.label.is_none());
    assert!(d.id.is_none());
    assert!(d.order.is_none());
    assert!(d.context.is_empty());
    assert_eq!(
        d.read
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["plugins"]
    );
    assert_eq!(
        d.update
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["details"]
    );
    assert!(!reads_item(&d, None));
    assert!(!d.source_is_shared("plugins"));
    assert!(d.create.is_none());
    assert!(
        plan_create(&d, &[], &context())
            .unwrap_err()
            .contains("no `create`")
    );
    assert!(matches!(d.remove, RemoveDef::None));
    assert!(plan_remove(&d, &context()).unwrap().is_none());
}

#[test]
fn the_read_is_public_and_the_update_accepts_only_a_cookie() {
    let d = plugin();
    let spec = Spec::embedded().unwrap();
    for (op, expected) in [
        (&d.read[0].1.op, AuthSet::default()),
        (
            &d.update[0].1.op,
            AuthSet {
                cookie: true,
                ..AuthSet::default()
            },
        ),
    ] {
        let operation = spec.operation(op).unwrap();
        assert!(!operation.transports.is_empty());
        for transport in &operation.transports {
            assert_eq!(transport.auth, expected, "{op}");
        }
    }
    // Public auth comes from the spec, not an override based on an unperformed live probe.
    assert!(!d.read[0].1.anonymous);
    assert!(!d.read[0].1.optional);
}

#[test]
fn the_batch_read_sends_one_id_in_the_required_integer_array_query() {
    let d = plugin();
    let source = &d.read[0].1;
    assert_eq!(source.op, "GET develop/v1/plugins");
    assert_eq!(source.params, [("pluginIds".to_owned(), ParamValue::Id)]);
    let params = resolve_params(&source.params, &context()).unwrap();
    // form + explode:false represents a single integer as pluginIds=123, without brackets.
    assert_eq!(params.len(), 1);
    assert_eq!(params.get("pluginIds"), Some(&json!("123")));

    let spec = Spec::embedded().unwrap();
    let operation = spec.operation(&source.op).unwrap();
    for transport in &operation.transports {
        assert_eq!(transport.parameters.len(), 1);
        let parameter = &transport.parameters[0];
        assert_eq!(parameter.name, "pluginIds");
        assert_eq!(parameter.location, ParamLocation::Query);
        assert!(parameter.required);
        let raw = spec.pointer(&transport.pointer).unwrap();
        let query = spec.resolve(&raw["parameters"][0]);
        assert_eq!(query["style"], "form");
        assert_eq!(query["explode"], false);
        assert_eq!(query["schema"]["type"], "array");
        assert_eq!(query["schema"]["items"]["type"], "integer");
        assert_eq!(query["schema"]["items"]["format"], "int64");
    }
}

#[test]
fn every_property_selects_its_own_row_and_only_the_details_are_writable() {
    let d = plugin();
    let expected = [
        ("name", PropertyKind::String, false),
        ("description", PropertyKind::String, false),
        ("commentsEnabled", PropertyKind::Boolean, false),
        ("versionId", PropertyKind::Integer, true),
        ("created", PropertyKind::String, true),
        ("updated", PropertyKind::String, true),
    ];
    assert_eq!(d.properties.len(), expected.len());
    for ((name, property), (expected_name, kind, read_only)) in d.properties.iter().zip(expected) {
        assert_eq!(name, expected_name);
        assert_eq!(property.kind, kind);
        assert_eq!(property.read_only, read_only);
        assert_eq!(
            property.read,
            [ReadRef {
                source: "plugins".to_owned(),
                pointer: format!("/data/[id=$id]/{name}"),
            }]
        );
        if read_only {
            assert!(property.write.is_empty(), "{name}");
        } else {
            // No writable property needs an exemption: all three details have read bindings.
            assert_eq!(
                property.write,
                [WriteRef {
                    target: "details".to_owned(),
                    pointer: format!("/{name}"),
                }]
            );
        }
        assert!(property.write_when.is_empty());
        assert!(property.default.is_none());
        assert!(!property.omitted_when_unset);
        assert!(!property.undocumented);
        assert_eq!(property.verified, Verified::Documented);
    }
    assert!(d.property("icon").is_none());
    assert!(d.property("content").is_none());
}

#[test]
fn observe_reads_every_property_of_the_matching_id_in_either_response_order() {
    let d = plugin();
    let selected = item();
    let unrelated = json!({
        "id": 999,
        "name": "Another Plugin",
        "description": "Not the selected plugin",
        "commentsEnabled": false,
        "versionId": 888,
        "created": "2025-01-01T00:00:00Z",
        "updated": "2025-01-02T00:00:00Z"
    });
    for rows in [json!([unrelated, selected]), json!([selected, unrelated])] {
        let mut warnings = Warnings::new();
        let out = observe(
            &d,
            &sources(json!({"data": rows})),
            "plugins.terrain",
            &mut warnings,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            out,
            desired(&[
                ("name", json!("Terrain Painter")),
                ("description", json!("Paint terrain in Studio")),
                ("commentsEnabled", json!(true)),
                ("versionId", json!(456)),
                ("created", json!("2026-01-01T00:00:00Z")),
                ("updated", json!("2026-01-02T00:00:00Z")),
            ])
            .into_iter()
            .map(|(name, value)| (name, Observed::Known(value)))
            .collect::<Vec<_>>()
        );
    }
}

#[test]
fn an_empty_missing_mismatched_or_malformed_batch_is_unknown() {
    let d = plugin();
    let mut unrelated = item();
    unrelated["id"] = json!(999);
    for body in [
        json!({"data": []}),
        json!({}),
        json!({"data": [unrelated]}),
        json!({"data": item()}),
    ] {
        let mut warnings = Warnings::new();
        let out = observe(&d, &sources(body.clone()), "plugins.terrain", &mut warnings);
        assert_eq!(out.len(), d.properties.len());
        assert!(
            out.iter().all(|(_, value)| *value == Observed::Unknown),
            "{body}: {out:?}"
        );
        assert!(!warnings.is_empty(), "{body}");
    }
}

#[test]
fn a_missing_item_id_never_uses_the_first_plugin() {
    let d = plugin();
    let mut sources = Sources::new();
    sources.insert("plugins", json!({"data": [item()]}));
    let mut warnings = Warnings::new();
    let out = observe(&d, &sources, "plugins.terrain", &mut warnings);
    assert_eq!(out.len(), d.properties.len());
    assert!(out.iter().all(|(_, value)| *value == Observed::Unknown));
    assert!(!warnings.is_empty());
}

#[test]
fn a_missing_or_mistyped_field_only_makes_that_property_unknown() {
    let d = plugin();
    for (field, _) in &d.properties {
        for mistyped in [false, true] {
            let mut row = item();
            if mistyped {
                row[field] = json!({"unexpected": true});
            } else {
                row.as_object_mut().unwrap().remove(field);
            }
            let mut warnings = Warnings::new();
            let out = observe(
                &d,
                &sources(json!({"data": [row]})),
                "plugins.terrain",
                &mut warnings,
            );
            for (name, value) in out {
                if &name == field {
                    assert_eq!(value, Observed::Unknown, "{field}");
                } else {
                    assert_eq!(
                        value,
                        Observed::Known(item()[&name].clone()),
                        "{field}: {name}"
                    );
                }
            }
            assert!(!warnings.is_empty(), "{field}");
        }
    }
}

#[test]
fn each_detail_update_sends_only_the_changed_field_and_the_id_in_the_path() {
    let d = plugin();
    let spec = Spec::embedded().unwrap();
    let operation = spec.operation(&d.update[0].1.op).unwrap();
    for transport in &operation.transports {
        assert_eq!(transport.parameters.len(), 1);
        let parameter = &transport.parameters[0];
        assert_eq!(parameter.name, "pluginId");
        assert_eq!(parameter.location, ParamLocation::Path);
        assert!(parameter.required);
        let raw = spec.pointer(&transport.pointer).unwrap();
        let parameter = spec.resolve(&raw["parameters"][0]);
        assert_eq!(parameter["schema"]["type"], "integer");
        assert_eq!(parameter["schema"]["format"], "int64");
    }
    for (name, value) in [
        ("name", json!("Terrain Painter Pro")),
        ("description", json!("")),
        ("commentsEnabled", json!(false)),
        ("commentsEnabled", json!(true)),
    ] {
        let (calls, left) =
            plan_update(&d, &desired(&[(name, value.clone())]), &context()).unwrap();
        assert!(left.is_empty());
        assert_eq!(calls.len(), 1);
        let call = &calls[0];
        assert_eq!(call.target, "details");
        assert_eq!(call.op, "PATCH develop/v1/plugins/{pluginId}");
        assert_eq!(call.params.len(), 1);
        assert_eq!(call.params.get("pluginId"), Some(&json!("123")));
        assert_eq!(call.body, WriteBody::Json(json!({(name): value})));
        assert_eq!(call.properties, [name]);
        assert!(!call.costs_robux);
        assert!(call.wait.is_none());
        assert!(call.id_pointer.is_none());
        assert!(call.identity_pointer.is_none());
    }
}

#[test]
fn all_details_share_one_patch_without_content_or_metadata() {
    let values = desired(&[
        ("name", json!("Terrain Painter Pro")),
        ("description", json!("Terrain tools for Studio")),
        ("commentsEnabled", json!(false)),
    ]);
    let (calls, left) = plan_update(&plugin(), &values, &context()).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].properties,
        ["name", "description", "commentsEnabled"]
    );
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({
            "name": "Terrain Painter Pro",
            "description": "Terrain tools for Studio",
            "commentsEnabled": false
        }))
    );
}
