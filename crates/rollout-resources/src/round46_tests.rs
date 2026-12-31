//! Tests for what round 46 added to the format: `blocked-by.kept` (a winner a completion rolled out), the reset that
//! quotes the draft's hash (`nothing-to-publish.reset.body` and `fixed`), and `unset-is: [null]` on the config's entries
//! (a `null` entry is the same as an absent one). What loading refuses, what the contract says, and how a value
//! compares. Nothing here has been run against Roblox.

use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

fn config() -> Definition {
    builtin_definition("config").unwrap().unwrap()
}

fn experiment() -> Definition {
    builtin_definition("experiment").unwrap().unwrap()
}

fn text() -> &'static str {
    include_str!("../../../resources/config.yml")
}

fn load(text: &str) -> Result<Definition, (String, String)> {
    match Definition::from_yaml_str(text) {
        Ok(definition) => Ok(definition),
        Err(DefinitionError::Invalid { location, message }) => Err((location, message)),
        Err(other) => panic!("{other:?}"),
    }
}

fn with(from: &str, to: &str) -> String {
    assert!(text().contains(from), "`{from}` is not in the definition");
    text().replacen(from, to, 1)
}

// ---- blocked-by.kept

#[test]
fn the_config_says_what_keeps_a_winner() {
    let definition = config();
    let kept = definition
        .blocked_by
        .as_ref()
        .and_then(|blocked| blocked.kept.as_ref())
        .expect("the config keeps a winner");
    assert_eq!(kept.completed_at, "/state");
    assert_eq!(kept.completed_is, ["EXPERIMENT_STATE_COMPLETED"]);
    assert_eq!(kept.baseline, "/variantMeta/isBaseline");
    assert_eq!(kept.value, "/configEntry/entryValue");
    assert!(!kept.text.is_empty());
}

#[test]
fn loading_refuses_a_kept_that_does_not_hold_together() {
    for (from, to, at) in [
        (
            "    completed: { at: /state, is: EXPERIMENT_STATE_COMPLETED }\n",
            "",
            "blocked-by.kept.completed",
        ),
        (
            "completed: { at: /state, is: EXPERIMENT_STATE_COMPLETED }",
            "completed: { at: /state, is: [] }",
            "blocked-by.kept.completed.is",
        ),
        (
            "completed: { at: /state, is: EXPERIMENT_STATE_COMPLETED }",
            "completed: { at: state, is: EXPERIMENT_STATE_COMPLETED }",
            "blocked-by.kept.completed.at",
        ),
        (
            "    baseline: /variantMeta/isBaseline\n",
            "",
            "blocked-by.kept.baseline",
        ),
        (
            "    value: /configEntry/entryValue\n",
            "    value: \"\"\n",
            "blocked-by.kept.value",
        ),
        (
            "    value: /configEntry/entryValue\n",
            "    value: /configEntry/entryValue\n    other: 1\n",
            "blocked-by.kept.other",
        ),
        (
            "    text: \"Roblox published the winner's value",
            "    text: \" \"\n    # Roblox published the winner's value",
            "blocked-by.kept.text",
        ),
    ] {
        let (location, message) = load(&with(from, to)).unwrap_err();
        assert!(location.ends_with(at), "{at}: {location}: {message}");
    }
}

#[test]
fn a_kind_that_names_no_kept_loads_and_keeps_nothing() {
    let start = text()
        .find("  # A completion that rolls out a winner")
        .unwrap();
    let end = text()
        .find("  text: \"Roblox's message, 2026-12-04: \\\"Configuration is used")
        .unwrap();
    let mut changed = text().to_owned();
    changed.replace_range(start..end, "");
    let definition = load(&changed).unwrap();
    assert!(definition.blocked_by.unwrap().kept.is_none());
}

