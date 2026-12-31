//! Tests for what round 41 added to the format: a condition's sentence that says `{found}`, `moves-on`, `forget-when`,
//! `held-when-changed`, `when-left-out`, and `translate`'s `called` and `publishes`. Nothing here has been run against
//! Roblox.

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

const ORDER: &str = "    moves-on: [draft, scheduled, running, [completed, cancelled]]\n";

// ------------------------------------------------------------------------------ the experiment says it as data

#[test]
fn the_experiment_says_its_order_what_finishes_it_and_what_a_completion_publishes() {
    let definition = experiment();
    let state = definition.property("state").unwrap();
    assert_eq!(
        state.moves_on,
        [
            vec![json!("draft")],
            vec![json!("scheduled")],
            vec![json!("running")],
            vec![json!("completed"), json!("cancelled")],
        ]
    );
    assert_eq!(state.default, Some(json!("draft")));
    assert_eq!(state.step_of(&json!("cancelled")), Some(3));
    assert_eq!(state.step_of(&json!("deleted")), None);
    let forget = definition.forget_when.as_ref().unwrap();
    assert_eq!(forget.property, "state");
    assert_eq!(forget.is, [json!("completed"), json!("cancelled")]);
    let time = definition.property("scheduledStartTime").unwrap();
    assert!(
        time.held_when_changed
            .as_deref()
            .unwrap()
            .contains("does not move a scheduled experiment's start")
    );
    let winner = definition.property("completeWith").unwrap();
    assert!(
        winner
            .when_left_out
            .as_deref()
            .unwrap()
            .starts_with("stopped with no winner")
    );
    let translate = winner.translate.as_ref().unwrap();
    assert_eq!(translate.called.as_deref(), Some("variant"));
    let publishes = translate.publishes.as_ref().unwrap();
    assert_eq!(
        (publishes.kind.as_str(), publishes.label.as_str()),
        ("config", "InExperienceConfig")
    );
    assert_eq!(publishes.property, "entries");
    assert_eq!(publishes.key, "/configEntry/key");
    // The contract passes it.
    assert_eq!(contract(&definition), []);
}

// ------------------------------------------------------------------------------ a guard that speaks of its call

#[test]
fn a_sentence_that_says_found_is_the_whole_hold_and_one_that_does_not_keeps_the_old_words() {
    let speaking = WriteGuard {
        property: "state".to_owned(),
        is: vec![json!("draft")],
        unset_passes: false,
        text: "rollout starts an experiment only from a draft, and this one is {found}: why."
            .to_owned(),
    };
    assert_eq!(
        speaking.hold_reason(&Observed::Known(json!("completed"))),
        Some(
            "held: rollout starts an experiment only from a draft, and this one is completed: why."
                .to_owned()
        )
    );
    assert_eq!(
        speaking.hold_reason(&Observed::Absent),
        Some("held: rollout starts an experiment only from a draft, and this one is not set on Roblox: why.".to_owned())
    );
    // A value that cannot be read keeps its lead-in, and the sentence has the word filled in.
    let unread = speaking.hold_reason(&Observed::Unknown).unwrap();
    assert!(
        unread.starts_with(
            "held: state could not be read, so rollout cannot tell whether it is draft"
        ) && unread.ends_with("this one is unreadable: why."),
        "{unread}"
    );
    assert_eq!(speaking.hold_reason(&Observed::Known(json!("draft"))), None);
    let plain = WriteGuard {
        text: "Only a draft.".to_owned(),
        ..speaking
    };
    assert_eq!(
        plain.hold_reason(&Observed::Known(json!("completed"))),
        Some(
            "held: state is completed, and rollout writes only while it is draft: Only a draft."
                .to_owned()
        )
    );
}

#[test]
fn every_guard_of_a_call_of_the_experiment_speaks_of_its_call() {
    let definition = experiment();
    for (target, says) in [
        ("start", "rollout starts an experiment"),
        ("schedule", "rollout schedules an experiment"),
        ("complete", "rollout completes an experiment"),
    ] {
        let call = definition
            .update
            .iter()
            .find(|(name, _)| name == target)
            .map(|(_, call)| call)
            .unwrap();
        assert_eq!(call.only_when.len(), 2, "{target}");
        for guard in &call.only_when {
            assert!(guard.text.starts_with(says), "{target}: {}", guard.text);
            assert!(guard.text.contains("{found}"), "{target}: {}", guard.text);
        }
    }
}

