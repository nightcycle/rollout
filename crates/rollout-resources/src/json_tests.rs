use rbx_web::lenient::Warnings;
use rbx_web::spec::{Spec, request_fields, response_fields};
use serde_json::{Value, json};

use super::*;
use crate::desired::{canonical_number, value_eq};

const EVENT: &str = r#"
kind: event
section: events
label:
  from: main:/title
list:
  op: GET apis/virtual-events/v3/universes/{universeId}/game-events
  params: { universeId: $experience.id }
  items: /gameEvents
  id: /id
read:
  main:
    op: GET apis/virtual-events/v3/game-events/{eventId}
    params: { eventId: $id }
create:
  op: POST apis/virtual-events/v3/universes/{universeId}/game-events
  params: { universeId: $experience.id }
  body: json
  id: /id
update:
  main:
    op: PATCH apis/virtual-events/v3/game-events/{eventId}
    params: { eventId: $id }
    body: json
properties:
  categories:
    type: json
    read: main:/categories
    write: [create:/categories, main:/categories]
  title:
    type: string
    read: main:/title
    write: [create:/title, main:/title]
"#;

fn event() -> Definition {
    Definition::from_yaml_str(EVENT).unwrap()
}

fn property(extra: &str) -> PropertyDef {
    let text = format!(
        "kind: event\nsingleton: true\nread:\n  main: {{ op: GET x/ID }}\nproperties:\n  categories:\n    type: json\n    read: main:/categories\n{extra}"
    );
    Definition::from_yaml_str(&text)
        .unwrap()
        .properties
        .remove(0)
        .1
}

fn observed(property: &PropertyDef, body: Value) -> (Observed, Warnings) {
    let mut sources = Sources::new();
    sources.insert("main", body);
    let mut warnings = Warnings::new();
    let value = observe_property("categories", property, &sources, "event", &mut warnings);
    (value, warnings)
}

#[test]
fn json_parses_with_any_default_and_no_extra_keys() {
    for (yaml, expected) in [
        (
            "[{category: a, rank: 1.0}]",
            json!([{"category": "a", "rank": 1}]),
        ),
        ("{nested: {rank: 2.0}}", json!({"nested": {"rank": 2}})),
        ("hello", json!("hello")),
        ("true", json!(true)),
        ("1.0", json!(1)),
        ("null", Value::Null),
    ] {
        let property = property(&format!("    default: {yaml}\n"));
        assert_eq!(property.kind, PropertyKind::Json);
        assert_eq!(property.default, Some(expected));
        assert_eq!(property.grade(), Grade::Full);
    }
    for extra in [
        "values: []",
        "members: {}",
        "extension: png",
        "import: []",
        "typo: true",
    ] {
        let text = EVENT.replace("type: json", &format!("type: json\n    {extra}"));
        let error = Definition::from_yaml_str(&text).unwrap_err();
        let key = extra.split(':').next().unwrap();
        assert!(matches!(error, DefinitionError::Invalid { location, .. }
            if location == format!("properties.categories.{key}")));
    }
}

#[test]
fn json_desired_accepts_whole_values_without_translating_contents() {
    let property = property("");
    for value in [
        json!([{"category": "ContentUpdate", "rank": 1}, {"enabled": false}]),
        json!({"z": [null, true], "a": {"wireName": "Keep This"}}),
        json!("42"),
        json!(true),
        json!(7),
        json!([]),
        json!({}),
    ] {
        let normalized = normalize_desired("categories", &property, &value).unwrap();
        assert_eq!(normalized.to_string(), value.to_string());
    }
}

#[test]
fn json_desired_canonicalizes_numbers_at_every_depth() {
    let value = json!({"z": [1.0, {"inner": [2.0, -3.0, 0.25, null]}], "a": -0.0});
    let normalized = normalize_desired("categories", &property(""), &value).unwrap();
    assert_eq!(
        normalized.to_string(),
        r#"{"z":[1,{"inner":[2,-3,0.25,null]}],"a":0}"#
    );
    for number in [1.0, -1.0, 0.25, 9.0e15, 1.0e20] {
        assert_eq!(
            normalize_desired("categories", &property(""), &json!(number)).unwrap(),
            canonical_number(number).unwrap()
        );
    }
}

