//! Tests for round 59: "A kind whose writes the guard sees" (`docs/13`). A kind with `blocked-by` is refused at
//! loading when an update target is not written by the blocked property, or when its `remove` is a call, since
//! `guard_write` judges entries and would see neither. Nothing here has been run against Roblox.

use rbx_web::spec::Spec;

use super::*;
use crate::definition::blocked_writes_problems;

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

/// The config with `extra` added to its `update` section.
fn with_update(extra: &str) -> String {
    let old = "update:\n";
    assert!(text().contains(old));
    text().replacen(old, &format!("{old}{extra}"), 1)
}

const RESTORE: &str = "  restore:\n    op: POST apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/revisions:restore\n    params: { universeId: $experience.id, repository: $id }\n    body: none\n";

#[test]
fn the_built_in_config_loads_and_its_targets_are_written_by_entries() {
    let config = builtin_definition("config").unwrap().unwrap();
    assert!(config.blocked_by.is_some());
    assert!(matches!(config.remove, RemoveDef::None));
    assert!(blocked_writes_problems(&config).is_empty());
    for (name, _) in &config.update {
        assert!(
            config
                .property("entries")
                .unwrap()
                .write
                .iter()
                .any(|write| write.target == *name),
            "{name}"
        );
    }
}

#[test]
fn a_project_patch_that_adds_a_body_none_restore_target_is_refused_at_loading() {
    let (location, message) = load(&with_update(RESTORE)).unwrap_err();
    assert_eq!(location, "update.restore", "{message}");
    assert!(message.contains("guard"), "{message}");
}

#[test]
fn a_project_patch_through_the_builtin_loader_is_refused_the_same_way() {
    let patch = serde_json::json!({"update": {"restore": {
        "op": "POST apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/revisions:restore",
        "params": {"universeId": "$experience.id", "repository": "$id"},
        "body": "none"
    }}});
    match builtin_with_patches(&[("config", &patch)]) {
        Err(DefinitionError::Invalid { location, .. }) => assert_eq!(location, "update.restore"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_target_with_a_json_body_that_entries_does_not_write_to_is_refused() {
    let extra = RESTORE.replace("body: none", "body: json");
    let (location, _) = load(&with_update(&extra)).unwrap_err();
    assert_eq!(location, "update.restore");
}

#[test]
fn a_remove_that_is_a_call_is_refused() {
    let old = "
remove: none
";
    assert!(text().contains(old));
    let base = text().replacen(
        old,
        "
remove:
  op: DELETE apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/draft
  params: { universeId: $experience.id, repository: $id }
  body: none
",
        1,
    );
    let (location, message) = load(&base).unwrap_err();
    assert_eq!(location, "remove", "{message}");
    assert!(message.contains("guard"), "{message}");
}

#[test]
fn a_kind_without_blocked_by_is_not_judged() {
    let other = builtin_definition("experience").unwrap().unwrap();
    assert!(other.blocked_by.is_none());
    assert!(blocked_writes_problems(&other).is_empty());
}

#[test]
fn the_contract_reports_bad_blocked_by_for_a_definition_built_another_way() {
    let spec = Spec::embedded().unwrap();
    let mut config = builtin_definition("config").unwrap().unwrap();
    assert_eq!(validate(&config, &spec), []);
    // A target no property writes to.
    let target = config.update[0].1.clone();
    config.update.push(("restore".to_owned(), target));
    let problems = validate(&config, &spec);
    assert!(
        problems
            .iter()
            .any(|p| p.kind == "bad-blocked-by" && p.location == "update.restore"),
        "{problems:?}"
    );
    // A removal that is a call.
    let mut config = builtin_definition("config").unwrap().unwrap();
    let call = config.update[0].1.clone();
    config.remove = RemoveDef::Call(Box::new(call));
    let problems = validate(&config, &spec);
    assert!(
        problems
            .iter()
            .any(|p| p.kind == "bad-blocked-by" && p.location == "remove"),
        "{problems:?}"
    );
}
