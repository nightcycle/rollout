//! Tests for `id: $key` ("A list over a map's members" in `docs/13`): a list whose items are the
//! members of an object, each with its key for an ID, as a scoring configuration's custom signals
//! are, in a map keyed by their names. Every definition here is built inline, over real operations
//! of the embedded spec.

use rbx_web::spec::Spec;
use serde_json::json;

use super::*;

const CONFIG: &str =
    "GET apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}";
const CONFIGS: &str = "GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}";

/// A kind named by the project whose items are the custom signals of one scoring configuration,
/// with `{extra}` as more properties.
fn signals(extra: &str) -> String {
    format!(
        r#"
kind: demo
section: demos
parent: experience
id: label
list:
  op: {CONFIG}
  params: {{ scoringConfigurationId: abc }}
  items: /scoringConfiguration/customSignals
  id: $key
properties:
  weight:
    type: number
    read: item:/weight
  kind:
    type: string
    read: item:/customSignalType
{extra}"#
    )
}

/// The custom signals of every scoring configuration of the experience, each keeping the
/// configuration it is in.
fn grouped(extra: &str) -> String {
    format!(
        r#"
kind: demo
section: demos
parent: experience
id: label
list:
  op: {CONFIGS}
  params: {{ universeId: $experience.id }}
  groups: /scoringConfigurations
  items: /customSignals
  keep: {{ scoringConfiguration: /id }}
  id: $key
properties:
  scoringConfiguration:
    type: string
    read: item:/scoringConfiguration
  weight:
    type: number
    read: item:/weight
{extra}"#
    )
}

fn invalid(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an invalid definition, found {other:?}"),
    }
}

fn pairs(problems: Vec<ContractProblem>) -> Vec<(String, String)> {
    problems.into_iter().map(|p| (p.kind, p.location)).collect()
}

// ------------------------------------------------------------------ the key

#[test]
fn the_id_may_be_the_key_of_each_member() {
    let d = Definition::from_yaml_str(&signals("")).unwrap();
    let list = d.list.as_ref().unwrap();
    assert!(list.over_members());
    assert_eq!(list.id, "$key");
    assert_eq!(list.items, "/scoringConfiguration/customSignals");
    // The same definition with the ID read from a field is not one.
    let by_field = signals("").replace("id: $key", "id: /name");
    assert!(
        !Definition::from_yaml_str(&by_field)
            .unwrap()
            .list
            .unwrap()
            .over_members()
    );
}

#[test]
fn the_members_may_be_the_items_of_each_group() {
    let d = Definition::from_yaml_str(&grouped("")).unwrap();
    let list = d.list.as_ref().unwrap();
    assert!(list.over_members());
    assert_eq!(list.groups.as_deref(), Some("/scoringConfigurations"));
    assert_eq!(list.items, "/customSignals");
    assert_eq!(
        list.keep,
        [("scoringConfiguration".to_owned(), "/id".to_owned())]
    );
}

#[test]
fn the_key_is_the_id_and_nothing_else_may_be_written_as_a_key() {
    // `$key` stands for the key only in `id`: a pointer there that starts with `$` is nothing else.
    for (what, text, location) in [
        (
            "items",
            signals("").replace("items: /scoringConfiguration/customSignals", "items: $key"),
            "list.items",
        ),
        (
            "where",
            signals("").replace("  id: $key\n", "  id: $key\n  where: { $key: x }\n"),
            "list.where.$key",
        ),
        (
            "a property read",
            signals("").replace("read: item:/weight", "read: item:$key"),
            "properties.weight.read",
        ),
        (
            "a spelling",
            signals("").replace("id: $key", "id: $keys"),
            "list.id",
        ),
    ] {
        let (found, message) = invalid(&text);
        assert_eq!(found, location, "{what}: {message}");
    }
}

#[test]
fn a_list_in_groups_keeps_a_field_of_the_group_beside_the_members() {
    // What each item keeps of its group is still a field of the item.
    let d = Definition::from_yaml_str(&grouped(
        "  also:\n    type: string\n    read: item:/scoringConfiguration\n",
    ))
    .unwrap();
    assert_eq!(d.properties.len(), 3);
}

// ------------------------------------------------------------------ the contract