#[test]
fn json_desired_rejects_top_level_null_but_preserves_existing_null_behavior() {
    let mut property = property("");
    assert_eq!(
        normalize_desired("categories", &property, &Value::Null),
        Err("expected a non-null JSON value; found null".to_owned())
    );
    property.kind = PropertyKind::String;
    assert_eq!(
        normalize_desired("title", &property, &Value::Null),
        Ok(Value::Null)
    );
}

#[test]
fn whole_value_equality_ignores_map_order_and_compares_nested_numbers() {
    for (left, right) in [
        (json!({"a": 1, "b": 2}), json!({"b": 2, "a": 1})),
        (json!(1), json!(1.0)),
        (json!([1]), json!([1.0])),
        (json!({"a": 1}), json!({"a": 1.0})),
        (json!([]), json!([])),
        (json!({}), json!({})),
        (json!(null), json!(null)),
        (json!(false), json!(false)),
        (json!("exact"), json!("exact")),
        (
            json!({"outer": [{"z": {"number": 1, "nil": null}, "a": [2, 3]}]}),
            json!({"outer": [{"a": [2.0, 3.0], "z": {"nil": null, "number": 1.0}}]}),
        ),
    ] {
        assert!(value_eq(&left, &right), "{left} != {right}");
        assert!(value_eq(&right, &left), "{right} != {left}");
    }
}

#[test]
fn whole_value_equality_detects_order_keys_types_and_nested_changes() {
    for (left, right) in [
        (json!([1, 2]), json!([2, 1])),
        (json!([1]), json!([1, 2])),
        (json!({"a": 1, "b": 2}), json!({"a": 1})),
        (json!({"a": 1}), json!({"a": 1, "b": 2})),
        (json!({"a": null}), json!({})),
        (json!([]), json!({})),
        (json!(1), json!("1")),
        (json!(true), json!(1)),
        (json!(true), json!(false)),
        (json!("exact"), json!("Exact")),
        (json!(null), json!(false)),
        (json!({"a": [{"b": [1, 2]}]}), json!({"a": [{"b": [1, 3]}]})),
    ] {
        assert!(!value_eq(&left, &right), "{left} == {right}");
        assert!(!value_eq(&right, &left), "{right} == {left}");
    }
}

#[test]
fn json_observes_whole_values_and_canonical_numbers_without_warnings() {
    for (value, expected) in [
        (
            json!([{"category": "a", "rank": 1.0}]),
            json!([{"category": "a", "rank": 1}]),
        ),
        (
            json!({"a": [{"rank": 2.0, "nil": null}]}),
            json!({"a": [{"rank": 2, "nil": null}]}),
        ),
        (json!("true"), json!("true")),
        (json!(false), json!(false)),
        (json!(1.0), json!(1)),
        (json!([]), json!([])),
        (json!({}), json!({})),
    ] {
        let (observed, warnings) = observed(&property(""), json!({"categories": value}));
        assert_eq!(observed, Observed::Known(expected));
        assert!(warnings.is_empty());
    }
}

#[test]
fn json_null_is_absent_or_the_default() {
    for (extra, expected) in [
        ("", Observed::Absent),
        ("    default: []\n", Observed::Known(json!([]))),
        (
            "    default: {rank: 1.0}\n",
            Observed::Known(json!({"rank": 1})),
        ),
        ("    default: null\n", Observed::Known(Value::Null)),
    ] {
        let (value, warnings) = observed(&property(extra), json!({"categories": null}));
        assert_eq!(value, expected);
        assert!(warnings.is_empty());
    }
}

#[test]
fn json_missing_is_unknown_unless_explicitly_omitted_when_unset() {
    // These deliberately omit the field to exercise the missing-field rule.
    let (value, warnings) = observed(&property("    default: []\n"), json!({}));
    assert_eq!(value, Observed::Unknown);
    let warnings: Vec<_> = warnings.iter().collect();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].pointer, "/categories");
    assert_eq!(warnings[0].found, "no such field");

    for (extra, expected) in [
        ("", Observed::Absent),
        ("    default: []\n", Observed::Known(json!([]))),
    ] {
        let property = property(&format!("    omitted-when-unset: true\n{extra}"));
        let (value, warnings) = observed(&property, json!({}));
        assert_eq!(value, expected);
        assert!(warnings.is_empty());
    }
}