#[test]
fn a_brace_other_than_found_is_refused_in_a_guard_s_sentence_and_by_the_contract() {
    let (location, message) = load(&with(
        "text: \"rollout starts an experiment only from a draft, and this one is {found}:",
        "text: \"rollout starts an experiment only from a draft, and this one is {state}:",
    ))
    .unwrap_err();
    assert_eq!(location, "update.start.only-when[0].text");
    assert!(message.contains("{found}"), "{message}");
    let mut definition = experiment();
    if let Some((_, call)) = definition.update.iter_mut().find(|(n, _)| n == "start") {
        call.only_when[0].text = "has a } brace".to_owned();
    }
    assert!(contract(&definition).contains(&pair("bad-guard", "update.start.only-when[0].text")));
}

// ------------------------------------------------------------------------------ moves-on

#[test]
fn moves_on_is_refused_where_it_could_not_order_anything() {
    let refuse = |to: &str| load(&with(ORDER, to)).unwrap_err();
    assert_eq!(
        refuse("    moves-on: [draft]\n").0,
        "properties.state.moves-on"
    );
    assert_eq!(
        refuse("    moves-on: [draft, scheduled, draft]\n").0,
        "properties.state.moves-on[2]"
    );
    assert_eq!(
        refuse("    moves-on: [draft, [], running]\n").0,
        "properties.state.moves-on[1]"
    );
    let (location, message) = refuse("    moves-on: [draft, sleeping]\n");
    assert_eq!(location, "properties.state.moves-on[1]");
    assert!(message.contains("expected one of"), "{message}");
    assert_eq!(
        refuse("    moves-on: draft\n").0,
        "properties.state.moves-on"
    );
    // A value that only Roblox sets is allowed in an order.
    assert!(load(&with(ORDER, "    moves-on: [draft, cancelled]\n")).is_ok());
}

#[test]
fn the_contract_says_moves_on_of_a_definition_built_another_way() {
    let mut definition = experiment();
    if let Some((_, state)) = definition.properties.iter_mut().find(|(n, _)| n == "state") {
        state.moves_on = vec![vec![json!("draft")], vec![json!("sleeping")]];
    }
    assert!(contract(&definition).contains(&pair("bad-guard", "properties.state.moves-on")));
    let mut definition = experiment();
    if let Some((_, state)) = definition.properties.iter_mut().find(|(n, _)| n == "state") {
        state.moves_on = vec![vec![json!("draft")]];
    }
    assert!(contract(&definition).contains(&pair("bad-guard", "properties.state.moves-on")));
}

// ------------------------------------------------------------------------------ forget-when

const FORGET: &str = "forget-when:\n  property: state\n  is: [completed, cancelled]\n";

#[test]
fn forget_when_is_refused_where_it_could_not_judge_or_forget() {
    let refuse = |from: &str, to: &str| load(&with(from, to)).unwrap_err();
    assert_eq!(
        refuse(
            FORGET,
            "forget-when:\n  property: nothing\n  is: completed\n"
        )
        .0,
        "forget-when.property"
    );
    assert_eq!(
        refuse(FORGET, "forget-when:\n  property: state\n  is: sleeping\n").0,
        "forget-when.is"
    );
    assert_eq!(
        refuse(
            "  text: \"A completed or cancelled experiment is over:",
            "  unset-passes: true\n  text: \"A completed or cancelled experiment is over:"
        )
        .0,
        "forget-when.unset-passes"
    );
    // A kind with nothing to remove has nothing to forget.
    let mut definition = experiment();
    definition.remove = RemoveDef::None;
    assert!(contract(&definition).contains(&pair("bad-guard", "forget-when")));
    // The property must be one Roblox reports.
    let mut definition = experiment();
    definition.forget_when.as_mut().unwrap().property = "scheduledStartTime".to_owned();
    definition
        .properties
        .iter_mut()
        .find(|(n, _)| n == "scheduledStartTime")
        .unwrap()
        .1
        .read
        .clear();
    assert!(contract(&definition).contains(&pair("bad-guard", "forget-when.property")));
}

// ------------------------------------------------------------------------------ the keys of a value for a call

