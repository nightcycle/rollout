//! Tests for the fields Roblox's document marks as required: the walk over a built call
//! (`missing_required`) and the contract rule (`missing-required`). The walk is tried over small
//! documents written here, and over real operations of the embedded spec through inline
//! definitions and the built-in ones.

use rollout_spec::Spec;
use serde_json::{Value, json};

use super::*;

// ------------------------------------------------------------------ a small document

/// A document with a JSON operation, a form operation, and one with no request schema.
fn small_spec() -> Spec {
    let thing = json!({
        "type": "object",
        "required": ["name", "kind"],
        "properties": {
            "name": {"type": "string"},
            "kind": {"type": "string"},
            "child": {
                "type": "object",
                "required": ["id"],
                "properties": {
                    "id": {"type": "string"},
                    "tags": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["key"],
                            "properties": {"key": {"type": "string"}}
                        }
                    }
                }
            },
            "filter": {
                "type": "array",
                "items": {"$ref": "#/components/schemas/Filter"}
            },
            "both": {
                "allOf": [
                    {"$ref": "#/components/schemas/PartA"},
                    {"$ref": "#/components/schemas/PartB"}
                ]
            },
            "either": {
                "oneOf": [
                    {"type": "object", "required": ["left"]},
                    {"type": "object", "required": ["right"]}
                ]
            },
            "loose": {"$ref": "#/components/schemas/Nowhere"}
        }
    });
    let document = json!({
        "openapi": "3.0.0",
        "servers": [{"url": "https://apis.roblox.com"}],
        "components": {"schemas": {
            "Filter": {
                "type": "object",
                "required": ["dimension", "values"],
                "properties": {
                    "dimension": {"type": "string"},
                    "values": {"type": "array", "items": {"type": "string"}}
                }
            },
            "PartA": {"type": "object", "required": ["a"], "properties": {"a": {"type": "string"}}},
            "PartB": {"type": "object", "required": ["b"], "properties": {"b": {"type": "string"}}},
            "Doc": {
                "type": "object",
                "required": ["assetId"],
                "properties": {
                    "assetId": {"type": "string"},
                    "creationContext": {
                        "type": "object",
                        "required": ["expectedPrice"],
                        "properties": {"expectedPrice": {"type": "integer"}}
                    }
                }
            }
        }},
        "paths": {
            "/x/v1/things": {
                "post": {
                    "operationId": "MakeThing",
                    "requestBody": {"content": {"application/json": {"schema": thing}}}
                }
            },
            "/x/v1/forms": {
                "post": {
                    "operationId": "MakeForm",
                    "requestBody": {"content": {"multipart/form-data": {"schema": {
                        "type": "object",
                        "required": ["file", "request", "title"],
                        "properties": {
                            "file": {"type": "string", "format": "binary"},
                            "title": {"type": "string"},
                            "request": {"allOf": [{"$ref": "#/components/schemas/Doc"}]}
                        }
                    }}}}
                }
            },
            "/x/v1/nothing": {"post": {"operationId": "TakeNothing"}}
        }
    });
    Spec::from_value(document).unwrap()
}

const THING: &str = "POST apis/x/v1/things";
const FORM: &str = "POST apis/x/v1/forms";

fn call_with(op: &str, body: WriteBody, masked: bool) -> WriteCall {
    WriteCall {
        target: "create".to_owned(),
        op: op.to_owned(),
        params: serde_json::Map::new(),
        body,
        properties: Vec::new(),
        costs_robux: false,
        spends_money: false,
        idempotency: None,
        id_pointer: None,
        new_id: None,
        identity_pointer: None,
        wait: None,
        then: None,
        failed: None,
        judged_by_read: false,
        masked,
        content_types: Vec::new(),
        chunked: None,
    }
}

fn thing(body: Value, masked: bool) -> Vec<String> {
    let call = call_with(THING, WriteBody::Json(body), masked);
    missing_required(&call, &small_spec())
        .into_iter()
        .map(|m| m.pointer)
        .collect()
}

