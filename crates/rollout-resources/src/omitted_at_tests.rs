//! `omitted-when-unset` in its pointer form: the one field Roblox leaves out while a value is not
//! set. Anything else that reaches nothing stays unknown.

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const SCORING: &str = include_str!("../../../resources/scoring-configuration.yml");

fn property(extra: &str) -> PropertyDef {
    let text = format!(
        "kind: thing\nsingleton: true\nread:\n  main: {{ op: GET x/ID }}\nproperties:\n  age:\n    type: number\n    read: main:/signalWeights/Age/weight\n{extra}"
    );
    Definition::from_yaml_str(&text)
        .unwrap()
        .properties
        .remove(0)
        .1
}

fn observed(property: &PropertyDef, body: Value) -> (Observed, usize) {
    let mut sources = Sources::new();
    sources.insert("main", body);
    let mut warnings = Warnings::new();
    let value = observe_property("age", property, &sources, "thing", &mut warnings);
    (value, warnings.len())
}

#[test]
fn the_pointer_form_is_parsed_and_true_keeps_its_meaning() {
    let by_pointer = property("    omitted-when-unset: /signalWeights/Age\n");
    assert_eq!(by_pointer.omitted_at.as_deref(), Some("/signalWeights/Age"));
    assert!(!by_pointer.omitted_when_unset);
    let by_flag = property("    omitted-when-unset: true\n");
    assert!(by_flag.omitted_when_unset);
    assert_eq!(by_flag.omitted_at, None);
    let neither = property("    omitted-when-unset: false\n");
    assert!(!neither.omitted_when_unset && neither.omitted_at.is_none());
}

#[test]
fn a_malformed_pointer_or_a_number_is_refused_at_its_key() {
    for bad in ["not-a-pointer", "\"\"", "3"] {
        let text = format!(
            "kind: thing\nsingleton: true\nread:\n  main: {{ op: GET x/ID }}\nproperties:\n  age:\n    type: number\n    read: main:/a/b\n    omitted-when-unset: {bad}\n"
        );
        match Definition::from_yaml_str(&text) {
            Err(DefinitionError::Invalid { location, .. }) => {
                assert_eq!(location, "properties.age.omitted-when-unset", "{bad}");
            }
            other => panic!("{bad}: {other:?}"),
        }
    }
    let text = "kind: thing\nsingleton: true\nread:\n  main: { op: GET x/ID }\nproperties:\n  age:\n    type: number\n    omitted-when-unset: /a\n";
    assert!(Definition::from_yaml_str(text).is_err());
}

#[test]
fn the_pointer_must_be_the_start_of_every_read_pointer() {
    let spec = Spec::embedded().unwrap();
    let good = Definition::from_yaml_str(SCORING).unwrap();
    assert_eq!(validate(&good, &spec), []);
    for wrong in ["/scoringConfiguration/signalWeights/Latency", "/other"] {
        let text = SCORING.replacen(
            "omitted-when-unset: /scoringConfiguration/signalWeights/Age",
            &format!("omitted-when-unset: {wrong}"),
            1,
        );
        let definition = Definition::from_yaml_str(&text).unwrap();
        let found: Vec<(String, String)> = validate(&definition, &spec)
            .into_iter()
            .map(|p| (p.kind, p.location))
            .collect();
        assert_eq!(
            found,
            [(
                "bad-read".to_owned(),
                "properties.weights.age.omitted-when-unset".to_owned()
            )],
            "{wrong}"
        );
    }
    // A prefix is by whole segments: `/signalWeights/Ag` is not the start of `/signalWeights/Age`.
    let text = SCORING.replacen(
        "omitted-when-unset: /scoringConfiguration/signalWeights/Age",
        "omitted-when-unset: /scoringConfiguration/signalWeights/Ag",
        1,
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    assert_eq!(validate(&definition, &spec).len(), 1);
    // The pointer may equal the read pointer.
    let text = SCORING.replacen(
        "omitted-when-unset: /scoringConfiguration/signalWeights/Age",
        "omitted-when-unset: /scoringConfiguration/signalWeights/Age/weight",
        1,
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    assert_eq!(validate(&definition, &spec), []);
}

#[test]
fn the_reader_gives_each_outcome_for_the_pointer_form() {
    let marked = property("    omitted-when-unset: /signalWeights/Age\n");
    // The field is there with its weight: known.
    assert_eq!(
        observed(&marked, json!({"signalWeights": {"Age": {"weight": 4}}})),
        (Observed::Known(json!(4)), 0)
    );
    // The field is missing from an intact parent: not set, and no warning.
    assert_eq!(
        observed(
            &marked,
            json!({"signalWeights": {"Latency": {"weight": 1}}})
        ),
        (Observed::Absent, 0)
    );
    // The field is null: not set.
    assert_eq!(
        observed(&marked, json!({"signalWeights": {"Age": null}})),
        (Observed::Absent, 0)
    );
    // The parent is missing: unknown.
    assert_eq!(
        observed(&marked, json!({"somethingElse": {}})),
        (Observed::Unknown, 1)
    );
    // The parent is not an object: unknown.
    assert_eq!(
        observed(&marked, json!({"signalWeights": [1, 2]})).0,
        Observed::Unknown
    );
    // The field is there but the rest of the pointer is not: unknown.
    assert_eq!(
        observed(&marked, json!({"signalWeights": {"Age": {"value": 4}}})),
        (Observed::Unknown, 1)
    );
    // Without the mark, a missing field is unknown.
    let plain = property("");
    assert_eq!(
        observed(&plain, json!({"signalWeights": {"Latency": {"weight": 1}}})),
        (Observed::Unknown, 1)
    );
}

#[test]
fn a_field_name_with_a_slash_is_matched_by_its_escape() {
    let text = "kind: thing\nsingleton: true\nread:\n  main: { op: GET x/ID }\nproperties:\n  v:\n    type: number\n    read: main:/m/a~1b/weight\n    omitted-when-unset: /m/a~1b\n";
    let property = Definition::from_yaml_str(text)
        .unwrap()
        .properties
        .remove(0)
        .1;
    let mut sources = Sources::new();
    sources.insert("main", json!({"m": {"other": 1}}));
    let mut warnings = Warnings::new();
    assert_eq!(
        observe_property("v", &property, &sources, "thing", &mut warnings),
        Observed::Absent
    );
    let mut sources = Sources::new();
    sources.insert("main", json!({"m": {"a/b": {"weight": 3}}}));
    assert_eq!(
        observe_property("v", &property, &sources, "thing", &mut warnings),
        Observed::Known(json!(3))
    );
}
