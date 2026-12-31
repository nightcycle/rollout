//! Round 16, fix 1: a call that goes out even when the save of a new item's ID failed
//! (`even-if-unsaved`, "A call that is sent when the ID of a new item could not be saved" in
//! `docs/13`).
//!
//! The definition is written inline over the pinned spec's advertising operations: it is a
//! stand-in for any kind that is created active and wants a pause straight after. Nothing here is
//! run against Roblox.

use rbx_web::spec::Spec;
use serde_json::json;

use super::*;

/// A gate has a `stop` and a `go`, each a call of one operation. The status chooses between them.
/// `stop` goes out even when the ID of a new gate could not be saved, and `go` waits for the others.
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
    even-if-unsaved: true
  go:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
    after-all: going first would change what the others limit
  main:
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
    write: main:/budget/amountMicros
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

fn contract(definition: &Definition) -> Vec<(String, String)> {
    validate(definition, &Spec::embedded().unwrap())
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect()
}

fn by_hand_create() -> TargetDef {
    TargetDef {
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
        after_all: None,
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
    }
}

// ------------------------------------------------------------------------------ the key

#[test]
fn the_definition_is_valid_against_the_pinned_spec() {
    assert_eq!(contract(&gate()), []);
}

#[test]
fn the_key_is_a_flag_of_an_update_target() {
    let d = gate();
    let marked: Vec<(&str, bool)> = d
        .update
        .iter()
        .map(|(name, target)| (name.as_str(), target.even_if_unsaved))
        .collect();
    assert_eq!(
        marked,
        [("stop", true), ("go", false), ("main", false)],
        "only the call that says so goes out unsaved"
    );
}

#[test]
fn false_is_the_same_as_leaving_it_out() {
    let text = with("even-if-unsaved: true", "even-if-unsaved: false");
    let d = Definition::from_yaml_str(&text).unwrap();
    assert!(d.update.iter().all(|(_, target)| !target.even_if_unsaved));
}

#[test]
fn the_key_must_be_true_or_false() {
    let (location, message) =
        parse_err(&with("even-if-unsaved: true", "even-if-unsaved: sometimes"));
    assert_eq!(location, "update.stop.even-if-unsaved");
    assert!(message.starts_with("expected true or false"), "{message}");
    let (location, message) = parse_err(&with("even-if-unsaved: true", "even-if-unsaved: \"\""));
    assert_eq!(location, "update.stop.even-if-unsaved");
    assert!(message.starts_with("expected true or false"), "{message}");
}

#[test]
fn the_key_is_refused_on_create_and_on_remove_with_its_location() {
    let on_create = with(
        "update:\n",
        "create:\n  op: POST apis/ads-management/v1/campaigns\n  body: json\n  id: /id\n  even-if-unsaved: true\nupdate:\n",
    );
    let (location, message) = parse_err(&on_create);
    assert_eq!(location, "create.even-if-unsaved");
    assert_eq!(
        message,
        "`even-if-unsaved` is only allowed on an update target"
    );
    let on_remove = with(
        "properties:\n",
        "remove:\n  op: PATCH apis/ads-management/v1/campaigns/{id}\n  params: { id: $id }\n  body: json\n  even-if-unsaved: true\nproperties:\n",
    );
    let (location, message) = parse_err(&on_remove);
    assert_eq!(location, "remove.even-if-unsaved");
    assert_eq!(
        message,
        "`even-if-unsaved` is only allowed on an update target"
    );
}

#[test]
fn a_call_cannot_both_wait_for_every_other_call_and_go_out_unsaved() {
    let text = with(
        "after-all: going first would change what the others limit",
        "after-all: going first would change what the others limit\n    even-if-unsaved: true",
    );
    let (location, message) = parse_err(&text);
    assert_eq!(location, "update.go.even-if-unsaved");
    assert!(
        message.contains("`even-if-unsaved` and `after-all` cannot be used together"),
        "{message}"
    );
}

