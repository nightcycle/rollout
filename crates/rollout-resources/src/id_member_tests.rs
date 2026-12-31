//! Tests for `$id` as a pointer segment ("Reading a member of a map" in `docs/13`): the segment
//! stands for the item's own ID as the key of a member of an object, so that a read can take the
//! member of a map that belongs to the item, as the assignment of a scoring configuration to a
//! place is, in a map keyed by the place's ID. Every definition here is built inline, over real
//! operations of the embedded spec.

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const PLACES: &str =
    "GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}/places";
const CONFIGS: &str = "GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}";
const READ: &str = "places:/placeScoringConfigurations/$id/id";

/// A kind named by the project, with one source over the assignments, and `{extra}` as more keys of
/// its one property `configuration`, which reads `{read}`.
fn demo(read: &str, extra: &str) -> String {
    format!(
        r#"
kind: demo
section: demos
parent: experience
id: label
read:
  places:
    op: {PLACES}
    params: {{ universeId: $experience.id }}
properties:
  configuration:
    type: string
    read: {read}
{extra}"#
    )
}

fn invalid(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an invalid definition, found {other:?}"),
    }
}

fn sources(id: Option<&str>, assignments: Value) -> Sources {
    let mut sources = Sources::new();
    if let Some(id) = id {
        sources.set_item_id(id);
    }
    sources.insert("places", assignments);
    sources
}

/// What two places are assigned.
fn assigned() -> Value {
    json!({"placeScoringConfigurations": {
        "123": {"id": "abc", "name": "Casual"},
        "456": {"id": "def", "name": "Ranked"},
    }})
}

fn observed(definition: &Definition, sources: &Sources) -> (Observed, Warnings) {
    let mut warnings = Warnings::new();
    let property = definition.property("configuration").unwrap();
    let value = observe_property("configuration", property, sources, "demos.x", &mut warnings);
    (value, warnings)
}

// ------------------------------------------------------------------ where it is allowed

#[test]
fn a_property_read_may_name_a_member_by_the_id() {
    let d = Definition::from_yaml_str(&demo(READ, "")).unwrap();
    assert_eq!(
        d.property("configuration").unwrap().read,
        [ReadRef {
            source: "places".to_owned(),
            pointer: "/placeScoringConfigurations/$id/id".to_owned(),
        }]
    );
}

#[test]
fn a_read_alternative_a_flags_member_and_a_scheduled_pointer_may_name_a_member_by_the_id() {
    let text = demo(
        "[places:/placeScoringConfigurations/$id/id, places:/placeScoringConfigurations/$id/name]",
        "",
    );
    let d = Definition::from_yaml_str(&text).unwrap();
    assert_eq!(d.property("configuration").unwrap().read.len(), 2);
    let flags = format!(
        "{}  modes:\n    type: flags\n    members:\n      on: places:/placeScoringConfigurations/$id/on\n",
        demo(READ, "")
    );
    let d = Definition::from_yaml_str(&flags).unwrap();
    assert!(matches!(
        d.property("modes").unwrap().kind,
        PropertyKind::Flags { .. }
    ));
    let queued = demo(
        READ,
        "    scheduled: places:/placeScoringConfigurations/$id/updatedTime\n",
    );
    let d = Definition::from_yaml_str(&queued).unwrap();
    assert_eq!(
        d.property("configuration")
            .unwrap()
            .scheduled
            .as_ref()
            .unwrap()
            .pointer,
        "/placeScoringConfigurations/$id/updatedTime"
    );
}

#[test]
fn the_pointer_form_of_omitted_when_unset_may_name_the_member_by_the_id() {
    let text = demo(
        READ,
        "    omitted-when-unset: /placeScoringConfigurations/$id\n",
    );
    let d = Definition::from_yaml_str(&text).unwrap();
    assert_eq!(
        d.property("configuration").unwrap().omitted_at.as_deref(),
        Some("/placeScoringConfigurations/$id")
    );
}

// ------------------------------------------------------------------ where it is not

const LIST: &str = r#"
kind: demo
section: demos
parent: experience
id: label
list:
  op: GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}
  params: { universeId: $experience.id }
  items: ITEMS
  id: ID
read:
  places:
    op: GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}/places
    params: { universeId: $experience.id }
