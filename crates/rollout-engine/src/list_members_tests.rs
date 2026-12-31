//! Tests for "A list over a map's members" in `docs/13`, through the reader: a response that holds
//! its items as the members of an object is read as one list of items, each with the key of its
//! member for an ID, and, in a list in groups, each keeping the fields of its group the definition
//! asks for. The definitions are written inline over the pinned spec's scoring configurations,
//! whose custom signals are such a map; no built-in kind is used.

use rbx_web::http::Method;
use rbx_web::lenient::Warnings;
use rollout_resources::Definition;
use serde_json::{Value, json};

use crate::reader::{ContextRead, EngineError, ListRead, ReadContext, list_items, list_read};
use crate::testing::routed_client;

const CONTEXT: ReadContext<'static> = ReadContext {
    experience_id: "100",
    parent_id: Some("100"),
};

const ONE: &str = "scoring-configuration/abc";
const ALL: &str = "scoring-configurations/100";

/// The custom signals of the configuration `abc`, with `{extra}` as more of the `list` key.
fn signals(extra: &str) -> Definition {
    Definition::from_yaml_str(&format!(
        "kind: signal\nsection: signals\nparent: experience\nid: label\nlist:\n  op: GET apis/matchmaking-api/v1/matchmaking/scoring-configuration/{{scoringConfigurationId}}\n  params: {{ scoringConfigurationId: abc }}\n  items: /scoringConfiguration/customSignals\n  id: $key\n{extra}properties:\n  weight:\n    type: number\n    read: item:/weight\n    read-only: true\n"
    ))
    .unwrap()
}

/// The custom signals of every configuration of the experience, each keeping its configuration.
fn grouped(extra: &str) -> Definition {
    Definition::from_yaml_str(&format!(
        "kind: signal\nsection: signals\nparent: experience\nid: label\nlist:\n  op: GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{{universeId}}\n  params: {{ universeId: $experience.id }}\n  groups: /scoringConfigurations\n  items: /customSignals\n  keep: {{ scoringConfiguration: /id }}\n  id: $key\n{extra}properties:\n  scoringConfiguration:\n    type: string\n    read: item:/scoringConfiguration\n    read-only: true\n  weight:\n    type: number\n    read: item:/weight\n    read-only: true\n"
    ))
    .unwrap()
}

fn one(signals: Value) -> Value {
    json!({"scoringConfiguration": {"id": "abc", "name": "Casual", "customSignals": signals}})
}

fn configuration(id: &str, signals: Value) -> Value {
    json!({"id": id, "name": id, "customSignals": signals})
}

fn all(configurations: Vec<Value>) -> Value {
    json!({"scoringConfigurations": configurations})
}

async fn read_whole(
    definition: &Definition,
    fragment: &str,
    response: Value,
) -> Result<(ListRead, Warnings), EngineError> {
    let (client, transport) = routed_client();
    transport.route_json(Method::Get, fragment, 200, response);
    let mut warnings = Warnings::new();
    let read = list_read(
        &client,
        definition,
        &CONTEXT,
        &ContextRead::default(),
        &mut warnings,
    )
    .await?;
    Ok((read, warnings))
}

async fn items(definition: &Definition, fragment: &str, response: Value) -> Vec<(String, Value)> {
    let (client, transport) = routed_client();
    transport.route_json(Method::Get, fragment, 200, response);
    let mut warnings = Warnings::new();
    list_items(
        &client,
        definition,
        &CONTEXT,
        &ContextRead::default(),
        &mut warnings,
    )
    .await
    .unwrap()
    .into_iter()
    .map(|item| (item.id, item.item))
    .collect()
}

#[tokio::test]
async fn each_member_is_an_item_with_its_key_for_an_id_in_the_order_of_the_response() {
    let found = items(
        &signals(""),
        ONE,
        one(json!({
            "skill": {"name": "skill", "weight": 8.0},
            "rank": {"name": "rank", "weight": 2.0},
        })),
    )
    .await;
    let ids: Vec<&str> = found.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["skill", "rank"]);
    // An item is the member as Roblox gave it: the key is its ID and is no field of it.
    assert_eq!(found[0].1, json!({"name": "skill", "weight": 8.0}));
    assert_eq!(found[1].1, json!({"name": "rank", "weight": 2.0}));
}