#[test]
fn a_call_that_commits_money_loads_and_the_contract_says_it_is_not_one_to_send_unsaved() {
    // A patch file may name `paused` in a campaign's `money` (`a_patch_file_that_names_real_values_
    // loads_and_changes_what_is_held`), and the definition loads and means what it says: apply does
    // not send such a call without the ID saved, and the contract check says it is not one to mark.
    // A property marked `money` that is written to the call, whatever the value:
    let by_write = with(
        "    write: main:/budget/amountMicros
",
        "    money: true
    write: stop:/budget/amountMicros
",
    );
    let d = Definition::from_yaml_str(&by_write).unwrap();
    let found: Vec<(String, String)> = validate(&d, &Spec::embedded().unwrap())
        .into_iter()
        .filter(|p| p.location.ends_with("even-if-unsaved"))
        .map(|p| (p.kind, p.message))
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "bad-write");
    assert!(found[0].1.contains("`budget.amountMicros`"), "{found:?}");
    assert!(found[0].1.contains("commits no money"), "{found:?}");
    assert!(found[0].1.contains("marked `money`"), "{found:?}");

    // A value that chooses the call, when the value is one that `money` names: here the resume.
    let by_value = with("active: go:/status", "active: stop:/status");
    let d = Definition::from_yaml_str(&by_value).unwrap();
    let found: Vec<(String, String)> = validate(&d, &Spec::embedded().unwrap())
        .into_iter()
        .filter(|p| p.location.ends_with("even-if-unsaved"))
        .map(|p| (p.kind, p.message))
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].1.contains("`status`"), "{found:?}");
    assert!(found[0].1.contains("`active`"), "{found:?}");
}

#[test]
fn a_value_that_money_does_not_name_may_choose_the_call() {
    // The pause saves money: `paused` is not in `money: [active]`, so `stop` is allowed as written.
    let d = gate();
    let status = d.property("status").unwrap();
    assert!(status.money.is_marked());
    assert!(!status.commits_money(&json!("paused")));
    assert!(d.update[0].1.even_if_unsaved);
}

// --------------------------------------------- what the contract says of a definition built by hand

#[test]
fn the_contract_says_it_of_a_definition_built_another_way() {
    let mut d = gate();
    d.create = Some(TargetDef {
        even_if_unsaved: true,
        ..by_hand_create()
    });
    let found: Vec<(String, String)> = contract(&d)
        .into_iter()
        .filter(|(_, location)| location.ends_with("even-if-unsaved"))
        .collect();
    assert_eq!(
        found,
        [("bad-write".to_owned(), "create.even-if-unsaved".to_owned())]
    );

    let mut d = gate();
    d.remove = RemoveDef::Call(Box::new(TargetDef {
        even_if_unsaved: true,
        ..by_hand_create()
    }));
    let found: Vec<(String, String)> = contract(&d)
        .into_iter()
        .filter(|(_, location)| location.ends_with("even-if-unsaved"))
        .collect();
    assert_eq!(
        found,
        [("bad-write".to_owned(), "remove.even-if-unsaved".to_owned())]
    );
}

#[test]
fn the_contract_says_it_of_a_call_that_waits_and_goes_out_unsaved() {
    let mut d = gate();
    if let Some((_, go)) = d.update.iter_mut().find(|(name, _)| name == "go") {
        go.even_if_unsaved = true;
    }
    // `go` is the resume, so it is also a call that commits money: both are said, at the same place.
    let found: Vec<(String, String)> = validate(&d, &Spec::embedded().unwrap())
        .into_iter()
        .filter(|p| p.location.ends_with("even-if-unsaved"))
        .map(|p| (p.kind, p.message))
        .collect();
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found.iter().all(|(kind, _)| kind == "bad-write"),
        "{found:?}"
    );
    assert!(
        found.iter().any(|(_, message)| message
            .contains("`even-if-unsaved` and `after-all` cannot be used together")),
        "{found:?}"
    );
}

#[test]
fn the_contract_says_it_of_a_call_that_commits_money() {
    // `go` is the resume: marked, it would commit money with the ID unsaved.
    let mut d = gate();
    d.update.retain(|(name, _)| name != "go");
    if let Some((_, status)) = d.properties.iter_mut().find(|(name, _)| name == "status") {
        status.write_when = vec![
            (
                json!("paused"),
                WriteRef {
                    target: "stop".to_owned(),
                    pointer: "/status".to_owned(),
                },
            ),
            (
                json!("active"),
                WriteRef {
                    target: "stop".to_owned(),
                    pointer: "/status".to_owned(),
                },
            ),
        ];
    }
    let found: Vec<(String, String)> = contract(&d)
        .into_iter()
        .filter(|(_, location)| location.ends_with("even-if-unsaved"))
        .collect();
    assert_eq!(
        found,
        [(
            "bad-write".to_owned(),
            "update.stop.even-if-unsaved".to_owned()
        )]
    );
}

// -------------------------------------------------------------------------- the order is unchanged

#[test]
fn the_key_does_not_move_a_call() {
    // The marked call stays where it is written: first.
    let d = gate();
    let changed = vec![
        ("status".to_owned(), json!("paused")),
        ("name".to_owned(), json!("Autumn Sale")),
    ];
    let (targets, left) = update_targets(&d, &changed).unwrap();
    assert!(left.is_empty());
    assert_eq!(targets, ["stop", "main"]);
}
