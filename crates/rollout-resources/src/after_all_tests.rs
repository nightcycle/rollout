//! Round 14, fix 1: a call that goes last, and a `write-when` that chooses between calls with a
//! body ("A call that goes last" and "A property's `write`" in `docs/13`).
//!
//! The definition is written inline over the pinned spec's advertising operations: it is a
//! stand-in for any kind whose value chooses between calls, one of which must wait for the others.
//! Nothing here is run against Roblox.

use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

/// A gate has a `stop` and a `go`, each a call of one operation. The status chooses between them,
/// and `go` goes after every other call, though it is written second.
const GATE: &str = r#"
kind: gate
section: gates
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
  stop:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
  go:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
    after-all: going first would change what the others limit
  main:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
  tail:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
properties:
  name:
    type: string
    read: main:/name
    write: main:/name
  budget.amountMicros:
    type: string
    read: main:/budget/amountMicros
    write: tail:/budget/amountMicros
  status:
    type: enum
    read: main:/status
    money: [active]
    write-when:
      paused: stop:/status
      active: go:/status
    values:
      - { name: active, wire: ACTIVE }
      - { name: paused, wire: PAUSED }
"#;

fn gate() -> Definition {
    Definition::from_yaml_str(GATE).unwrap()
}

fn with(from: &str, to: &str) -> String {
    assert!(GATE.contains(from), "`{from}` is not in the definition");
    GATE.replacen(from, to, 1)
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn ctx() -> ParamContext<'static> {
    ParamContext {
        id: Some("77"),
        experience_id: Some("5"),
        parent_id: Some("5"),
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

fn order(definition: &Definition, items: &[(&str, Value)]) -> Vec<String> {
    let (calls, left) = plan_update(definition, &desired(items), &ctx()).unwrap();
    assert!(left.is_empty(), "{left:?}");
    calls.into_iter().map(|c| c.target).collect()
}

fn contract(definition: &Definition) -> Vec<(String, String)> {
    validate(definition, &Spec::embedded().unwrap())
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect()
}

fn wr(target: &str, pointer: &str) -> WriteRef {
    WriteRef {
        target: target.to_owned(),
        pointer: pointer.to_owned(),
    }
}

// ------------------------------------------------------------------------------ the key

#[test]
fn the_definition_is_valid_against_the_pinned_spec() {
    assert_eq!(contract(&gate()), []);
}

#[test]
fn after_all_is_a_sentence_on_an_update_target_and_nothing_else_has_it() {
    let d = gate();
    let after: Vec<(&str, Option<&str>)> = d
        .update
        .iter()
        .map(|(name, target)| (name.as_str(), target.after_all.as_deref()))
        .collect();
    assert_eq!(
        after,
        [
            ("stop", None),
            ("go", Some("going first would change what the others limit")),
            ("main", None),
            ("tail", None)
        ]
    );
}

#[test]
fn after_all_must_be_text_and_not_empty() {
    let (location, message) = parse_err(&with(
        "after-all: going first would change what the others limit",
        "after-all: true",
    ));
    assert_eq!(location, "update.go.after-all");
    assert!(message.starts_with("expected text"), "{message}");
    let (location, message) = parse_err(&with(
        "after-all: going first would change what the others limit",
        "after-all: \"\"",
    ));
    assert_eq!(location, "update.go.after-all");
    assert_eq!(message, "must not be empty");
}

#[test]
fn after_all_is_refused_on_create_and_on_remove_with_its_location() {
    let on_create = with(
        "update:\n",
        "create:\n  op: POST apis/ads-management/v1/campaigns\n  body: json\n  id: /id\n  after-all: no\nupdate:\n",
    );
    let (location, message) = parse_err(&on_create);
    assert_eq!(location, "create.after-all");
    assert_eq!(message, "`after-all` is only allowed on an update target");
    let on_remove = with(
        "properties:\n",
        "remove:\n  op: PATCH apis/ads-management/v1/campaigns/{id}\n  params: { id: $id }\n  body: json\n  after-all: no\nproperties:\n",
    );
    let (location, message) = parse_err(&on_remove);
    assert_eq!(location, "remove.after-all");
    assert_eq!(message, "`after-all` is only allowed on an update target");
}

#[test]
fn the_contract_says_it_of_a_definition_built_another_way() {
    let mut d = gate();
    d.create = Some(TargetDef {
        op: "POST apis/ads-management/v1/campaigns".to_owned(),
        params: Vec::new(),
        body: BodyKind::Json,
        mask: None,
        id: Some("/id".to_owned()),
        id_from: Vec::new(),
        identity: None,
        costs_robux: false,
        spends_money: false,
        fixed: Vec::new(),
        wait: None,
        then: None,
        whole: false,
        after_all: Some("no".to_owned()),
        after_changes: None,
        even_if_unsaved: false,
        failed: None,
        judged_by_read: false,
        caution: None,
        not_found_is_not_gone: None,
        confirmed_by: None,
        replace_after_listed: false,
        approved_when: None,
        warn_when: None,
        only_when: Vec::new(),
        starts_as: Vec::new(),
        chunked: None,
    });
    assert_eq!(
        contract(&d)
            .into_iter()
            .filter(|(kind, _)| kind == "bad-write")
            .collect::<Vec<_>>(),
        [("bad-write".to_owned(), "create.after-all".to_owned())]
    );
}

// ------------------------------------------------------------------------- the order of calls

#[test]
fn a_call_that_goes_last_is_made_after_the_others_wherever_it_is_written() {
    let d = gate();
    // `go` is written before `main` and `tail`, and goes after both.
    assert_eq!(
        order(
            &d,
            &[
                ("status", json!("active")),
                ("budget.amountMicros", json!("3000000")),
                ("name", json!("Autumn Sale")),
            ]
        ),
        ["main", "tail", "go"]
    );
    // The other value chooses the call that is not marked, which stays where it is written: first.
    assert_eq!(
        order(
            &d,
            &[
                ("status", json!("paused")),
                ("budget.amountMicros", json!("3000000")),
                ("name", json!("Autumn Sale")),
            ]
        ),
        ["stop", "main", "tail"]
    );
    // Alone it is the only call.
    assert_eq!(order(&d, &[("status", json!("active"))]), ["go"]);
}

#[test]
fn calls_that_go_last_keep_the_order_they_are_written_in_among_themselves() {
    let text = with(
        "  tail:\n    op: PATCH apis/ads-management/v1/campaigns/{id}\n    params: { id: $id }\n    body: json\n",
        "  tail:\n    op: PATCH apis/ads-management/v1/campaigns/{id}\n    params: { id: $id }\n    body: json\n    after-all: the tail waits too\n",
    );
    let d = Definition::from_yaml_str(&text).unwrap();
    let all = [
        ("status", json!("active")),
        ("budget.amountMicros", json!("3000000")),
        ("name", json!("Autumn Sale")),
    ];
    assert_eq!(order(&d, &all), ["main", "go", "tail"]);
    // The targets the calls would go to are the same, with the same order, from `update_targets`.
    let changed = desired(&all);
    let (targets, left) = update_targets(&d, &changed).unwrap();
    assert!(left.is_empty());
    assert_eq!(targets, ["main", "go", "tail"]);
}

// ---------------------------------------------------- `write-when` with a field to write

#[test]
fn a_write_when_entry_may_name_a_field_of_a_json_body() {
    let d = gate();
    let status = d.property("status").unwrap();
    assert!(status.write.is_empty());
    assert_eq!(
        status.write_when,
        [
            (json!("paused"), wr("stop", "/status")),
            (json!("active"), wr("go", "/status"))
        ]
    );
    assert_eq!(status.write_targets(), ["stop", "go"]);
    assert!(status.is_written());
}

#[test]
fn a_value_is_written_at_the_field_of_the_call_it_chooses_and_in_no_other() {
    let d = gate();
    let go =
        plan_update_target(&d, &desired(&[("status", json!("active"))]), "go", &ctx()).unwrap();
    assert_eq!(go.properties, ["status"]);
    match &go.body {
        WriteBody::Json(body) => assert_eq!(body, &json!({"status": "ACTIVE"})),
        other => panic!("expected a json body, got {other:?}"),
    }
    assert!(go.spends_money, "a resume commits money: {go:?}");
    let stop =
        plan_update_target(&d, &desired(&[("status", json!("paused"))]), "stop", &ctx()).unwrap();
    assert_eq!(stop.properties, ["status"]);
    match &stop.body {
        WriteBody::Json(body) => assert_eq!(body, &json!({"status": "PAUSED"})),
        other => panic!("expected a json body, got {other:?}"),
    }
    assert!(!stop.spends_money, "a pause does not: {stop:?}");
    // The call the value did not choose carries nothing of it.
    let none =
        plan_update_target(&d, &desired(&[("status", json!("paused"))]), "go", &ctx()).unwrap();
    assert!(none.properties.is_empty(), "{none:?}");
    match &none.body {
        WriteBody::Json(body) => assert_eq!(body, &json!({})),
        other => panic!("expected a json body, got {other:?}"),
    }
}

#[test]
fn a_value_no_entry_names_is_written_by_no_call() {
    // The enum has two values, and the value of a third would be left over: the plan says it cannot
    // be written. A definition that gives `status` a value that no entry names leaves it unwritten.
    let text = with(
        "      - { name: paused, wire: PAUSED }\n",
        "      - { name: paused, wire: PAUSED }\n      - { name: stopped, wire: STOPPED }\n",
    );
    let d = Definition::from_yaml_str(&text).unwrap();
    let (calls, left) = plan_update(&d, &desired(&[("status", json!("stopped"))]), &ctx()).unwrap();
    assert!(calls.is_empty());
    assert_eq!(left, ["status"]);
}

#[test]
fn an_entry_may_name_a_target_or_a_field_in_one_map() {
    let text = "kind: thing\nsingleton: true\nread:\n  main: { op: GET x/ID }\nupdate:\n  json: { op: PATCH x/ID, body: json }\n  off: { op: POST x/ID/off, body: none }\nproperties:\n  mode:\n    type: boolean\n    read: main:/mode\n    write-when: { true: 'json:/mode', false: off }\n";
    let d = Definition::from_yaml_str(text).unwrap();
    assert_eq!(
        d.property("mode").unwrap().write_when,
        [
            (json!(true), wr("json", "/mode")),
            (json!(false), wr("off", ""))
        ]
    );
}

// --------------------------------- what loading refuses of an entry that names a field

/// The gate with one more property, `other`, whose `write-when` has one entry, `entry`.
fn other_with(entry: &str) -> String {
    format!("{GATE}  other:\n    type: string\n    write-when: {{ x: '{entry}' }}\n")
}

#[test]
fn an_entry_with_nothing_after_the_colon_is_refused() {
    // A target that has a `json` body is told what a pointer into it must name...
    let (location, message) = parse_err(&other_with("stop:"));
    assert_eq!(location, "properties.other.write-when.x");
    assert_eq!(message, "a pointer into a json body must name a field");
    // ...and any other is told what the entry may be.
    let (location, message) = parse_err(&other_with("gone:"));
    assert_eq!(location, "properties.other.write-when.x");
    assert_eq!(
        message,
        "expected a target name, or `target:/pointer` with a field after the colon"
    );
}

#[test]
fn a_field_of_a_target_with_a_mask_a_whole_target_or_another_body_is_refused() {
    // The target has a mask: what shares a field is written together, which only `write` says.
    let masked = with(
        "  tail:\n    op: PATCH apis/ads-management/v1/campaigns/{id}\n    params: { id: $id }\n    body: json\n",
        "  tail:\n    op: PATCH apis/ads-management/v1/campaigns/{id}\n    params: { id: $id }\n    body: json\n    mask: updateMask\n",
    )
    .replace("paused: stop:/status", "paused: tail:/status");
    let (location, message) = parse_err(&masked);
    assert_eq!(location, "properties.status.write-when.paused");
    assert!(message.contains("with a `mask`"), "{message}");
    let whole = with(
        "  tail:\n    op: PATCH apis/ads-management/v1/campaigns/{id}\n    params: { id: $id }\n    body: json\n",
        "  tail:\n    op: PATCH apis/ads-management/v1/campaigns/{id}\n    params: { id: $id }\n    body: json\n    whole: true\n",
    )
    .replace("paused: stop:/status", "paused: tail:/status");
    let (location, message) = parse_err(&whole);
    assert_eq!(location, "properties.status.write-when.paused");
    assert!(message.contains("`whole` target"), "{message}");
    for (body, said) in [
        ("multipart", "`body: multipart`"),
        ("none", "`body: none`"),
        ("raw", "`body: raw`"),
    ] {
        let other = with(
            "  tail:\n    op: PATCH apis/ads-management/v1/campaigns/{id}\n    params: { id: $id }\n    body: json\n",
            &format!(
                "  tail:\n    op: PATCH apis/ads-management/v1/campaigns/{{id}}\n    params: {{ id: $id }}\n    body: {body}\n"
            ),
        )
        .replace("paused: stop:/status", "paused: tail:/status");
        let (location, message) = parse_err(&other);
        assert_eq!(location, "properties.status.write-when.paused", "{body}");
        assert!(message.contains(said), "{body}: {message}");
    }
}

#[test]
fn a_field_that_is_the_whole_body_or_a_position_in_a_list_is_refused() {
    let whole = with("paused: stop:/status", "paused: stop:/");
    let (location, message) = parse_err(&whole);
    assert_eq!(location, "properties.status.write-when.paused");
    assert_eq!(
        message,
        "`write-when` writes a value at a field, not as the whole body"
    );
    let position = with("paused: stop:/status", "paused: stop:/status/0");
    let (_, message) = parse_err(&position);
    assert_eq!(
        message,
        "`write-when` writes a value at a field of an object, not at a position in a list"
    );
}

#[test]
fn remove_cannot_be_written_to_by_an_entry() {
    let text = with("paused: stop:/status", "paused: remove:/status");
    let (location, message) = parse_err(&text);
    assert_eq!(location, "properties.status.write-when.paused");
    assert_eq!(message, "`remove` is reserved and cannot be written to");
}

// ---------------------------------------------- what the contract says of a definition built by hand

/// A definition whose `status` entry for `active` is `entry`, put there by hand, as a definition
/// that was not loaded from text can have it.
fn with_entry_by_hand(entry: WriteRef) -> Definition {
    let mut d = gate();
    let (_, status) = d
        .properties
        .iter_mut()
        .find(|(name, _)| name == "status")
        .unwrap();
    for (key, found) in status.write_when.iter_mut() {
        if key == &json!("active") {
            *found = entry.clone();
        }
    }
    d
}

#[test]
fn the_contract_says_where_an_entry_that_names_a_field_cannot_go() {
    // A target with `body: none` takes no fields.
    let mut d = with_entry_by_hand(wr("off", "/status"));
    d.update.push((
        "off".to_owned(),
        TargetDef {
            body: BodyKind::None,
            after_all: None,
            ..d.update[0].1.clone()
        },
    ));
    let found = contract(&d);
    assert_eq!(
        found,
        [(
            "bad-write".to_owned(),
            "properties.status.write-when[1]".to_owned()
        )]
    );
    // A masked target does, and so does a whole one.
    for (mask, whole) in [(Some("updateMask".to_owned()), false), (None, true)] {
        let mut d = with_entry_by_hand(wr("tail", "/status"));
        if let Some((_, tail)) = d.update.iter_mut().find(|(name, _)| name == "tail") {
            tail.mask = mask.clone();
            tail.whole = whole;
        }
        let found: Vec<(String, String)> = contract(&d)
            .into_iter()
            .filter(|(_, location)| location == "properties.status.write-when[1]")
            .collect();
        assert_eq!(
            found,
            [(
                "bad-write".to_owned(),
                "properties.status.write-when[1]".to_owned()
            )],
            "{mask:?} {whole}"
        );
    }
}

#[test]
fn the_contract_checks_the_field_against_the_request_of_the_call() {
    let d = with_entry_by_hand(wr("go", "/noSuchField"));
    assert_eq!(
        contract(&d),
        [(
            "unknown-write-pointer".to_owned(),
            "properties.status.write-when[1]".to_owned()
        )]
    );
    // A target that is not there is as it was for a name.
    let d = with_entry_by_hand(wr("gone", "/status"));
    assert_eq!(
        contract(&d),
        [(
            "unknown-target".to_owned(),
            "properties.status.write-when[1]".to_owned()
        )]
    );
    let d = with_entry_by_hand(wr("create", "/status"));
    assert_eq!(
        contract(&d),
        [(
            "bad-write".to_owned(),
            "properties.status.write-when[1]".to_owned()
        )]
    );
}

#[test]
fn a_name_that_selects_a_target_with_a_body_is_still_refused() {
    let d = with_entry_by_hand(wr("go", ""));
    assert_eq!(
        contract(&d),
        [(
            "bad-write".to_owned(),
            "properties.status.write-when[1]".to_owned()
        )]
    );
}

/// The experience update, with no mask, requires `/templateRootPlace` in its request. A target
/// that nothing writes it to can never make the call right, and a field that only a `write-when`
/// entry writes is written all the same.
#[test]
fn a_field_only_a_write_when_entry_writes_counts_as_written_for_what_roblox_requires() {
    let text = |writer: &str| {
        format!(
            "kind: experience\nsingleton: true\nread:\n  cloud:\n    op: GET apis/cloud/v2/universes/{{universeId}}\n    params: {{ universeId: $id }}\nupdate:\n  cloud:\n    op: PATCH apis/cloud/v2/universes/{{universeId}}\n    params: {{ universeId: $id }}\n    body: json\nproperties:\n  root:\n    type: string\n    read: cloud:/templateRootPlace\n    {writer}\n"
        )
    };
    let problems = |text: &str| contract(&Definition::from_yaml_str(text).unwrap());
    // Written by a `write`: nothing is missing.
    assert_eq!(problems(&text("write: cloud:/templateRootPlace")), []);
    // Written by a `write-when` entry alone: nothing is missing either.
    assert_eq!(
        problems(&text("write-when: { main: 'cloud:/templateRootPlace' }")),
        []
    );
    // Written at another field: the required one is still missing.
    assert_eq!(
        problems(&text("write-when: { main: 'cloud:/visibility' }")),
        [("missing-required".to_owned(), "update.cloud".to_owned())]
    );
}
