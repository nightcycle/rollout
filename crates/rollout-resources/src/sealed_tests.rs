//! Tests for `sealed` properties ("Types" in `docs/13`): a value Roblox takes only encrypted,
//! such as a secret's. What loading accepts and refuses, what the contract check says, the values
//! a project may give, and the calls that carry one.

use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const SECRET: &str = include_str!("../../../resources/secret.yml");

/// The secret definition with one passage replaced.
fn with(old: &str, new: &str) -> String {
    assert!(SECRET.contains(old), "`{old}` is not in secret.yml");
    SECRET.replacen(old, new, 1)
}

fn definition(text: &str) -> Definition {
    Definition::from_yaml_str(text).unwrap()
}

fn invalid(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an invalid definition, found {other:?}"),
    }
}

fn contract(text: &str) -> Vec<(String, String)> {
    validate(&definition(text), &Spec::embedded().unwrap())
        .into_iter()
        .map(|problem| (problem.kind, problem.location))
        .collect()
}

fn pair(kind: &str, location: &str) -> (String, String) {
    (kind.to_owned(), location.to_owned())
}

fn secret() -> Definition {
    definition(SECRET)
}

fn property(definition: &Definition) -> &PropertyDef {
    definition.property("value").unwrap()
}

fn keys() -> Vec<(String, Result<String, String>)> {
    vec![
        ("publicKey".to_owned(), Ok("KEY".to_owned())),
        ("keyId".to_owned(), Ok("k1".to_owned())),
    ]
}

fn context(keys: &[(String, Result<String, String>)]) -> ParamContext<'_> {
    ParamContext {
        id: Some("DISCORD_WEBHOOK"),
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: keys,
        fresh: &[],
    }
}

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

#[test]
fn a_sealed_property_is_written_with_a_key_from_the_context_and_never_read() {
    let d = secret();
    let value = property(&d);
    assert_eq!(
        value.kind,
        PropertyKind::Sealed {
            seal: ParamValue::Context("publicKey".to_owned())
        }
    );
    assert!(value.read.is_empty());
    assert_eq!(value.grade(), Grade::None);
    assert_eq!(value.write_targets(), ["create", "main"]);
}

#[test]
fn the_secret_definition_matches_the_pinned_spec() {
    assert_eq!(contract(SECRET), []);
}

#[test]
fn a_sealed_property_needs_its_key() {
    let (location, message) = invalid(&with("    seal: $context.publicKey\n", ""));
    assert_eq!(location, "properties.value.seal");
    assert_eq!(message, "required key is missing");
}

#[test]
fn the_key_is_a_context_value_and_nothing_else() {
    for seal in ["$id", "$experience.id", "KEY", "5"] {
        let (location, _) = invalid(&with(
            "    seal: $context.publicKey\n",
            &format!("    seal: {seal}\n"),
        ));
        assert_eq!(location, "properties.value.seal", "{seal}");
    }
}

#[test]
fn a_context_value_that_does_not_exist_is_a_contract_problem() {
    assert_eq!(
        contract(&with("seal: $context.publicKey", "seal: $context.nothing")),
        [pair("unknown-context", "properties.value.seal")]
    );
}

#[test]
fn only_a_sealed_property_has_a_seal() {
    let (location, _) = invalid(&with(
        "    type: string\n",
        "    type: string\n    seal: $context.publicKey\n",
    ));
    assert_eq!(location, "properties.domain.seal");
}

#[test]
fn a_sealed_property_is_not_read() {
    assert_eq!(
        contract(&with(
            "    write: [create:/secret, main:/secret]",
            "    read: item:/secret\n    write: [create:/secret, main:/secret]"
        )),
        [pair("bad-read", "properties.value.read")]
    );
}

#[test]
fn a_sealed_property_is_written() {
    // The domain lists the value in its `sent-with`, which needs the value to write somewhere.
    let text = with("    write: [create:/secret, main:/secret]\n", "")
        .replace("    sent-with: [value]\n", "");
    let problems = contract(&text);
    assert!(
        problems.contains(&pair("bad-write", "properties.value.write")),
        "{problems:?}"
    );
}

#[test]
fn a_sealed_property_is_written_into_a_json_body_only() {
    let problems = contract(&with(
        "  op: POST apis/cloud/v2/universes/{universeId}/secrets\n  params: { universeId: $experience.id }\n  body: json",
        "  op: POST apis/cloud/v2/universes/{universeId}/secrets\n  params: { universeId: $experience.id }\n  body: multipart",
    ));
    assert!(
        problems.contains(&pair("bad-write", "properties.value.write[0]")),
        "{problems:?}"
    );
}

#[test]
fn a_sealed_property_cannot_be_read_only_defaulted_recreated_or_sent_with() {
    for (extra, location) in [
        ("    read-only: true\n", "properties.value.write"),
        ("    default: x\n", "properties.value.default"),
        ("    recreate: true\n", "properties.value.recreate"),
        ("    sent-with: [domain]\n", "properties.value.sent-with"),
        (
            "    omitted-when-unset: true\n",
            "properties.value.omitted-when-unset",
        ),
    ] {
        let (found, _) = invalid(&with(
            "    seal: $context.publicKey\n",
            &format!("    seal: $context.publicKey\n{extra}"),
        ));
        assert_eq!(found, location, "{extra}");
    }
}

