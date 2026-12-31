//! Tests for the `not-found-is-not-gone` key of a `remove` call ("Remove" in `docs/13`): a 404
//! answer to the removal does not mean the item is gone, so the removal fails and the item stays.
//!
//! The definition is written inline over the pinned spec's advertising operations: it stands in
//! for any kind that Roblox never deletes, and not a built-in kind.

use serde_json::json;

use super::*;

const ARCHIVED: &str = r#"
kind: archived
section: archiveds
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
  main:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
remove:
  op: PATCH apis/ads-management/v1/campaigns/{id}
  params: { id: $id }
  body: json
  fixed: { /status: CANCELLED }
  not-found-is-not-gone: "Roblox does not delete one, so a 404 does not mean it is gone"
properties:
  name:
    type: string
    read: main:/name
    write: main:/name
"#;

fn archived() -> Definition {
    Definition::from_yaml_str(ARCHIVED).unwrap()
}

fn with(from: &str, to: &str) -> String {
    assert!(ARCHIVED.contains(from), "`{from}` is not in the definition");
    ARCHIVED.replacen(from, to, 1)
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn removal(definition: &Definition) -> &TargetDef {
    match &definition.remove {
        RemoveDef::Call(target) => target,
        other => panic!("removal is a call, found {other:?}"),
    }
}

#[test]
fn the_definition_is_valid_against_the_pinned_spec() {
    let problems = validate(&archived(), &rbx_web::spec::Spec::embedded().unwrap());
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn the_key_parses_to_the_sentence_and_a_removal_without_it_has_none() {
    assert_eq!(
        removal(&archived()).not_found_is_not_gone.as_deref(),
        Some("Roblox does not delete one, so a 404 does not mean it is gone")
    );
    let plain = Definition::from_yaml_str(&with(
        "  not-found-is-not-gone: \"Roblox does not delete one, so a 404 does not mean it is gone\"\n",
        "",
    ))
    .unwrap();
    assert_eq!(removal(&plain).not_found_is_not_gone, None);
}

#[test]
fn the_key_is_a_sentence_and_not_a_flag() {
    for (text, message) in [
        ("true", "expected text, found true"),
        ("false", "expected text, found false"),
        ("\"\"", "must not be empty"),
        ("[1]", "expected text, found [1]"),
    ] {
        let (location, found) = parse_err(&with(
            "\"Roblox does not delete one, so a 404 does not mean it is gone\"",
            text,
        ));
        assert_eq!(location, "remove.not-found-is-not-gone", "{text}");
        assert_eq!(found, message, "{text}");
    }
}

#[test]
fn the_key_is_allowed_on_a_remove_call_and_on_nothing_else() {
    for (from, to, location) in [
        (
            "    params: { id: $id }\n    body: json\nremove:",
            "    params: { id: $id }\n    body: json\n    not-found-is-not-gone: \"x\"\nremove:",
            "update.main.not-found-is-not-gone",
        ),
        (
            "update:\n",
            "create:\n  op: POST apis/ads-management/v1/campaigns\n  body: json\n  not-found-is-not-gone: \"x\"\nupdate:\n",
            "create.not-found-is-not-gone",
        ),
    ] {
        let (found, message) = parse_err(&with(from, to));
        assert_eq!(found, location);
        assert_eq!(
            message,
            "`not-found-is-not-gone` is only allowed on `remove`"
        );
    }
}

#[test]
fn the_contract_says_it_of_a_definition_built_with_the_key_anywhere_else() {
    // Loading refuses the key on a create and on an update target, so the contract's rule is shown
    // on a definition that was not loaded from text.
    let mut definition = archived();
    let spec = rbx_web::spec::Spec::embedded().unwrap();
    assert!(validate(&definition, &spec).is_empty());
    definition.update[0].1.not_found_is_not_gone = Some("x".to_owned());
    let problems = validate(&definition, &spec);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].kind, "bad-write");
    assert_eq!(problems[0].location, "update.main.not-found-is-not-gone");
    assert_eq!(
        problems[0].message,
        "`not-found-is-not-gone` is only allowed on `remove`"
    );
}

#[test]
fn a_removal_that_sets_values_or_does_nothing_has_nowhere_for_the_key() {
    // `remove: { set: ... }` writes through the update calls and `remove: none` makes no call:
    // neither can be answered 404 by a call of its own.
    let (location, message) = parse_err(&with(
        "remove:\n  op: PATCH apis/ads-management/v1/campaigns/{id}\n  params: { id: $id }\n  body: json\n  fixed: { /status: CANCELLED }\n  not-found-is-not-gone: \"Roblox does not delete one, so a 404 does not mean it is gone\"\n",
        "remove:\n  set: { name: gone }\n  not-found-is-not-gone: \"x\"\n",
    ));
    assert_eq!(location, "remove.not-found-is-not-gone");
    assert_eq!(message, "unknown key `not-found-is-not-gone`");
}

#[test]
fn a_removal_call_that_says_it_still_plans_the_same_call() {
    // The key changes what apply does with a 404, and nothing about the call.
    let definition = archived();
    let context = ParamContext {
        id: Some("555"),
        experience_id: Some("100"),
        parent_id: Some("100"),
        value: None,
        context: &[],
        fresh: &[],
    };
    let call = plan_remove(&definition, &context).unwrap().unwrap();
    assert_eq!(call.target, "remove");
    assert_eq!(call.params["id"], json!("555"));
    assert_eq!(call.body, WriteBody::Json(json!({"status": "CANCELLED"})));
}

#[test]
fn only_the_campaigns_cancel_says_so_among_the_built_in_kinds() {
    let found: Vec<String> = builtin()
        .unwrap()
        .iter()
        .filter(|d| {
            matches!(&d.remove, RemoveDef::Call(target) if target.not_found_is_not_gone.is_some())
        })
        .map(|d| d.kind.clone())
        .collect();
    assert_eq!(found, ["adCampaign"]);
}
