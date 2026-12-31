//! Tests for what round 40 added to the format: a label two entries share (`translate`), the failures of an
//! operation whose outcome is not known (`unknown-when`), a move that waits for the item's other changes
//! (`after-changes`), and the values a new item reads as (`starts-as`). Nothing here has been run against Roblox.

use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

fn experiment() -> Definition {
    builtin_definition("experiment").unwrap().unwrap()
}

fn text() -> &'static str {
    include_str!("../../../resources/experiment.yml")
}

fn load(text: &str) -> Result<Definition, (String, String)> {
    match Definition::from_yaml_str(text) {
        Ok(definition) => Ok(definition),
        Err(DefinitionError::Invalid { location, message }) => Err((location, message)),
        Err(other) => panic!("{other:?}"),
    }
}

/// The experiment's file with one passage changed.
fn with(from: &str, to: &str) -> String {
    assert!(text().contains(from), "`{from}` is not in the definition");
    text().replacen(from, to, 1)
}

fn contract(definition: &Definition) -> Vec<(String, String)> {
    validate(definition, &Spec::embedded().unwrap())
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect()
}

fn pair(kind: &str, location: &str) -> (String, String) {
    (kind.to_owned(), location.to_owned())
}

const UNKNOWN: &str = "      unknown-when: { at: /operation/error/errorType, is: [EXPERIMENT_API_ERROR_TYPE_SYSTEM_ERROR] }\n";

// ------------------------------------------------------------------------------ the label

fn translate() -> Translate {
    experiment()
        .property("completeWith")
        .unwrap()
        .translate
        .clone()
        .unwrap()
}

#[test]
fn a_label_two_entries_share_is_refused_whichever_lists_hold_them() {
    let translate = translate();
    let twice = json!([
        {"variantMeta": {"variantId": "9001", "label": "friendly"}},
        {"variantMeta": {"variantId": "9002", "label": "friendly"}}
    ]);
    // Both in one list.
    let refused = translate_label(
        "completeWith",
        &translate,
        "friendly",
        &[("inGameConfigVariants", Some(&twice))],
    )
    .unwrap_err();
    assert_eq!(
        refused,
        "completeWith: `friendly` is the label of more than one entry (in inGameConfigVariants), so rollout cannot tell which the call is for: give each entry a label of its own"
    );
    // One in each of two lists: both lists are named, once each.
    let one = json!([{"variantMeta": {"variantId": "9001", "label": "friendly"}}]);
    let other = json!([{"variantMeta": {"variantId": "7", "label": "friendly"}}]);
    let refused = translate_label(
        "completeWith",
        &translate,
        "friendly",
        &[
            ("inGameConfigVariants", Some(&one)),
            ("matchmakingVariants", Some(&other)),
        ],
    )
    .unwrap_err();
    assert!(
        refused.contains("more than one entry (in inGameConfigVariants and matchmakingVariants)"),
        "{refused}"
    );
    // A label that only one entry holds is still translated, and so is one entry with the other labels beside it.
    let mixed = json!([
        {"variantMeta": {"variantId": "9001", "label": "control"}},
        {"variantMeta": {"variantId": "9002", "label": "friendly"}}
    ]);
    assert_eq!(
        translate_label(
            "completeWith",
            &translate,
            "friendly",
            &[("inGameConfigVariants", Some(&mixed))]
        ),
        Ok(json!("9002"))
    );
}

// ------------------------------------------------------------------------------ unknown-when

#[test]
fn every_wait_of_the_experiment_says_which_failure_leaves_the_outcome_open() {
    let definition = experiment();
    let mut waits = 0;
    let mut check = |where_: &str, wait: Option<&Box<WaitDef>>| {
        let wait = wait.unwrap_or_else(|| panic!("{where_} waits"));
        let unknown = wait
            .unknown_when
            .as_ref()
            .unwrap_or_else(|| panic!("{where_} has unknown-when"));
        assert_eq!(unknown.at, "/operation/error/errorType", "{where_}");
        assert_eq!(
            unknown.is,
            ["EXPERIMENT_API_ERROR_TYPE_SYSTEM_ERROR"],
            "{where_}"
        );
        waits += 1;
    };
    check(
        "create",
        definition.create.as_ref().and_then(|c| c.wait.as_ref()),
    );
    for (name, call) in &definition.update {
        check(name, call.wait.as_ref());
    }
    match &definition.remove {
        RemoveDef::Call(target) => check("remove", target.wait.as_ref()),
        other => panic!("{other:?}"),
    }
    assert_eq!(waits, 6);
    assert!(
        contract(&definition).is_empty(),
        "{:?}",
        contract(&definition)
    );
}