#[test]
fn the_project_names_an_environment_variable() {
    let d = secret();
    let value = property(&d);
    for name in ["DISCORD_WEBHOOK", "_x", "a1"] {
        let given = json!({ "env": name });
        assert_eq!(
            normalize_desired("value", value, &given),
            Ok(given.clone()),
            "{name}"
        );
        assert_eq!(sealed_variable(&given), Some(name));
    }
}

#[test]
fn a_literal_value_is_refused_without_repeating_it() {
    let d = secret();
    let value = property(&d);
    let message = "a secret's value is not written in rollout.yml; name an environment variable: value: { env: NAME }";
    for literal in [
        json!("https://discord.example/api/webhooks/distinctive-plaintext"),
        json!(1234),
        json!(true),
        json!(["distinctive-plaintext"]),
    ] {
        let error = normalize_desired("value", value, &literal).unwrap_err();
        assert_eq!(error, message);
        assert!(!error.contains("distinctive-plaintext"));
    }
}

#[test]
fn a_map_that_is_not_an_environment_variable_is_refused() {
    let d = secret();
    let value = property(&d);
    for given in [
        json!(null),
        json!({}),
        json!({ "env": 5 }),
        json!({ "env": "A", "also": "B" }),
        json!({ "environment": "A" }),
    ] {
        let error = normalize_desired("value", value, &given).unwrap_err();
        assert!(error.contains("{ env: NAME }"), "{given}: {error}");
    }
    assert!(normalize_desired("value", value, &json!({ "env": "" })).is_err());
    for name in ["1ABC", "A-B", "A B", "A.B"] {
        let error = normalize_desired("value", value, &json!({ "env": name })).unwrap_err();
        assert!(error.contains("letters, digits and underscores"), "{name}");
        assert!(!error.contains(name), "{name}");
    }
}

#[test]
fn a_sealed_value_is_never_compared() {
    let d = secret();
    let value = property(&d);
    assert_eq!(
        compare(value, &json!({ "env": "A" }), &Observed::Known(json!("x"))),
        Difference::Unknown
    );
}

#[test]
fn a_create_carries_the_name_the_key_id_and_the_sealed_value() {
    let d = secret();
    let keys = keys();
    let (call, left) = plan_create(
        &d,
        &desired(&[("value", json!("SEALED")), ("domain", json!("*"))]),
        &context(&keys),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(
        call.body,
        WriteBody::Json(json!({
            "id": "DISCORD_WEBHOOK",
            "key_id": "k1",
            "secret": "SEALED",
            "domain": "*"
        }))
    );
}

#[test]
fn a_rewrite_sends_the_value_and_the_key_id_and_nothing_else() {
    let d = secret();
    let keys = keys();
    let (calls, left) =
        plan_update(&d, &desired(&[("value", json!("SEALED"))]), &context(&keys)).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target, "main");
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({ "key_id": "k1", "secret": "SEALED" }))
    );
    assert_eq!(calls[0].properties, ["value"]);
}

#[test]
fn a_changed_domain_alone_sends_the_key_id_it_is_fixed_with_and_not_the_value() {
    // The definition layer sends what the project gives. The value that must go with a change of
    // domain is added by the engine, from `sent-with` ("Sealed values" in `docs/13`).
    let d = secret();
    let keys = keys();
    let (calls, _) = plan_update(
        &d,
        &desired(&[("domain", json!("a.example"))]),
        &context(&keys),
    )
    .unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target, "main");
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({ "domain": "a.example", "key_id": "k1" }))
    );
    assert_eq!(secret().property("domain").unwrap().sent_with, ["value"]);
}

#[test]
fn both_changed_make_one_call() {
    let d = secret();
    let keys = keys();
    let (calls, _) = plan_update(
        &d,
        &desired(&[("value", json!("SEALED")), ("domain", json!("a.example"))]),
        &context(&keys),
    )
    .unwrap();
    let targets: Vec<&str> = calls.iter().map(|c| c.target.as_str()).collect();
    assert_eq!(targets, ["main"]);
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({ "domain": "a.example", "key_id": "k1", "secret": "SEALED" }))
    );
}

#[test]
fn a_sealed_property_takes_no_companions_and_is_nobody_elses() {
    // On a masked target, properties that share a field are written together; a sealed one never
    // is, and never makes another one a companion.
    let text = r#"
kind: demo
section: demos
parent: experience
id: label
context:
  publicKey: key:/secret
read:
  key:
    op: GET apis/cloud/v2/universes/{universeId}/secrets/public-key
    params: { universeId: $experience.id }
update:
  main:
    op: PATCH apis/cloud/v2/universes/{universeId}/secrets/{secretId}
    params: { universeId: $experience.id, secretId: $id }
    body: json
    mask: updateMask
properties:
  value:
    type: sealed
    seal: $context.publicKey
    write: main:/secret
  domain:
    type: string
    read: item:/domain
    write: main:/secret
list:
  op: GET apis/cloud/v2/universes/{universeId}/secrets
  params: { universeId: $experience.id }
  items: /secrets
  id: /id
"#;
    let d = definition(text);
    assert_eq!(written_together(&d, "value"), Vec::<String>::new());
    assert_eq!(written_together(&d, "domain"), Vec::<String>::new());
}
