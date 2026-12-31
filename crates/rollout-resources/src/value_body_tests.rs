//! Tests for a value as the body ("Writes" in `docs/13`): a `json` target that a property writes
//! with the pointer `/` sends that property's value, by itself, as the whole JSON body. The calls
//! it builds, what loading rejects, and the contract check over real operations.

use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const LIST: &str = "GET gameinternationalization/v1/supported-languages/games/{gameId}";
const AUTOMATIC: &str = "PATCH gameinternationalization/v1/supported-languages/games/{gameId}/languages/{languageCode}/automatic-translation-status";
const NAMES: &str = "PATCH gameinternationalization/v1/name-description/games/{gameId}";
const SOURCE_LANGUAGE: &str = "PATCH gameinternationalization/v1/source-language/games/{gameId}";
const ENTRY: &str =
    "POST apis/datastores/v1/universes/{universeId}/standard-datastores/datastore/entries/entry";

/// A kind named by the project with one property of `kind`, written with `/` to the update target
/// `main`, which calls `op` and has `target_extra` more keys.
fn kind(op: &str, kind: &str, target_extra: &str, more: &str) -> String {
    format!(
        r#"
kind: demo
section: demos
parent: experience
id: label
list:
  op: {LIST}
  params: {{ gameId: $experience.id }}
  items: /data
  id: /languageCode
read:
  main:
    op: {LIST}
    params: {{ gameId: $experience.id }}
update:
  main:
    op: {op}
    params: {{ gameId: $experience.id, languageCode: $id }}
    body: json
{target_extra}properties:
  value:
    type: {kind}
    read: main:/data/0/languageCode
    write: main:/
{more}"#
    )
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

fn call(d: &Definition, value: Value) -> WriteCall {
    let context = ParamContext {
        id: Some("es"),
        experience_id: Some("5"),
        ..ParamContext::default()
    };
    let changed = vec![("value".to_owned(), value)];
    let (mut calls, left) = plan_update(d, &changed, &context).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    calls.remove(0)
}

/// The bytes the body would be sent as.
fn bytes(call: &WriteCall) -> String {
    match &call.body {
        WriteBody::Json(value) => serde_json::to_string(value).unwrap(),
        other => panic!("expected a json body, found {other:?}"),
    }
}

// ------------------------------------------------------------------ the call

#[test]
fn a_boolean_is_the_whole_body() {
    let d = definition(&kind(AUTOMATIC, "boolean", "", ""));
    assert_eq!(bytes(&call(&d, json!(true))), "true");
    assert_eq!(bytes(&call(&d, json!(false))), "false");
}

#[test]
fn a_string_is_the_whole_body_in_quotes() {
    let d = definition(&kind(ENTRY, "string", "", ""));
    assert_eq!(bytes(&call(&d, json!("a \"b\" c"))), "\"a \\\"b\\\" c\"");
}

#[test]
fn an_integer_is_the_whole_body() {
    let d = definition(&kind(AUTOMATIC, "integer", "", ""));
    assert_eq!(bytes(&call(&d, json!(5))), "5");
    let d = definition(&kind(AUTOMATIC, "number", "", ""));
    assert_eq!(bytes(&call(&d, json!(2.5))), "2.5");
}

#[test]
fn an_enum_is_sent_as_its_wire_name() {
    let more =
        "    values:\n      - { name: on, wire: Enabled }\n      - { name: off, wire: Disabled }\n";
    let text = kind(ENTRY, "enum", "", more);
    let d = definition(&text);
    assert_eq!(bytes(&call(&d, json!("on"))), "\"Enabled\"");
}

#[test]
fn the_parameters_are_still_resolved() {
    let d = definition(&kind(AUTOMATIC, "boolean", "", ""));
    let call = call(&d, json!(true));
    assert_eq!(call.params.get("gameId"), Some(&json!("5")));
    assert_eq!(call.params.get("languageCode"), Some(&json!("es")));
    assert_eq!(call.properties, ["value"]);
}

#[test]
fn a_value_with_nothing_to_send_is_an_error() {
    let d = definition(&kind(AUTOMATIC, "boolean", "", ""));
    let context = ParamContext {
        id: Some("es"),
        experience_id: Some("5"),
        ..ParamContext::default()
    };
    let changed = vec![("value".to_owned(), Value::Null)];
    let error = plan_update(&d, &changed, &context).unwrap_err();
    assert!(error.contains("no value to send"), "{error}");
}

#[test]
fn nothing_is_required_of_a_body_that_is_one_value() {
    let spec = Spec::embedded().unwrap();
    let d = definition(&kind(AUTOMATIC, "boolean", "", ""));
    assert_eq!(missing_required(&call(&d, json!(true)), &spec), []);
}

// ------------------------------------------------------------------ loading

#[test]
fn a_second_property_cannot_write_to_the_target() {
    let more = "  other:\n    type: boolean\n    read: main:/data/0/y\n    write: main:/\n";
    let (location, message) = invalid(&kind(AUTOMATIC, "boolean", "", more));
    assert_eq!(location, "properties.other.write");
    assert!(message.contains("whole body"), "{message}");
    // Nor can another write a field of it.
    let more = "  other:\n    type: boolean\n    read: main:/data/0/y\n    write: main:/flag\n";
    let (location, _) = invalid(&kind(AUTOMATIC, "boolean", "", more));
    assert_eq!(location, "properties.other.write");
}

#[test]
fn the_property_cannot_write_a_field_beside_the_whole_body() {
    let text = kind(AUTOMATIC, "boolean", "", "")
        .replace("    write: main:/\n", "    write: [main:/, main:/flag]\n");
    let (location, _) = invalid(&text);
    assert_eq!(location, "properties.value.write");
}

#[test]
fn the_target_has_no_fixed_mask_or_whole() {
    let (location, _) = invalid(&kind(AUTOMATIC, "boolean", "    fixed:\n      /a: b\n", ""));
    assert_eq!(location, "update.main.fixed");
    let (location, _) = invalid(&kind(AUTOMATIC, "boolean", "    mask: updateMask\n", ""));
    assert_eq!(location, "update.main.mask");
    let (location, _) = invalid(&kind(AUTOMATIC, "boolean", "    whole: true\n", ""));
    assert_eq!(location, "update.main.whole");
}

#[test]
fn a_flags_member_cannot_be_the_whole_body() {
    let text = format!(
        r#"
kind: demo
section: demos
parent: experience
id: label
list:
  op: {LIST}
  params: {{ gameId: $experience.id }}
  items: /data
  id: /languageCode
read:
  main:
    op: {LIST}
    params: {{ gameId: $experience.id }}
update:
  main:
    op: {AUTOMATIC}
    params: {{ gameId: $experience.id, languageCode: $id }}
    body: json
properties:
  modes:
    type: flags
    members:
      on: {{ read: "main:/data/0/languageCode", write: "main:/" }}
"#
    );
    let (location, message) = invalid(&text);
    assert_eq!(location, "properties.modes.members");
    assert!(message.contains("flags member"), "{message}");
}

#[test]
fn the_whole_body_may_be_written_on_create_too() {
    let text = format!(
        r#"
kind: demo
section: demos
parent: experience
id: label
list:
  op: {LIST}
  params: {{ gameId: $experience.id }}
  items: /data
  id: /languageCode
read:
  main:
    op: {LIST}
    params: {{ gameId: $experience.id }}
create:
  op: {AUTOMATIC}
  params: {{ gameId: $experience.id, languageCode: $id }}
  body: json
properties:
  value:
    type: boolean
    read: main:/data/0/languageCode
    write: create:/
"#
    );
    let d = definition(&text);
    let context = ParamContext {
        id: Some("es"),
        experience_id: Some("5"),
        ..ParamContext::default()
    };
    let (call, _) = plan_create(&d, &[("value".to_owned(), json!(false))], &context).unwrap();
    assert_eq!(bytes(&call), "false");
}

// ------------------------------------------------------------------ the contract

fn problems(text: &str) -> Vec<ContractProblem> {
    validate(&definition(text), &Spec::embedded().unwrap())
}

#[test]
fn a_boolean_property_fits_a_boolean_body() {
    assert_eq!(problems(&kind(AUTOMATIC, "boolean", "", "")), []);
}

#[test]
fn a_string_property_fits_a_string_body() {
    let text = format!(
        r#"
kind: demo
section: demos
parent: experience
id: label
list:
  op: {LIST}
  params: {{ gameId: $experience.id }}
  items: /data
  id: /languageCode
read:
  main:
    op: {LIST}
    params: {{ gameId: $experience.id }}
update:
  main:
    op: {ENTRY}
    params: {{ universeId: $experience.id, datastoreName: $id, entryKey: $id }}
    body: json
properties:
  value:
    type: string
    read: main:/data/0/languageCode
    write: main:/
"#
    );
    assert_eq!(problems(&text), []);
}

#[test]
fn a_property_of_another_type_does_not_fit() {
    let found = problems(&kind(AUTOMATIC, "integer", "", ""));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].kind, "bad-write");
    assert_eq!(found[0].location, "properties.value.write");
    assert!(
        found[0].message.contains("type boolean") && found[0].message.contains("type integer"),
        "{}",
        found[0].message
    );
    let found = problems(&kind(AUTOMATIC, "string", "", ""));
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn an_operation_that_takes_an_object_does_not_fit() {
    let found = problems(&kind(NAMES, "boolean", "", ""));
    let found: Vec<_> = found.iter().filter(|p| p.kind == "bad-write").collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].location, "properties.value.write");
    assert!(
        found[0].message.contains("an object"),
        "{}",
        found[0].message
    );
}

#[test]
fn an_operation_with_no_request_schema_is_skipped() {
    // `source-language` takes its value in the query and has no body.
    let found = problems(&kind(SOURCE_LANGUAGE, "boolean", "", ""));
    assert!(found.iter().all(|p| p.kind != "bad-write"), "{found:?}");
}

#[test]
fn a_json_property_is_not_held_to_a_type() {
    assert_eq!(problems(&kind(AUTOMATIC, "json", "", "")), []);
}