properties:
  configuration:
    type: string
    read: places:/placeScoringConfigurations/$id/id
"#;

#[test]
fn list_pointers_cannot_name_a_member_by_the_id() {
    for (items, id, expected) in [
        ("/scoringConfigurations/$id", "/id", "list.items"),
        ("/scoringConfigurations", "/$id", "list.id"),
    ] {
        let (location, message) = invalid(&LIST.replace("ITEMS", items).replace("ID", id));
        assert_eq!(location, expected, "{message}");
        assert!(message.contains("`$id`"), "{message}");
    }
}

#[test]
fn a_label_rule_cannot_name_a_member_by_the_id() {
    let base = r#"
kind: demo
section: demos
parent: experience
label:
  LABEL
list:
  op: GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}
  params: { universeId: $experience.id }
  items: /scoringConfigurations
  id: /id
read:
  places:
    op: GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}/places
    params: { universeId: $experience.id }
properties:
  configuration:
    type: string
    read: places:/placeScoringConfigurations/$id/id
"#;
    for (label, expected) in [
        (
            "from: places:/placeScoringConfigurations/$id/name",
            "label.from",
        ),
        (
            "fixed:\n    - { when: \"places:/placeScoringConfigurations/$id/name\", equals: x, use: start }",
            "label.fixed[0].when",
        ),
    ] {
        let (location, message) = invalid(&base.replace("LABEL", label));
        assert_eq!(location, expected, "{message}");
        assert!(message.contains("`$id`"), "{message}");
    }
}

#[test]
fn a_context_value_a_write_a_filter_and_the_other_pointers_of_a_definition_cannot_either() {
    // Where the segment is not read, a `$id` would be a member of that name, which no field of
    // Roblox's has: it is a mistake, and loading says so.
    for (extra, expected) in [
        (
            "context:\n  c: places:/placeScoringConfigurations/$id/id\n",
            "context.c",
        ),
        (
            "update:\n  main:\n    op: POST apis/matchmaking-api/v1/matchmaking/scoring-configuration/place\n    body: json\n    fixed: { /a/$id/b: x }\n",
            "update.main.fixed./a/$id/b",
        ),
    ] {
        let text = format!("{}{extra}", demo(READ, ""));
        let (location, message) = invalid(&text);
        assert_eq!(location, expected, "{message}");
        assert!(message.contains("`$id`"), "{message}");
    }
    let write = demo(READ, "    write: main:/a/$id/b\n").replace(
        "properties:\n",
        "update:\n  main:\n    op: POST apis/matchmaking-api/v1/matchmaking/scoring-configuration/place\n    body: json\nproperties:\n",
    );
    let (location, message) = invalid(&write);
    assert_eq!(location, "properties.configuration.write");
    assert!(message.contains("`$id`"), "{message}");
}

#[test]
fn an_import_entry_cannot_name_a_member_by_the_id() {
    let file = |entry: &str| {
        format!(
            "{}  icon:\n    type: file\n    read: places:/placeScoringConfigurations/$id/icon\n    import:\n      - {entry}\n",
            demo(READ, "")
        )
    };
    let (location, message) = invalid(&file(
        "op: GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}/places\n        params: { universeId: $experience.id }\n        location: /placeScoringConfigurations/$id/url",
    ));
    assert_eq!(location, "properties.icon.import[0].location");
    assert!(message.contains("`$id`"), "{message}");
    let (location, message) = invalid(&file("url: places:/placeScoringConfigurations/$id/url"));
    assert_eq!(location, "properties.icon.import[0].url");
    assert!(message.contains("`$id`"), "{message}");
}

#[test]
fn a_singleton_cannot_name_a_member_by_the_id() {
    let base = r#"
kind: demo
singleton: true
read:
  places:
    op: GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}/places
    params: { universeId: $id }
properties:
  PROPERTY
"#;
    for (property, expected) in [
        (
            "configuration:\n    type: string\n    read: places:/placeScoringConfigurations/$id/id",
            "properties.configuration.read",
        ),
        (
            "configuration:\n    type: flags\n    members:\n      on: places:/placeScoringConfigurations/$id/on",
            "properties.configuration.members.on",
        ),
    ] {
        let (location, message) = invalid(&base.replace("PROPERTY", property));
        assert_eq!(location, expected, "{message}");
        assert!(message.contains("singleton"), "{message}");
    }
}