#[test]
fn the_contract_accepts_what_the_config_says_of_the_experiment() {
    let definitions = vec![config(), experiment()];
    let problems = validate_blocked_by(&definitions, &Spec::embedded().unwrap());
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn the_contract_refuses_a_state_the_spec_does_not_give() {
    for (from, to, at) in [
        (
            "completed: { at: /state, is: EXPERIMENT_STATE_COMPLETED }",
            "completed: { at: /state, is: EXPERIMENT_STATE_FINISHED }",
            "blocked-by.kept.completed.is",
        ),
        (
            "running: { at: /state, is: EXPERIMENT_STATE_RUNNING }",
            "running: { at: /state, is: EXPERIMENT_STATE_GOING }",
            "blocked-by.running.is",
        ),
    ] {
        let definitions = vec![load(&with(from, to)).unwrap(), experiment()];
        let problems = validate_blocked_by(&definitions, &Spec::embedded().unwrap());
        assert!(
            problems
                .iter()
                .any(|(kind, p)| kind == "config" && p.location == at),
            "{at}: {problems:?}"
        );
    }
}

#[test]
fn the_contract_refuses_a_path_that_is_not_in_the_experiments_schema() {
    for (from, to, at) in [
        (
            "completed: { at: /state, is: EXPERIMENT_STATE_COMPLETED }",
            "completed: { at: /status, is: EXPERIMENT_STATE_COMPLETED }",
            "blocked-by.kept.completed.at",
        ),
        (
            "baseline: /variantMeta/isBaseline",
            "baseline: /variantMeta/isControl",
            "blocked-by.kept.baseline",
        ),
        (
            "value: /configEntry/entryValue",
            "value: /configEntry/entryValues",
            "blocked-by.kept.value",
        ),
        (
            "uses: { from: [inGameConfigVariants], key: /configEntry/key }",
            "uses: { from: [inGameConfigVariants], key: /configEntry/name }",
            "blocked-by.uses.key",
        ),
    ] {
        let definitions = vec![load(&with(from, to)).unwrap(), experiment()];
        let problems = validate_blocked_by(&definitions, &Spec::embedded().unwrap());
        assert!(
            problems
                .iter()
                .any(|(kind, p)| kind == "config" && p.location == at),
            "{at}: {problems:?}"
        );
    }
}

#[test]
fn the_contract_refuses_a_blocking_kind_that_is_not_there() {
    let definitions = vec![config()];
    let problems = validate_blocked_by(&definitions, &Spec::embedded().unwrap());
    assert!(
        problems
            .iter()
            .any(|(_, p)| p.location == "blocked-by.kind"),
        "{problems:?}"
    );
}

// ---- the reset quotes the draft's hash

#[test]
fn the_configs_reset_sends_the_hash_of_the_draft_the_write_made() {
    let definition = config();
    for name in ["overwrite", "patch"] {
        let target = definition
            .update
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, t)| t)
            .unwrap();
        let reset = target
            .then
            .as_ref()
            .and_then(|then| then.nothing_to_publish.as_ref())
            .and_then(|nothing| nothing.reset.as_ref())
            .unwrap();
        assert_eq!(reset.body, BodyKind::Json, "{name}");
        assert_eq!(reset.fixed.len(), 1, "{name}");
        assert_eq!(reset.fixed[0].0, "/draftHash");
    }
    assert_eq!(validate(&definition, &Spec::embedded().unwrap()), []);
}

fn then_of_overwrite() -> ThenCall {
    let definition = config();
    let changed = [("entries".to_owned(), json!({"a": 1}))];
    let context = ParamContext {
        id: Some("InExperienceConfig"),
        experience_id: Some("100"),
        ..ParamContext::default()
    };
    plan_update_target(&definition, &changed, "overwrite", &context)
        .unwrap()
        .then
        .unwrap()
}

#[test]
fn the_reset_is_built_from_the_answer_of_the_call_that_made_the_draft() {
    let then = then_of_overwrite();
    let reset = then
        .reset_call(&json!({"draftHash": "h3"}))
        .unwrap()
        .unwrap();
    assert_eq!(reset.body, WriteBody::Json(json!({"draftHash": "h3"})));
    assert_eq!(reset.params["repository"], json!("InExperienceConfig"));
    assert!(reset.op.starts_with("DELETE "));
}

#[test]
fn a_reset_with_no_hash_to_quote_is_not_built() {
    let then = then_of_overwrite();
    for response in [json!({}), json!({"draftHash": null}), Value::Null] {
        let built = then.reset_call(&response).unwrap();
        assert!(
            built.as_ref().is_err_and(|e| e.contains("draftHash")),
            "{response}: {built:?}"
        );
    }
}

#[test]
fn loading_refuses_a_reset_that_does_not_hold_together() {
    let old =
        "          body: json\n          fixed:\n            /draftHash: $response:/draftHash\n";
    assert!(text().contains(old));
    for (to, at) in [
        (
            "          body: multipart\n          fixed:\n            /draftHash: $response:/draftHash\n",
            "nothing-to-publish.reset.body",
        ),
        (
            "          body: json\n          fixed:\n            draftHash: $response:/draftHash\n",
            "fixed",
        ),
    ] {
        let (location, message) = load(&text().replacen(old, to, 1)).unwrap_err();
        assert!(location.contains(at), "{at}: {location}: {message}");
    }
}