#[test]
fn the_keys_of_a_value_for_a_call_are_refused_where_they_could_not_stand() {
    let refuse = |from: &str, to: &str| load(&with(from, to)).unwrap_err();
    // `when-left-out` needs `optional`; `held-when-changed` needs a read; both need `input-for`.
    assert_eq!(
        refuse("    optional: true\n    translate:", "    translate:").0,
        "properties.completeWith.when-left-out"
    );
    assert_eq!(
        refuse(
            "    read: main:/experiment/scheduledTime\n    omitted-when-unset: true\n",
            ""
        )
        .0,
        "properties.scheduledStartTime.held-when-changed"
    );
    assert_eq!(
        refuse(
            "  universeGoalMetric:\n    verified: verified\n",
            "  universeGoalMetric:\n    when-left-out: x\n    verified: verified\n"
        )
        .0,
        "properties.universeGoalMetric.when-left-out"
    );
    assert_eq!(
        refuse(
            "  universeGoalMetric:\n    verified: verified\n",
            "  universeGoalMetric:\n    held-when-changed: x\n    verified: verified\n"
        )
        .0,
        "properties.universeGoalMetric.held-when-changed"
    );
    assert_eq!(
        refuse(
            "    when-left-out: \"stopped with no winner: no variant is rolled out\"",
            "    when-left-out: \" \""
        )
        .0,
        "properties.completeWith.when-left-out"
    );
}

#[test]
fn publishes_is_refused_where_it_says_too_little_and_the_contract_checks_its_pointers() {
    let refuse = |from: &str, to: &str| load(&with(from, to)).unwrap_err();
    assert_eq!(
        refuse("        key: /configEntry/key\n", "").0,
        "properties.completeWith.translate.publishes.key"
    );
    assert_eq!(
        refuse(
            "        into: { kind: config, label: InExperienceConfig, property: entries }\n",
            ""
        )
        .0,
        "properties.completeWith.translate.publishes.into"
    );
    assert_eq!(
        refuse(
            "into: { kind: config, label: InExperienceConfig, property: entries }",
            "into: { kind: config, label: \"\", property: entries }"
        )
        .0,
        "properties.completeWith.translate.publishes.into.label"
    );
    assert_eq!(
        refuse(
            "        value: /configEntry/entryValue\n",
            "        value: configEntry\n"
        )
        .0,
        "properties.completeWith.translate.publishes.value"
    );
    let mut definition = experiment();
    definition
        .properties
        .iter_mut()
        .find(|(n, _)| n == "completeWith")
        .unwrap()
        .1
        .translate
        .as_mut()
        .unwrap()
        .publishes
        .as_mut()
        .unwrap()
        .key = String::new();
    assert!(contract(&definition).contains(&pair(
        "bad-input",
        "properties.completeWith.translate.publishes.key"
    )));
}

#[test]
fn the_contract_says_held_when_changed_and_when_left_out_of_a_definition_built_another_way() {
    let mut definition = experiment();
    {
        let time = &mut definition
            .properties
            .iter_mut()
            .find(|(n, _)| n == "scheduledStartTime")
            .unwrap()
            .1;
        time.read.clear();
    }
    assert!(contract(&definition).contains(&pair(
        "bad-input",
        "properties.scheduledStartTime.held-when-changed"
    )));
    let mut definition = experiment();
    definition
        .properties
        .iter_mut()
        .find(|(n, _)| n == "completeWith")
        .unwrap()
        .1
        .optional = false;
    assert!(
        contract(&definition).contains(&pair("bad-input", "properties.completeWith.when-left-out"))
    );
}

// ------------------------------------------------------------------------------ the entry a label names

#[test]
fn the_entry_a_label_names_is_found_in_the_lists_the_read_shows() {
    let translate = experiment()
        .property("completeWith")
        .unwrap()
        .translate
        .clone()
        .unwrap();
    let variants: Value = json!([
        {"variantMeta": {"variantId": "9001", "label": "control"}, "configEntry": {"key": "welcome"}},
        {"variantMeta": {"variantId": "9002", "label": "friendly"}, "configEntry": {"key": "welcome", "entryValue": "Hi"}}
    ]);
    let lives = [
        ("inGameConfigVariants", Some(&variants)),
        ("matchmakingVariants", None),
    ];
    let (from, entry) = translate_entry("completeWith", &translate, "friendly", &lives).unwrap();
    assert_eq!(from, "inGameConfigVariants");
    assert_eq!(entry["configEntry"]["entryValue"], json!("Hi"));
    let missing = translate_entry("completeWith", &translate, "grumpy", &lives).unwrap_err();
    assert!(missing.contains("control, friendly"), "{missing}");
    // The value a call carries is still what `translate_label` takes from the same entry.
    assert_eq!(
        translate_label("completeWith", &translate, "friendly", &lives),
        Ok(json!("9002"))
    );
}