#[test]
fn unknown_when_is_refused_where_it_could_not_say_anything() {
    // A single text is a list of one.
    let one = with(
        UNKNOWN,
        "      unknown-when: { at: /operation/error/errorType, is: EXPERIMENT_API_ERROR_TYPE_SYSTEM_ERROR }\n",
    );
    assert!(load(&one).is_ok());
    // The key has `at` and `is`, and no other.
    let refuse = |to: &str| load(&with(UNKNOWN, to)).unwrap_err();
    let (location, _) = refuse("      unknown-when: { is: [X] }\n");
    assert_eq!(location, "update.main.wait.unknown-when.at");
    let (location, _) = refuse("      unknown-when: { at: /operation/error/errorType }\n");
    assert_eq!(location, "update.main.wait.unknown-when.is");
    let (location, message) =
        refuse("      unknown-when: { at: /operation/error/errorType, is: [] }\n");
    assert_eq!(location, "update.main.wait.unknown-when.is");
    assert!(message.contains("empty"), "{message}");
    let (location, _) = refuse("      unknown-when: { at: /operation/error/errorType, is: [3] }\n");
    assert_eq!(location, "update.main.wait.unknown-when.is");
    let (location, _) =
        refuse("      unknown-when: { at: /operation/error/errorType, is: [X], also: 1 }\n");
    assert_eq!(location, "update.main.wait.unknown-when.also");
    let (location, _) = refuse("      unknown-when: { at: '', is: [X] }\n");
    assert_eq!(location, "update.main.wait.unknown-when.at");
    // It says which of the failures `failed` reports, so it needs `failed`.
    let (location, message) = load(&with(
        "      failed: /operation/error\n      # As the create's: a system error leaves the outcome open (`unknown-when`).\n",
        "      # As the create's: a system error leaves the outcome open (`unknown-when`).\n",
    ))
    .unwrap_err();
    assert!(location.ends_with("wait.unknown-when"), "{location}");
    assert!(
        message.contains("needs `failed`") || message.contains("the wait needs `failed`"),
        "{message}"
    );
}

#[test]
fn the_contract_checks_where_unknown_when_reads() {
    let mut d = experiment();
    for (name, call) in d.update.iter_mut() {
        if name != "start" {
            continue;
        }
        if let Some(wait) = call.wait.as_mut()
            && let Some(unknown) = wait.unknown_when.as_mut()
        {
            unknown.at = "/operation/nothing".to_owned();
        }
    }
    let found = contract(&d);
    assert!(
        found.contains(&pair("bad-wait", "update.start.wait.unknown-when.at")),
        "{found:?}"
    );
    // Without `failed` too, for a definition built another way.
    let mut d = experiment();
    for (name, call) in d.update.iter_mut() {
        if name == "start"
            && let Some(wait) = call.wait.as_mut()
        {
            wait.failed = None;
        }
    }
    let found = contract(&d);
    assert!(
        found.contains(&pair("bad-wait", "update.start.wait.unknown-when")),
        "{found:?}"
    );
}

// ------------------------------------------------------------------------------ after-changes

#[test]
fn the_three_moves_wait_for_the_items_other_changes_and_go_last() {
    let definition = experiment();
    for target in ["start", "schedule", "complete"] {
        let call = definition
            .update
            .iter()
            .find(|(name, _)| name == target)
            .map(|(_, call)| call)
            .unwrap_or_else(|| panic!("no {target}"));
        assert!(call.after_changes.is_some(), "{target}");
        assert!(
            call.after_all.is_none() && !call.even_if_unsaved,
            "{target}"
        );
    }
    let main = definition
        .update
        .iter()
        .find(|(name, _)| name == "main")
        .map(|(_, call)| call)
        .unwrap();
    assert!(main.after_changes.is_none());
    // The edit goes first, whichever the project changes, and the move after it.
    let (targets, _) = update_targets(
        &definition,
        &[
            ("state".to_owned(), json!("running")),
            ("exposurePercent".to_owned(), json!(30)),
        ],
    )
    .unwrap();
    assert_eq!(targets, ["main", "start"]);
}