#[test]
fn the_definition_is_checked_against_the_schema_of_the_members() {
    let spec = Spec::embedded().unwrap();
    assert_eq!(
        validate(&Definition::from_yaml_str(&signals("")).unwrap(), &spec),
        []
    );
    assert_eq!(
        validate(&Definition::from_yaml_str(&grouped("")).unwrap(), &spec),
        []
    );
    // Every field of a custom signal the survey names is in the schema of the members.
    for field in [
        "name",
        "weight",
        "description",
        "customSignalType",
        "playerCategoricalSignalConfiguration/playerAttribute/id",
        "playerCategoricalSignalConfiguration/curveType",
        "serverCategoricalSignalConfiguration/serverAttribute/id",
        "serverCategoricalSignalConfiguration/comparisonType",
        "serverCategoricalSignalConfiguration/constantValue",
        "serverNumericalSignalConfiguration/maxRelevantDifference",
        "playerNumericalSignalConfiguration/aggregation/aggregationFunction",
    ] {
        let text = signals(&format!(
            "  more:\n    type: string\n    read: item:/{field}\n"
        ));
        let d = Definition::from_yaml_str(&text).unwrap();
        assert_eq!(validate(&d, &spec), [], "{field}");
    }
}

#[test]
fn a_field_the_members_do_not_have_is_an_unknown_pointer() {
    let spec = Spec::embedded().unwrap();
    for text in [
        signals("  more:\n    type: string\n    read: item:/nope\n"),
        grouped("  more:\n    type: string\n    read: item:/nope\n"),
    ] {
        let d = Definition::from_yaml_str(&text).unwrap();
        assert_eq!(
            pairs(validate(&d, &spec)),
            [(
                "unknown-pointer".to_owned(),
                "properties.more.read".to_owned()
            )]
        );
    }
    // What the group does not have cannot be kept, so the item has no such member either.
    let text = grouped("").replace("/id }", "/nope }");
    let d = Definition::from_yaml_str(&text).unwrap();
    assert_eq!(
        pairs(validate(&d, &spec)),
        [
            (
                "unknown-pointer".to_owned(),
                "list.keep.scoringConfiguration".to_owned()
            ),
            (
                "unknown-pointer".to_owned(),
                "properties.scoringConfiguration.read".to_owned()
            ),
        ]
    );
}

#[test]
fn the_key_needs_an_object_in_the_schema() {
    let spec = Spec::embedded().unwrap();
    // `scoringConfigurations` is a list, whose elements have no key.
    let text = signals("")
        .replace(CONFIG, CONFIGS)
        .replace("scoringConfigurationId: abc", "universeId: $experience.id")
        .replace(
            "/scoringConfiguration/customSignals",
            "/scoringConfigurations",
        );
    let d = Definition::from_yaml_str(&text).unwrap();
    let problems: Vec<ContractProblem> = validate(&d, &spec)
        .into_iter()
        .filter(|p| p.kind == "bad-list")
        .collect();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].location, "list.id");
    assert!(
        problems[0].message.contains("$key") && problems[0].message.contains("array"),
        "{}",
        problems[0].message
    );
}

#[test]
fn an_object_listed_without_the_key_says_how_to_list_its_members() {
    let spec = Spec::embedded().unwrap();
    let text = signals("").replace("id: $key", "id: /name");
    let d = Definition::from_yaml_str(&text).unwrap();
    let problems: Vec<ContractProblem> = validate(&d, &spec)
        .into_iter()
        .filter(|p| p.kind == "bad-list")
        .collect();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].location, "list.items");
    assert!(
        problems[0].message.contains("$key"),
        "{}",
        problems[0].message
    );
}

#[test]
fn a_list_of_an_array_is_as_it_was() {
    let spec = Spec::embedded().unwrap();
    let text = r#"
kind: demo
section: demos
parent: experience
id: label
list:
  op: GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}
  params: { universeId: $experience.id }
  items: /scoringConfigurations
  id: /id
properties:
  name:
    type: string
    read: item:/name
"#;
    assert_eq!(
        validate(&Definition::from_yaml_str(text).unwrap(), &spec),
        []
    );
}

#[test]
fn a_filter_reads_the_fields_of_the_member() {
    let spec = Spec::embedded().unwrap();
    let text = signals("").replace(
        "  id: $key\n",
        "  id: $key\n  where: { /customSignalType: ServerNumerical }\n  except: { /weight: 0 }\n",
    );
    let d = Definition::from_yaml_str(&text).unwrap();
    let list = d.list.as_ref().unwrap();
    assert_eq!(
        list.filters,
        [("/customSignalType".to_owned(), json!("ServerNumerical"))]
    );
    assert_eq!(validate(&d, &spec), []);
    let bad = text.replace("/customSignalType: ServerNumerical", "/nope: x");
    let d = Definition::from_yaml_str(&bad).unwrap();
    assert_eq!(
        pairs(validate(&d, &spec)),
        [("unknown-pointer".to_owned(), "list.where./nope".to_owned())]
    );
}