#[tokio::test]
async fn the_key_is_the_id_whatever_the_member_says_its_name_is() {
    let found = items(
        &signals(""),
        ONE,
        one(json!({"skill": {"name": "another", "weight": 1}})),
    )
    .await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, "skill");
}

#[tokio::test]
async fn a_key_made_of_digits_or_with_a_slash_is_an_id_as_any_other() {
    let found = items(
        &signals(""),
        ONE,
        one(json!({"007": {"weight": 1}, "a/b~c": {"weight": 2}})),
    )
    .await;
    let ids: Vec<&str> = found.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["007", "a/b~c"]);
}

#[tokio::test]
async fn an_empty_map_is_a_whole_list_of_no_items_and_a_missing_one_proves_nothing() {
    let (read, _) = read_whole(&signals(""), ONE, one(json!({}))).await.unwrap();
    assert!(read.items.is_empty());
    assert!(read.complete && read.items_whole);
    assert!(read.shows_absent("skill"));
    for body in [
        json!({"scoringConfiguration": {"id": "abc"}}),
        json!({"scoringConfiguration": {"id": "abc", "customSignals": null}}),
    ] {
        let (read, _) = read_whole(&signals(""), ONE, body).await.unwrap();
        assert!(read.items.is_empty());
        // The map is not there: Roblox may leave out an empty one, and no signal is shown gone.
        assert!(!read.complete);
        assert!(!read.shows_absent("skill"));
    }
}

#[tokio::test]
async fn a_value_that_is_not_an_object_fails_the_list() {
    for body in [
        one(json!(["a", "b"])),
        one(json!("none")),
        one(json!(4)),
        one(json!(true)),
    ] {
        let error = read_whole(&signals(""), ONE, body).await.unwrap_err();
        let EngineError::List { kind, message } = error else {
            panic!("expected a list error");
        };
        assert_eq!(kind, "signal");
        assert!(
            message.contains("/scoringConfiguration/customSignals") && message.contains("map"),
            "{message}"
        );
    }
}

#[tokio::test]
async fn a_member_that_is_not_an_object_is_still_an_item() {
    let found = items(&signals(""), ONE, one(json!({"a": 5, "b": null, "c": "x"}))).await;
    let kinds: Vec<(&str, &Value)> = found.iter().map(|(id, v)| (id.as_str(), v)).collect();
    assert_eq!(
        kinds,
        [("a", &json!(5)), ("b", &json!(null)), ("c", &json!("x"))]
    );
}

#[tokio::test]
async fn a_key_with_no_text_is_an_item_with_no_usable_id() {
    let (read, warnings) = read_whole(
        &signals(""),
        ONE,
        one(json!({"": {"weight": 1}, "  ": {"weight": 2}, "ok": {"weight": 3}})),
    )
    .await
    .unwrap();
    let ids: Vec<&str> = read.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["ok"]);
    assert!(!read.items_whole);
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    // A list that is asked whether an item is there cannot be trusted with a row it could not name.
    assert!(!read.complete);
}

#[tokio::test]
async fn where_and_except_test_the_fields_of_each_member() {
    let definition =
        signals("  where: { /customSignalType: ServerNumerical }\n  except: { /weight: 0 }\n");
    let found = items(
        &definition,
        ONE,
        one(json!({
            "a": {"customSignalType": "ServerNumerical", "weight": 1},
            "b": {"customSignalType": "PlayerNumerical", "weight": 1},
            "c": {"customSignalType": "ServerNumerical", "weight": 0},
            "d": {"customSignalType": "ServerNumerical", "weight": 4},
        })),
    )
    .await;
    let ids: Vec<&str> = found.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["a", "d"]);
    // The rows a filter leaves out are still rows Roblox returned, so the list shows them there.
    let (read, _) = read_whole(
        &definition,
        ONE,
        one(json!({"b": {"customSignalType": "PlayerNumerical", "weight": 1}})),
    )
    .await
    .unwrap();
    assert!(read.items.is_empty());
    assert!(!read.shows_absent("b"));
    assert!(read.shows_absent("z"));
}