#[test]
fn after_changes_is_for_an_update_target_and_for_none_that_goes_last_another_way() {
    let sentence = "    after-changes: first would go before\n";
    let on_main = with("    whole: true\n", &format!("    whole: true\n{sentence}"));
    assert!(load(&on_main).is_ok());
    let (location, _) = load(&with(
        "  id: /operation/experiment/id\n",
        "  id: /operation/experiment/id\n  after-changes: first would go before\n",
    ))
    .unwrap_err();
    assert_eq!(location, "create.after-changes");
    let (location, _) = load(&with(
        "  body: none\n  wait:\n    op: GET apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/operations/{operationId}\n    params: { universeId: $experience.id }\n    operation: /operation/operationId\n    param: operationId\n    done: /operation/done\n    failed: /operation/error\n",
        "  body: none\n  after-changes: first would go before\n  wait:\n    op: GET apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/operations/{operationId}\n    params: { universeId: $experience.id }\n    operation: /operation/operationId\n    param: operationId\n    done: /operation/done\n    failed: /operation/error\n",
    ))
    .unwrap_err();
    assert_eq!(location, "remove.after-changes");
    // Not with `after-all`, nor with `even-if-unsaved`, nor empty.
    let (location, message) = load(&with(
        "    whole: true\n",
        "    whole: true\n    after-changes: x\n    after-all: y\n",
    ))
    .unwrap_err();
    assert_eq!(location, "update.main.after-changes");
    assert!(message.contains("`after-all`"), "{message}");
    let (location, message) = load(&with(
        "    whole: true\n",
        "    whole: true\n    after-changes: x\n    even-if-unsaved: true\n",
    ))
    .unwrap_err();
    assert_eq!(location, "update.main.even-if-unsaved");
    assert!(message.contains("`after-changes`"), "{message}");
    let (location, _) = load(&with(
        "    whole: true\n",
        "    whole: true\n    after-changes: ''\n",
    ))
    .unwrap_err();
    assert_eq!(location, "update.main.after-changes");
}

#[test]
fn the_contract_says_after_changes_of_a_definition_built_another_way() {
    let mut d = experiment();
    d.create.as_mut().unwrap().after_changes = Some("x".to_owned());
    for (name, call) in d.update.iter_mut() {
        if name == "main" {
            call.after_all = Some("y".to_owned());
            call.after_changes = Some("x".to_owned());
            call.even_if_unsaved = true;
        }
    }
    let found = contract(&d);
    assert!(
        found.contains(&pair("bad-write", "create.after-changes")),
        "{found:?}"
    );
    assert!(
        found.contains(&pair("bad-write", "update.main.after-changes")),
        "{found:?}"
    );
}

// ------------------------------------------------------------------------------ starts-as

#[test]
fn a_new_experiment_reads_as_a_draft() {
    let definition = experiment();
    let create = definition.create.as_ref().unwrap();
    assert_eq!(create.starts_as, [("state".to_owned(), json!("draft"))]);
    assert!(
        contract(&definition).is_empty(),
        "{:?}",
        contract(&definition)
    );
}

#[test]
fn starts_as_is_refused_where_a_new_item_could_not_read_so() {
    let refuse = |to: &str| load(&with("  starts-as: { state: draft }\n", to)).unwrap_err();
    let (location, _) = refuse("  starts-as: { nothing: draft }\n");
    assert_eq!(location, "create.starts-as.nothing");
    let (location, message) = refuse("  starts-as: { state: sleeping }\n");
    assert_eq!(location, "create.starts-as.state");
    assert!(message.contains("sleeping"), "{message}");
    let (location, _) = refuse("  starts-as: { state: null }\n");
    assert_eq!(location, "create.starts-as.state");
    let (location, _) = refuse("  starts-as: {}\n");
    assert_eq!(location, "create.starts-as");
    let (location, _) = refuse("  starts-as: [state]\n");
    assert_eq!(location, "create.starts-as");
    // A property with no read has nothing a new item could read as.
    let (location, message) = refuse("  starts-as: { completeWith: friendly, state: draft }\n");
    assert_eq!(location, "create.starts-as.completeWith");
    assert!(
        message.contains("no `read`") || message.contains("read"),
        "{message}"
    );
    // It is for `create` alone.
    let (location, _) = load(&with(
        "    whole: true\n",
        "    whole: true\n    starts-as: { state: draft }\n",
    ))
    .unwrap_err();
    assert_eq!(location, "update.main.starts-as");
}

#[test]
fn the_contract_says_starts_as_of_a_definition_built_another_way() {
    let mut d = experiment();
    {
        let create = d.create.as_mut().unwrap();
        create.starts_as = vec![
            ("nothing".to_owned(), json!("draft")),
            ("state".to_owned(), Value::String("sleeping".to_owned())),
        ];
    }
    for (name, call) in d.update.iter_mut() {
        if name == "main" {
            call.starts_as = vec![("state".to_owned(), json!("draft"))];
        }
    }
    let found = contract(&d);
    assert!(
        found.contains(&pair("bad-starts-as", "create.starts-as.nothing")),
        "{found:?}"
    );
    assert!(
        found.contains(&pair("bad-starts-as", "create.starts-as.state")),
        "{found:?}"
    );
    assert!(
        found.contains(&pair("bad-write", "update.main.starts-as")),
        "{found:?}"
    );
}
