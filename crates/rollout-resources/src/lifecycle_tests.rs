//! Tests for the lifecycle of an experiment and the format extensions it needs ("A guard of one call", "A value
//! that no call writes" and "A value for the call another property chooses" in `docs/13`): the calls the project's
//! `state` chooses, the guard each has, the values a call carries, and what loading and the contract refuse.
//! Nothing here has been run against Roblox.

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

fn changed(pairs: &[(&str, Value)]) -> Vec<(String, Value)> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn context() -> ParamContext<'static> {
    ParamContext {
        id: Some("exp-1"),
        experience_id: Some("123456789"),
        ..ParamContext::default()
    }
}

/// A small kind with one call, for what the experiment's own file need not show. `call` is added to the call, and
/// `property` to the status (a line of YAML at the depth of a property's keys).
fn gate(call: &str, property: &str) -> String {
    format!(
        "kind: gate\nsingleton: true\nread:\n  main:\n    op: GET apis/ads-management/v1/campaigns/{{id}}\n    params: {{ id: $id }}\nupdate:\n  go:\n    op: POST apis/ads-management/v1/campaigns/{{id}}\n    params: {{ id: $id }}\n    body: none\n{call}properties:\n  status:\n    type: enum\n    read: main:/status\n    write-when: {{ active: go }}\n{property}    values:\n      - {{ name: active, wire: ACTIVE }}\n      - {{ name: stopped, wire: STOPPED }}\n"
    )
}

// ------------------------------------------------------------------------------ the calls

#[test]
fn the_three_moves_are_calls_of_their_own_that_the_value_of_state_chooses() {
    let definition = experiment();
    assert!(
        contract(&definition).is_empty(),
        "{:?}",
        contract(&definition)
    );
    let base = "experiments/{experimentId}";
    let wanted = [
        ("start", "start", BodyKind::None, "running"),
        ("schedule", "schedule", BodyKind::Json, "scheduled"),
        ("complete", "complete", BodyKind::Json, "completed"),
    ];
    for (target, verb, body, value) in wanted {
        let call = definition
            .update
            .iter()
            .find(|(name, _)| name == target)
            .map(|(_, call)| call)
            .unwrap_or_else(|| panic!("no {target}"));
        assert!(
            call.op.ends_with(&format!("{base}:{verb}")) && call.op.starts_with("POST "),
            "{}",
            call.op
        );
        assert_eq!(call.body, body, "{target}");
        // Each waits for the operation it starts, as the other writes do.
        let wait = call
            .wait
            .as_ref()
            .unwrap_or_else(|| panic!("{target} waits"));
        assert_eq!(wait.operation, "/operation/operationId");
        assert_eq!(wait.failed.as_deref(), Some("/operation/error"));
        // Each carries a guard of its own, two conditions.
        assert_eq!(call.only_when.len(), 2, "{target}");
        assert_eq!(call.only_when[1].property, "operationalStatus");
        assert_eq!(call.only_when[1].is, [json!("ready")]);
        assert!(call.only_when[1].unset_passes);
        // And the value chooses it.
        let (_, chosen) = definition
            .property("state")
            .unwrap()
            .write_when
            .iter()
            .find(|(key, _)| key == &json!(value))
            .unwrap_or_else(|| panic!("no {value}"));
        assert_eq!(chosen.target, target);
    }
    // A start and a schedule go from a draft, a completion from a running experiment.
    for (target, from) in [
        ("start", "draft"),
        ("schedule", "draft"),
        ("complete", "running"),
    ] {
        let call = &definition
            .update
            .iter()
            .find(|(n, _)| n == target)
            .unwrap()
            .1;
        assert_eq!(call.only_when[0].property, "state");
        assert_eq!(call.only_when[0].is, [json!(from)], "{target}");
        assert!(!call.only_when[0].unset_passes);
    }
    // The update of the draft's own fields has none: the kind's guard holds it.
    let main = &definition
        .update
        .iter()
        .find(|(n, _)| n == "main")
        .unwrap()
        .1;
    assert!(main.only_when.is_empty());
    assert_eq!(definition.only_when.len(), 2);
    // The discard is no move of the lifecycle: the kind's guard holds it.
    assert!(matches!(definition.remove, RemoveDef::Call(_)));
}