#[tokio::test]
async fn every_group_has_its_members_and_each_item_keeps_the_field_of_its_group() {
    let found = items(
        &grouped(""),
        ALL,
        all(vec![
            configuration("c1", json!({"skill": {"weight": 8}, "rank": {"weight": 2}})),
            configuration("c2", json!({"gap": {"weight": 5}})),
            configuration("c3", json!({})),
        ]),
    )
    .await;
    let ids: Vec<&str> = found.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["skill", "rank", "gap"]);
    assert_eq!(
        found[0].1,
        json!({"weight": 8, "scoringConfiguration": "c1"})
    );
    assert_eq!(found[1].1["scoringConfiguration"], "c1");
    assert_eq!(found[2].1["scoringConfiguration"], "c2");
}

#[tokio::test]
async fn a_name_that_two_groups_both_hold_fails_the_list() {
    // The call that follows would name the wrong configuration: rollout cannot tell which one the
    // item is in.
    let error = read_whole(
        &grouped(""),
        ALL,
        all(vec![
            configuration("c1", json!({"skill": {"weight": 8}})),
            configuration("c2", json!({"skill": {"weight": 3}})),
        ]),
    )
    .await
    .unwrap_err();
    let EngineError::List { message, .. } = error else {
        panic!("expected a list error");
    };
    assert!(
        message.contains("`skill`") && message.contains("two groups"),
        "{message}"
    );
}

#[tokio::test]
async fn a_group_with_no_map_has_no_items_and_proves_nothing_of_any() {
    let (read, _) = read_whole(
        &grouped(""),
        ALL,
        json!({"scoringConfigurations": [
            {"id": "c1", "name": "c1"},
            {"id": "c2", "name": "c2", "customSignals": {"gap": {"weight": 5}}},
        ]}),
    )
    .await
    .unwrap();
    let ids: Vec<&str> = read.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["gap"]);
    assert!(!read.complete);
}

#[tokio::test]
async fn a_group_whose_map_is_not_an_object_fails_the_list_with_its_position() {
    let error = read_whole(
        &grouped(""),
        ALL,
        all(vec![
            configuration("c1", json!({"skill": {"weight": 8}})),
            configuration("c2", json!(["not", "a", "map"])),
        ]),
    )
    .await
    .unwrap_err();
    let EngineError::List { message, .. } = error else {
        panic!("expected a list error");
    };
    assert!(message.contains("group 2"), "{message}");
}

#[tokio::test]
async fn the_same_rows_returned_again_are_listed_once() {
    // A list that is read in more than one page lists a row once however often it comes back; here
    // the one page is a map whose members are the rows, so a repeat can only come from the
    // groups holding the same configuration twice.
    let (read, _) = read_whole(
        &grouped(""),
        ALL,
        all(vec![
            configuration("c1", json!({"skill": {"weight": 8}})),
            configuration("c1", json!({"skill": {"weight": 8}})),
        ]),
    )
    .await
    .unwrap();
    assert_eq!(read.items.len(), 1);
}

/// A list in groups says which groups the response had, each with what it keeps of itself, whether or not an
/// item is in it: the places an environment has (round 26: an additional import never takes a label for an item of
/// another place when the label's own place is one of them).
#[tokio::test]
async fn a_list_in_groups_says_every_group_it_had_an_empty_one_included() {
    let (read, _) = read_whole(
        &grouped(""),
        ALL,
        all(vec![
            configuration("cfg-empty", json!({})),
            configuration("cfg-full", json!({"skill": {"weight": 1.0}})),
        ]),
    )
    .await
    .unwrap();
    assert_eq!(
        read.groups,
        [
            vec![("scoringConfiguration".to_owned(), json!("cfg-empty"))],
            vec![("scoringConfiguration".to_owned(), json!("cfg-full"))]
        ]
    );
    assert_eq!(read.items.len(), 1);
}

#[tokio::test]
async fn a_list_that_is_not_in_groups_has_no_groups() {
    let (read, _) = read_whole(&signals(""), ONE, one(json!({"skill": {"weight": 1.0}})))
        .await
        .unwrap();
    assert!(read.groups.is_empty());
}
