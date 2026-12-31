//! Tests for lists in a body (a whole-number segment in a write pointer is a position in a list)
//! and for `failed` (a failure a call reports inside a success). The kinds are written inline over
//! real operations of the embedded spec: the supported languages and the translated names of an
//! experience.

use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

/// A supported language: the body of its create call is a list of changes.
const LANGUAGE: &str = r#"
kind: language
section: languages
parent: experience
id: label
context:
  codeType: types:/data/0/languageCodeType
read:
  types:
    op: GET gameinternationalization/v1/supported-languages/games/{gameId}
    params: { gameId: $experience.id }
create:
  op: PATCH gameinternationalization/v1/supported-languages/games/{gameId}
  params: { gameId: $experience.id }
  body: json
  fixed:
    /0/languageCode: $id
    /0/languageCodeType: $context.codeType
    /0/delete: false
properties:
  codeType:
    type: string
    read: types:/data/0/languageCodeType
    read-only: true
"#;

/// A translated name: one element of the `data` list of the update call.
const NAME: &str = r#"
kind: translation
section: translations
parent: experience
label:
  from: item:/languageCode
list:
  op: GET gameinternationalization/v1/name-description/games/{gameId}
  params: { gameId: $experience.id }
  items: /data
  id: /languageCode
update:
  main:
    op: PATCH gameinternationalization/v1/name-description/games/{gameId}
    params: { gameId: $experience.id }
    body: json
    fixed:
      /data/0/languageCode: $id
      /data/0/updateType: Name
    failed: /failedOperations
properties:
  name:
    type: string
    read: item:/name
    write: main:/data/0/name
"#;

fn spec() -> Spec {
    Spec::embedded().unwrap()
}

