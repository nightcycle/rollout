//! Tests for the definition of an event hosted by a group, and for the change to `event` that goes
//! with it.
//!
//! Roblox gives an event one host field, which names a user or a group. `event.yml` manages the
//! events a user hosts and leaves out those a group hosts; `group-event.yml` manages those a group
//! hosts and takes the group's ID as a property that is written when the event is created. These
//! tests check the contract, the shape, that no event is claimed by both kinds, and the bodies of
//! the calls.

use std::collections::BTreeSet;

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const LIST: &str = "GET apis/virtual-events/v3/universes/{universeId}/game-events";
const READ: &str = "GET apis/virtual-events/v3/game-events/{eventId}";
const CREATE: &str = "POST apis/virtual-events/v3/universes/{universeId}/game-events";
const UPDATE: &str = "PATCH apis/virtual-events/v3/game-events/{eventId}";
const DELETE: &str = "DELETE apis/virtual-events/v3/game-events/{eventId}";

fn group_event() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/group-event.yml")).unwrap()
}

fn event() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/event.yml")).unwrap()
}

fn context() -> ParamContext<'static> {
    ParamContext {
        id: Some("77"),
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

fn json_body(call: &WriteCall) -> &Value {
    match &call.body {
        WriteBody::Json(value) => value,
        other => panic!("expected a json body, got {other:?}"),
    }
}

fn names(d: &Definition) -> Vec<&str> {
    d.properties.iter().map(|(n, _)| n.as_str()).collect()
}

/// An event as Roblox answers for one, with every field of the spec's `GameEventResponse`.
fn event_body(id: &str, host_type: &str, host_id: u64) -> Value {
    json!({
        "id": id,
        "title": "Summer Festival",
        "displayTitle": "Summer Festival",
        "subtitle": "Join us",
        "displaySubtitle": "Join us",
        "description": "A long event",
        "displayDescription": "A long event",
        "startTime": "2027-06-01T00:00:00+00:00",
        "endTime": "2027-06-08T00:00:00+00:00",
        "universeId": 5,
        "placeId": 1234,
        "host": {
            "hostType": host_type,
            "hostId": host_id,
            "hostName": "Builders",
            "hasVerifiedBadge": false
        },
        "visibility": "public",
        "featuringStatus": "enabled",
        "tagline": "Summer!",
        "categories": [{"category": "festival", "rank": 0}],
        "categoriesUpdated": null,
        "scheduledConfigs": null,
        "thumbnails": [{"mediaId": 3, "rank": 0}],
        "allThumbnailsCreated": true,
        "userRsvpStatus": "none",
        "createTime": "2027-01-01T00:00:00+00:00",
        "updateTime": "2027-01-02T00:00:00+00:00"
    })
}

#[test]
fn both_match_the_pinned_spec() {
    let spec = Spec::embedded().unwrap();
    assert_eq!(validate(&group_event(), &spec), []);
    assert_eq!(validate(&event(), &spec), []);
}

#[test]
fn it_is_built_in_after_the_icon_kind() {
    let all = builtin().unwrap();
    let at = |kind: &str| all.iter().position(|d| d.kind == kind).unwrap();
    assert_eq!(at("groupEvent"), at("icon") + 1);
    assert_eq!(all[at("groupEvent")], group_event());
    assert_eq!(all[at("event")], event());
    assert_eq!(
        builtin_definition("groupEvent").unwrap().unwrap(),
        group_event()
    );
}

#[test]
fn it_has_the_shape_the_file_says() {
    let d = group_event();
    assert_eq!(d.kind, "groupEvent");
    assert_eq!(d.section.as_deref(), Some("groupEvents"));
    assert_eq!(d.parent.as_deref(), Some("experience"));
    // Roblox hands out the ID, so the label is the project's choice, made from the title.
    assert!(!d.id_is_label());
    assert!(!d.singleton);
    assert!(d.example_label.is_none());
    assert!(d.context.is_empty());
    assert!(d.order.is_none());
    let label = d.label.as_ref().unwrap();
    assert!(label.fixed.is_empty());
    assert_eq!(
        label.from,
        Some(ReadRef {
            source: "main".to_owned(),
            pointer: "/title".to_owned()
        })
    );
    let sources: Vec<(&str, &str)> = d
        .read
        .iter()
        .map(|(n, s)| (n.as_str(), s.op.as_str()))
        .collect();
    assert_eq!(sources, [("main", READ)]);
    assert!(!d.source("main").unwrap().optional);
    assert!(!d.source("main").unwrap().anonymous);
    let updates: Vec<(&str, &str, BodyKind)> = d
        .update
        .iter()
        .map(|(n, t)| (n.as_str(), t.op.as_str(), t.body))
        .collect();
    assert_eq!(updates, [("main", UPDATE, BodyKind::Json)]);
    let create = d.create.as_ref().unwrap();
    assert_eq!(create.op, CREATE);
    assert_eq!(create.body, BodyKind::Json);
    assert_eq!(create.id.as_deref(), Some("/id"));
    assert!(!create.costs_robux);
    assert!(create.fixed.is_empty());
    // Roblox deletes an event for good: the definition removes by calling it.
    let RemoveDef::Call(remove) = &d.remove else {
        panic!("removal is a call, found {:?}", d.remove);
    };
    assert_eq!(remove.op, DELETE);
    assert_eq!(remove.body, BodyKind::None);
    assert!(remove.fixed.is_empty());

    let list = d.list.as_ref().unwrap();
    assert_eq!(list.op, LIST);
    assert_eq!(list.items, "/gameEvents");
    assert_eq!(list.id, "/id");
    let page = list.page.as_ref().unwrap();
    assert_eq!(page.param, "pageToken");
    assert_eq!(page.next, "/nextPageToken");
    assert!(!list.anonymous);
    assert_eq!(
        list.filters,
        [("/host/hostType".to_owned(), json!("group"))]
    );
    assert!(list.except.is_empty());
    let params = resolve_params(&list.params, &context()).unwrap();
    assert_eq!(
        Value::Object(params),
        json!({"universeId": "5", "pageSize": 100, "endsAfter": "1970-01-01T00:00:00Z"})
    );
}

#[test]
fn event_leaves_out_what_a_group_hosts_and_changes_nothing_else_about_its_list() {
    let list = event().list.unwrap();
    assert_eq!(list.op, LIST);
    assert_eq!(list.items, "/gameEvents");
    assert_eq!(list.id, "/id");
    assert!(list.filters.is_empty());
    assert_eq!(list.except, [("/host/hostType".to_owned(), json!("group"))]);
    // The filter reads no context value, so listing events still needs nothing else.
    assert!(!listing_uses_context(&event()));
    assert!(!listing_uses_context(&group_event()));
    let params = resolve_params(&list.params, &context()).unwrap();
    assert_eq!(
        Value::Object(params),
        json!({"universeId": "5", "pageSize": 100, "endsAfter": "1970-01-01T00:00:00Z"})
    );
}

#[test]
fn it_is_the_event_kind_with_a_group_filter_a_group_id_and_no_checked_mark() {
    let e = event();
    let g = group_event();
    assert_eq!(g.read, e.read);
    assert_eq!(g.create, e.create);
    assert_eq!(g.update, e.update);
    assert_eq!(g.remove, e.remove);
    assert_eq!(g.label, e.label);
    assert_eq!(g.parent, e.parent);
    assert_eq!(g.context, e.context);
    assert_eq!(g.order, e.order);
    assert_eq!(g.id, e.id);
    let (mut gl, mut el) = (g.list.clone().unwrap(), e.list.clone().unwrap());
    (gl.filters, gl.except) = (Vec::new(), Vec::new());
    (el.filters, el.except) = (Vec::new(), Vec::new());
    assert_eq!(gl, el);
    // Every property of `event` is there with the same type, read, write and default; none of
    // them is marked as checked, because nothing here has been run against Roblox.
    for (name, property) in &e.properties {
        let mut expected = property.clone();
        expected.verified = Verified::Documented;
        assert_eq!(g.property(name), Some(&expected), "{name}");
    }
    for (name, property) in &g.properties {
        assert_eq!(property.verified, Verified::Documented, "{name}");
        assert!(!property.omitted_when_unset, "{name}");
        assert!(property.omitted_at.is_none(), "{name}");
    }
    let extra: Vec<&str> = names(&g)
        .into_iter()
        .filter(|n| e.property(n).is_none())
        .collect();
    assert_eq!(extra, ["groupId"]);
    assert_eq!(names(&g)[0], "groupId");
    // The event kind itself keeps its checked marks.
    assert_eq!(e.property("title").unwrap().verified, Verified::Verified);
}

#[test]
fn the_group_id_is_read_from_the_host_and_written_when_the_event_is_created() {
    let d = group_event();
    let property = d.property("groupId").unwrap();
    assert_eq!(property.kind, PropertyKind::Integer);
    assert_eq!(
        property.read,
        [ReadRef {
            source: "main".to_owned(),
            pointer: "/host/hostId".to_owned()
        }]
    );
    assert_eq!(
        property.write,
        [WriteRef {
            target: "create".to_owned(),
            pointer: "/groupId".to_owned()
        }]
    );
    assert!(!property.read_only);
    assert!(!property.recreate, "a delete cannot be undone");
    assert!(property.default.is_none());
    let doubt = property.doubt.as_deref().unwrap();
    assert!(doubt.contains("authenticated user"), "{doubt}");
    assert!(
        doubt.contains("Caller lacks permission or quota is exhausted"),
        "{doubt}"
    );
    // No update target writes it: the host cannot be changed after the event is made.
    for (target, _) in &d.update {
        assert!(
            property.write.iter().all(|w| &w.target != target),
            "{target}"
        );
    }
}

#[test]
fn every_property_that_is_not_read_only_has_a_write() {
    for d in [group_event(), event()] {
        for (name, property) in &d.properties {
            assert!(
                property.read_only || !property.write.is_empty(),
                "{} `{name}` is neither read-only nor written",
                d.kind
            );
        }
    }
    // Read-only: the localised display text and the thumbnail flag, as for `event`.
    let group = group_event();
    let read_only: Vec<&str> = group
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
}

#[test]
fn the_property_list_is_the_events_with_the_group_first() {
    assert_eq!(
        names(&group_event()),
        [
            "groupId",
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
}

#[test]
fn the_spec_lets_the_two_kinds_be_told_apart_and_takes_the_group_only_at_creation() {
    let spec = Spec::embedded().unwrap();
    let fields = |op: &str, response: bool| {
        let transport = &spec.operation(op).unwrap().transports[0];
        if response {
            rbx_web::spec::response_fields(&spec, transport)
        } else {
            rbx_web::spec::request_fields(&spec, transport)
        }
    };
    // The list's rows and the single read both carry the host and its type.
    for (op, prefix) in [(LIST, "/gameEvents/[]"), (READ, "")] {
        let found = fields(op, true);
        let kind = |field: &str| found.get(&format!("{prefix}/host/{field}")).cloned();
        assert!(
            kind("hostType").is_some_and(|k| k.starts_with("enum(user|group)")),
            "{op}: {:?}",
            kind("hostType")
        );
        assert!(
            kind("hostId").is_some_and(|k| k.starts_with("integer(int64)")),
            "{op}: {:?}",
            kind("hostId")
        );
    }
    // The create takes the group, and the update does not.
    let group = fields(CREATE, false).get("/groupId").cloned();
    assert!(
        group
            .as_ref()
            .is_some_and(|k| k.starts_with("integer(int64)")),
        "{group:?}"
    );
    assert!(!fields(UPDATE, false).contains_key("/groupId"));
    assert!(
        fields(UPDATE, false)
            .keys()
            .all(|k| !k.starts_with("/host"))
    );

    // What the document says, which is what the `doubt` and the comments quote.
    let transport = &spec.operation(CREATE).unwrap().transports[0];
    let operation = spec.pointer(&transport.pointer).unwrap();
    let request = spec.resolve(&operation["requestBody"]["content"]["application/json"]["schema"]);
    let request = spec.resolve(&request["allOf"][0]);
    let group = &request["properties"]["groupId"];
    assert_eq!(group["type"], "integer");
    assert_eq!(group["format"], "int64");
    assert_eq!(
        group["description"],
        "Group host. When omitted, the authenticated user is the host."
    );
    assert_eq!(
        operation["responses"]["403"]["description"],
        "Caller lacks permission or quota is exhausted."
    );
    // The host's type is one of two values.
    let host =
        spec.resolve(
            &spec.resolve(&operation["responses"]["200"]["content"]["application/json"]["schema"])
                ["properties"]["host"]["allOf"][0],
        );
    let host_type = spec.resolve(&host["properties"]["hostType"]["allOf"][0]);
    assert_eq!(host_type["enum"], json!(["user", "group"]));
}

fn rows() -> Value {
    json!({"gameEvents": [
        event_body("1", "user", 9),
        event_body("2", "group", 9),
        event_body("3", "group", 4000),
        {"id": "4", "title": "No host", "host": null},
        {"id": "5", "title": "Host left out"},
        event_body("6", "Group", 7),
        event_body("7", "organisation", 7),
    ]})
}

fn listed(d: &Definition, response: &Value) -> Vec<String> {
    let list = d.list.as_ref().unwrap();
    response["gameEvents"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| list_item_matches(list, item, &[]).unwrap())
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn an_event_a_group_hosts_is_listed_by_one_kind_and_every_other_by_the_other() {
    let response = rows();
    assert_eq!(listed(&group_event(), &response), ["2", "3"]);
    // A user's events, an event with no host or a null one, and a type the kinds do not know stay
    // with `event`; the spelling must match exactly for a host to be a group.
    assert_eq!(listed(&event(), &response), ["1", "4", "5", "6", "7"]);
    // No event is claimed by both, and every event is claimed by one.
    let groups: BTreeSet<String> = listed(&group_event(), &response).into_iter().collect();
    let users: BTreeSet<String> = listed(&event(), &response).into_iter().collect();
    assert!(groups.is_disjoint(&users));
    assert_eq!(groups.len() + users.len(), 7);
}

#[test]
fn the_same_host_id_for_a_user_and_a_group_is_two_different_hosts() {
    // Event 1 is hosted by user 9 and event 2 by group 9: only the type tells them apart.
    let response = rows();
    let g = group_event();
    let list = g.list.as_ref().unwrap();
    let items = response["gameEvents"].as_array().unwrap();
    assert!(!list_item_matches(list, &items[0], &[]).unwrap());
    assert!(list_item_matches(list, &items[1], &[]).unwrap());
}

#[test]
fn the_group_id_and_every_other_property_are_observed_from_one_event() {
    let d = group_event();
    let mut sources = Sources::new();
    sources.insert("main", event_body("77", "group", 4000));
    let mut warnings = Warnings::new();
    let observed = observe(&d, &sources, "groupEvents.summerFestival", &mut warnings);
    assert!(warnings.is_empty());
    let known = |n: &str, v: Value| (n.to_owned(), Observed::Known(v));
    assert_eq!(
        observed,
        [
            known("groupId", json!(4000)),
            known("title", json!("Summer Festival")),
            known("subtitle", json!("Join us")),
            known("description", json!("A long event")),
            known("tagline", json!("Summer!")),
            known("startTime", json!("2027-06-01T00:00:00+00:00")),
            known("endTime", json!("2027-06-08T00:00:00+00:00")),
            known("visibility", json!("public")),
            known("featuringStatus", json!("enabled")),
            known("placeId", json!(1234)),
            known("categories", json!([{"category": "festival", "rank": 0}])),
            known("thumbnails", json!([{"mediaId": 3, "rank": 0}])),
            known("displayTitle", json!("Summer Festival")),
            known("displaySubtitle", json!("Join us")),
            known("displayDescription", json!("A long event")),
            known("allThumbnailsCreated", json!(true)),
        ]
    );
    assert_eq!(
        suggest_label(&d, &sources, &BTreeSet::new()),
        "summerFestival"
    );
    // The spec's fields are what the fixture has.
    let spec = Spec::embedded().unwrap();
    let transport = &spec.operation(READ).unwrap().transports[0];
    let top: BTreeSet<String> = rbx_web::spec::response_fields(&spec, transport)
        .into_keys()
        .filter(|p| p.matches('/').count() == 1)
        .map(|p| p.trim_start_matches('/').to_owned())
        .collect();
    let fixture: BTreeSet<String> = event_body("77", "group", 4000)
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(fixture, top);
}

#[test]
fn a_host_that_is_null_or_left_out_leaves_the_group_id_absent_or_unknown() {
    let d = group_event();
    let property = d.property("groupId").unwrap();
    let read = |body: Value| {
        let mut sources = Sources::new();
        sources.insert("main", body);
        let mut warnings = Warnings::new();
        let value = observe_property("groupId", property, &sources, "x", &mut warnings);
        (value, warnings.len())
    };
    // A null host is not set. Nothing says Roblox leaves the field out, so a missing one is not.
    assert_eq!(read(json!({"host": null})), (Observed::Absent, 0));
    assert_eq!(read(json!({})), (Observed::Unknown, 1));
    assert_eq!(
        read(json!({"host": {"hostType": "group"}})),
        (Observed::Unknown, 1)
    );
}

#[test]
fn creating_an_event_sends_the_group_with_every_other_property_as_json() {
    let values = desired(&[
        ("groupId", json!(4000)),
        ("title", json!("Summer Festival")),
        ("subtitle", json!("Join us")),
        ("description", json!("A long event")),
        ("tagline", json!("Summer!")),
        ("startTime", json!("2027-06-01T00:00:00Z")),
        ("endTime", json!("2027-06-08T00:00:00Z")),
        ("visibility", json!("public")),
        ("featuringStatus", json!("disabled")),
        ("placeId", json!(1234)),
        ("categories", json!([{"category": "festival", "rank": 0}])),
        ("thumbnails", json!([{"mediaId": 3, "rank": 0}])),
    ]);
    let (call, left) = plan_create(&group_event(), &values, &context()).unwrap();
    assert!(left.is_empty());
    assert_eq!(call.target, "create");
    assert_eq!(call.op, CREATE);
    assert_eq!(
        call.params,
        json!({"universeId": "5"}).as_object().unwrap().clone()
    );
    assert_eq!(call.id_pointer.as_deref(), Some("/id"));
    assert!(!call.costs_robux);
    assert_eq!(
        json_body(&call),
        &json!({
            "groupId": 4000,
            "title": "Summer Festival",
            "subtitle": "Join us",
            "description": "A long event",
            "tagline": "Summer!",
            "startTime": "2027-06-01T00:00:00Z",
            "endTime": "2027-06-08T00:00:00Z",
            "visibility": "public",
            "featuringStatus": "disabled",
            "placeId": 1234,
            "categories": [{"category": "festival", "rank": 0}],
            "thumbnails": [{"mediaId": 3, "rank": 0}]
        })
    );
    // The group's ID is a JSON number, as the spec types the field.
    assert!(json_body(&call)["groupId"].is_i64());
    assert_eq!(
        call.properties,
        [
            "groupId",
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
            "thumbnails"
        ]
    );
}

#[test]
fn a_create_without_a_group_says_nothing_of_a_host() {
    // The kind cannot require it: Roblox then makes the authenticated user the host.
    let (call, left) = plan_create(
        &group_event(),
        &desired(&[("title", json!("Summer Festival"))]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(json_body(&call), &json!({"title": "Summer Festival"}));
    assert!(json_body(&call).get("groupId").is_none());
}

#[test]
fn updating_the_title_sends_it_alone_and_the_group_cannot_be_updated() {
    let (calls, left) = plan_update(
        &group_event(),
        &desired(&[("title", json!("New title"))]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target, "main");
    assert_eq!(calls[0].op, UPDATE);
    assert_eq!(
        calls[0].params,
        json!({"eventId": "77"}).as_object().unwrap().clone()
    );
    assert_eq!(json_body(&calls[0]), &json!({"title": "New title"}));

    // A changed group is no change to send: the plan skips it as set only at creation.
    let (calls, left) = plan_update(
        &group_event(),
        &desired(&[("groupId", json!(4001)), ("title", json!("New title"))]),
        &context(),
    )
    .unwrap();
    assert_eq!(left, ["groupId"]);
    assert_eq!(calls.len(), 1);
    assert_eq!(json_body(&calls[0]), &json!({"title": "New title"}));
    let (calls, left) = plan_update(
        &group_event(),
        &desired(&[("groupId", json!(4001))]),
        &context(),
    )
    .unwrap();
    assert!(calls.is_empty());
    assert_eq!(left, ["groupId"]);
}

#[test]
fn removing_an_event_deletes_it_with_no_body() {
    let call = plan_remove(&group_event(), &context()).unwrap().unwrap();
    assert_eq!(call.target, "remove");
    assert_eq!(call.op, DELETE);
    assert_eq!(
        call.params,
        json!({"eventId": "77"}).as_object().unwrap().clone()
    );
    assert_eq!(call.body, WriteBody::None);
    assert!(!call.costs_robux);
}

#[test]
fn the_contract_flags_a_wrong_pointer_in_the_filter_or_the_group_read() {
    // Controls: the pointers into the host are checked against the response schema.
    let spec = Spec::embedded().unwrap();
    let mut wrong = group_event();
    wrong.list.as_mut().unwrap().filters = vec![("/host/kind".to_owned(), json!("group"))];
    let problems = validate(&wrong, &spec);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].location.starts_with("list"), "{problems:?}");

    let mut wrong = event();
    wrong.list.as_mut().unwrap().except = vec![("/hosts/hostType".to_owned(), json!("group"))];
    let problems = validate(&wrong, &spec);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].location.starts_with("list"), "{problems:?}");

    let mut wrong = group_event();
    let property = wrong
        .properties
        .iter_mut()
        .find(|(n, _)| n == "groupId")
        .unwrap();
    property.1.read[0].pointer = "/host/id".to_owned();
    let problems = validate(&wrong, &spec);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].location.contains("groupId"), "{problems:?}");
}
