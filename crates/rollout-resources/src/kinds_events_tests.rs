//! Tests for the definitions of game events and matchmaking.

use std::collections::BTreeSet;

use rollout_lenient::Warnings;
use rollout_spec::Spec;
use serde_json::{Value, json};

use super::*;

fn event() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/event.yml")).unwrap()
}

fn player() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/player-attribute.yml")).unwrap()
}

fn server() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/server-attribute.yml")).unwrap()
}

fn scoring() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/scoring-configuration.yml")).unwrap()
}

fn context() -> ParamContext<'static> {
    ParamContext {
        id: Some("abc"),
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: &[],
    }
}

fn sources(name: &str, value: Value) -> Sources {
    let mut s = Sources::new();
    s.insert(name, value);
    s
}

fn observed(definition: &Definition, s: &Sources) -> Vec<(String, Observed)> {
    let mut warnings = Warnings::new();
    let out = observe(definition, s, "test", &mut warnings);
    assert!(warnings.is_empty(), "unexpected warnings");
    out
}

fn source_names(definition: &Definition) -> Vec<&str> {
    definition.read.iter().map(|(n, _)| n.as_str()).collect()
}

fn update_names(definition: &Definition) -> Vec<&str> {
    definition.update.iter().map(|(n, _)| n.as_str()).collect()
}

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

fn property_names(d: &Definition) -> Vec<&str> {
    d.properties.iter().map(|(n, _)| n.as_str()).collect()
}

fn all() -> [Definition; 4] {
    [event(), player(), server(), scoring()]
}

fn json_body(body: &WriteBody) -> &Value {
    let WriteBody::Json(v) = body else {
        panic!("expected a json body, found {body:?}");
    };
    v
}

#[test]
fn all_definitions_match_the_pinned_spec() {
    let spec = Spec::embedded().unwrap();
    for d in all() {
        assert_eq!(validate(&d, &spec), [], "{}", d.kind);
    }
}

#[test]
fn shapes() {
    let e = event();
    assert_eq!(e.kind, "event");
    assert_eq!(e.section.as_deref(), Some("events"));
    assert_eq!(e.parent.as_deref(), Some("experience"));
    assert_eq!(source_names(&e), ["main"]);
    assert_eq!(update_names(&e), ["main"]);
    assert!(e.create.is_some());
    assert!(matches!(&e.remove, RemoveDef::Call(t)
        if t.body == BodyKind::None
            && t.op == "DELETE apis/virtual-events/v3/game-events/{eventId}"));
    let list = e.list.as_ref().unwrap();
    assert_eq!(list.items, "/gameEvents");
    assert_eq!(list.id, "/id");
    let page = list.page.as_ref().unwrap();
    assert_eq!(page.param, "pageToken");
    assert_eq!(page.next, "/nextPageToken");

    for (d, kind, section, listed) in [
        (
            player(),
            "playerAttribute",
            "playerAttributes",
            "/playerAttributeSchema",
        ),
        (
            server(),
            "serverAttribute",
            "serverAttributes",
            "/serverAttributeSchema",
        ),
    ] {
        assert_eq!(d.kind, kind);
        assert_eq!(d.section.as_deref(), Some(section));
        assert_eq!(d.parent.as_deref(), Some("experience"));
        assert!(d.read.is_empty());
        assert!(reads_item(&d, None));
        assert_eq!(update_names(&d), ["main"]);
        assert!(d.create.is_some());
        assert!(matches!(&d.remove, RemoveDef::Call(t) if t.body == BodyKind::None));
        let list = d.list.as_ref().unwrap();
        assert_eq!(list.items, listed);
        assert_eq!(list.id, "/id");
        assert!(list.page.is_none());
    }

    let s = scoring();
    assert_eq!(s.kind, "scoringConfiguration");
    assert_eq!(s.section.as_deref(), Some("scoringConfigurations"));
    assert_eq!(s.parent.as_deref(), Some("experience"));
    assert_eq!(source_names(&s), ["scoring"]);
    assert_eq!(update_names(&s), ["main"]);
    assert!(s.create.is_some());
    assert!(matches!(&s.remove, RemoveDef::Call(t) if t.body == BodyKind::None));
    let list = s.list.as_ref().unwrap();
    assert_eq!(list.items, "/scoringConfigurations");
    assert_eq!(list.id, "/id");
}