fn ctx() -> ParamContext<'static> {
    ParamContext {
        id: Some("fr"),
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn pair(kind: &str, location: &str) -> (String, String) {
    (kind.to_owned(), location.to_owned())
}

fn contract(text: &str) -> Vec<(String, String)> {
    validate(&Definition::from_yaml_str(text).unwrap(), &spec())
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect()
}

fn messages(text: &str) -> Vec<String> {
    validate(&Definition::from_yaml_str(text).unwrap(), &spec())
        .into_iter()
        .map(|p| format!("{} {} {}", p.kind, p.location, p.message))
        .collect()
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn with(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "{from}");
    text.replacen(from, to, 1)
}

fn json_body(call: &WriteCall) -> &Value {
    match &call.body {
        WriteBody::Json(v) => v,
        other => panic!("expected a json body, got {other:?}"),
    }
}

fn name_call(text: &str, values: &[(&str, Value)]) -> Result<WriteCall, String> {
    let definition = Definition::from_yaml_str(text).unwrap();
    let changed: Vec<(String, Value)> = values
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect();
    plan_update_target(&definition, &changed, "main", &ctx())
}

// ------------------------------------------------------------------ building

#[test]
fn a_body_whose_pointers_all_begin_with_a_position_is_a_list() {
    let definition = Definition::from_yaml_str(LANGUAGE).unwrap();
    let context = vec![("codeType".to_owned(), Ok("Language".to_owned()))];
    let ctx = ParamContext {
        context: &context,
        ..ctx()
    };
    let (call, left) = plan_create(&definition, &[], &ctx).unwrap();
    assert!(left.is_empty());
    assert_eq!(
        json_body(&call),
        &json!([{"languageCode": "fr", "languageCodeType": "Language", "delete": false}])
    );
    assert_eq!(call.failed, None);
}

#[test]
fn a_list_inside_an_object_is_built_with_its_element() {
    let call = name_call(NAME, &[("name", json!("Nom"))]).unwrap();
    assert_eq!(
        json_body(&call),
        &json!({"data": [{"languageCode": "fr", "updateType": "Name", "name": "Nom"}]})
    );
    assert_eq!(call.failed.as_deref(), Some("/failedOperations"));
}

#[test]
fn two_elements_are_two_positions_in_any_order() {
    // The second element comes first in the file; the list is still in position order.
    let text = with(
        &with(
            NAME,
            "      /data/0/languageCode: $id\n",
            "      /data/1/languageCode: de\n      /data/1/updateType: Name\n      /data/0/languageCode: $id\n",
        ),
        "    write: main:/data/0/name",
        "    write: [main:/data/0/name, main:/data/1/name]",
    );
    let call = name_call(&text, &[("name", json!("Nom"))]).unwrap();
    assert_eq!(
        json_body(&call),
        &json!({"data": [
            {"languageCode": "fr", "updateType": "Name", "name": "Nom"},
            {"languageCode": "de", "updateType": "Name", "name": "Nom"},
        ]})
    );
}

#[test]
fn a_position_that_is_skipped_is_a_hole_and_the_error_names_the_list_and_the_position() {
    let text = without_fixed(NAME);
    let text = with(&text, "main:/data/0/name", "main:/data/2/name");
    let error = name_call(&text, &[("name", json!("Nom"))]).unwrap_err();
    assert!(error.contains("`/data`"), "{error}");
    assert!(error.contains("position 0"), "{error}");
    assert!(error.contains("hole"), "{error}");
    // A position written beside one that is filled leaves the ones between them open.
    let text = with(NAME, "main:/data/0/name", "main:/data/3/name");
    let error = name_call(&text, &[("name", json!("Nom"))]).unwrap_err();
    assert!(error.contains("position 1"), "{error}");
}

#[test]
fn a_hole_in_a_list_that_is_the_whole_body_names_the_body() {
    let text = with(
        LANGUAGE,
        "    /0/languageCodeType",
        "    /2/languageCodeType",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let context = vec![("codeType".to_owned(), Ok("Language".to_owned()))];
    let ctx = ParamContext {
        context: &context,
        ..ctx()
    };
    let error = plan_create(&definition, &[], &ctx).unwrap_err();
    assert!(error.contains("the body"), "{error}");
    assert!(error.contains("position 1"), "{error}");
}

#[test]
fn a_position_and_a_name_at_the_same_place_are_an_error_naming_both_pointers() {
    // Seen when the definition is parsed.
    let (location, message) = parse_err(&with(
        NAME,
        "    write: main:/data/0/name",
        "    write: main:/data/name",
    ));
    assert_eq!(location, "update.main");
    assert!(message.contains("`/data/0/languageCode`"), "{message}");
    assert!(message.contains("`/data/name`"), "{message}");
    // At the first segment too.
    let (location, message) = parse_err(&with(
        LANGUAGE,
        "    /0/delete: false\n",
        "    /0/delete: false\n    /name: x\n",
    ));
    assert_eq!(location, "create");
    assert!(message.contains("`/name`"), "{message}");
    assert!(message.contains("`/0/"), "{message}");
}

#[test]
fn a_clash_that_only_the_values_make_is_found_when_the_call_is_built() {
    // `/data` holds a whole map, and another pointer goes inside it by position.
    let text = with(
        &with(
            NAME,
            "properties:
  name:",
            "properties:
  extra:
    type: json
    read: item:/extra
    write: main:/data
  name:",
        ),
        "    fixed:\n      /data/0/languageCode: $id\n      /data/0/updateType: Name\n",
        "",
    );
    let error =
        name_call(&text, &[("name", json!("Nom")), ("extra", json!({"k": 1}))]).unwrap_err();
    assert!(error.contains("`/data/0/name`"), "{error}");
    assert!(error.contains("`/data`"), "{error}");
}

#[test]
fn a_segment_with_a_leading_zero_or_a_sign_is_a_name() {
    for segment in ["01", "+1", "-1", "00"] {
        let text = with(
            &without_fixed(NAME),
            "main:/data/0/name",
            &format!("main:/data/{segment}/name"),
        );
        let call = name_call(&text, &[("name", json!("Nom"))]).unwrap();
        assert_eq!(
            json_body(&call),
            &json!({"data": {segment: {"name": "Nom"}}}),
            "{segment}"
        );
    }
}

#[test]
fn a_mask_names_the_fields_of_the_body_and_a_list_inside_one_is_just_that_field() {
    let text = with(
        &with(
            NAME,
            "    body: json\n",
            "    body: json\n    mask: updateMask\n",
        ),
        "type: string\n    read: item:/name\n    write: main:/data/0/name",
        "type: string\n    read: item:/name\n    write: main:/data/0/name\n  title:\n    type: string\n    read: item:/title\n    write: main:/title",
    );
    let call = name_call(&text, &[("name", json!("Nom")), ("title", json!("T"))]).unwrap();
    assert_eq!(
        json_body(&call),
        &json!({"data": [{"languageCode": "fr", "updateType": "Name", "name": "Nom"}], "title": "T"})
    );
    assert_eq!(call.params.get("updateMask"), Some(&json!("data,title")));
}

#[test]
fn a_body_that_is_a_list_contributes_nothing_to_a_mask() {
    let text = with(
        LANGUAGE,
        "  body: json\n",
        "  body: json\n  mask: updateMask\n",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let context = vec![("codeType".to_owned(), Ok("Language".to_owned()))];
    let ctx = ParamContext {
        context: &context,
        ..ctx()
    };
    let (call, _) = plan_create(&definition, &[], &ctx).unwrap();
    assert!(json_body(&call).is_array());
    // A mask that names nothing is left out of the call.
    assert_eq!(call.params.get("updateMask"), None);
}

#[test]
fn a_list_inside_a_json_document_in_a_form_is_built() {
    let text = r#"
kind: asset
section: assets
read:
  main:
    op: GET apis/assets/v1/assets/{assetId}
    params: { assetId: $id }
create:
  op: POST apis/assets/v1/assets
  body: multipart
  fixed:
    /request/tags/0: first
    /request/tags/1: second
properties:
  name:
    type: string
    read: main:/displayName
    write: create:/request/tags/2
"#;
    let definition = Definition::from_yaml_str(text).unwrap();
    let (call, _) =
        plan_create(&definition, &[("name".to_owned(), json!("third"))], &ctx()).unwrap();
    let WriteBody::Multipart { fields, .. } = &call.body else {
        panic!("expected a form");
    };
    assert_eq!(
        fields,
        &[(
            "request".to_owned(),
            r#"{"tags":["first","second","third"]}"#.to_owned()
        )]
    );
    // A hole inside the document is an error naming the field and the list.
    let holed = with(text, "    /request/tags/1: second\n", "");
    let definition = Definition::from_yaml_str(&holed).unwrap();
    let error =
        plan_create(&definition, &[("name".to_owned(), json!("third"))], &ctx()).unwrap_err();
    assert!(error.contains("`request`"), "{error}");
    assert!(error.contains("`/tags`"), "{error}");
    assert!(error.contains("position 1"), "{error}");
}

#[test]
fn a_list_in_a_follow_up_call_and_in_an_order_call_is_built() {
    let text = format!(
        r#"
kind: config
section: configs
parent: experience
id: label
read:
  published:
    op: GET {PREFIX}
    params: {{ universeId: $experience.id, repository: $id }}
create:
  op: PUT {PREFIX}/draft:overwrite
  params: {{ universeId: $experience.id, repository: $id }}
  body: json
  then:
    op: POST {PREFIX}/publish
    params: {{ universeId: $experience.id, repository: $id }}
    body: json
    fixed:
      /items/0/hash: $response:/draftHash
      /items/1/hash: fixed
    failed: /errors
  failed: /problems
properties:
  entries:
    type: json
    read: published:/entries
    write: create:/entries
"#,
        PREFIX = "apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}"
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let (call, _) = plan_create(&definition, &[], &ctx()).unwrap();
    assert_eq!(call.failed.as_deref(), Some("/problems"));
    let then = call.then.as_ref().unwrap();
    assert_eq!(then.failed.as_deref(), Some("/errors"));
    let follow = finish_then(then, &json!({"draftHash": "abc"}), &[]).unwrap();
    assert_eq!(
        json_body(&follow),
        &json!({"items": [{"hash": "abc"}, {"hash": "fixed"}]})
    );
    assert_eq!(follow.failed.as_deref(), Some("/errors"));
}

const PREFIX: &str =
    "apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}";

// ------------------------------------------------------------------ contract

#[test]
fn the_two_example_kinds_are_valid() {
    assert_eq!(contract(LANGUAGE), Vec::<(String, String)>::new());
    assert_eq!(contract(NAME), Vec::<(String, String)>::new());
}

#[test]
fn a_position_on_a_list_field_is_checked_against_the_element_schema() {
    // A field the element does not have.
    assert_eq!(
        contract(&with(NAME, "main:/data/0/name", "main:/data/0/nope")),
        [pair("unknown-write-pointer", "properties.name.write")]
    );
    // A fixed pointer too.
    assert_eq!(
        contract(&with(LANGUAGE, "/0/delete", "/0/nope")),
        [pair("unknown-write-pointer", "create.fixed./0/nope")]
    );
    // A second element is as valid as the first.
    assert_eq!(
        contract(&with(NAME, "main:/data/0/name", "main:/data/7/name")),
        Vec::<(String, String)>::new()
    );
}

#[test]
fn a_position_on_a_field_that_is_not_a_list_or_not_there_is_unknown() {
    let on_text = messages(&with(NAME, "main:/data/0/name", "main:/data/0/name/3"));
    assert_eq!(on_text.len(), 1, "{on_text:?}");
    assert!(on_text[0].starts_with("unknown-write-pointer properties.name.write"));
    assert!(on_text[0].contains("not a list"), "{on_text:?}");
    assert!(on_text[0].contains("string"), "{on_text:?}");
    assert_eq!(
        contract(&with(NAME, "main:/data/0/name", "main:/nowhere/0/name")),
        [pair("unknown-write-pointer", "properties.name.write")]
    );
    // The body of the name call is an object, not a list.
    assert_eq!(
        contract(&with(
            &without_fixed(NAME),
            "main:/data/0/name",
            "main:/0/name"
        )),
        [pair("unknown-write-pointer", "properties.name.write")]
    );
    // And a name where the spec has a list.
    assert_eq!(
        contract(&with(
            &without_fixed(NAME),
            "main:/data/0/name",
            "main:/data/name"
        )),
        [pair("unknown-write-pointer", "properties.name.write")]
    );
}

#[test]
fn a_position_with_a_leading_zero_is_a_name_to_the_contract_too() {
    assert_eq!(
        contract(&with(
            &without_fixed(NAME),
            "main:/data/0/name",
            "main:/data/01/name"
        )),
        [pair("unknown-write-pointer", "properties.name.write")]
    );
}

#[test]
fn an_undocumented_property_is_not_checked() {
    let text = with(
        NAME,
        "    read: item:/name\n",
        "    read: item:/name\n    undocumented: true\n",
    );
    let text = with(&text, "main:/data/0/name", "main:/data/0/name/3");
    assert_eq!(contract(&text), Vec::<(String, String)>::new());
}

#[test]
fn a_mask_on_a_target_whose_body_is_a_list_is_a_problem_at_the_mask() {
    let text = with(LANGUAGE, "  body: json\n", "  body: json\n  mask: gameId\n");
    assert_eq!(contract(&text), [pair("bad-write", "create.mask")]);
    // A body that merely holds a list keeps its mask.
    let text = with(
        NAME,
        "    body: json\n",
        "    body: json\n    mask: gameId\n",
    );
    assert_eq!(contract(&text), Vec::<(String, String)>::new());
}

// ------------------------------------------------------------------ failed: parsing

#[test]
fn failed_is_parsed_on_every_kind_of_write_call() {
    let text = format!(
        r#"
kind: config
section: configs
parent: experience
label:
  from: item:/name
list:
  op: GET {PREFIX}
  params: {{ universeId: $experience.id, repository: x }}
  items: /entries
  id: /name
create:
  op: PUT {PREFIX}/draft:overwrite
  params: {{ universeId: $experience.id, repository: $id }}
  body: json
  failed: /a
  then:
    op: POST {PREFIX}/publish
    params: {{ universeId: $experience.id, repository: $id }}
    body: none
    failed: /b
update:
  main:
    op: PUT {PREFIX}/draft:overwrite
    params: {{ universeId: $experience.id, repository: $id }}
    body: json
    failed: /c
remove:
  op: PUT {PREFIX}/draft:overwrite
  params: {{ universeId: $experience.id, repository: $id }}
  body: none
  failed: /d
order:
  op: POST gameinternationalization/v1/game-thumbnails/games/{{gameId}}/language-codes/{{languageCode}}/images/order
  params: {{ gameId: $experience.id, languageCode: en-us }}
  ids: /mediaAssetIds
  type: integer
  failed: /e
properties:
  entries:
    type: json
    read: item:/entries
    write: [create:/entries, main:/entries]
"#
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let create = definition.create.as_ref().unwrap();
    assert_eq!(create.failed.as_deref(), Some("/a"));
    assert_eq!(create.then.as_ref().unwrap().failed.as_deref(), Some("/b"));
    assert_eq!(definition.update[0].1.failed.as_deref(), Some("/c"));
    let RemoveDef::Call(remove) = &definition.remove else {
        panic!("expected a remove call");
    };
    assert_eq!(remove.failed.as_deref(), Some("/d"));
    assert_eq!(
        definition.order.as_ref().unwrap().failed.as_deref(),
        Some("/e")
    );
    // And every planned call carries it.
    let (call, _) = plan_create(&definition, &[], &ctx()).unwrap();
    assert_eq!(call.failed.as_deref(), Some("/a"));
    assert_eq!(
        plan_remove(&definition, &ctx())
            .unwrap()
            .unwrap()
            .failed
            .as_deref(),
        Some("/d")
    );
    let order = plan_order(&definition, &["1".to_owned()], &ctx())
        .unwrap()
        .unwrap();
    assert_eq!(order.failed.as_deref(), Some("/e"));
    // A target with none has none.
    let plain = Definition::from_yaml_str(LANGUAGE).unwrap();
    assert_eq!(plain.create.as_ref().unwrap().failed, None);
}

#[test]
fn failed_must_be_a_pointer_that_names_a_field() {
    let (location, message) = parse_err(&with(NAME, "failed: /failedOperations", "failed: \"\""));
    assert_eq!(location, "update.main.failed");
    assert!(message.contains("name a field"), "{message}");
    let (location, _) = parse_err(&with(NAME, "failed: /failedOperations", "failed: nope"));
    assert_eq!(location, "update.main.failed");
    let (location, _) = parse_err(&with(NAME, "failed: /failedOperations", "failed: 3"));
    assert_eq!(location, "update.main.failed");
    // A key a target does not have is still refused.
    let (location, _) = parse_err(&with(NAME, "failed: /failedOperations", "failure: /x"));
    assert_eq!(location, "update.main.failure");
}

// ------------------------------------------------------------------ failed: the rule

#[test]
fn nothing_at_the_pointer_is_no_failure() {
    let response = json!({
        "null": null, "no": false, "text": "", "list": [], "map": {},
        "failedOperations": [], "deep": {"errors": []}
    });
    for pointer in [
        "/missing",
        "/null",
        "/no",
        "/text",
        "/list",
        "/map",
        "/failedOperations",
        "/deep/errors",
        "/deep/missing/x",
    ] {
        assert_eq!(reported_failure(&response, pointer), None, "{pointer}");
    }
    // A response that is not a map has nothing at any pointer.
    assert_eq!(reported_failure(&json!(null), "/x"), None);
    assert_eq!(reported_failure(&json!([1]), "/x"), None);
}

#[test]
fn anything_else_at_the_pointer_is_a_failure_and_the_reason_is_compact_json() {
    let response = json!({
        "failedOperations": [{"languageCode": "fr", "errorCode": 19}],
        "yes": true, "zero": 0, "text": "bad", "map": {"a": 1}, "list": [null]
    });
    assert_eq!(
        reported_failure(&response, "/failedOperations").as_deref(),
        Some(r#"[{"languageCode":"fr","errorCode":19}]"#)
    );
    assert_eq!(reported_failure(&response, "/yes").as_deref(), Some("true"));
    assert_eq!(reported_failure(&response, "/zero").as_deref(), Some("0"));
    assert_eq!(
        reported_failure(&response, "/text").as_deref(),
        Some("\"bad\"")
    );
    assert_eq!(
        reported_failure(&response, "/map").as_deref(),
        Some(r#"{"a":1}"#)
    );
    assert_eq!(
        reported_failure(&response, "/list").as_deref(),
        Some("[null]")
    );
}

#[test]
fn a_long_reason_is_cut_at_200_characters_on_a_character_boundary() {
    // Exactly 200 characters of JSON (the two quotes and 198 more): not cut.
    let exact = json!({"x": "a".repeat(198)});
    let reason = reported_failure(&exact, "/x").unwrap();
    assert_eq!(reason.chars().count(), 200);
    assert!(!reason.ends_with('…'));
    // One more: cut, with the mark.
    let longer = json!({"x": "a".repeat(199)});
    let reason = reported_failure(&longer, "/x").unwrap();
    assert_eq!(reason.chars().count(), 201);
    assert!(reason.ends_with("a…"), "{reason}");
    // Multi-byte characters are never split.
    let wide = json!({"x": "é".repeat(500)});
    let reason = reported_failure(&wide, "/x").unwrap();
    assert_eq!(reason.chars().count(), 201);
    assert!(reason.starts_with("\"éé"));
    assert!(reason.ends_with("é…"));
}

// ------------------------------------------------------------------ failed: contract

#[test]
fn failed_is_checked_against_the_response_of_the_operation() {
    assert_eq!(contract(NAME), Vec::<(String, String)>::new());
    assert_eq!(
        contract(&with(NAME, "failed: /failedOperations", "failed: /nope")),
        [pair("unknown-pointer", "update.main.failed")]
    );
    // A pointer inside the elements is found as well.
    assert_eq!(
        contract(&with(
            NAME,
            "failed: /failedOperations",
            "failed: /failedOperations/0/errorCode"
        )),
        Vec::<(String, String)>::new()
    );
}

#[test]
fn failed_on_create_remove_order_and_then_is_checked_too() {
    let on_create = with(
        LANGUAGE,
        "  body: json\n",
        "  body: json\n  failed: /nope\n",
    );
    // The patch of the supported languages answers with an empty model: with no response schema
    // to check against, the pointer is left alone.
    assert_eq!(contract(&on_create), Vec::<(String, String)>::new());
    // The patch of the supported languages answers with an empty model: no response schema to
    // check against, so a pointer there is not found.
    let order = r#"
kind: image
section: images
parent: experience
label:
  from: item:/imageId
list:
  op: GET games/v2/games/{universeId}/media
  params: { universeId: $experience.id }
  items: /data
  id: /imageId
order:
  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/order
  params: { gameId: $experience.id, languageCode: en-us }
  ids: /mediaAssetIds
  type: integer
  failed: /nope
properties:
  alt:
    type: string
    read: item:/altText
"#;
    // The order call answers with an empty model, so there is no response to check against.
    assert_eq!(contract(order), Vec::<(String, String)>::new());
    let on_then = format!(
        r#"
kind: config
section: configs
parent: experience
id: label
read:
  published:
    op: GET {PREFIX}
    params: {{ universeId: $experience.id, repository: $id }}
create:
  op: PUT {PREFIX}/draft:overwrite
  params: {{ universeId: $experience.id, repository: $id }}
  body: json
  then:
    op: POST {PREFIX}/publish
    params: {{ universeId: $experience.id, repository: $id }}
    body: none
    failed: /nope
properties:
  entries:
    type: json
    read: published:/entries
    write: create:/entries
"#
    );
    assert_eq!(
        contract(&on_then),
        [pair("unknown-pointer", "create.then.failed")]
    );
    let on_remove = on_then.replace(
        "properties:\n",
        &format!(
            "remove:\n  op: PUT {PREFIX}/draft:overwrite\n  params: {{ universeId: $experience.id, repository: $id }}\n  body: none\n  failed: /nope\nproperties:\n"
        ),
    );
    assert!(
        contract(&on_remove).contains(&pair("unknown-pointer", "remove.failed")),
        "{:?}",
        contract(&on_remove)
    );
}

#[test]
fn with_a_wait_failed_is_checked_against_the_response_of_the_wait() {
    let text = r#"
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
  failed: /error/message
properties:
  name:
    type: string
    read: main:/displayName
    write: create:/request/displayName
  file:
    type: file
    extension: png
    read: main:/revisionId
    write: create:/fileContent
"#;
    assert_eq!(contract(text), Vec::<(String, String)>::new());
    assert_eq!(
        contract(&with(text, "failed: /error/message", "failed: /nope")),
        [pair("unknown-pointer", "create.failed")]
    );
}

/// The name kind with no `fixed` entries at all.
fn without_fixed(text: &str) -> String {
    with(
        text,
        "    fixed:\n      /data/0/languageCode: $id\n      /data/0/updateType: Name\n",
        "",
    )
}