#[test]
fn the_contract_refuses_a_reset_body_the_spec_does_not_have() {
    let old =
        "          body: json\n          fixed:\n            /draftHash: $response:/draftHash\n";
    let changed = text().replacen(
        old,
        "          body: json\n          fixed:\n            /hash: $response:/draftHash\n",
        1,
    );
    let problems = validate(&load(&changed).unwrap(), &Spec::embedded().unwrap());
    assert!(
        problems
            .iter()
            .any(|p| p.location.contains("nothing-to-publish.reset.fixed")),
        "{problems:?}"
    );
    let none = text().replacen(
        old,
        "          body: none\n          fixed:\n            /draftHash: $response:/draftHash\n",
        1,
    );
    let problems = validate(&load(&none).unwrap(), &Spec::embedded().unwrap());
    assert!(
        problems.iter().any(|p| p.kind == "bad-then"),
        "{problems:?}"
    );
}

// ---- a null entry is the same as an absent one

#[test]
fn an_entry_named_null_equals_an_absent_one() {
    let definition = config();
    let entries = definition.property("entries").unwrap();
    let desired = json!({"a": 1, "gone": null});
    let live = Observed::Known(json!({"a": 1}));
    assert_eq!(compare(entries, &desired, &live), Difference::Same);
    // Roblox may read a removed entry back as `null`.
    let live = Observed::Known(json!({"a": 1, "gone": null}));
    assert_eq!(compare(entries, &desired, &live), Difference::Same);
}

#[test]
fn an_entry_named_null_that_roblox_has_is_a_change() {
    let definition = config();
    let entries = definition.property("entries").unwrap();
    let desired = json!({"a": 1, "gone": null});
    let live = Observed::Known(json!({"a": 1, "gone": "x"}));
    assert!(matches!(
        compare(entries, &desired, &live),
        Difference::Changed { .. }
    ));
    let live = Observed::Known(json!({"a": 2}));
    assert!(matches!(
        compare(entries, &desired, &live),
        Difference::Changed { .. }
    ));
}

#[test]
fn an_entry_set_to_a_value_is_still_a_change_where_roblox_lacks_it() {
    let definition = config();
    let entries = definition.property("entries").unwrap();
    let live = Observed::Known(json!({"a": 1}));
    assert!(matches!(
        compare(entries, &json!({"a": 1, "b": 2}), &live),
        Difference::Changed { .. }
    ));
}

// ---- round 47: an entry named null is left out of a call that sends the whole map

fn body_of(call: &WriteCall) -> Value {
    match &call.body {
        WriteBody::Json(body) => body.clone(),
        other => panic!("{other:?}"),
    }
}

fn config_context() -> ParamContext<'static> {
    ParamContext {
        id: Some("InExperienceConfig"),
        experience_id: Some("100"),
        ..ParamContext::default()
    }
}

#[test]
fn an_entry_named_null_is_left_out_of_the_overwrite_and_the_create_but_not_the_patch() {
    let definition = config();
    let entries = json!({"keep": "1", "gone": null});
    let changed = [("entries".to_owned(), entries.clone())];
    let overwrite =
        plan_update_target(&definition, &changed, "overwrite", &config_context()).unwrap();
    assert_eq!(body_of(&overwrite)["entries"], json!({"keep": "1"}));
    let fresh = [FreshValue {
        source: "draft".to_owned(),
        pointer: "/draftHash".to_owned(),
        value: Ok(json!("h1")),
    }];
    let with_draft = ParamContext {
        fresh: &fresh,
        ..config_context()
    };
    let patch = plan_update_target(&definition, &changed, "patch", &with_draft).unwrap();
    assert_eq!(
        body_of(&patch)["entries"],
        entries,
        "a partial call names a removal"
    );
    let (create, _) = plan_create(&definition, &changed, &config_context()).unwrap();
    assert_eq!(body_of(&create)["entries"], json!({"keep": "1"}));
}

#[test]
fn only_a_property_that_reads_null_as_unset_has_its_nulls_left_out_of_a_whole_call() {
    // The same value for a property that does not say `null` is unset (the rules): nothing is left out.
    let definition = config();
    let changed = [(
        "conditionalRules.rules".to_owned(),
        json!({"r1": null, "r2": {"condition": "x"}}),
    )];
    let overwrite =
        plan_update_target(&definition, &changed, "overwrite", &config_context()).unwrap();
    assert_eq!(
        body_of(&overwrite)["conditionalRules"]["rules"],
        json!({"r1": null, "r2": {"condition": "x"}})
    );
}