#[test]
fn a_value_chooses_the_call_and_a_draft_or_a_deletion_chooses_none() {
    let definition = experiment();
    for (value, target) in [
        ("running", "start"),
        ("scheduled", "schedule"),
        ("completed", "complete"),
    ] {
        let (targets, left) =
            update_targets(&definition, &changed(&[("state", json!(value))])).unwrap();
        assert_eq!(targets, [target], "{value}");
        assert!(left.is_empty(), "{value}");
    }
    // No call writes `draft`: the definition holds it, with a sentence of its own, and so for `deleted`.
    let (targets, left) =
        update_targets(&definition, &changed(&[("state", json!("draft"))])).unwrap();
    assert!(targets.is_empty());
    assert_eq!(left, ["state"]);
    let state = definition.property("state").unwrap();
    assert!(
        held_value(state, &json!("draft"))
            .unwrap()
            .contains("no call that returns an experiment to a draft")
    );
    assert!(
        held_value(state, &json!("deleted"))
            .unwrap()
            .contains("take the experiment out of the project")
    );
    assert!(held_value(state, &json!("running")).is_none());
    assert!(held_value(state, &json!("cancelled")).is_none());
}

#[test]
fn a_start_has_no_body_a_schedule_carries_the_time_and_a_completion_the_variant_id() {
    let definition = experiment();
    let start = plan_update_target(
        &definition,
        &changed(&[("state", json!("running"))]),
        "start",
        &context(),
    )
    .unwrap();
    assert_eq!(start.body, WriteBody::None);
    assert!(start.op.ends_with("experiments/{experimentId}:start"));
    assert_eq!(start.params.get("experimentId"), Some(&json!("exp-1")));
    assert_eq!(start.properties, ["state"]);
    assert!(start.wait.is_some());
    let schedule = plan_update_target(
        &definition,
        &changed(&[
            ("state", json!("scheduled")),
            ("scheduledStartTime", json!("2027-01-15T12:00:00Z")),
        ]),
        "schedule",
        &context(),
    )
    .unwrap();
    assert_eq!(
        schedule.body,
        WriteBody::Json(json!({"scheduledStartTime": "2027-01-15T12:00:00Z"}))
    );
    let mut carried = schedule.properties.clone();
    carried.sort();
    assert_eq!(carried, ["scheduledStartTime", "state"]);
    let complete = plan_update_target(
        &definition,
        &changed(&[
            ("state", json!("completed")),
            ("completeWith", json!("9002")),
        ]),
        "complete",
        &context(),
    )
    .unwrap();
    assert_eq!(complete.body, WriteBody::Json(json!({"variantId": "9002"})));
    // With no variant the body is empty: Roblox's document says the experiment is then stopped with no winner.
    let none = plan_update_target(
        &definition,
        &changed(&[("state", json!("completed"))]),
        "complete",
        &context(),
    )
    .unwrap();
    assert_eq!(none.body, WriteBody::Json(json!({})));
}

#[test]
fn the_values_for_a_call_are_the_ones_written_to_the_call_the_value_chooses() {
    let definition = experiment();
    assert_eq!(
        call_inputs(&definition, "state", &json!("scheduled")),
        [("scheduledStartTime".to_owned(), false)]
    );
    assert_eq!(
        call_inputs(&definition, "state", &json!("completed")),
        [("completeWith".to_owned(), true)]
    );
    // A start has no value, a draft chooses no call, and a property that chooses none has none.
    assert!(call_inputs(&definition, "state", &json!("running")).is_empty());
    assert!(call_inputs(&definition, "state", &json!("draft")).is_empty());
    assert!(call_inputs(&definition, "name", &json!("x")).is_empty());
    // They are no change of their own and take no call of their own: they have no write-when and are not read-only.
    for name in ["scheduledStartTime", "completeWith"] {
        let property = definition.property(name).unwrap();
        assert_eq!(property.input_for.as_deref(), Some("state"), "{name}");
        assert!(
            property.write_when.is_empty() && !property.read_only,
            "{name}"
        );
    }
    assert!(definition.property("completeWith").unwrap().read.is_empty());
    assert!(
        !definition
            .property("scheduledStartTime")
            .unwrap()
            .read
            .is_empty()
    );
}

