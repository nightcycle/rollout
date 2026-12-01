//! `each` on a `json` property: a pointer applied to every value of the map it reads.

use rollout_lenient::Warnings;
use rollout_spec::Spec;
use serde_json::{Value, json};

use super::*;

const SCORING: &str = include_str!("../../../resources/scoring-configuration.yml");

fn custom() -> PropertyDef {
    Definition::from_yaml_str(SCORING)
        .unwrap()
        .properties
        .into_iter()
        .find(|(name, _)| name == "customSignalWeights")
        .unwrap()
        .1
}

fn read(property: &PropertyDef, body: Value) -> (Observed, Warnings) {
    let mut sources = Sources::new();
    sources.insert("scoring", body);
    let mut warnings = Warnings::new();
    let value = observe_property(
        "customSignalWeights",
        property,
        &sources,
        "sc",
        &mut warnings,
    );
    (value, warnings)
}

#[test]
fn a_map_of_objects_reads_as_a_map_of_their_weights() {
    let property = custom();
    assert_eq!(property.each.as_deref(), Some("/weight"));
    let (value, warnings) = read(
        &property,
        json!({"scoringConfiguration": {"customSignals": {
            "skill": {"name": "skill", "weight": 8},
            "ping": {"name": "ping", "weight": 2.5}
        }}}),
    );
    assert_eq!(value, Observed::Known(json!({"skill": 8, "ping": 2.5})));
    assert!(warnings.is_empty());
}

#[test]
fn an_empty_map_is_an_empty_map_and_a_null_is_the_default() {
    let property = custom();
    assert_eq!(
        read(
            &property,
            json!({"scoringConfiguration": {"customSignals": {}}})
        )
        .0,
        Observed::Known(json!({}))
    );
    assert_eq!(
        read(
            &property,
            json!({"scoringConfiguration": {"customSignals": null}})
        )
        .0,
        Observed::Known(json!({}))
    );
}

#[test]
fn an_entry_without_the_pointer_makes_the_property_unknown_naming_the_key() {
    let property = custom();
    let (value, warnings) = read(
        &property,
        json!({"scoringConfiguration": {"customSignals": {
            "skill": {"name": "skill", "weight": 8},
            "odd": {"name": "odd"}
        }}}),
    );
    assert_eq!(value, Observed::Unknown);
    let text: Vec<String> = warnings.iter().map(|w| w.to_string()).collect();
    assert_eq!(text.len(), 1, "{text:?}");
    assert!(text[0].contains("odd"), "{text:?}");
    // A null where the pointer points is nothing found, too.
    let (value, _) = read(
        &property,
        json!({"scoringConfiguration": {"customSignals": {"odd": {"weight": null}}}}),
    );
    assert_eq!(value, Observed::Unknown);
}

#[test]
fn a_read_that_is_not_a_map_or_a_list_is_unknown() {
    let property = custom();
    for body in [json!("text"), json!(5), json!(true)] {
        let (value, warnings) = read(
            &property,
            json!({"scoringConfiguration": {"customSignals": body}}),
        );
        assert_eq!(value, Observed::Unknown);
        assert_eq!(warnings.len(), 1);
    }
}

#[test]
fn a_list_is_read_element_by_element() {
    let text = "kind: thing\nsingleton: true\nread:\n  main: { op: GET x/ID }\nproperties:\n  v:\n    type: json\n    read: main:/items\n    each: /weight\n";
    let property = Definition::from_yaml_str(text)
        .unwrap()
        .properties
        .remove(0)
        .1;
    let mut sources = Sources::new();
    sources.insert("main", json!({"items": [{"weight": 1}, {"weight": 2}]}));
    let mut warnings = Warnings::new();
    assert_eq!(
        observe_property("v", &property, &sources, "thing", &mut warnings),
        Observed::Known(json!([1, 2]))
    );
}

#[test]
fn each_is_for_json_only_and_must_be_a_pointer() {
    for (kind, extra, location) in [
        ("string", "each: /weight", "properties.v.each"),
        ("number", "each: /weight", "properties.v.each"),
        ("json", "each: weight", "properties.v.each"),
        ("json", "each: 3", "properties.v.each"),
    ] {
        let text = format!(
            "kind: thing\nsingleton: true\nread:\n  main: {{ op: GET x/ID }}\nproperties:\n  v:\n    type: {kind}\n    read: main:/a\n    {extra}\n"
        );
        match Definition::from_yaml_str(&text) {
            Err(DefinitionError::Invalid { location: at, .. }) => {
                assert_eq!(at, location, "{kind} {extra}")
            }
            other => panic!("{kind} {extra}: {other:?}"),
        }
    }
}

#[test]
fn the_pointer_is_in_the_elements_of_a_list_the_spec_describes() {
    let spec = Spec::embedded().unwrap();
    let make = |each: &str| {
        let text = format!(
            "kind: event\nsingleton: true\nread:\n  main:\n    op: GET apis/virtual-events/v3/game-events/{{eventId}}\n    params: {{ eventId: x }}\nproperties:\n  categories:\n    type: json\n    read: main:/categories\n    each: {each}\n"
        );
        Definition::from_yaml_str(&text).unwrap()
    };
    let found = |each: &str| -> Vec<(String, String)> {
        validate(&make(each), &spec)
            .into_iter()
            .map(|p| (p.kind, p.location))
            .collect()
    };
    assert_eq!(found("/category"), []);
    assert_eq!(
        found("/nonsense"),
        [(
            "unknown-pointer".to_owned(),
            "properties.categories.each".to_owned()
        )]
    );
    // The built-in scoring definition passes: a map's value schema is not listed by the spec.
    assert_eq!(
        validate(&Definition::from_yaml_str(SCORING).unwrap(), &spec),
        []
    );
}

// Round 7, fix 13: `last: empty` on a list's page.

#[test]
fn page_last_accepts_only_empty() {
    let make = |last: &str| {
        let text = format!(
            "kind: thing\nsection: things\nlabel: {{ from: 'item:/name' }}\nlist:\n  op: GET x/ID\n  items: /data\n  id: /id\n  page: {{ param: cursor, next: /next{last} }}\nproperties:\n  name: {{ type: string, read: 'item:/name' }}\n"
        );
        Definition::from_yaml_str(&text)
    };
    let plain = make("").unwrap();
    assert!(!plain.list.unwrap().page.unwrap().last_empty);
    let said = make(", last: empty").unwrap();
    assert!(said.list.unwrap().page.unwrap().last_empty);
    for bad in [", last: nonempty", ", last: true", ", last: 3"] {
        match make(bad) {
            Err(DefinitionError::Invalid { location, .. }) => {
                assert_eq!(location, "list.page.last", "{bad}");
            }
            other => panic!("{bad}: {other:?}"),
        }
    }
}
