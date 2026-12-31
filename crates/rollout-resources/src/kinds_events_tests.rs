//! Tests for the definitions of game events and matchmaking.

use std::collections::BTreeSet;

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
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
        fresh: &[],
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
            "categories",
            "thumbnails",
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

fn event_body() -> Value {
    json!({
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
    })
}

#[test]
fn event_label_and_observe() {
    let d = event();
    let s = sources("main", event_body());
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
            k("categories", json!([{"category": "festival", "rank": 0}])),
            k("thumbnails", json!([{"mediaId": 3, "rank": 0}])),
            k("displayTitle", json!("Summer Festival")),
            k("displaySubtitle", json!("Join us")),
            k("displayDescription", json!("A long event")),
            k("allThumbnailsCreated", json!(true)),
        ]
    );
}

#[test]
fn event_whole_values_have_matching_read_and_write_shapes() {
    let spec = Spec::embedded().unwrap();
    let definition = event();
    let read = spec.operation(&definition.read[0].1.op).unwrap();
    for name in ["categories", "thumbnails"] {
        let pointer = format!("/{name}");
        let subtree = |fields: std::collections::BTreeMap<String, String>| {
            fields
                .into_iter()
                .filter(|(path, _)| path == &pointer || path.starts_with(&format!("{pointer}/")))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let expected = subtree(rbx_web::spec::response_fields(&spec, &read.transports[0]));
        assert_eq!(expected.get(&pointer).map(String::as_str), Some("array"));
        for transport in &read.transports {
            assert_eq!(
                subtree(rbx_web::spec::response_fields(&spec, transport)),
                expected
            );
        }
        for target in [definition.create.as_ref().unwrap(), &definition.update[0].1] {
            for transport in &spec.operation(&target.op).unwrap().transports {
                assert_eq!(
                    subtree(rbx_web::spec::request_fields(&spec, transport)),
                    expected
                );
            }
        }
    }
}

#[test]
fn event_whole_values_compare_and_write_alongside_a_scalar() {
    let definition = event();
    let body = event_body();
    let live = observed(&definition, &sources("main", body.clone()));
    for (name, reordered) in [
        ("categories", json!([{"rank": 0, "category": "festival"}])),
        ("thumbnails", json!([{"rank": 0, "mediaId": 3}])),
    ] {
        let property = definition.property(name).unwrap();
        assert_eq!(property.kind, PropertyKind::Json);
        assert!(!property.read_only);
        assert!(!property.omitted_when_unset);
        assert!(property.default.is_none());
        assert_eq!(property.read.len(), 1);
        assert_eq!(property.read[0].source, "main");
        assert_eq!(property.read[0].pointer, format!("/{name}"));
        let observed = &live.iter().find(|(key, _)| key == name).unwrap().1;
        assert_eq!(compare(property, &reordered, observed), Difference::Same);

        // Empty arrays remain explicit values; this does not assert how Roblox applies them.
        for value in [body[name].clone(), json!([])] {
            let value = normalize_desired(name, property, &value).unwrap();
            let values = desired(&[(name, value.clone()), ("title", json!("Summer Festival"))]);
            let (create, left) = plan_create(&definition, &values, &context()).unwrap();
            assert!(left.is_empty());
            let (updates, left) = plan_update(&definition, &values, &context()).unwrap();
            assert!(left.is_empty());
            assert_eq!(updates.len(), 1);
            assert_eq!(create.target, "create");
            assert_eq!(updates[0].target, "main");
            for call in [&create, &updates[0]] {
                assert_eq!(
                    call.body,
                    WriteBody::Json(json!({name: value, "title": "Summer Festival"}))
                );
                assert_eq!(call.properties, ["title", name]);
            }
        }
    }
}

#[test]
fn event_whole_values_distinguish_empty_null_and_missing() {
    let definition = event();
    for name in ["categories", "thumbnails"] {
        let property = definition.property(name).unwrap();
        for (body, expected, warns) in [
            (json!({name: []}), Observed::Known(json!([])), false),
            (json!({name: null}), Observed::Absent, false),
            (json!({}), Observed::Unknown, true),
        ] {
            let mut warnings = Warnings::new();
            assert_eq!(
                observe_property(
                    name,
                    property,
                    &sources("main", body),
                    "test",
                    &mut warnings
                ),
                expected
            );
            assert_eq!(!warnings.is_empty(), warns);
        }
    }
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
    // The name, nine weights and the custom weights; the write-only template is not observed.
    assert_eq!(out.len(), 11);
    assert_eq!(
        out[10],
        ("customSignalWeights".to_owned(), Observed::Known(json!({})))
    );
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
fn a_signals_weight_is_the_configurations_to_write_through_its_update() {
    // Seen live on 2026-12-02: a signal's own create and update ignore the weight they are sent (a
    // signal made with weight 1 was listed at 0.0), and the configuration's update with
    // `customSignalWeights: {"skill": 1}` was taken, after which the signal was listed at 1.0. So the
    // project sets a signal's weight here, and `customSignals.<name>.weight` only reports it.
    let d = scoring();
    let weights = d.property("customSignalWeights").unwrap();
    assert!(!weights.read_only);
    assert_eq!(weights.read_only_note, None);
    assert_eq!(
        weights.write,
        [WriteRef {
            target: "main".to_owned(),
            pointer: "/customSignalWeights".to_owned(),
        }]
    );
    // Not by the create: a configuration that is just made has no signal to give a weight to, and
    // the update that follows a create carries what the create did not.
    assert!(!weights.written_to_create() && weights.is_written());
    assert_eq!(weights.write_targets(), ["main"]);
    assert_eq!(weights.default, Some(json!({})));
    assert_eq!(weights.each.as_deref(), Some("/weight"));
    // rollout's own write ran live on 2026-12-02 (a weight set, then a map that left the signal out),
    // and one thing about it was not tried.
    assert_eq!(weights.verified, Verified::Verified);
    let doubt = weights.doubt.as_deref().unwrap();
    assert!(doubt.contains("2026-12-02"), "{doubt}");
    assert!(
        doubt.contains("leaves out keeps the weight it had"),
        "{doubt}"
    );
    assert!(doubt.contains("does not exist yet"), "{doubt}");
    // The update sends the project's map, as one value, beside the configuration's ID.
    let (calls, left) = plan_update(
        &d,
        &desired(&[("customSignalWeights", json!({"skill": 1}))]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].properties, ["customSignalWeights"]);
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({
            "scoringConfigurationId": "abc",
            "customSignalWeights": {"skill": 1}
        }))
    );
    // A create carries none of it, and leaves it for the update that follows.
    let (call, left) = plan_create(
        &d,
        &desired(&[
            ("name", json!("Casual Play")),
            ("customSignalWeights", json!({"skill": 1})),
        ]),
        &context(),
    )
    .unwrap();
    assert_eq!(left, ["customSignalWeights"]);
    assert_eq!(
        call.body,
        WriteBody::Json(json!({"universeId": 5, "name": "Casual Play"}))
    );
}