// ------------------------------------------------------------------------------ the label

fn variants_with(ids: [&str; 2]) -> Value {
    json!([
        {"variantMeta": {"variantId": ids[0], "label": "control", "isBaseline": true}},
        {"variantMeta": {"variantId": ids[1], "label": "friendly", "isBaseline": false}}
    ])
}

fn translate() -> Translate {
    experiment()
        .property("completeWith")
        .unwrap()
        .translate
        .clone()
        .unwrap()
}

#[test]
fn a_label_is_turned_into_the_id_the_read_pairs_with_it() {
    let translate = translate();
    assert_eq!(
        translate.from,
        ["inGameConfigVariants", "matchmakingVariants"]
    );
    let live = variants_with(["9001", "9002"]);
    let lives = [
        ("inGameConfigVariants", Some(&live)),
        ("matchmakingVariants", None),
    ];
    assert_eq!(
        translate_label("completeWith", &translate, "friendly", &lives),
        Ok(json!("9002"))
    );
    assert_eq!(
        translate_label("completeWith", &translate, "control", &lives),
        Ok(json!("9001"))
    );
    // A list that is not the first is looked in too, and a whole number is an ID as well.
    let other = json!([{"variantMeta": {"variantId": 7, "label": "b"}}]);
    let lives = [
        ("inGameConfigVariants", Some(&live)),
        ("matchmakingVariants", Some(&other)),
    ];
    assert_eq!(
        translate_label("completeWith", &translate, "b", &lives),
        Ok(json!(7))
    );
}

#[test]
fn a_label_that_is_not_there_or_has_no_id_is_refused_with_the_reason() {
    let translate = translate();
    let live = variants_with(["9001", "9002"]);
    let lives = [("inGameConfigVariants", Some(&live))];
    let missing = translate_label("completeWith", &translate, "grumpy", &lives).unwrap_err();
    assert_eq!(
        missing,
        "completeWith: `grumpy` is not one of the labels Roblox's read of the item shows (control, friendly)"
    );
    let none = translate_label(
        "completeWith",
        &translate,
        "friendly",
        &[("inGameConfigVariants", None)],
    )
    .unwrap_err();
    assert!(none.contains("shows none"), "{none}");
    // A variant whose ID is empty, null or missing is a variant with no ID.
    for ids in [json!(""), Value::Null] {
        let live = json!([{"variantMeta": {"variantId": ids, "label": "friendly"}}]);
        let refused = translate_label(
            "completeWith",
            &translate,
            "friendly",
            &[("inGameConfigVariants", Some(&live))],
        )
        .unwrap_err();
        assert_eq!(
            refused,
            "completeWith: the entry of inGameConfigVariants labelled `friendly` has no value at /variantMeta/variantId yet, and the call needs it"
        );
    }
    let live = json!([{"variantMeta": {"label": "friendly"}}]);
    assert!(
        translate_label(
            "completeWith",
            &translate,
            "friendly",
            &[("inGameConfigVariants", Some(&live))]
        )
        .is_err()
    );
}

// ------------------------------------------------------------------------------ loading