#[test]
fn json_null_parent_and_failed_source_follow_existing_observation_rules() {
    let mut property = property("");
    property.read[0].pointer = "/event/categories".to_owned();
    let (value, warnings) = observed(&property, json!({"event": null}));
    assert_eq!(value, Observed::Absent);
    assert!(warnings.is_empty());
    let mut sources = Sources::new();
    sources.insert_failure("main", "read failed");
    let mut warnings = Warnings::new();
    assert_eq!(
        observe_property("categories", &property, &sources, "event", &mut warnings),
        Observed::Unknown
    );
    assert_eq!(warnings.iter().count(), 1);
}

#[test]
fn json_compare_returns_whole_changes_and_uses_structural_defaults() {
    let property = property("");
    let desired = json!([{"category": "a", "rank": 1}]);
    assert_eq!(
        compare(
            &property,
            &desired,
            &Observed::Known(json!([{"rank": 1.0, "category": "a"}]))
        ),
        Difference::Same
    );
    let live = json!([{"category": "b", "rank": 1}]);
    assert_eq!(
        compare(&property, &desired, &Observed::Known(live.clone())),
        Difference::Changed {
            from: Some(live),
            to: desired
        }
    );
    assert_eq!(
        compare(&property, &json!([]), &Observed::Absent),
        Difference::Changed {
            from: None,
            to: json!([])
        }
    );
    assert_eq!(
        compare(&property, &json!([]), &Observed::Unknown),
        Difference::Unknown
    );
    let mut property = property;
    property.default = Some(json!({"a": [1], "b": null}));
    assert_eq!(
        compare(
            &property,
            &json!({"b": null, "a": [1.0]}),
            &Observed::Absent
        ),
        Difference::Same
    );
}

#[test]
fn json_create_and_update_set_the_whole_value_alongside_a_scalar() {
    let context = ParamContext {
        id: Some("7"),
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    };
    for pointer in ["/categories", "/event/details/categories"] {
        let mut definition = event();
        for (_, property) in &mut definition.properties {
            if property.kind == PropertyKind::Json {
                for write in &mut property.write {
                    write.pointer = pointer.to_owned();
                }
            }
        }
        // The event API has no mask. Exercise generic mask construction independently of
        // the embedded-spec contract fixture, without claiming the event API accepts one.
        definition.create.as_mut().unwrap().mask = Some("updateMask".to_owned());
        definition.update[0].1.mask = Some("updateMask".to_owned());
        for value in [
            json!([{"category": "a", "rank": 1}]),
            json!({"filters": [true, null]}),
            json!("scalar"),
            json!([]),
        ] {
            let desired = vec![
                ("categories".to_owned(), value.clone()),
                ("title".to_owned(), json!("Launch")),
            ];
            assert_eq!(
                wire_value(definition.property("categories").unwrap(), &value),
                value
            );
            let (create, left) = plan_create(&definition, &desired, &context).unwrap();
            assert!(left.is_empty());
            let (updates, left) = plan_update(&definition, &desired, &context).unwrap();
            assert!(left.is_empty());
            assert_eq!(updates.len(), 1);
            for call in [&create, &updates[0]] {
                let WriteBody::Json(body) = &call.body else {
                    panic!("not json")
                };
                let expected = if pointer == "/categories" {
                    json!({"categories": value, "title": "Launch"})
                } else {
                    json!({"event": {"details": {"categories": value}}, "title": "Launch"})
                };
                assert_eq!(body, &expected);
                assert_eq!(
                    call.params["updateMask"],
                    if pointer == "/categories" {
                        "categories,title"
                    } else {
                        "event,title"
                    }
                );
                assert_eq!(call.properties, ["categories", "title"]);
            }
        }
    }
}

#[test]
fn json_contract_accepts_event_categories_in_the_embedded_spec() {
    let spec = Spec::embedded().unwrap();
    let definition = event();
    let read = spec.operation(&definition.read[0].1.op).unwrap();
    assert_eq!(
        response_fields(&spec, &read.transports[0])
            .get("/categories")
            .map(String::as_str),
        Some("array")
    );
    for target in [definition.create.as_ref().unwrap(), &definition.update[0].1] {
        let op = spec.operation(&target.op).unwrap();
        assert_eq!(
            request_fields(&spec, &op.transports[0])
                .get("/categories")
                .map(String::as_str),
            Some("array")
        );
    }
    assert_eq!(validate(&definition, &spec), []);
}

