//! Tests for `blocked-by` ("A write that is refused while another item runs" in `docs/13`): what loading refuses, what the
//! contract says, the calls chosen for a whole and a partial write, and that the built-in definitions agree with each
//! other. Nothing here has been run against Roblox.

use rbx_web::spec::Spec;
use serde_json::json;

use super::*;

fn config() -> Definition {
    builtin_definition("config").unwrap().unwrap()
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

#[test]
fn the_config_says_what_blocks_it_and_the_contract_accepts_it() {
    let definition = config();
    let blocked = definition.blocked_by.as_ref().unwrap();
    assert_eq!(blocked.kind, "experiment");
    assert_eq!(blocked.repositories, ["InExperienceConfig"]);
    assert_eq!(blocked.running_is, ["EXPERIMENT_STATE_RUNNING"]);
    assert_eq!(
        (blocked.whole.as_str(), blocked.partial.as_str()),
        ("overwrite", "patch")
    );
    assert!(blocked.doubt.contains("scheduled"));
    assert_eq!(validate(&definition, &Spec::embedded().unwrap()), []);
}

#[test]
fn the_built_in_kinds_agree_on_what_blocked_by_names() {
    let all = builtin().unwrap();
    for definition in &all {
        let Some(blocked) = &definition.blocked_by else {
            continue;
        };
        let other = all.iter().find(|d| d.kind == blocked.kind).unwrap();
        assert!(other.list.is_some());
        for name in &blocked.uses_from {
            assert!(other.property(name).is_some(), "{name}");
        }
        assert!(other.property(&blocked.freed_property).is_some());
        for value in &blocked.freed_is {
            assert!(
                normalize_desired(
                    &blocked.freed_property,
                    other.property(&blocked.freed_property).unwrap(),
                    value
                )
                .is_ok(),
                "{value}"
            );
        }
    }
}

#[test]
fn a_whole_write_is_the_overwrite_and_a_partial_one_the_patch() {
    let definition = config();
    let changed = [("entries".to_owned(), json!({"a": 1}))];
    assert_eq!(
        update_targets(&definition, &changed).unwrap().0,
        ["overwrite"]
    );
    assert_eq!(
        update_targets_in(&definition, &changed, false).unwrap().0,
        ["overwrite"]
    );
    assert_eq!(
        update_targets_in(&definition, &changed, true).unwrap().0,
        ["patch"]
    );
    // The rules have no partial call: no call carries them.
    let rules = [("conditionalRules.rules".to_owned(), json!({}))];
    let (targets, left) = update_targets_in(&definition, &rules, true).unwrap();
    assert!(targets.is_empty());
    assert_eq!(left, ["conditionalRules.rules"]);
}

#[test]
fn loading_refuses_a_blocked_by_that_does_not_hold_together() {
    for (from, to, at) in [
        (
            "call: { whole: overwrite, partial: patch }",
            "call: { whole: overwrite, partial: overwrite }",
            "blocked-by.call",
        ),
        (
            "call: { whole: overwrite, partial: patch }",
            "call: { whole: overwrite, partial: nothing }",
            "blocked-by.call.partial",
        ),
        (
            "property: entries\n  # A whole call",
            "property: configVersion\n  # A whole call",
            "blocked-by.property",
        ),
        (
            "  confirm-empty-after: 10\n",
            "",
            "blocked-by.confirm-empty-after",
        ),
        (
            "confirm-empty-after: 10",
            "confirm-empty-after: 0",
            "blocked-by.confirm-empty-after",
        ),
        (
            "confirm-empty-after: 10",
            "confirm-empty-after: 61",
            "blocked-by.confirm-empty-after",
        ),
        (
            "confirm-empty-after: 10",
            "confirm-empty-after: ten",
            "blocked-by.confirm-empty-after",
        ),
        (
            "source: draft\n    # A draft",
            "source: nowhere\n    # A draft",
            "blocked-by.draft.source",
        ),
        (
            "  repositories: [InExperienceConfig]\n",
            "",
            "blocked-by.repositories",
        ),
        (
            "  text: \"Roblox's message",
            "  surprise: 1\n  text: \"Roblox's message",
            "blocked-by.surprise",
        ),
        (
            "running: { at: /state, is: EXPERIMENT_STATE_RUNNING }",
            "running: { at: state, is: EXPERIMENT_STATE_RUNNING }",
            "blocked-by.running.at",
        ),
    ] {
        let (location, message) = load(&with(from, to)).unwrap_err();
        assert_eq!(location, at, "{message}");
    }
    // A partial call that is `whole` carries every property, which is not partial.
    let (location, _) = load(&with(
        "  patch:\n    op: PATCH apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/draft\n    params: { universeId: $experience.id, repository: $id }\n    body: json\n",
        "  patch:\n    op: PATCH apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/draft\n    params: { universeId: $experience.id, repository: $id }\n    body: json\n    whole: true\n",
    ))
    .unwrap_err();
    assert_eq!(location, "blocked-by.call.partial");
}

#[test]
fn the_contract_says_a_draft_pointer_the_spec_does_not_have() {
    let definition = load(&with(
        "{ draft: /conditionalRules/rulesOrder,",
        "{ draft: /nothing/here,",
    ))
    .unwrap();
    let problems = validate(&definition, &Spec::embedded().unwrap());
    assert!(
        problems
            .iter()
            .any(|p| p.kind == "unknown-pointer" && p.location == "blocked-by.draft.compare"),
        "{problems:?}"
    );
}