#[test]
fn a_pointer_has_one_id_segment_at_most() {
    let (location, message) = invalid(&demo(
        "places:/placeScoringConfigurations/$id/signalWeights/$id/weight",
        "",
    ));
    assert_eq!(location, "properties.configuration.read");
    assert!(message.contains("one `$id`"), "{message}");
}

#[test]
fn a_segment_that_only_contains_the_text_is_a_member_name_like_any_other() {
    // Only a segment that is exactly `$id` stands for the ID.
    for read in [
        "places:/placeScoringConfigurations/$ids/id",
        "places:/placeScoringConfigurations/a$id/id",
        "places:/placeScoringConfigurations/$id2",
    ] {
        assert!(Definition::from_yaml_str(&demo(read, "")).is_ok(), "{read}");
    }
}

// ------------------------------------------------------------------ reading

#[test]
fn a_read_takes_the_member_whose_key_is_the_id() {
    let d = Definition::from_yaml_str(&demo(READ, "")).unwrap();
    let (value, warnings) = observed(&d, &sources(Some("123"), assigned()));
    assert_eq!(value, Observed::Known(json!("abc")));
    assert!(warnings.is_empty());
    let (value, _) = observed(&d, &sources(Some("456"), assigned()));
    assert_eq!(value, Observed::Known(json!("def")));
}

#[test]
fn a_key_made_of_digits_names_a_member_and_not_a_position() {
    // The keys of this map are place IDs, and a pointer segment of digits is a position in a list
    // for every other step: a member of an object with such a name is still the one the ID names.
    let d = Definition::from_yaml_str(&demo(READ, "")).unwrap();
    let body = json!({"placeScoringConfigurations": {"0": {"id": "zero"}, "007": {"id": "bond"}, "9007199254740993": {"id": "large"}}});
    for (id, expected) in [
        ("0", "zero"),
        ("007", "bond"),
        ("9007199254740993", "large"),
    ] {
        let (value, warnings) = observed(&d, &sources(Some(id), body.clone()));
        assert_eq!(value, Observed::Known(json!(expected)), "{id}");
        assert!(warnings.is_empty(), "{id}");
    }
}

#[test]
fn the_rest_of_the_pointer_goes_on_below_the_member() {
    let text = demo(
        "places:/placeScoringConfigurations/$id/signalWeights/Age/weight",
        "",
    )
    .replace("type: string", "type: number");
    let d = Definition::from_yaml_str(&text).unwrap();
    let body =
        json!({"placeScoringConfigurations": {"123": {"signalWeights": {"Age": {"weight": 2.5}}}}});
    assert_eq!(
        observed(&d, &sources(Some("123"), body)).0,
        Observed::Known(json!(2.5))
    );
    // A pointer that ends at the member reads the member itself.
    let text =
        demo("places:/placeScoringConfigurations/$id", "").replace("type: string", "type: json");
    let d = Definition::from_yaml_str(&text).unwrap();
    assert_eq!(
        observed(&d, &sources(Some("123"), assigned())).0,
        Observed::Known(json!({"id": "abc", "name": "Casual"}))
    );
}

#[test]
fn an_id_with_a_slash_or_a_tilde_is_matched_exactly() {
    let d = Definition::from_yaml_str(&demo(READ, "")).unwrap();
    let body = json!({"placeScoringConfigurations": {"a/b~c": {"id": "x"}, "A/B~C": {"id": "y"}}});
    assert_eq!(
        observed(&d, &sources(Some("a/b~c"), body.clone())).0,
        Observed::Known(json!("x"))
    );
    // The comparison is exact: case matters.
    assert_eq!(
        observed(&d, &sources(Some("A/B~C"), body)).0,
        Observed::Known(json!("y"))
    );
    let (value, _) = observed(
        &d,
        &sources(
            Some("abc"),
            json!({"placeScoringConfigurations": {"ABC": {"id": "z"}}}),
        ),
    );
    assert_eq!(value, Observed::Unknown);
}