#[test]
fn json_contract_checks_pointers_without_restricting_schema_types() {
    let spec = Spec::embedded().unwrap();
    for pointer in ["/categories", "/title", "/placeId"] {
        let definition =
            Definition::from_yaml_str(&EVENT.replace(":/categories", &format!(":{pointer}")))
                .unwrap();
        // Avoid making the JSON property's read the label source when testing a string field.
        let mut definition = definition;
        definition.label = None;
        assert_eq!(validate(&definition, &spec), [], "{pointer}");
    }
    let definition =
        Definition::from_yaml_str(&EVENT.replace(":/categories", ":/doesNotExist")).unwrap();
    let problems = validate(&definition, &spec);
    let pairs: Vec<_> = problems
        .iter()
        .map(|p| (p.kind.as_str(), p.location.as_str()))
        .collect();
    assert_eq!(
        pairs,
        [
            ("unknown-write-pointer", "properties.categories.write[0]"),
            ("unknown-write-pointer", "properties.categories.write[1]"),
            ("unknown-pointer", "properties.categories.read"),
        ]
    );
}

#[test]
fn json_contract_rejects_every_non_json_body_at_the_write() {
    let spec = Spec::embedded().unwrap();
    for body in [BodyKind::Multipart, BodyKind::Raw, BodyKind::None] {
        for create in [true, false] {
            let mut definition = event();
            definition
                .properties
                .retain(|(name, _)| name == "categories");
            let target = if create {
                definition.create.as_mut().unwrap()
            } else {
                &mut definition.update[0].1
            };
            target.body = body;
            let problems = validate(&definition, &spec);
            assert_eq!(problems.len(), 1, "{body:?}: {problems:?}");
            assert_eq!(problems[0].kind, "bad-write");
            assert_eq!(
                problems[0].location,
                if create {
                    "properties.categories.write[0]"
                } else {
                    "properties.categories.write[1]"
                }
            );
        }
    }
}

#[test]
fn json_contract_rejects_write_when_at_the_property() {
    let spec = Spec::embedded().unwrap();
    let text = EVENT.replace(
        "write: [create:/categories, main:/categories]",
        "write-when: { true: main }",
    );
    let mut definition = Definition::from_yaml_str(&text).unwrap();
    definition.update[0].1.body = BodyKind::None;
    definition
        .properties
        .retain(|(name, _)| name == "categories");
    let problems = validate(&definition, &spec);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].kind, "bad-write");
    assert_eq!(problems[0].location, "properties.categories");
}

#[test]
fn json_contract_rejects_a_label_from_any_read_alternative() {
    let spec = Spec::embedded().unwrap();
    for read in ["main:/categories", "[main:/categories, main:/title]"] {
        let text = EVENT.replace("read: main:/categories", &format!("read: {read}"));
        let text = if read.starts_with('[') {
            text
        } else {
            text.replace("from: main:/title", "from: main:/categories")
        };
        let problems = validate(&Definition::from_yaml_str(&text).unwrap(), &spec);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(problems[0].kind, "bad-label");
        assert_eq!(problems[0].location, "label.from");
    }
}

#[test]
fn json_observed_values_round_trip_through_project_yaml_for_import() {
    // Import handles non-file Known values without translation. This crate's boundary is
    // observation: prove its output can be written as project YAML and normalized back.
    let property = property("    default: []\n");
    let value = json!([{"category": "contentUpdate", "rank": 1.0, "extra": {"nil": null, "list": [true, "a"]}}]);
    let (live, warnings) = observed(&property, json!({"categories": value}));
    assert!(warnings.is_empty());
    let Observed::Known(known) = &live else {
        panic!("not known")
    };
    assert_ne!(
        compare(&property, property.default.as_ref().unwrap(), &live),
        Difference::Same
    );
    let project = json!({"events": {"launch": {"categories": known}}});
    let yaml = serde_yaml_ng::to_string(&project).unwrap();
    let restored: Value = serde_yaml_ng::from_str(&yaml).unwrap();
    let desired = normalize_desired(
        "categories",
        &property,
        &restored["events"]["launch"]["categories"],
    )
    .unwrap();
    assert_eq!(compare(&property, &desired, &live), Difference::Same);
    assert_eq!(
        desired,
        json!([{"category": "contentUpdate", "rank": 1, "extra": {"nil": null, "list": [true, "a"]}}])
    );
}