#[test]
fn a_guard_of_one_call_is_read_like_the_kinds_and_refused_where_it_cannot_stand() {
    // The kind's own guard is the one it always was; a call's has its location in `update.<call>.only-when`.
    let start_guard = "      - property: state\n        is: draft\n        text: \"rollout starts";
    let (location, message) = load(&with(
        start_guard,
        "      - property: nothing\n        is: draft\n        text: \"rollout starts",
    ))
    .unwrap_err();
    assert_eq!(location, "update.start.only-when[0].property");
    assert!(message.contains("no property `nothing`"), "{message}");
    // A list of conditions may not be empty.
    let (location, _) = load(&gate("    only-when: []\n", "")).unwrap_err();
    assert_eq!(location, "update.go.only-when");
    // A condition names a property the kind reads, from a source and not from a list's row.
    assert!(
        load(&gate(
            "    only-when: { property: status, is: active, text: x }\n",
            ""
        ))
        .is_ok()
    );
    // A value the property cannot have is refused, with the property's own message.
    let (location, _) = load(&with(
        "      - property: state\n        is: running\n        text: \"rollout completes",
        "      - property: state\n        is: paused\n        text: \"rollout completes",
    ))
    .unwrap_err();
    assert_eq!(location, "update.complete.only-when[0].is");
}

#[test]
fn only_an_update_target_has_a_guard_of_its_own() {
    let on_create = with(
        "create:\n  op: POST apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/experiments\n",
        "create:\n  only-when: { property: state, is: draft, text: x }\n  op: POST apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/experiments\n",
    );
    let (location, _) = load(&on_create).unwrap_err();
    assert_eq!(location, "create.only-when");
    let on_remove = with(
        "remove:\n  op: DELETE",
        "remove:\n  only-when: { property: state, is: draft, text: x }\n  op: DELETE",
    );
    let (location, _) = load(&on_remove).unwrap_err();
    assert_eq!(location, "remove.only-when");
}

#[test]
fn a_value_that_no_call_writes_needs_a_sentence_and_a_call_that_writes_another() {
    let hold = |entries: &str| {
        gate("", "").replace(
            "write-when: { active: go }",
            &format!("write-when: {entries}"),
        )
    };
    assert!(load(&hold("{ active: go, stopped: { hold: why } }")).is_ok());
    let (location, _) = load(&hold("{ active: go, stopped: { hold: ' ' } }")).unwrap_err();
    assert_eq!(location, "properties.status.write-when.stopped.hold");
    let (location, _) = load(&hold("{ active: go, stopped: { why: x } }")).unwrap_err();
    assert!(
        location.starts_with("properties.status.write-when.stopped"),
        "{location}"
    );
    let (location, message) = load(&hold("{ stopped: { hold: why } }")).unwrap_err();
    assert_eq!(location, "properties.status.write-when");
    assert!(
        message.contains("at least one value that a call does"),
        "{message}"
    );
}