#[test]
fn matchmaking_updates_require_and_can_send_every_writable_field_together() {
    let examples = [
        (
            player(),
            desired(&[
                ("defaultValue.boolValue", json!(false)),
                ("defaultValue.numericValue", json!(1200)),
                ("defaultValue.stringValue", json!("")),
                ("defaultValue.type", json!("Number")),
                ("valueLocation.locationCase", json!("DataStoreLocation")),
                ("valueLocation.dataStoreName", json!("Ratings")),
                ("valueLocation.scope", json!("global")),
                ("valueLocation.keyTemplate", json!("{userId}")),
                ("valueLocation.valuePath", json!("elo")),
            ]),
        ),
        (
            server(),
            desired(&[
                ("defaultValue.sourceCase", json!("Constant")),
                ("defaultValue.constant.boolValue", json!(false)),
                ("defaultValue.constant.numericValue", json!(0)),
                ("defaultValue.constant.stringValue", json!("us")),
                ("defaultValue.constant.type", json!("String")),
                ("defaultValue.playerAttributeReference", json!("p1")),
            ]),
        ),
        (
            scoring(),
            desired(&[
                ("name", json!("Casual Play")),
                ("weights.occupancy", json!(2)),
                ("weights.age", json!(0)),
                ("weights.language", json!(0)),
                ("weights.latency", json!(1.5)),
                ("weights.preferredPlayers", json!(3)),
                ("weights.voiceChat", json!(0)),
                ("weights.deviceType", json!(0)),
                ("weights.playHistory", json!(0)),
                ("weights.textChat", json!(0)),
                ("customSignalWeights", json!({})),
            ]),
        ),
    ];
    let spec = Spec::embedded().unwrap();
    for (definition, values) in examples {
        let target = &definition.update[0].1;
        assert!(target.whole && target.mask.is_none(), "{}", definition.kind);
        assert!(validate(&definition, &spec).is_empty());
        let names: Vec<_> = values.iter().map(|(name, _)| name.as_str()).collect();
        let writers: Vec<_> = definition
            .properties
            .iter()
            .filter(|(_, property)| property.write.iter().any(|write| write.target == "main"))
            .map(|(name, property)| {
                assert!(!property.read.is_empty(), "{}.{name}", definition.kind);
                name.as_str()
            })
            .collect();
        assert_eq!(writers, names);
        for name in &names {
            let companions: Vec<_> = names
                .iter()
                .copied()
                .filter(|other| other != name)
                .collect();
            assert_eq!(
                written_together(&definition, name),
                companions,
                "{}.{name}",
                definition.kind
            );
        }
        let (calls, left) = plan_update(&definition, &values, &context()).unwrap();
        assert!(left.is_empty());
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].properties, names);
        for (name, value) in &values {
            let write = definition
                .property(name)
                .unwrap()
                .write
                .iter()
                .find(|write| write.target == "main")
                .unwrap();
            assert_eq!(
                json_body(&calls[0].body).pointer(&write.pointer),
                Some(value),
                "{}.{name}",
                definition.kind
            );
        }
        if definition.kind == "scoringConfiguration" {
            let name = definition.property("name").unwrap();
            assert_eq!(
                name.write
                    .iter()
                    .map(|write| write.target.as_str())
                    .collect::<Vec<_>>(),
                ["create", "main"]
            );
            assert_eq!(json_body(&calls[0].body)["name"], "Casual Play");
        }
    }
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