#[test]
fn every_writable_property_has_a_write() {
    for d in all() {
        for (name, property) in &d.properties {
            assert!(
                property.read_only || !property.write.is_empty(),
                "{} `{name}` is neither read-only nor written",
                d.kind
            );
        }
    }
    // Read-only on an event: the localised display text and the thumbnail flag.
    let e = event();
    let read_only: Vec<&str> = e
        .properties
        .iter()
        .filter(|(_, p)| p.read_only)
        .map(|(n, _)| n.as_str())
        .collect();
    assert_eq!(
        read_only,
        [
            "displayTitle",
            "displaySubtitle",
            "displayDescription",
            "allThumbnailsCreated"
        ]
    );
    // An attribute's name and data type are fixed at create: the PATCH bodies have no field for them.
    for d in [player(), server()] {
        for name in ["name", "dataType"] {
            let p = &d.properties.iter().find(|(n, _)| n == name).unwrap().1;
            assert_eq!(p.write.len(), 1);
            assert_eq!(p.write[0].target, "create");
        }
    }
}

#[test]
fn property_lists() {
    assert_eq!(
        property_names(&event()),
        [
            "title",
            "subtitle",
            "description",
            "tagline",
            "startTime",
            "endTime",
            "visibility",
            "featuringStatus",
            "placeId",
            "displayTitle",
            "displaySubtitle",
            "displayDescription",
            "allThumbnailsCreated"
        ]
    );
    let d = scoring();
    let weights: Vec<&str> = d
        .properties
        .iter()
        .map(|(n, _)| n.as_str())
        .filter(|n| n.starts_with("weights."))
        .collect();
    assert_eq!(weights.len(), 9);
    assert!(!weights.contains(&"weights.invalid"));
}

#[test]
fn event_label_and_observe() {
    let d = event();
    let item = json!({
        "id": "77",
        "title": "Summer Festival",
        "displayTitle": "Summer Festival",
        "subtitle": "Join us",
        "displaySubtitle": "Join us",
        "description": "A long event",
        "displayDescription": "A long event",
        "startTime": "2027-06-01T00:00:00Z",
        "endTime": "2027-06-08T00:00:00Z",
        "universeId": 5,
        "placeId": 1234,
        "host": {"hostType": "user", "hostId": 9, "hostName": "x", "hasVerifiedBadge": false},
        "visibility": "public",
        "featuringStatus": "enabled",
        "tagline": "Summer!",
        "categories": [{"category": "festival", "rank": 0}],
        "thumbnails": [{"mediaId": 3, "rank": 0}],
        "allThumbnailsCreated": true,
        "createTime": "2027-01-01T00:00:00Z",
        "updateTime": "2027-01-02T00:00:00Z"
    });
    let s = sources("main", item);
    assert_eq!(suggest_label(&d, &s, &BTreeSet::new()), "summerFestival");
    let k = |n: &str, v: Value| (n.to_owned(), Observed::Known(v));
    assert_eq!(
        observed(&d, &s),
        [
            k("title", json!("Summer Festival")),
            k("subtitle", json!("Join us")),
            k("description", json!("A long event")),
            k("tagline", json!("Summer!")),
            k("startTime", json!("2027-06-01T00:00:00Z")),
            k("endTime", json!("2027-06-08T00:00:00Z")),
            k("visibility", json!("public")),
            k("featuringStatus", json!("enabled")),
            k("placeId", json!(1234)),
            k("displayTitle", json!("Summer Festival")),
            k("displaySubtitle", json!("Join us")),
            k("displayDescription", json!("A long event")),
            k("allThumbnailsCreated", json!(true)),
        ]
    );
}