#[test]
fn a_value_for_a_call_is_refused_where_it_could_not_be_carried() {
    let refuse = |from: &str, to: &str| load(&with(from, to)).unwrap_err();
    // It is for a property that exists, and that chooses a call by name.
    let (location, _) = refuse(
        "    input-for: state\n    read: main:/experiment/scheduledTime",
        "    input-for: nothing\n    read: main:/experiment/scheduledTime",
    );
    assert_eq!(location, "properties.scheduledStartTime.input-for");
    let (location, message) = refuse(
        "    input-for: state\n    read: main:/experiment/scheduledTime",
        "    input-for: name\n    read: main:/experiment/scheduledTime",
    );
    assert_eq!(location, "properties.scheduledStartTime.input-for");
    assert!(message.contains("chooses no call"), "{message}");
    // It is written to a call that property chooses, and to a call with a body.
    let (location, message) = refuse(
        "    write: schedule:/scheduledStartTime\n",
        "    write: main:/scheduledStartTime\n",
    );
    assert_eq!(location, "properties.scheduledStartTime.write");
    assert!(
        message.contains("not a call that `state` chooses"),
        "{message}"
    );
    // It needs a write; it cannot choose a call itself, be read-only, take a default or be sent with another.
    let nowrite = with("    write: schedule:/scheduledStartTime\n", "")
        .lines()
        .filter(|l| !l.contains("The spec says only that the schedule's body"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let (location, _) = load(&nowrite).unwrap_err();
    assert_eq!(location, "properties.scheduledStartTime.input-for");
    let (location, _) = refuse(
        "    omitted-when-unset: true\n    write: schedule:/scheduledStartTime\n",
        "    omitted-when-unset: true\n    read-only: true\n    write: schedule:/scheduledStartTime\n",
    );
    assert!(
        location.starts_with("properties.scheduledStartTime"),
        "{location}"
    );
    let (location, _) = refuse(
        "    write: schedule:/scheduledStartTime\n",
        "    write: schedule:/scheduledStartTime\n    write-when: { true: start }\n",
    );
    assert!(
        location.starts_with("properties.scheduledStartTime"),
        "{location}"
    );
    // `optional` and `translate` are for a value for a call, and a label is text that is looked up in a list.
    let (location, _) = refuse(
        "  exposurePercent:\n    verified: verified\n    type: integer\n",
        "  exposurePercent:\n    verified: verified\n    optional: true\n    type: integer\n",
    );
    assert_eq!(location, "properties.exposurePercent.optional");
    let (location, message) = refuse(
        "      from: [inGameConfigVariants, matchmakingVariants]",
        "      from: [inGameConfigVariants, state]",
    );
    assert_eq!(location, "properties.completeWith.translate.from");
    assert!(message.contains("must be a `json` property"), "{message}");
    let (location, _) = refuse(
        "      from: [inGameConfigVariants, matchmakingVariants]",
        "      from: [nothing]",
    );
    assert_eq!(location, "properties.completeWith.translate.from");
    let (location, _) = refuse(
        "      label: /variantMeta/label\n",
        "      label: variantMeta\n",
    );
    assert_eq!(location, "properties.completeWith.translate.label");
    let (location, _) = refuse(
        "    type: string\n    input-for: state\n    optional: true\n",
        "    type: integer\n    input-for: state\n    optional: true\n",
    );
    assert_eq!(location, "properties.completeWith.translate");
}

// ------------------------------------------------------------------------------ the contract

#[test]
fn the_contract_says_it_of_a_definition_built_another_way() {
    // A guard on a call that names a property with no read.
    let mut d = experiment();
    d.properties
        .iter_mut()
        .find(|(n, _)| n == "state")
        .unwrap()
        .1
        .read
        .clear();
    let found = contract(&d);
    assert!(
        found.contains(&pair("bad-guard", "update.start.only-when[0].property")),
        "{found:?}"
    );
    assert!(
        found.contains(&pair("bad-guard", "update.complete.only-when[0].property")),
        "{found:?}"
    );
    // A value for a call whose owner chooses none.
    let mut d = experiment();
    d.properties
        .iter_mut()
        .find(|(n, _)| n == "state")
        .unwrap()
        .1
        .write_when
        .clear();
    let found = contract(&d);
    assert!(
        found.contains(&pair(
            "bad-input",
            "properties.scheduledStartTime.input-for"
        )),
        "{found:?}"
    );
    // A value for a call written to a call that is not the one chosen.
    let mut d = experiment();
    d.properties
        .iter_mut()
        .find(|(n, _)| n == "completeWith")
        .unwrap()
        .1
        .write[0]
        .target = "start".to_owned();
    let found = contract(&d);
    assert!(
        found.contains(&pair("bad-input", "properties.completeWith.write")),
        "{found:?}"
    );
    // A name that chooses a call with a body, with no value for it, is refused as before.
    let mut d = experiment();
    d.properties
        .iter_mut()
        .find(|(n, _)| n == "scheduledStartTime")
        .unwrap()
        .1
        .write
        .clear();
    let found = contract(&d);
    assert!(
        found.contains(&pair("bad-write", "properties.state.write-when[1]")),
        "{found:?}"
    );
}

#[test]
fn a_kind_with_a_guard_on_a_call_has_no_property_that_replaces_an_item() {
    let mut d = experiment();
    d.only_when.clear();
    d.gone_when = None;
    d.properties
        .iter_mut()
        .find(|(n, _)| n == "name")
        .unwrap()
        .1
        .recreate = true;
    let found = contract(&d);
    assert!(
        found.contains(&pair("bad-guard", "properties.name.recreate")),
        "{found:?}"
    );
}
