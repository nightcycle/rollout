//! Tests for `add-only` ("A list that can only be added to" in `docs/13`): a `json` property whose
//! value is a list that Roblox only grows. What loading accepts, the comparison ("the live list
//! contains every element the project lists"), and what is left to say about what the project
//! does not list.

use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

/// A kind with no create: the list, a read, and an update that appends.
const LISTED: &str = r#"
kind: listed
section: listeds
parent: experience
label:
  from: item:/name
list:
  op: GET apis/ads-management/v1/campaigns
  params: { targetUniverseIds: $experience.id }
  items: /campaigns
  id: /id
read:
  main:
    op: GET apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
update:
  main:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
properties:
  name:
    type: string
    read: main:/name
    write: main:/name
  creativeAssetIds:
    type: json
    add-only: true
    read: main:/creativeAssetIds
    write: main:/creativeAssetIds
"#;

fn listed() -> Definition {
    Definition::from_yaml_str(LISTED).unwrap()
}

fn with(from: &str, to: &str) -> String {
    assert!(LISTED.contains(from), "`{from}` is not in the definition");
    LISTED.replacen(from, to, 1)
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn contract(text: &str) -> Vec<(String, String)> {
    validate(
        &Definition::from_yaml_str(text).unwrap(),
        &Spec::embedded().unwrap(),
    )
    .into_iter()
    .map(|p| (p.kind, p.location))
    .collect()
}

fn pair(kind: &str, location: &str) -> (String, String) {
    (kind.to_owned(), location.to_owned())
}

fn ids() -> PropertyDef {
    listed().property("creativeAssetIds").unwrap().clone()
}

fn known(value: Value) -> Observed {
    Observed::Known(value)
}

// ------------------------------------------------------------------ loading

#[test]
fn add_only_parses_on_a_json_property_and_is_off_by_default() {
    let def = listed();
    assert!(def.property("creativeAssetIds").unwrap().add_only);
    assert!(!def.property("name").unwrap().add_only);
    assert_eq!(contract(LISTED), []);
}

#[test]
fn add_only_is_only_for_a_json_property() {
    let (location, message) = parse_err(&with(
        "    type: string\n    read: main:/name\n    write: main:/name\n",
        "    type: string\n    add-only: true\n    read: main:/name\n    write: main:/name\n",
    ));
    assert_eq!(location, "properties.name.add-only");
    assert_eq!(message, "`add-only` is only allowed on a `json` property");
}

#[test]
fn add_only_is_about_a_write() {
    let (location, message) = parse_err(&with(
        "    add-only: true\n    read: main:/creativeAssetIds\n    write: main:/creativeAssetIds\n",
        "    add-only: true\n    read: main:/creativeAssetIds\n",
    ));
    assert_eq!(location, "properties.creativeAssetIds.add-only");
    assert_eq!(
        message,
        "`add-only` is about a write, and this property has none"
    );
}

#[test]
fn an_add_only_list_has_no_default_because_a_list_that_is_absent_reads_as_empty() {
    let (location, message) = parse_err(&with(
        "    add-only: true\n",
        "    add-only: true\n    default: []\n",
    ));
    assert_eq!(location, "properties.creativeAssetIds.default");
    assert_eq!(
        message,
        "an add-only list has no default: a list Roblox leaves out reads as empty"
    );
}

#[test]
fn add_only_takes_true_or_false() {
    let (location, message) = parse_err(&with("    add-only: true\n", "    add-only: 3\n"));
    assert_eq!(location, "properties.creativeAssetIds.add-only");
    assert!(message.starts_with("expected true or false"), "{message}");
    // `false` is the same as leaving it out.
    let def =
        Definition::from_yaml_str(&with("    add-only: true\n", "    add-only: false\n")).unwrap();
    assert!(!def.property("creativeAssetIds").unwrap().add_only);
}

#[test]
fn the_project_gives_a_list() {
    let property = ids();
    for value in [json!(["111"]), json!([]), json!([{"id": 1}])] {
        assert_eq!(
            normalize_desired("creativeAssetIds", &property, &value),
            Ok(value.clone())
        );
    }
    for value in [json!("111"), json!({"a": 1}), json!(7), json!(true)] {
        let message = normalize_desired("creativeAssetIds", &property, &value).unwrap_err();
        assert!(
            message.starts_with("expected a list, which Roblox can only add to;"),
            "{message}"
        );
    }
    // A json property that is not add-only still takes any value.
    let plain = Definition::from_yaml_str(&with("    add-only: true\n", ""))
        .unwrap()
        .property("creativeAssetIds")
        .unwrap()
        .clone();
    assert_eq!(
        normalize_desired("creativeAssetIds", &plain, &json!("111")),
        Ok(json!("111"))
    );
}

// ----------------------------------------------------------------- comparing

#[test]
fn a_live_list_that_contains_every_element_is_the_same_whatever_else_it_holds() {
    let property = ids();
    for (desired, live) in [
        (json!(["a"]), json!(["a"])),
        (json!(["a", "b"]), json!(["b", "a"])),
        (json!(["a"]), json!(["x", "a", "y"])),
        (json!([]), json!(["a"])),
        (json!([]), json!([])),
        (json!([1, 2]), json!([2.0, 1.0])),
        (json!([{"b": 1, "a": 2}]), json!([{"a": 2, "b": 1}])),
        (json!(["a", "a"]), json!(["a"])),
    ] {
        assert_eq!(
            compare(&property, &desired, &known(live.clone())),
            Difference::Same,
            "{desired} in {live}"
        );
    }
}

#[test]
fn a_list_that_lacks_elements_changes_by_the_ones_it_lacks_in_the_projects_order() {
    let property = ids();
    assert_eq!(
        compare(&property, &json!(["a", "b", "c"]), &known(json!(["b"]))),
        Difference::Changed {
            from: Some(json!(["b"])),
            to: json!(["a", "c"]),
        }
    );
    // Each missing element once, however often the project lists it.
    assert_eq!(
        compare(&property, &json!(["a", "a", "b"]), &known(json!(["b"]))),
        Difference::Changed {
            from: Some(json!(["b"])),
            to: json!(["a"]),
        }
    );
    // An element is the same when its value is.
    assert_eq!(
        compare(
            &property,
            &json!([{"id": 1.0}, {"id": 2}]),
            &known(json!([{"id": 1}]))
        ),
        Difference::Changed {
            from: Some(json!([{"id": 1}])),
            to: json!([{"id": 2}]),
        }
    );
}

#[test]
fn a_list_roblox_leaves_out_reads_as_empty_and_one_it_cannot_read_is_unknown() {
    let property = ids();
    assert_eq!(
        compare(&property, &json!(["a"]), &Observed::Absent),
        Difference::Changed {
            from: None,
            to: json!(["a"]),
        }
    );
    assert_eq!(
        compare(&property, &json!(["a"]), &known(Value::Null)),
        Difference::Changed {
            from: None,
            to: json!(["a"]),
        }
    );
    assert_eq!(
        compare(&property, &json!([]), &Observed::Absent),
        Difference::Same
    );
    assert_eq!(
        compare(&property, &json!(["a"]), &Observed::Unknown),
        Difference::Unknown
    );
    // Roblox answered something that is not a list: that is not a list that lacks an element.
    assert_eq!(
        compare(&property, &json!(["a"]), &known(json!("a"))),
        Difference::Unknown
    );
}

#[test]
fn what_roblox_has_that_the_project_does_not_list_is_counted() {
    let desired = json!(["a"]);
    assert_eq!(add_only_extra(&desired, &known(json!(["a", "b", "c"]))), 2);
    assert_eq!(add_only_extra(&desired, &known(json!(["a"]))), 0);
    assert_eq!(add_only_extra(&desired, &known(json!(["b", "b"]))), 2);
    assert_eq!(add_only_extra(&json!([]), &known(json!(["a", "b"]))), 2);
    assert_eq!(add_only_extra(&desired, &Observed::Absent), 0);
    assert_eq!(add_only_extra(&desired, &Observed::Unknown), 0);
    assert_eq!(add_only_extra(&desired, &known(json!("a"))), 0);
}

#[test]
fn a_property_that_is_not_add_only_compares_a_list_whole_as_before() {
    let plain = Definition::from_yaml_str(&with("    add-only: true\n", ""))
        .unwrap()
        .property("creativeAssetIds")
        .unwrap()
        .clone();
    assert_eq!(
        compare(&plain, &json!(["a"]), &known(json!(["a", "b"]))),
        Difference::Changed {
            from: Some(json!(["a", "b"])),
            to: json!(["a"]),
        }
    );
}

// ------------------------------------------------------------------ contract

#[test]
fn an_add_only_property_reads_and_writes_a_list_where_the_spec_says() {
    assert_eq!(
        contract(&with(
            "    add-only: true\n    read: main:/creativeAssetIds\n    write: main:/creativeAssetIds\n",
            "    add-only: true\n    read: main:/name\n    write: main:/name\n"
        )),
        [
            pair("bad-read", "properties.creativeAssetIds.read"),
            pair("bad-write", "properties.creativeAssetIds.write")
        ]
    );
}