#[test]
fn a_member_that_is_not_there_is_a_missing_field_and_says_so() {
    let d = Definition::from_yaml_str(&demo(READ, "")).unwrap();
    let sources = sources(Some("789"), assigned());
    let (value, warnings) = observed(&d, &sources);
    assert_eq!(value, Observed::Unknown);
    assert_eq!(warnings.len(), 1);
    let warning = warnings.iter().next().unwrap();
    assert_eq!(warning.found, "no such field");
    assert_eq!(warning.pointer, "/placeScoringConfigurations/$id/id");
    // With the property marked, a place with no assignment has none, and nothing is said.
    for mark in [
        "    omitted-when-unset: true\n",
        "    omitted-when-unset: /placeScoringConfigurations/$id\n",
    ] {
        let d = Definition::from_yaml_str(&demo(READ, mark)).unwrap();
        let (value, warnings) = observed(&d, &sources);
        assert_eq!(value, Observed::Absent, "{mark}");
        assert!(warnings.is_empty(), "{mark}");
    }
}

#[test]
fn the_pointer_form_of_omitted_when_unset_wants_the_map_to_be_there() {
    let d = Definition::from_yaml_str(&demo(
        READ,
        "    omitted-when-unset: /placeScoringConfigurations/$id\n",
    ))
    .unwrap();
    // The map is missing: that is something else wrong, not a place with no assignment.
    let (value, warnings) = observed(&d, &sources(Some("123"), json!({"other": {}})));
    assert_eq!(value, Observed::Unknown);
    assert_eq!(warnings.len(), 1);
    // The map is not an object.
    let (value, _) = observed(
        &d,
        &sources(Some("123"), json!({"placeScoringConfigurations": ["x"]})),
    );
    assert_eq!(value, Observed::Unknown);
    // The member is there without what is read below it.
    let (value, warnings) = observed(
        &d,
        &sources(
            Some("123"),
            json!({"placeScoringConfigurations": {"123": {"name": "Casual"}}}),
        ),
    );
    assert_eq!(value, Observed::Unknown);
    assert_eq!(warnings.len(), 1);
    // The flag form takes any missing field for a value that is not set.
    let flag = Definition::from_yaml_str(&demo(READ, "    omitted-when-unset: true\n")).unwrap();
    assert_eq!(
        observed(&flag, &sources(Some("123"), json!({"other": {}}))).0,
        Observed::Absent
    );
}

#[test]
fn the_pointer_form_may_name_a_field_below_the_member() {
    // The field Roblox leaves out is one of the member's, not the member: the ID is in the middle of
    // the pointer, and still stands for the key.
    let text = demo(
        "places:/placeScoringConfigurations/$id/signalWeights/Age/weight",
        "    omitted-when-unset: /placeScoringConfigurations/$id/signalWeights/Age
",
    )
    .replace("type: string", "type: number");
    let d = Definition::from_yaml_str(&text).unwrap();
    let with =
        |weights: Value| json!({"placeScoringConfigurations": {"123": {"signalWeights": weights}}});
    // The weight is there.
    assert_eq!(
        observed(
            &d,
            &sources(Some("123"), with(json!({"Age": {"weight": 3}})))
        )
        .0,
        Observed::Known(json!(3))
    );
    // The member has weights, and none for `Age`: not set, and nothing is said.
    let (value, warnings) = observed(
        &d,
        &sources(Some("123"), with(json!({"Latency": {"weight": 1}}))),
    );
    assert_eq!(value, Observed::Absent);
    assert!(warnings.is_empty());
    // There is no member for the item: that is not the field being left out.
    let (value, warnings) = observed(&d, &sources(Some("999"), with(json!({}))));
    assert_eq!(value, Observed::Unknown);
    assert_eq!(warnings.len(), 1);
}

#[test]
fn a_null_map_or_a_null_member_is_a_value_that_is_not_set() {
    let d = Definition::from_yaml_str(&demo(READ, "")).unwrap();
    for body in [
        json!({"placeScoringConfigurations": null}),
        json!({"placeScoringConfigurations": {"123": null}}),
        json!({"placeScoringConfigurations": {"123": {"id": null}}}),
    ] {
        let (value, warnings) = observed(&d, &sources(Some("123"), body.clone()));
        assert_eq!(value, Observed::Absent, "{body}");
        assert!(warnings.is_empty(), "{body}");
    }
}

