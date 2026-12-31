//! Tests for a list of text ("A list of text" in `docs/13`): the `text-elements` key of a `json`
//! property, what the project may write in such a list, how Roblox's answer is read, and what the
//! contract checks against the spec.
//!
//! The definitions are written inline over the pinned spec's advertising operations: they stand
//! in for any kind with a list of IDs that Roblox types as text, and YAML would read as numbers.

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const LISTS: &str = r#"
kind: lists
section: lists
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
  ids:
    type: json
    text-elements: true
    read: main:/creativeAssetIds
    write: main:/creativeAssetIds
"#;

fn lists() -> Definition {
    Definition::from_yaml_str(LISTS).unwrap()
}

fn with(from: &str, to: &str) -> String {
    assert!(LISTS.contains(from), "`{from}` is not in the definition");
    LISTS.replacen(from, to, 1)
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn ids(definition: &Definition) -> &PropertyDef {
    definition.property("ids").unwrap()
}

#[test]
fn the_definition_is_valid_against_the_pinned_spec() {
    let problems = validate(&lists(), &Spec::embedded().unwrap());
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn text_elements_parses_on_a_json_property_and_defaults_to_false() {
    let definition = lists();
    assert!(ids(&definition).text_elements);
    assert!(!definition.property("name").unwrap().text_elements);
    let plain = Definition::from_yaml_str(&with("    text-elements: true\n", "")).unwrap();
    assert!(!ids(&plain).text_elements);
    let said_no =
        Definition::from_yaml_str(&with("text-elements: true", "text-elements: false")).unwrap();
    assert!(!ids(&said_no).text_elements);
}

#[test]
fn text_elements_is_a_key_of_a_json_property_and_nothing_else() {
    let (location, message) = parse_err(&with(
        "    write: main:/name\n",
        "    write: main:/name\n    text-elements: true\n",
    ));
    assert_eq!(location, "properties.name.text-elements");
    assert_eq!(
        message,
        "`text-elements` is only allowed on a `json` property"
    );
    let (location, message) = parse_err(&with("text-elements: true", "text-elements: please"));
    assert_eq!(location, "properties.ids.text-elements");
    assert!(message.starts_with("expected true or false"), "{message}");
}

#[test]
fn a_whole_number_in_the_list_is_its_decimal_text_and_anything_else_is_refused() {
    let definition = lists();
    let normalize = |value: Value| normalize_desired("ids", ids(&definition), &value);
    assert_eq!(normalize(json!([111])), Ok(json!(["111"])));
    assert_eq!(normalize(json!(["111"])), Ok(json!(["111"])));
    assert_eq!(
        normalize(json!([111, "222", -3, 4.0])),
        Ok(json!(["111", "222", "-3", "4"]))
    );
    assert_eq!(normalize(json!([])), Ok(json!([])));
    // The element is named by its place in the list.
    assert_eq!(
        normalize(json!(["1", 1.5])).unwrap_err(),
        "element 1: expected text or a whole number, which is sent as its digits; found 1.5"
    );
    assert_eq!(
        normalize(json!([{}])).unwrap_err(),
        "element 0: expected text or a whole number, which is sent as its digits; found {}"
    );
    assert!(
        normalize(json!([true]))
            .unwrap_err()
            .starts_with("element 0:")
    );
    assert!(
        normalize(json!([null]))
            .unwrap_err()
            .starts_with("element 0:")
    );
    // A number too big for a whole number of this size is not one.
    assert!(
        normalize(json!([18_446_744_073_709_551_615_u64]))
            .unwrap_err()
            .starts_with("element 0:")
    );
    // The value is a list, not a map and not one ID.
    assert_eq!(
        normalize(json!("111")).unwrap_err(),
        "expected a list of text; found \"111\""
    );
    assert!(normalize(json!({"a": 1})).is_err());
    assert!(normalize(Value::Null).is_err());
}

#[test]
fn a_default_of_a_list_of_text_is_text_and_is_refused_when_it_is_not() {
    let with_default = |default: &str| {
        with(
            "    text-elements: true\n",
            &format!("    text-elements: true\n    default: {default}\n"),
        )
    };
    let definition = Definition::from_yaml_str(&with_default("[7]")).unwrap();
    assert_eq!(ids(&definition).default, Some(json!(["7"])));
    let (location, message) = parse_err(&with_default("[1.5]"));
    assert_eq!(location, "properties.ids.default");
    assert!(message.starts_with("element 0: expected text"), "{message}");
}

#[test]
fn what_roblox_returns_is_read_as_text_and_a_list_that_cannot_be_is_unknown() {
    let definition = lists();
    let read = |body: Value| {
        let mut sources = Sources::new();
        sources.insert("main", body);
        let mut warnings = Warnings::new();
        let observed = observe(&definition, &sources, "lists.one", &mut warnings);
        let found = observed.into_iter().find(|(n, _)| n == "ids").unwrap().1;
        (found, warnings)
    };
    let (found, warnings) = read(json!({"name": "A", "creativeAssetIds": ["111", 222]}));
    assert_eq!(found, Observed::Known(json!(["111", "222"])));
    assert!(warnings.is_empty(), "{warnings:?}");
    let (found, warnings) = read(json!({"name": "A", "creativeAssetIds": []}));
    assert_eq!(found, Observed::Known(json!([])));
    assert!(warnings.is_empty(), "{warnings:?}");
    // Something in it that is not text is not guessed at.
    let (found, warnings) = read(json!({"name": "A", "creativeAssetIds": ["111", {"id": 2}]}));
    assert_eq!(found, Observed::Unknown);
    assert_eq!(warnings.iter().count(), 1);
    let warning = warnings.iter().next().unwrap().to_string();
    assert!(warning.contains("/creativeAssetIds/1"), "{warning}");
    assert!(
        warning.contains("expected text or a whole number"),
        "{warning}"
    );
    // A list Roblox leaves out, or nulls, is not set; a field that is not a list is read as it is.
    let (found, _) = read(json!({"name": "A", "creativeAssetIds": null}));
    assert_eq!(found, Observed::Absent);
}

#[test]
fn a_number_in_the_project_equals_the_text_roblox_returns() {
    let definition = lists();
    let project = normalize_desired("ids", ids(&definition), &json!([111, 222])).unwrap();
    let mut sources = Sources::new();
    sources.insert(
        "main",
        json!({"name": "A", "creativeAssetIds": ["111", "222"]}),
    );
    let mut warnings = Warnings::new();
    let live = observe_property(
        "ids",
        ids(&definition),
        &sources,
        "lists.one",
        &mut warnings,
    );
    assert_eq!(compare(ids(&definition), &project, &live), Difference::Same);
}

// ---------------------------------------------------------------------------------- contract

fn problems_at(definition: &Definition, location_prefix: &str) -> Vec<ContractProblem> {
    validate(definition, &Spec::embedded().unwrap())
        .into_iter()
        .filter(|problem| problem.location.starts_with(location_prefix))
        .collect()
}

/// The built-in event with `text-elements` set on its categories, which the spec types as a list of
/// objects, in what it returns and in what it takes.
fn events_with_text_categories() -> Definition {
    let mut definition =
        Definition::from_yaml_str(include_str!("../../../resources/event.yml")).unwrap();
    let (_, categories) = definition
        .properties
        .iter_mut()
        .find(|(name, _)| name == "categories")
        .unwrap();
    categories.text_elements = true;
    definition
}

#[test]
fn the_contract_accepts_a_list_the_spec_types_as_text_in_what_it_reads_and_what_it_writes() {
    assert_eq!(problems_at(&lists(), "properties.ids"), []);
}

#[test]
fn the_contract_rejects_elements_the_spec_types_as_something_other_than_text() {
    let problems = problems_at(&events_with_text_categories(), "properties.categories");
    let found: Vec<(&str, &str)> = problems
        .iter()
        .map(|p| (p.kind.as_str(), p.location.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("bad-read", "properties.categories.read"),
            ("bad-write", "properties.categories.write[0]"),
            ("bad-write", "properties.categories.write[1]"),
        ],
        "{problems:?}"
    );
    for problem in &problems {
        assert!(
            problem.message.starts_with(
                "a list of text has text elements, and the elements of `/categories` are object"
            ),
            "{problem:?}"
        );
    }
}

#[test]
fn the_contract_rejects_a_field_that_is_not_a_list() {
    // `name` is text in what the campaign returns and takes: not a list at all.
    let text = with(
        "read: main:/creativeAssetIds\n    write: main:/creativeAssetIds\n",
        "read: main:/name\n    write: main:/name\n",
    );
    let problems = problems_at(&Definition::from_yaml_str(&text).unwrap(), "properties.ids");
    let found: Vec<(&str, &str)> = problems
        .iter()
        .map(|p| (p.kind.as_str(), p.location.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("bad-read", "properties.ids.read"),
            ("bad-write", "properties.ids.write")
        ],
        "{problems:?}"
    );
    assert!(
        problems[0]
            .message
            .starts_with("a list of text is a list, and `/name` is string in the response of"),
        "{:?}",
        problems[0]
    );
}

#[test]
fn only_the_creatives_of_a_campaign_are_a_list_of_text_among_the_built_in_kinds() {
    let found: Vec<(String, String)> = builtin()
        .unwrap()
        .iter()
        .flat_map(|d| {
            d.properties
                .iter()
                .filter(|(_, p)| p.text_elements)
                .map(|(name, _)| (d.kind.clone(), name.clone()))
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(
        found,
        [("adCampaign".to_owned(), "creativeAssetIds".to_owned())]
    );
}