fn form(fields: &[(&str, Value)], files: &[&str], masked: bool) -> Vec<String> {
    let body = WriteBody::Multipart {
        fields: fields
            .iter()
            .map(|(name, value)| {
                let text = match value {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                ((*name).to_owned(), text)
            })
            .collect(),
        files: files
            .iter()
            .map(|field| FilePart {
                field: (*field).to_owned(),
                property: "file".to_owned(),
                path: "a.png".to_owned(),
            })
            .collect(),
    };
    missing_required(&call_with(FORM, body, masked), &small_spec())
        .into_iter()
        .map(|m| m.pointer)
        .collect()
}

fn none_found() -> Vec<String> {
    Vec::new()
}

// ------------------------------------------------------------------ the walk

#[test]
fn a_required_field_at_the_top_is_missing_until_the_body_has_it() {
    assert_eq!(thing(json!({}), false), ["/name", "/kind"]);
    assert_eq!(thing(json!({"name": "n"}), false), ["/kind"]);
    assert_eq!(
        thing(json!({"name": "n", "kind": "k"}), false),
        none_found()
    );
}

#[test]
fn a_field_set_to_null_is_there() {
    assert_eq!(
        thing(json!({"name": null, "kind": null}), false),
        none_found()
    );
}

#[test]
fn a_field_is_found_whatever_its_case() {
    assert_eq!(
        thing(json!({"Name": "n", "KIND": "k"}), false),
        none_found()
    );
}

#[test]
fn the_required_field_of_a_nested_object_is_missing_by_its_pointer() {
    let found = thing(json!({"name": 1, "kind": 1, "child": {}}), false);
    assert_eq!(found, ["/child/id"]);
    let found = thing(
        json!({"name": 1, "kind": 1, "child": {"id": "x", "tags": [{"key": 1}, {}]}}),
        false,
    );
    assert_eq!(found, ["/child/tags/1/key"]);
}

#[test]
fn every_element_of_a_list_is_checked() {
    let body = json!({
        "name": 1,
        "kind": 1,
        "filter": [
            {"dimension": "d", "values": ["a"]},
            {"dimension": "e"},
            {}
        ]
    });
    assert_eq!(
        thing(body, false),
        [
            "/filter/1/values",
            "/filter/2/dimension",
            "/filter/2/values"
        ]
    );
}

#[test]
fn a_json_value_with_one_complete_and_one_incomplete_element_names_the_incomplete_one() {
    // The first element is whole and the second lacks `values`.
    let body = json!({
        "name": 1,
        "kind": 1,
        "filter": [{"dimension": "d", "values": []}, {"dimension": "e"}]
    });
    assert_eq!(thing(body, false), ["/filter/1/values"]);
}

#[test]
fn allof_is_the_union_of_its_parts() {
    let body = json!({"name": 1, "kind": 1, "both": {}});
    assert_eq!(thing(body, false), ["/both/a", "/both/b"]);
    let body = json!({"name": 1, "kind": 1, "both": {"a": 1}});
    assert_eq!(thing(body, false), ["/both/b"]);
}

#[test]
fn oneof_and_what_cannot_be_followed_say_nothing() {
    let body = json!({"name": 1, "kind": 1, "either": {}, "loose": {"anything": 1}});
    assert_eq!(thing(body, false), none_found());
}

#[test]
fn a_value_that_is_not_the_kind_the_schema_describes_is_left_alone() {
    // `child` is a string here; the walk is not a type check.
    let body = json!({"name": 1, "kind": 1, "child": "text", "filter": 3});
    assert_eq!(thing(body, false), none_found());
}

#[test]
fn a_mask_exempts_the_top_level_only() {
    // The body's own top level is exempt, what is below it is not.
    assert_eq!(thing(json!({}), true), none_found());
    assert_eq!(thing(json!({"child": {}}), true), ["/child/id"]);
    assert_eq!(
        thing(json!({"filter": [{"dimension": "d"}]}), true),
        ["/filter/0/values"]
    );
}

#[test]
fn no_request_schema_means_nothing_is_checked() {
    let spec = small_spec();
    let call = call_with(
        "POST apis/x/v1/nothing",
        WriteBody::Json(json!({"anything": 1})),
        false,
    );
    assert_eq!(missing_required(&call, &spec), []);
    let call = call_with("POST apis/x/v1/unknown", WriteBody::Json(json!({})), false);
    assert_eq!(missing_required(&call, &spec), []);
    // A form for an operation that takes JSON has no form schema to check against.
    let call = call_with(
        THING,
        WriteBody::Multipart {
            fields: Vec::new(),
            files: Vec::new(),
        },
        false,
    );
    assert_eq!(missing_required(&call, &spec), []);
}

#[test]
fn a_body_of_none_or_a_raw_file_is_not_checked() {
    let spec = small_spec();
    assert_eq!(
        missing_required(&call_with(THING, WriteBody::None, false), &spec),
        []
    );
    let raw = WriteBody::Raw {
        property: "file".to_owned(),
        path: "a.png".to_owned(),
    };
    assert_eq!(missing_required(&call_with(THING, raw, false), &spec), []);
}

#[test]
fn a_form_needs_its_required_fields_and_files() {
    assert_eq!(form(&[], &[], false), ["/file", "/request", "/title"]);
    // A file counts as the field it fills.
    let request = json!({"assetId": "1", "creationContext": {"expectedPrice": 0}});
    assert_eq!(
        form(
            &[("request", request.clone()), ("title", json!("t"))],
            &["file"],
            false
        ),
        none_found()
    );
    assert_eq!(
        form(&[("request", request), ("title", json!("t"))], &[], false),
        ["/file"]
    );
}

#[test]
fn a_json_document_in_a_form_field_is_checked_with_the_field_first() {
    let request = json!({"creationContext": {}});
    assert_eq!(
        form(
            &[("request", request), ("title", json!("t"))],
            &["file"],
            false
        ),
        ["/request/assetId", "/request/creationContext/expectedPrice"]
    );
}

#[test]
fn a_mask_exempts_the_top_level_of_each_document_in_a_form_and_not_below_it() {
    let request = json!({"creationContext": {}});
    assert_eq!(
        form(
            &[("request", request), ("title", json!("t"))],
            &["file"],
            true
        ),
        ["/request/creationContext/expectedPrice"]
    );
    // The form's own fields are still required: the mask describes the documents.
    assert_eq!(
        form(&[("title", json!("t"))], &["file"], true),
        ["/request"]
    );
}

#[test]
fn a_plain_form_field_that_happens_to_look_like_json_is_not_a_document() {
    // `title` has no object schema, so its text is never read as a document.
    let request = json!({"assetId": "1", "creationContext": {"expectedPrice": 0}});
    assert_eq!(
        form(
            &[("request", request), ("title", json!("{}"))],
            &["file"],
            false
        ),
        none_found()
    );
}

// --------------------------------------------------- a call built from a definition

const PASS: &str = r#"
kind: pass
section: passes
parent: experience
read:
  main:
    op: GET apis/game-passes/v1/universes/{universeId}/game-passes/{gamePassId}/creator
    params: { universeId: $experience.id, gamePassId: $id }
create:
  op: POST apis/game-passes/v1/universes/{universeId}/game-passes
  params: { universeId: $experience.id }
  body: multipart
  id: /gamePassId
properties:
  description:
    type: string
    read: main:/description
    write: create:/description
"#;

fn context() -> ParamContext<'static> {
    ParamContext {
        id: None,
        experience_id: Some("100"),
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn kind(name: &str) -> Definition {
    builtin()
        .unwrap()
        .into_iter()
        .find(|d| d.kind == name)
        .unwrap()
}

#[test]
fn a_create_planned_without_a_required_field_is_found_missing() {
    let definition = Definition::from_yaml_str(PASS).unwrap();
    let (call, _) = plan_create(
        &definition,
        &[("description".to_owned(), json!("d"))],
        &context(),
    )
    .unwrap();
    let found = missing_required(&call, &Spec::embedded().unwrap());
    assert_eq!(
        found,
        [MissingField {
            pointer: "/name".to_owned()
        }]
    );
}

#[test]
fn an_alert_with_nothing_set_lacks_every_required_field() {
    let definition = kind("analyticsAlert");
    let (call, _) = plan_create(&definition, &[], &context()).unwrap();
    let found: Vec<String> = missing_required(&call, &Spec::embedded().unwrap())
        .into_iter()
        .map(|m| m.pointer)
        .collect();
    assert_eq!(
        found,
        [
            "/condition",
            "/consecutiveOccurrences",
            "/interval",
            "/metric",
            "/name",
            "/severity"
        ]
    );
}

/// Every value an alert needs for a create, in canonical form.
fn alert_values() -> Vec<(String, Value)> {
    [
        ("name", json!("n")),
        ("metric", json!("m")),
        ("severity", json!("SEV_0")),
        ("interval", json!("OneHour")),
        ("consecutiveOccurrences", json!(1)),
        ("condition.operator", json!("Gt")),
        ("condition.threshold", json!(1.5)),
        ("condition.evaluationMode", json!("Absolute")),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect()
}

fn alert_missing(values: Vec<(String, Value)>) -> Vec<String> {
    let (call, _) = plan_create(&kind("analyticsAlert"), &values, &context()).unwrap();
    missing_required(&call, &Spec::embedded().unwrap())
        .into_iter()
        .map(|m| m.pointer)
        .collect()
}

#[test]
fn an_alert_with_every_required_value_lacks_nothing() {
    assert_eq!(alert_missing(alert_values()), none_found());
}

#[test]
fn a_json_property_with_an_incomplete_element_is_named_by_the_element() {
    let mut values = alert_values();
    values.push((
        "filter".to_owned(),
        json!([
            {"dimension": "PlatformType", "values": ["Phone"]},
            {"dimension": "CountryCode"}
        ]),
    ));
    assert_eq!(alert_missing(values), ["/filter/1/values"]);
}

#[test]
fn a_masked_update_is_not_asked_for_what_only_a_create_needs() {
    // The Cloud update of an experience marks `templateRootPlace` required, and its mask names
    // what changes.
    let definition = kind("experience");
    let changed = [("visibility".to_owned(), json!("public"))];
    let call = plan_update_target(
        &definition,
        &changed,
        "cloud",
        &ParamContext {
            id: Some("5"),
            ..context()
        },
    )
    .unwrap();
    assert!(call.masked);
    assert_eq!(missing_required(&call, &Spec::embedded().unwrap()), []);
    // The same body without the mask is missing it.
    let mut unmasked = call;
    unmasked.masked = false;
    let found = missing_required(&unmasked, &Spec::embedded().unwrap());
    assert!(
        found.iter().any(|m| m.pointer == "/templateRootPlace"),
        "{found:?}"
    );
}

// --------------------------------------------------------------- the contract rule

fn problems(text: &str) -> Vec<(String, String)> {
    validate(
        &Definition::from_yaml_str(text).unwrap(),
        &Spec::embedded().unwrap(),
    )
    .into_iter()
    .map(|p| (p.kind, p.location))
    .collect()
}

fn with(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "{from}");
    text.replacen(from, to, 1)
}

fn missing(kind: &str, location: &str) -> (String, String) {
    (kind.to_owned(), location.to_owned())
}

#[test]
fn a_target_that_can_never_write_a_required_field_is_a_problem_at_the_target() {
    assert_eq!(problems(PASS), [missing("missing-required", "create")]);
    let found = validate(
        &Definition::from_yaml_str(PASS).unwrap(),
        &Spec::embedded().unwrap(),
    );
    assert!(found[0].message.contains("`/name`"), "{}", found[0].message);
}

#[test]
fn a_property_or_a_fixed_entry_that_writes_the_field_clears_it() {
    let by_property = with(
        PASS,
        "properties:\n",
        "properties:\n  name:\n    type: string\n    read: main:/name\n    write: create:/name\n",
    );
    assert_eq!(problems(&by_property), Vec::<(String, String)>::new());
    let by_fixed = with(
        PASS,
        "  id: /gamePassId\n",
        "  id: /gamePassId\n  fixed: { /name: Pass }\n",
    );
    assert_eq!(problems(&by_fixed), Vec::<(String, String)>::new());
}

#[test]
fn the_top_level_a_mask_describes_is_exempt() {
    const EXPERIENCE: &str = r#"
kind: experience
singleton: true
read:
  cloud:
    op: GET apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
update:
  cloud:
    op: PATCH apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
    body: json
    mask: updateMask
properties:
  visibility:
    type: string
    read: cloud:/visibility
    write: cloud:/visibility
"#;
    assert_eq!(problems(EXPERIENCE), Vec::<(String, String)>::new());
    // Without the mask the same target can never write what the document requires.
    let unmasked = with(EXPERIENCE, "    mask: updateMask\n", "");
    assert_eq!(
        problems(&unmasked),
        [missing("missing-required", "update.cloud")]
    );
}

#[test]
fn a_form_is_checked_at_its_top_level_and_in_its_documents() {
    const ASSET: &str = r#"
kind: asset
section: assets
read:
  main:
    op: GET apis/assets/v1/assets/{assetId}
    params: { assetId: $id }
create:
  op: POST apis/assets/v1/assets
  body: multipart
  wait:
    op: GET apis/assets/v1/operations/{operationId}
    operation: /operationId
    param: operationId
    done: /done
  id: /response/assetId
properties:
  name:
    type: string
    read: main:/displayName
    write: create:/request/displayName
"#;
    // The form requires `fileContent`, and nothing writes a file; the document in `request` has
    // nothing of its own that is required.
    let found = validate(
        &Definition::from_yaml_str(ASSET).unwrap(),
        &Spec::embedded().unwrap(),
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].kind, "missing-required");
    assert_eq!(found[0].location, "create");
    assert!(
        found[0].message.contains("`/fileContent`"),
        "{}",
        found[0].message
    );
}

/// Operations of a document written here, so a follow-up, a removal and an order can be told
/// apart.
fn calls_spec() -> Spec {
    let object = |required: &[&str]| {
        let mut properties: serde_json::Map<String, Value> = ["a", "b"]
            .into_iter()
            .map(|name| (name.to_owned(), json!({"type": "string"})))
            .collect();
        properties.insert(
            "ids".to_owned(),
            json!({"type": "array", "items": {"type": "string"}}),
        );
        json!({"content": {"application/json": {"schema": {
            "type": "object", "required": required, "properties": properties
        }}}})
    };
    Spec::from_value(json!({
        "openapi": "3.0.0",
        "servers": [{"url": "https://apis.roblox.com"}],
        "paths": {
            "/c/v1/things": {
                "post": {"operationId": "A", "requestBody": object(&[])},
                "get": {"operationId": "L", "responses": {"200": {"content": {"application/json": {"schema": {
                    "type": "array",
                    "items": {"type": "object", "properties": {
                        "id": {"type": "string"},
                        "other": {"type": "string"}
                    }}
                }}}}}}
            },
            "/c/v1/follow": {"post": {"operationId": "B", "requestBody": object(&["a"])}},
            "/c/v1/drop": {"delete": {"operationId": "D", "requestBody": object(&["b"])}},
            "/c/v1/sort": {"post": {"operationId": "O", "requestBody": object(&["a", "ids"])}},
            "/c/v1/nest": {"post": {"operationId": "N", "requestBody": {"content": {"application/json": {"schema": {
                "type": "object",
                "required": ["nest"],
                "properties": {"nest": {
                    "type": "object",
                    "required": ["x", "y"],
                    "properties": {"x": {"type": "string"}, "y": {"type": "string"}}
                }}
            }}}}}}
        }
    }))
    .unwrap()
}

fn calls_problems(text: &str) -> Vec<(String, String)> {
    validate(&Definition::from_yaml_str(text).unwrap(), &calls_spec())
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect()
}

const CALLS: &str = r#"
kind: thing
section: things
label:
  from: item:/id
list:
  op: GET apis/c/v1/things
  items: ""
  id: /id
create:
  op: POST apis/c/v1/things
  body: json
  id: /id
  then:
    op: POST apis/c/v1/follow
    body: json
    fixed:
      /a: x
remove:
  op: DELETE apis/c/v1/drop
  body: json
  fixed:
    /b: x
order:
  op: POST apis/c/v1/sort
  ids: /ids
  fixed:
    /a: x
properties:
  name:
    type: string
    read: item:/id
    write: create:/a
"#;

#[test]
fn a_follow_up_a_removal_and_an_order_are_targets_too() {
    assert_eq!(calls_problems(CALLS), Vec::<(String, String)>::new());
    // The follow-up, the removal and the order each lack a field of their own.
    let then = with(
        CALLS,
        "    fixed:\n      /a: x\n",
        "    fixed:\n      /b: x\n",
    );
    assert_eq!(
        calls_problems(&then),
        [missing("missing-required", "create.then")]
    );
    let remove = with(CALLS, "    /b: x\n", "    /a: x\n");
    assert_eq!(
        calls_problems(&remove),
        [missing("missing-required", "remove")]
    );
    let order = with(CALLS, "    /a: x\nproperties", "    /b: x\nproperties");
    assert_eq!(
        calls_problems(&order),
        [missing("missing-required", "order")]
    );
}

#[test]
fn the_ids_of_an_order_count_as_written() {
    // `ids` is required by the order call, and written by the `ids` pointer itself.
    assert_eq!(calls_problems(CALLS), Vec::<(String, String)>::new());
}

#[test]
fn every_built_in_definition_passes_the_rule() {
    let spec = Spec::embedded().unwrap();
    let definitions = builtin().unwrap();
    assert!(definitions.len() >= 22);
    for definition in definitions {
        let found: Vec<_> = validate(&definition, &spec)
            .into_iter()
            .filter(|p| p.kind == "missing-required")
            .collect();
        assert!(found.is_empty(), "{}: {found:?}", definition.kind);
    }
}

const NESTED: &str = r#"
kind: thing
section: things
list:
  op: GET apis/c/v1/things
  items: ""
  id: /id
label:
  from: item:/id
create:
  op: POST apis/c/v1/nest
  body: json
  id: /id
properties:
  x:
    type: string
    read: item:/id
    write: create:/nest/x
"#;

#[test]
fn an_object_a_write_passes_through_is_a_place_to_check() {
    // `nest` is there because a property writes into it, and `y` is written by nothing.
    let found = validate(&Definition::from_yaml_str(NESTED).unwrap(), &calls_spec());
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].kind, "missing-required");
    assert_eq!(found[0].location, "create");
    assert!(
        found[0].message.contains("`/nest/y`"),
        "{}",
        found[0].message
    );
    // Written by a `fixed` entry as well as by a property, it is complete.
    let fixed = with(
        NESTED,
        "  id: /id\nproperties",
        "  id: /id\n  fixed: { /nest/y: v }\nproperties",
    );
    assert_eq!(calls_problems(&fixed), Vec::<(String, String)>::new());
}

#[test]
fn a_target_that_writes_nothing_at_all_lacks_the_top_level_field() {
    let nothing = with(NESTED, "    write: create:/nest/x\n", "");
    assert_eq!(
        calls_problems(&nothing),
        [missing("missing-required", "create")]
    );
}

#[test]
fn a_json_property_supplies_everything_beneath_its_pointer() {
    let whole = with(
        NESTED,
        "    type: string\n    read: item:/id\n    write: create:/nest/x\n",
        "    type: json\n    read: item:/other\n    write: create:/nest\n",
    );
    assert_eq!(calls_problems(&whole), Vec::<(String, String)>::new());
}