#[test]
fn a_map_that_is_not_an_object_is_unknown_with_a_warning() {
    let d = Definition::from_yaml_str(&demo(READ, "")).unwrap();
    for body in [
        json!({"placeScoringConfigurations": ["a", "b"]}),
        json!({"placeScoringConfigurations": "none"}),
        json!({"placeScoringConfigurations": 4}),
    ] {
        let (value, warnings) = observed(&d, &sources(Some("123"), body.clone()));
        assert_eq!(value, Observed::Unknown, "{body}");
        assert_eq!(warnings.len(), 1, "{body}");
        let warning = warnings.iter().next().unwrap();
        assert_eq!(warning.pointer, "/placeScoringConfigurations", "{body}");
        assert_eq!(warning.expected, "object", "{body}");
    }
    // The source is the map itself.
    let root = Definition::from_yaml_str(&demo("places:/$id/id", "")).unwrap();
    let (value, _) = observed(&root, &sources(Some("123"), json!([1, 2])));
    assert_eq!(value, Observed::Unknown);
    let (value, _) = observed(&root, &sources(Some("123"), json!({"123": {"id": "abc"}})));
    assert_eq!(value, Observed::Known(json!("abc")));
}

#[test]
fn a_value_that_cannot_be_used_below_the_member_names_the_member_in_the_warning() {
    let d = Definition::from_yaml_str(&demo(READ, "")).unwrap();
    let body = json!({"placeScoringConfigurations": {"123": {"id": {"nested": true}}}});
    let (value, warnings) = observed(&d, &sources(Some("123"), body));
    assert_eq!(value, Observed::Unknown);
    assert_eq!(warnings.len(), 1);
    assert_eq!(
        warnings.iter().next().unwrap().pointer,
        "/placeScoringConfigurations/123/id"
    );
}

#[test]
fn with_no_id_the_read_is_not_attempted_and_says_why() {
    let d = Definition::from_yaml_str(&demo(READ, "")).unwrap();
    let sources = sources(None, assigned());
    let property = d.property("configuration").unwrap();
    let reason = read_failure(property, &sources).unwrap();
    assert!(reason.contains("no ID yet"), "{reason}");
    let (value, warnings) = observed(&d, &sources);
    assert_eq!(value, Observed::Unknown);
    assert_eq!(warnings.len(), 1);
}

#[test]
fn a_failed_source_is_unknown_as_ever() {
    let d = Definition::from_yaml_str(&demo(READ, "")).unwrap();
    let mut sources = Sources::new();
    sources.set_item_id("123");
    sources.insert_failure("places", "HTTP 403: Insufficient scope");
    let (value, warnings) = observed(&d, &sources);
    assert_eq!(value, Observed::Unknown);
    assert_eq!(warnings.len(), 1);
    assert_eq!(
        read_failure(d.property("configuration").unwrap(), &sources).as_deref(),
        Some("HTTP 403: Insufficient scope")
    );
}

#[test]
fn a_selection_step_and_a_context_value_before_the_segment_still_resolve() {
    let text = demo(
        "places:/placeScoringConfigurations/[kind=$context.kind]/$id/id",
        "",
    );
    let d = Definition::from_yaml_str(&text).unwrap();
    let mut sources = Sources::new();
    sources.set_item_id("123");
    sources.set_context(vec![("kind".to_owned(), Ok("ranked".to_owned()))]);
    sources.insert(
        "places",
        json!({"placeScoringConfigurations": [
            {"kind": "casual", "123": {"id": "no"}},
            {"kind": "ranked", "123": {"id": "yes"}},
        ]}),
    );
    assert_eq!(observed(&d, &sources).0, Observed::Known(json!("yes")));
}

#[test]
fn the_missing_member_is_named_in_the_reason_a_property_is_unknown() {
    let d = Definition::from_yaml_str(&demo(READ, "")).unwrap();
    let property = d.property("configuration").unwrap();
    let missing = sources(Some("789"), assigned());
    assert_eq!(
        member_miss(&missing, &property.read[0]).as_deref(),
        Some("no member of /placeScoringConfigurations is named 789")
    );
    // A member that is there, a map that is not, and a pointer with no segment say nothing.
    assert_eq!(
        member_miss(&sources(Some("123"), assigned()), &property.read[0]),
        None
    );
    assert_eq!(
        member_miss(&sources(Some("123"), json!({})), &property.read[0]),
        None
    );
    let plain = ReadRef {
        source: "places".to_owned(),
        pointer: "/placeScoringConfigurations".to_owned(),
    };
    assert_eq!(member_miss(&missing, &plain), None);
}

