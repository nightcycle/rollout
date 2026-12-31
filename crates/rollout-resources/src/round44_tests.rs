//! Tests for what round 44 added to the config's definition: how a draft is judged (`blocked-by.draft`: `absent-on`,
//! `omit-when-absent`, `against`, `compare`) and `then.nothing-to-publish`. What loading refuses, what the contract
//! says, and how a refusal is recognised. Nothing here has been run against Roblox.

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
fn the_config_says_how_its_draft_is_judged() {
    let definition = config();
    let blocked = definition.blocked_by.as_ref().unwrap();
    assert_eq!(blocked.draft_absent_on, [404]);
    assert_eq!(blocked.draft_omit_when_absent, ["/draftHash"]);
    assert_eq!(blocked.draft_against, "published");
    assert_eq!(blocked.draft_compare.len(), 3);
    assert_eq!(blocked.draft_compare[0].each.as_deref(), Some("/value"));
    assert_eq!(
        blocked.draft_compare[0].property.as_deref(),
        Some("entries")
    );
    assert_eq!(validate(&definition, &Spec::embedded().unwrap()), []);
}

#[test]
fn loading_refuses_a_draft_that_is_not_judged_by_something() {
    for (from, to, at) in [
        (
            "absent-on: [404]",
            "absent-on: []",
            "blocked-by.draft.absent-on",
        ),
        (
            "absent-on: [404]",
            "absent-on: [200]",
            "blocked-by.draft.absent-on",
        ),
        (
            "against: published",
            "against: nowhere",
            "blocked-by.draft.against",
        ),
        (
            "each: /value, property: entries",
            "each: value",
            "blocked-by.draft",
        ),
        (
            "each: /value, property: entries",
            "each: /value, property: nothing",
            "blocked-by.draft.compare.property",
        ),
    ] {
        let (location, message) = load(&with(from, to)).unwrap_err();
        assert!(location.starts_with(at), "{location}: {message}");
    }
}

#[test]
fn the_contract_says_an_omitted_field_the_partial_call_does_not_send() {
    let definition = load(&with(
        "omit-when-absent: [/draftHash]",
        "omit-when-absent: [/other]",
    ))
    .unwrap();
    let problems = validate(&definition, &Spec::embedded().unwrap());
    assert!(
        problems.iter().any(
            |p| p.kind == "bad-blocked-by" && p.location == "blocked-by.draft.omit-when-absent"
        ),
        "{problems:?}"
    );
}

#[test]
fn the_publishes_of_the_overwrite_and_the_patch_name_the_refusal_and_the_reset() {
    let definition = config();
    for name in ["overwrite", "patch"] {
        let target = definition
            .update
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, t)| t)
            .unwrap();
        let nothing = target
            .then
            .as_ref()
            .and_then(|then| then.nothing_to_publish.as_ref())
            .unwrap_or_else(|| panic!("{name} has no nothing-to-publish"));
        assert_eq!((nothing.status, nothing.code.as_str()), (400, "EmptyDraft"));
        let reset = nothing.reset.as_ref().unwrap();
        assert!(reset.op.starts_with("DELETE "), "{}", reset.op);
    }
}

#[test]
fn loading_refuses_a_nothing_to_publish_that_does_not_hold_together() {
    let old = "        status: 400\n        code: EmptyDraft\n";
    for (from, to, at) in [
        ("status: 400", "status: 200", "nothing-to-publish.status"),
        ("code: EmptyDraft", "code: \"\"", "nothing-to-publish.code"),
        (
            "status: 400\n        code: EmptyDraft",
            "code: EmptyDraft",
            "nothing-to-publish.status",
        ),
    ] {
        assert!(text().contains(old));
        let (location, message) = load(&with(from, to)).unwrap_err();
        assert!(location.ends_with(at), "{location}: {message}");
    }
    let definition = load(&with(
        "op: DELETE apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/draft",
        "op: DELETE apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/nowhere",
    ))
    .unwrap();
    let problems = validate(&definition, &Spec::embedded().unwrap());
    assert!(
        problems
            .iter()
            .any(|p| p.kind == "unknown-operation"
                && p.location.contains("nothing-to-publish.reset")),
        "{problems:?}"
    );
}

#[test]
fn a_refusal_is_recognised_by_its_status_and_the_code_member_of_its_body() {
    let definition = config();
    let changed = [("entries".to_owned(), json!({"a": 1}))];
    let (targets, _) = update_targets(&definition, &changed).unwrap();
    assert_eq!(targets, ["overwrite"]);
    let context = ParamContext {
        id: Some("InExperienceConfig"),
        experience_id: Some("100"),
        ..ParamContext::default()
    };
    let call = plan_update_target(&definition, &changed, "overwrite", &context).unwrap();
    let then = call.then.unwrap();
    let live = r#"UnknownOp: HTTP 400: {"validationErrors":[{"key":"","code":"EmptyDraft","message":"The draft contains no changes from the current published configuration and cannot be published."}]}"#;
    assert!(then.refused_with_nothing_to_publish(Some(400), live));
    // Spaces around the colon, and a body cut short after the code.
    assert!(then.refused_with_nothing_to_publish(Some(400), r#"{"code" : "EmptyDraft", "mess"#));
    assert!(!then.refused_with_nothing_to_publish(Some(409), live));
    assert!(!then.refused_with_nothing_to_publish(None, live));
    assert!(!then.refused_with_nothing_to_publish(Some(400), r#"{"code":"EmptyDraftX"}"#));
    assert!(!then.refused_with_nothing_to_publish(Some(400), "EmptyDraft"));
    // Round 46: the reset quotes the hash from the response of the call that made the draft.
    let reset = then
        .reset_call(&json!({"draftHash": "h3"}))
        .unwrap()
        .unwrap();
    assert_eq!(reset.params["repository"], json!("InExperienceConfig"));
    assert_eq!(reset.body, WriteBody::Json(json!({"draftHash": "h3"})));
}