#[test]
fn event_update_call() {
    let (calls, left) = plan_update(
        &event(),
        &desired(&[("visibility", json!("private"))]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "main");
    assert_eq!(
        call.op,
        "PATCH apis/virtual-events/v3/game-events/{eventId}"
    );
    assert_eq!(call.params.get("eventId"), Some(&json!("abc")));
    assert_eq!(call.params.len(), 1);
    assert_eq!(call.body, WriteBody::Json(json!({"visibility": "private"})));
}

#[test]
fn event_create_call() {
    let (call, left) = plan_create(
        &event(),
        &desired(&[
            ("title", json!("Summer Festival")),
            ("subtitle", json!("Join us")),
            ("description", json!("A long event")),
            ("tagline", json!("Summer!")),
            ("startTime", json!("2027-06-01T00:00:00Z")),
            ("endTime", json!("2027-06-08T00:00:00Z")),
            ("visibility", json!("moderated")),
            ("featuringStatus", json!("disabled")),
            ("placeId", json!(1234)),
        ]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(call.target, "create");
    assert_eq!(
        call.op,
        "POST apis/virtual-events/v3/universes/{universeId}/game-events"
    );
    assert_eq!(call.params.get("universeId"), Some(&json!("5")));
    assert_eq!(call.params.len(), 1);
    assert_eq!(call.id_pointer.as_deref(), Some("/id"));
    assert!(!call.costs_robux);
    assert_eq!(
        call.body,
        WriteBody::Json(json!({
            "title": "Summer Festival",
            "subtitle": "Join us",
            "description": "A long event",
            "tagline": "Summer!",
            "startTime": "2027-06-01T00:00:00Z",
            "endTime": "2027-06-08T00:00:00Z",
            "visibility": "moderated",
            "featuringStatus": "disabled",
            "placeId": 1234
        }))
    );
}

#[test]
fn event_remove_deletes_without_a_body() {
    let call = plan_remove(&event(), &context()).unwrap().unwrap();
    assert_eq!(call.target, "remove");
    assert_eq!(
        call.op,
        "DELETE apis/virtual-events/v3/game-events/{eventId}"
    );
    assert_eq!(call.params.get("eventId"), Some(&json!("abc")));
    assert_eq!(call.params.len(), 1);
    assert_eq!(call.body, WriteBody::None);
}

#[test]
fn event_list_asks_for_past_events_too() {
    let d = event();
    let list = d.list.as_ref().unwrap();
    let params = resolve_params(&list.params, &context()).unwrap();
    assert_eq!(params.get("universeId"), Some(&json!("5")));
    assert_eq!(params.get("pageSize"), Some(&json!(100)));
    assert_eq!(
        params.get("endsAfter"),
        Some(&json!("1970-01-01T00:00:00Z"))
    );
}

#[test]
fn player_attribute_label_and_observe() {
    let d = player();
    let item = json!({
        "id": "p1",
        "universeId": 5,
        "name": "Skill Rating",
        "dataType": "Number",
        "defaultValue": {
            "boolValue": false,
            "numericValue": 1500.0,
            "stringValue": "",
            "type": "Number"
        },
        "attributeValueLocation": {
            "locationCase": "DataStoreLocation",
            "dataStoreLocation": {
                "dataStoreName": "Ratings",
                "scope": "global",
                "keyTemplate": "{userId}",
                "valuePath": "elo"
            }
        },
        "createdTime": "2027-01-01T00:00:00Z",
        "updatedTime": "2027-01-02T00:00:00Z"
    });
    let s = sources("item", item);
    assert_eq!(suggest_label(&d, &s, &BTreeSet::new()), "skillRating");
    let k = |n: &str, v: Value| (n.to_owned(), Observed::Known(v));
    assert_eq!(
        observed(&d, &s),
        [
            k("name", json!("Skill Rating")),
            k("dataType", json!("Number")),
            k("defaultValue.boolValue", json!(false)),
            k("defaultValue.numericValue", json!(1500)),
            k("defaultValue.stringValue", json!("")),
            k("defaultValue.type", json!("Number")),
            k("valueLocation.locationCase", json!("DataStoreLocation")),
            k("valueLocation.dataStoreName", json!("Ratings")),
            k("valueLocation.scope", json!("global")),
            k("valueLocation.keyTemplate", json!("{userId}")),
            k("valueLocation.valuePath", json!("elo")),
        ]
    );
}

#[test]
fn player_attribute_calls() {
    let d = player();
    let (call, left) = plan_create(
        &d,
        &desired(&[
            ("name", json!("Skill")),
            ("dataType", json!("Number")),
            ("defaultValue.numericValue", json!(1000.0)),
            ("defaultValue.type", json!("Number")),
            ("valueLocation.locationCase", json!("DataStoreLocation")),
            ("valueLocation.dataStoreName", json!("Ratings")),
            ("valueLocation.scope", json!("global")),
            ("valueLocation.keyTemplate", json!("{userId}")),
            ("valueLocation.valuePath", json!("elo")),
        ]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(
        call.op,
        "POST apis/matchmaking-api/v1/matchmaking/player-attribute"
    );
    assert!(call.params.is_empty());
    assert_eq!(
        call.id_pointer.as_deref(),
        Some("/playerAttributeDefinition/id")
    );
    assert_eq!(
        call.body,
        WriteBody::Json(json!({
            "universeId": 5,
            "name": "Skill",
            "dataType": "Number",
            "defaultValue": {"numericValue": 1000.0, "type": "Number"},
            "attributeValueLocation": {
                "locationCase": "DataStoreLocation",
                "dataStoreLocation": {
                    "dataStoreName": "Ratings",
                    "scope": "global",
                    "keyTemplate": "{userId}",
                    "valuePath": "elo"
                }
            }
        }))
    );
    assert!(json_body(&call.body)["universeId"].is_u64());

    let (calls, left) = plan_update(
        &d,
        &desired(&[("defaultValue.numericValue", json!(1200.0))]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].op,
        "PATCH apis/matchmaking-api/v1/matchmaking/player-attribute/{attributeId}"
    );
    assert_eq!(calls[0].params.get("attributeId"), Some(&json!("abc")));
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({"attributeId": "abc", "defaultValue": {"numericValue": 1200.0}}))
    );

    let call = plan_remove(&d, &context()).unwrap().unwrap();
    assert_eq!(
        call.op,
        "DELETE apis/matchmaking-api/v1/matchmaking/player-attribute/{attributeId}"
    );
    assert_eq!(call.params.get("attributeId"), Some(&json!("abc")));
    assert_eq!(call.params.len(), 1);
    assert_eq!(call.body, WriteBody::None);
}

#[test]
fn name_and_data_type_cannot_be_updated() {
    let (calls, left) =
        plan_update(&player(), &desired(&[("name", json!("Other"))]), &context()).unwrap();
    assert!(calls.is_empty());
    assert_eq!(left.len(), 1);
}

#[test]
fn server_attribute_label_and_observe() {
    let d = server();
    let item = json!({
        "id": "s1",
        "universeId": 5,
        "name": "Region",
        "dataType": "String",
        "defaultValue": {
            "sourceCase": "Constant",
            "constant": {
                "boolValue": false,
                "numericValue": 0.0,
                "stringValue": "eu",
                "type": "String"
            },
            "playerAttributeReference": {"id": "p1"}
        },
        "createdTime": "2027-01-01T00:00:00Z",
        "updatedTime": "2027-01-02T00:00:00Z"
    });
    let s = sources("item", item);
    assert_eq!(suggest_label(&d, &s, &BTreeSet::new()), "region");
    let k = |n: &str, v: Value| (n.to_owned(), Observed::Known(v));
    assert_eq!(
        observed(&d, &s),
        [
            k("name", json!("Region")),
            k("dataType", json!("String")),
            k("defaultValue.sourceCase", json!("Constant")),
            k("defaultValue.constant.boolValue", json!(false)),
            k("defaultValue.constant.numericValue", json!(0)),
            k("defaultValue.constant.stringValue", json!("eu")),
            k("defaultValue.constant.type", json!("String")),
            k("defaultValue.playerAttributeReference", json!("p1")),
        ]
    );
}

#[test]
fn server_attribute_calls() {
    let d = server();
    let (call, left) = plan_create(
        &d,
        &desired(&[
            ("name", json!("Region")),
            ("dataType", json!("String")),
            ("defaultValue.sourceCase", json!("Constant")),
            ("defaultValue.constant.stringValue", json!("eu")),
            ("defaultValue.constant.type", json!("String")),
            ("defaultValue.playerAttributeReference", json!("p1")),
        ]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(
        call.op,
        "POST apis/matchmaking-api/v1/matchmaking/server-attribute"
    );
    assert_eq!(
        call.id_pointer.as_deref(),
        Some("/playerAttributeDefinition/id")
    );
    assert_eq!(
        call.body,
        WriteBody::Json(json!({
            "universeId": 5,
            "name": "Region",
            "dataType": "String",
            "defaultValue": {
                "sourceCase": "Constant",
                "constant": {"stringValue": "eu", "type": "String"},
                "playerAttributeReference": {"id": "p1"}
            }
        }))
    );

    let (calls, left) = plan_update(
        &d,
        &desired(&[("defaultValue.constant.stringValue", json!("us"))]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(
        calls[0].op,
        "PATCH apis/matchmaking-api/v1/matchmaking/server-attribute/{attributeId}"
    );
    assert_eq!(
        calls[0].body,
        WriteBody::Json(
            json!({"attributeId": "abc", "defaultValue": {"constant": {"stringValue": "us"}}})
        )
    );

    let call = plan_remove(&d, &context()).unwrap().unwrap();
    assert_eq!(
        call.op,
        "DELETE apis/matchmaking-api/v1/matchmaking/server-attribute/{attributeId}"
    );
    assert_eq!(call.params.get("attributeId"), Some(&json!("abc")));
    assert_eq!(call.body, WriteBody::None);
}

const SIGNALS: [&str; 9] = [
    "Occupancy",
    "Age",
    "Language",
    "Latency",
    "PreferredPlayers",
    "VoiceChat",
    "DeviceType",
    "PlayHistory",
    "TextChat",
];

fn scoring_body() -> Value {
    let mut weights = serde_json::Map::new();
    for (i, name) in std::iter::once("Invalid").chain(SIGNALS).enumerate() {
        weights.insert(
            name.to_owned(),
            json!({"weight": i as f64 * 0.5, "signalType": name}),
        );
    }
    json!({"scoringConfiguration": {
        "id": "c1",
        "name": "Casual Play",
        "signalWeights": weights,
        "customSignals": {},
        "createdTime": "2027-01-01T00:00:00Z",
        "updatedTime": "2027-01-02T00:00:00Z"
    }})
}

#[test]
fn scoring_label_and_observe() {
    let d = scoring();
    let s = sources("scoring", scoring_body());
    assert_eq!(suggest_label(&d, &s, &BTreeSet::new()), "casualPlay");
    let out = observed(&d, &s);
    // The name and nine weights; the write-only template is not observed.
    assert_eq!(out.len(), 10);
    assert_eq!(
        out[0],
        ("name".to_owned(), Observed::Known(json!("Casual Play")))
    );
    assert_eq!(
        out[1],
        ("weights.occupancy".to_owned(), Observed::Known(json!(0.5)))
    );
    assert_eq!(
        out[9],
        ("weights.textChat".to_owned(), Observed::Known(json!(4.5)))
    );
}

#[test]
fn scoring_calls() {
    let d = scoring();
    let (call, left) = plan_create(
        &d,
        &desired(&[
            ("name", json!("Casual Play")),
            ("weights.occupancy", json!(2.0)),
            ("weights.latency", json!(1.5)),
            ("template", json!("NotApplicable")),
        ]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(
        call.op,
        "POST apis/matchmaking-api/v1/matchmaking/scoring-configuration"
    );
    assert!(call.params.is_empty());
    assert_eq!(call.id_pointer.as_deref(), Some("/scoringConfiguration/id"));
    assert!(!call.costs_robux);
    assert_eq!(
        call.body,
        WriteBody::Json(json!({
            "universeId": 5,
            "name": "Casual Play",
            "matchmakingSignalWeights": {"Occupancy": 2.0, "Latency": 1.5},
            "template": "NotApplicable"
        }))
    );

    let (calls, left) = plan_update(
        &d,
        &desired(&[("weights.preferredPlayers", json!(3.0))]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].op,
        "PATCH apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}"
    );
    assert_eq!(
        calls[0].params.get("scoringConfigurationId"),
        Some(&json!("abc"))
    );
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({
            "scoringConfigurationId": "abc",
            "matchmakingSignalWeights": {"PreferredPlayers": 3.0}
        }))
    );

    let call = plan_remove(&d, &context()).unwrap().unwrap();
    assert_eq!(
        call.op,
        "DELETE apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}"
    );
    assert_eq!(
        call.params.get("scoringConfigurationId"),
        Some(&json!("abc"))
    );
    assert_eq!(call.params.len(), 1);
    assert_eq!(call.body, WriteBody::None);
}

#[test]
fn template_is_write_only() {
    let d = scoring();
    let p = &d
        .properties
        .iter()
        .find(|(n, _)| n == "template")
        .unwrap()
        .1;
    assert!(p.read.is_empty());
    assert_eq!(p.write.len(), 1);
    assert_eq!(p.write[0].target, "create");
}