#[test]
fn presence_follows_the_segment_too() {
    let d = Definition::from_yaml_str(&demo(READ, "")).unwrap();
    let reference = &d.property("configuration").unwrap().read[0];
    let presence = |id: &str, body: Value| {
        sources(Some(id), body).presence(&reference.source, &reference.pointer)
    };
    assert_eq!(
        presence("123", assigned()),
        Some(rbx_web::lenient::Presence::Present)
    );
    assert_eq!(
        presence("789", assigned()),
        Some(rbx_web::lenient::Presence::Missing)
    );
    assert_eq!(
        presence("123", json!({"placeScoringConfigurations": {"123": null}})),
        Some(rbx_web::lenient::Presence::Null)
    );
    assert_eq!(
        presence("123", json!({"placeScoringConfigurations": ["x"]})),
        Some(rbx_web::lenient::Presence::WrongShape)
    );
    assert_eq!(
        presence("123", json!({})),
        Some(rbx_web::lenient::Presence::Missing)
    );
}

// ------------------------------------------------------------------ the contract

#[test]
fn the_segment_is_checked_against_the_response_schema() {
    let spec = Spec::embedded().unwrap();
    let good = Definition::from_yaml_str(&demo(READ, "")).unwrap();
    assert_eq!(validate(&good, &spec), []);
    // What is below the member is checked in the schema of the map's values.
    for below in [
        "/id",
        "/name",
        "/createdTime",
        "/signalWeights/Age/weight",
        "/customSignals",
    ] {
        let text = demo(
            &format!("places:/placeScoringConfigurations/$id{below}"),
            "",
        );
        let definition = Definition::from_yaml_str(&text).unwrap();
        assert_eq!(validate(&definition, &spec), [], "{below}");
    }
    let bad = Definition::from_yaml_str(&demo("places:/placeScoringConfigurations/$id/nope", ""))
        .unwrap();
    let problems = validate(&bad, &spec);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].kind, "unknown-pointer");
    assert_eq!(problems[0].location, "properties.configuration.read");
    assert!(
        problems[0].message.contains("nope"),
        "{}",
        problems[0].message
    );
}

#[test]
fn the_segment_needs_an_object_in_the_schema() {
    let spec = Spec::embedded().unwrap();
    // `scoringConfigurations` is a list, whose elements are not keyed.
    let text = demo("places:/scoringConfigurations/$id/id", "").replace(PLACES, CONFIGS);
    let array = Definition::from_yaml_str(&text).unwrap();
    // A string field is no object either.
    let text = r#"
kind: demo
section: demos
parent: experience
id: label
read:
  scoring:
    op: GET apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}
    params: { scoringConfigurationId: $id }
properties:
  holder:
    type: string
    read: scoring:/scoringConfiguration/name/$id
"#;
    let string = Definition::from_yaml_str(text).unwrap();
    for (definition, location, kind) in [
        (array, "properties.configuration.read", "array"),
        (string, "properties.holder.read", "string"),
    ] {
        let problems = validate(&definition, &spec);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(problems[0].kind, "unknown-pointer");
        assert_eq!(problems[0].location, location);
        assert!(
            problems[0].message.contains("`$id`") && problems[0].message.contains(kind),
            "{}",
            problems[0].message
        );
    }
}

#[test]
fn the_pointer_of_omitted_when_unset_must_still_be_the_start_of_every_read() {
    let spec = Spec::embedded().unwrap();
    let good = Definition::from_yaml_str(&demo(
        READ,
        "    omitted-when-unset: /placeScoringConfigurations/$id\n",
    ))
    .unwrap();
    assert_eq!(validate(&good, &spec), []);
    let wrong = Definition::from_yaml_str(&demo(
        READ,
        "    omitted-when-unset: /placeScoringConfigurations/other\n",
    ))
    .unwrap();
    let found: Vec<(String, String)> = validate(&wrong, &spec)
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect();
    assert_eq!(
        found,
        [(
            "bad-read".to_owned(),
            "properties.configuration.omitted-when-unset".to_owned()
        )]
    );
}
