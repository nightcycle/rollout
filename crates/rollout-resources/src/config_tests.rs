//! Tests for the three additions a config repository needs: items named by the project
//! (`id: label`), a follow-up call (`then`, `$response`) and a fresh value in a write (`$read`).

use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const PREFIX: &str =
    "apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}";

/// A config repository as a kind: known by its name, written to its draft quoting the draft's
/// hash, then published quoting the hash the draft write returned.
fn config_yaml() -> String {
    format!(
        r#"
kind: config
section: configs
parent: experience
id: label
read:
  published:
    op: GET {PREFIX}
    params: {{ universeId: $experience.id, repository: $id }}
  draft:
    op: GET {PREFIX}/draft
    params: {{ universeId: $experience.id, repository: $id }}
    optional: true
update:
  main:
    op: PUT {PREFIX}/draft:overwrite
    params: {{ universeId: $experience.id, repository: $id }}
    body: json
    fixed:
      /draftHash: $read.draft:/draftHash
    then:
      op: POST {PREFIX}/publish
      params: {{ universeId: $experience.id, repository: $id }}
      body: json
      fixed:
        /draftHash: $response:/draftHash
        /deploymentStrategy: Immediate
properties:
  entries:
    type: json
    read: published:/entries
    write: main:/entries
"#
    )
}

fn config() -> Definition {
    Definition::from_yaml_str(&config_yaml()).unwrap()
}

/// The config definition with one text replaced.
fn config_with(from: &str, to: &str) -> String {
    let text = config_yaml();
    assert!(text.contains(from), "{from} is not in the definition");
    text.replacen(from, to, 1)
}

fn spec() -> Spec {
    Spec::embedded().unwrap()
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn problems(text: &str) -> Vec<(String, String)> {
    let definition = Definition::from_yaml_str(text).unwrap();
    validate(&definition, &spec())
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect()
}

fn pair(kind: &str, location: &str) -> (String, String) {
    (kind.to_owned(), location.to_owned())
}

fn fresh(source: &str, pointer: &str, value: Result<Value, &str>) -> FreshValue {
    FreshValue {
        source: source.to_owned(),
        pointer: pointer.to_owned(),
        value: value.map_err(str::to_owned),
    }
}

fn changed() -> Vec<(String, Value)> {
    vec![("entries".to_owned(), json!({"a": 1}))]
}

fn json_body(call: &WriteCall) -> &Value {
    match &call.body {
        WriteBody::Json(v) => v,
        other => panic!("expected a json body, got {other:?}"),
    }
}

// ------------------------------------------------------------------ a correct definition

#[test]
fn a_definition_that_uses_all_three_passes_the_contract() {
    assert_eq!(problems(&config_yaml()), Vec::<(String, String)>::new());
}

// ------------------------------------------------------------------ id: label

#[test]
fn id_label_is_parsed_and_the_label_rule_is_optional_with_a_list() {
    assert!(config().id_is_label());
    assert!(
        !Definition::from_yaml_str(&config_with("id: label\n", ""))
            .unwrap()
            .id_is_label()
    );
    let listed = format!(
        r#"
kind: language
section: languages
id: label
list:
  op: GET apis/cloud/v2/universes/{{universe_id}}/places
  params: {{ universe_id: $experience.id }}
  items: /places
  id: /path
read:
  main:
    op: GET {PREFIX}
    params: {{ universeId: $experience.id, repository: $id }}
properties:
  entries:
    type: json
    read: main:/entries
"#
    );
    let definition = Definition::from_yaml_str(&listed).unwrap();
    assert!(definition.label.is_none());
    assert!(definition.list.is_some());
    // Without `id: label`, a `list` still needs a `label` rule.
    let (location, _) = parse_err(&listed.replace("id: label\n", ""));
    assert_eq!(location, "label");
}

#[test]
fn id_with_any_other_value_is_a_bad_id_at_id() {
    for other in ["id: name", "id: 5", "id: [label]", "id: true"] {
        let text = config_with("id: label", other);
        assert_eq!(problems(&text), [pair("bad-id", "id")], "{other}");
    }
}

#[test]
fn id_on_a_singleton_is_a_bad_id_at_id() {
    let text = r#"
kind: experience
singleton: true
id: label
read:
  cloud:
    op: GET apis/cloud/v2/universes/{universeId}
    params: { universeId: $experience.id }
properties:
  displayName:
    type: string
    read: cloud:/displayName
"#;
    assert_eq!(problems(text), [pair("bad-id", "id")]);
}

#[test]
fn a_create_with_an_id_pointer_is_a_bad_id_at_create_id() {
    let text = config_yaml().replace(
        "update:\n",
        &format!(
            "create:\n  op: PUT {PREFIX}/draft:overwrite\n  params: {{ universeId: $experience.id, repository: $id }}\n  body: json\n  id: /draftHash\nupdate:\n"
        ),
    );
    assert_eq!(problems(&text), [pair("bad-id", "create.id")]);
    // The same create without the pointer is fine.
    let fine = text.replace("  id: /draftHash\n", "");
    assert_eq!(problems(&fine), Vec::<(String, String)>::new());
}

#[test]
fn a_create_with_an_id_pointer_is_fine_in_a_kind_that_is_not_named_by_the_project() {
    let text = config_yaml()
        .replace("id: label\n", "")
        .replace(
            "update:\n",
            &format!(
                "create:\n  op: PUT {PREFIX}/draft:overwrite\n  params: {{ universeId: $experience.id, repository: $id }}\n  body: json\n  id: /draftHash\nupdate:\n"
            ),
        );
    assert_eq!(problems(&text), Vec::<(String, String)>::new());
}

// ------------------------------------------------------------------ then: parsing

#[test]
fn then_is_parsed_with_each_key() {
    let definition = config();
    let then = definition.update[0].1.then.as_ref().unwrap();
    assert_eq!(
        then.op,
        "POST apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/publish"
    );
    assert_eq!(
        then.params,
        [
            ("universeId".to_owned(), ParamValue::ExperienceId),
            ("repository".to_owned(), ParamValue::Id)
        ]
    );
    assert_eq!(then.body, BodyKind::Json);
    assert_eq!(then.fixed.len(), 2);
    assert_eq!(then.fixed[0].0, "/draftHash");
    assert_eq!(
        then.fixed[0].1.value,
        ParamValue::Response("/draftHash".to_owned())
    );
    assert_eq!(
        then.fixed[1].1.value,
        ParamValue::Literal(json!("Immediate"))
    );
    // The first target has the `$read`, and nothing else has a follow-up.
    assert_eq!(
        definition.update[0].1.fixed[0].1.value,
        ParamValue::Read(ReadRef {
            source: "draft".to_owned(),
            pointer: "/draftHash".to_owned()
        })
    );
}

#[test]
fn then_is_allowed_on_create_and_not_on_remove() {
    let on_create = config_yaml().replace(
        "update:\n",
        &format!(
            "create:\n  op: PUT {PREFIX}/draft:overwrite\n  params: {{ universeId: $experience.id, repository: $id }}\n  body: json\n  then:\n    op: POST {PREFIX}/publish\n    params: {{ universeId: $experience.id, repository: $id }}\n    body: json\n    fixed:\n      /draftHash: $response:/draftHash\nupdate:\n"
        ),
    );
    let definition = Definition::from_yaml_str(&on_create).unwrap();
    assert!(definition.create.as_ref().unwrap().then.is_some());
    assert_eq!(problems(&on_create), Vec::<(String, String)>::new());

    let on_remove = config_yaml().replace(
        "properties:\n",
        &format!(
            "remove:\n  op: PUT {PREFIX}/draft:overwrite\n  params: {{ universeId: $experience.id, repository: $id }}\n  body: json\n  then:\n    op: POST {PREFIX}/publish\n    body: none\nproperties:\n"
        ),
    );
    assert_eq!(parse_err(&on_remove).0, "remove.then");
}

#[test]
fn then_rejections_name_the_place() {
    // A key it does not have, and a second level of follow-up.
    let (location, _) = parse_err(&config_with(
        "      body: json\n      fixed:\n        /draftHash: $response",
        "      body: json\n      mask: updateMask\n      fixed:\n        /draftHash: $response",
    ));
    assert_eq!(location, "update.main.then.mask");
    let (location, _) = parse_err(&config_with(
        "        /deploymentStrategy: Immediate\n",
        &format!(
            "        /deploymentStrategy: Immediate\n      then:\n        op: POST {PREFIX}/publish\n        body: none\n"
        ),
    ));
    assert_eq!(location, "update.main.then.then");
    // A body is required, and `op` too.
    let (location, _) = parse_err(&config_with(
        "      body: json\n      fixed:\n        /draftHash: $response",
        "      fixed:\n        /draftHash: $response",
    ));
    assert_eq!(location, "update.main.then.body");
    let (location, _) = parse_err(&config_with(
        &format!("      op: POST {PREFIX}/publish\n"),
        "",
    ));
    assert_eq!(location, "update.main.then.op");
    // A pointer that is not one.
    let (location, _) = parse_err(&config_with(
        "        /deploymentStrategy: Immediate\n",
        "        deploymentStrategy: Immediate\n",
    ));
    assert_eq!(location, "update.main.then.fixed.deploymentStrategy");
}

#[test]
fn a_body_that_is_not_json_or_none_is_a_bad_then_at_its_body() {
    for body in ["multipart", "raw"] {
        let text = config_with(
            "      body: json\n      fixed:\n        /draftHash: $response",
            &format!("      body: {body}\n      fixed:\n        /draftHash: $response"),
        );
        let found = problems(&text);
        assert!(
            found.contains(&pair("bad-then", "update.main.then.body")),
            "{body}: {found:?}"
        );
    }
    // `none` is fine, but then there is no body to put `fixed` in.
    let text = config_with(
        "      body: json\n      fixed:\n        /draftHash: $response:/draftHash\n        /deploymentStrategy: Immediate\n",
        "      body: none\n",
    );
    assert_eq!(problems(&text), Vec::<(String, String)>::new());
    let text = config_with(
        "      body: json\n      fixed:\n        /draftHash: $response:/draftHash\n        /deploymentStrategy: Immediate\n",
        "      body: none\n      fixed:\n        /draftHash: Immediate\n",
    );
    assert_eq!(
        problems(&text),
        [pair("bad-then", "update.main.then.fixed")]
    );
}

#[test]
fn response_is_accepted_in_a_then_and_nowhere_else() {
    let message_of = |text: &str| parse_err(text);
    // In the target the follow-up follows: an unknown expression.
    let (location, message) = message_of(&config_with(
        "      /draftHash: $read.draft:/draftHash\n",
        "      /draftHash: $response:/draftHash\n",
    ));
    assert_eq!(location, "update.main.fixed./draftHash");
    assert!(message.contains("unknown expression"), "{message}");
    // In its parameters.
    let (location, _) = message_of(&config_with(
        "    params: { universeId: $experience.id, repository: $id }\n    body: json\n    fixed:\n      /draftHash: $read",
        "    params: { universeId: $experience.id, repository: $response:/x }\n    body: json\n    fixed:\n      /draftHash: $read",
    ));
    assert_eq!(location, "update.main.params.repository");
    // In a source, in `create`.
    let (location, _) = message_of(&config_with(
        "    optional: true\n",
        "    optional: true\n    anonymous: $response:/x\n",
    ));
    assert_eq!(location, "read.draft.anonymous");
    let (location, message) = message_of(&config_with(
        "  published:\n    op: GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}\n    params: { universeId: $experience.id, repository: $id }",
        "  published:\n    op: GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}\n    params: { universeId: $experience.id, repository: $response:/id }",
    ));
    assert_eq!(location, "read.published.params.repository");
    assert!(message.contains("unknown expression"), "{message}");
    // In a follow-up it is accepted, in its parameters too.
    let text = config_with(
        "    then:\n      op: POST apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/publish\n      params: { universeId: $experience.id, repository: $id }",
        "    then:\n      op: POST apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/publish\n      params: { universeId: $experience.id, repository: $response:/draftHash }",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let then = definition.update[0].1.then.as_ref().unwrap();
    assert_eq!(
        then.params[1],
        (
            "repository".to_owned(),
            ParamValue::Response("/draftHash".to_owned())
        )
    );
}

#[test]
fn a_response_expression_must_name_a_field() {
    for bad in [
        "$response",
        "$response:",
        "$response:draftHash",
        "$responses:/x",
    ] {
        let text = config_with("$response:/draftHash", &format!("\"{bad}\""));
        let (location, _) = parse_err(&text);
        assert_eq!(location, "update.main.then.fixed./draftHash", "{bad}");
    }
}

// ------------------------------------------------------------------ then: contract

#[test]
fn then_is_checked_against_the_spec() {
    // An operation the spec does not have.
    let text = config_with(
        &format!("op: POST {PREFIX}/publish"),
        "op: POST apis/nope/publish",
    );
    assert_eq!(
        problems(&text),
        [pair("unknown-operation", "update.main.then.op")]
    );
    // A parameter the operation does not have.
    let text = config_with(
        "      params: { universeId: $experience.id, repository: $id }\n      body: json\n      fixed:\n        /draftHash: $response",
        "      params: { universeId: $experience.id, repository: $id, extra: 1 }\n      body: json\n      fixed:\n        /draftHash: $response",
    );
    assert_eq!(
        problems(&text),
        [pair("unknown-parameter", "update.main.then.params.extra")]
    );
    // A body field the operation does not take.
    let text = config_with(
        "        /deploymentStrategy: Immediate\n",
        "        /nope: Immediate\n",
    );
    assert_eq!(
        problems(&text),
        [pair(
            "unknown-write-pointer",
            "update.main.then.fixed./nope"
        )]
    );
    // `$value` is not for a follow-up.
    let text = config_with(
        "      params: { universeId: $experience.id, repository: $id }\n      body: json\n      fixed:\n        /draftHash: $response",
        "      params: { universeId: $experience.id, repository: $value }\n      body: json\n      fixed:\n        /draftHash: $response",
    );
    assert_eq!(
        problems(&text),
        [pair("bad-expression", "update.main.then.params.repository")]
    );
}

#[test]
fn a_response_pointer_must_be_in_the_response_of_the_call_it_follows() {
    let text = config_with("$response:/draftHash", "$response:/nope");
    assert_eq!(
        problems(&text),
        [pair("unknown-pointer", "update.main.then.fixed./draftHash")]
    );
    let text = config_with(
        "      params: { universeId: $experience.id, repository: $id }\n      body: json\n      fixed:\n        /draftHash: $response",
        "      params: { universeId: $experience.id, repository: $response:/nope }\n      body: json\n      fixed:\n        /draftHash: $response",
    );
    assert_eq!(
        problems(&text),
        [pair(
            "unknown-pointer",
            "update.main.then.params.repository"
        )]
    );
}

#[test]
fn with_a_wait_the_response_pointer_is_checked_against_the_progress_response() {
    // The overwrite response has `draftHash`; the operation it waits on does not.
    let text = config_with(
        "    body: json\n    fixed:\n      /draftHash: $read",
        "    body: json\n    wait:\n      op: GET apis/assets/v1/operations/{operationId}\n      operation: /draftHash\n      param: operationId\n      done: /done\n    fixed:\n      /draftHash: $read",
    );
    let found = problems(&text);
    assert!(
        found.contains(&pair(
            "unknown-pointer",
            "update.main.then.fixed./draftHash"
        )),
        "{found:?}"
    );
}

// ------------------------------------------------------------------ $read: parsing

#[test]
fn read_is_accepted_in_update_remove_and_then_and_parsed_on_create_for_the_contract() {
    let read = |source: &str, pointer: &str| {
        ParamValue::Read(ReadRef {
            source: source.to_owned(),
            pointer: pointer.to_owned(),
        })
    };
    // An update target's params and fixed.
    let text = config_with(
        "params: { universeId: $experience.id, repository: $id }\n    body: json\n    fixed:\n      /draftHash: $read.draft:/draftHash",
        "params: { universeId: $experience.id, repository: $read.draft:/draftHash }\n    body: json\n    fixed:\n      /draftHash: $read.draft:/draftHash",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    assert_eq!(
        definition.update[0].1.params[1].1,
        read("draft", "/draftHash")
    );
    // A remove call's.
    let text = config_yaml().replace(
        "properties:\n",
        &format!(
            "remove:\n  op: PUT {PREFIX}/draft:overwrite\n  params: {{ universeId: $experience.id, repository: $id }}\n  body: json\n  fixed:\n    /draftHash: $read.draft:/draftHash\nproperties:\n"
        ),
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let RemoveDef::Call(target) = &definition.remove else {
        panic!("expected a remove call");
    };
    assert_eq!(target.fixed[0].1.value, read("draft", "/draftHash"));
    assert_eq!(problems(&text), Vec::<(String, String)>::new());
    // A follow-up's.
    let text = config_with("$response:/draftHash", "$read.draft:/draftHash");
    let definition = Definition::from_yaml_str(&text).unwrap();
    let then = definition.update[0].1.then.as_ref().unwrap();
    assert_eq!(then.fixed[0].1.value, read("draft", "/draftHash"));
}

#[test]
fn read_is_not_accepted_where_nothing_is_written() {
    // A source's parameters, a list's, a wait's.
    let (location, message) = parse_err(&config_with(
        "    optional: true\n",
        "    optional: true\n    params: { x: $read.draft:/draftHash }\n",
    ));
    assert_eq!(location, "read.draft.params.x");
    assert!(message.contains("unknown expression"), "{message}");
    let text = config_with(
        "  draft:\n    op: GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/draft\n    params: { universeId: $experience.id, repository: $id }",
        "  draft:\n    op: GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/draft\n    params: { universeId: $experience.id, repository: $read.published:/x }",
    );
    let (location, message) = parse_err(&text);
    assert_eq!(location, "read.draft.params.repository");
    assert!(message.contains("unknown expression"), "{message}");
}

#[test]
fn a_malformed_read_names_the_place() {
    for bad in [
        "$read.draft",
        "$read.draft:",
        "$read.:/x",
        "$read:/x",
        "$read.draft:x",
        "$readdraft:/x",
    ] {
        let text = config_with("$read.draft:/draftHash", &format!("\"{bad}\""));
        let (location, _) = parse_err(&text);
        assert_eq!(location, "update.main.fixed./draftHash", "{bad}");
    }
}

// ------------------------------------------------------------------ $read: contract

#[test]
fn read_on_create_is_a_bad_expression() {
    let create = |inner: &str| {
        config_yaml().replace(
            "update:\n",
            &format!(
                "create:\n  op: PUT {PREFIX}/draft:overwrite\n  params: {{ universeId: $experience.id, repository: $id }}\n  body: json\n{inner}update:\n"
            ),
        )
    };
    let in_fixed = create("  fixed:\n    /draftHash: $read.draft:/draftHash\n");
    assert_eq!(
        problems(&in_fixed),
        [pair("bad-expression", "create.fixed./draftHash")]
    );
    let in_params = create("").replace(
        "create:\n  op: PUT apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/draft:overwrite\n  params: { universeId: $experience.id, repository: $id }",
        "create:\n  op: PUT apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/draft:overwrite\n  params: { universeId: $experience.id, repository: $read.draft:/draftHash }",
    );
    assert_eq!(
        problems(&in_params),
        [pair("bad-expression", "create.params.repository")]
    );
    // Nor in a follow-up to a create.
    let in_then = create(&format!(
        "  then:\n    op: POST {PREFIX}/publish\n    params: {{ universeId: $experience.id, repository: $id }}\n    body: json\n    fixed:\n      /draftHash: $read.draft:/draftHash\n"
    ));
    assert_eq!(
        problems(&in_then),
        [pair("bad-expression", "create.then.fixed./draftHash")]
    );
}

#[test]
fn read_must_name_a_source_of_the_kind_and_a_pointer_in_its_response() {
    let text = config_with("$read.draft:/draftHash", "$read.nowhere:/draftHash");
    assert_eq!(
        problems(&text),
        [pair("unknown-source", "update.main.fixed./draftHash")]
    );
    let text = config_with("$read.draft:/draftHash", "$read.draft:/nope");
    assert_eq!(
        problems(&text),
        [pair("unknown-pointer", "update.main.fixed./draftHash")]
    );
    // `item` is the list's copy, which cannot be read again.
    let text = config_with("$read.draft:/draftHash", "$read.item:/draftHash");
    assert_eq!(
        problems(&text),
        [pair("unknown-source", "update.main.fixed./draftHash")]
    );
    // The same checks in a follow-up and in parameters.
    let text = config_with("$response:/draftHash", "$read.nowhere:/draftHash");
    assert_eq!(
        problems(&text),
        [pair("unknown-source", "update.main.then.fixed./draftHash")]
    );
    let text = config_with(
        "params: { universeId: $experience.id, repository: $id }\n    body: json\n    fixed:\n      /draftHash: $read.draft:/draftHash",
        "params: { universeId: $experience.id, repository: $read.draft:/nope }\n    body: json\n    fixed:\n      /draftHash: $read.draft:/draftHash",
    );
    assert_eq!(
        problems(&text),
        [pair("unknown-pointer", "update.main.params.repository")]
    );
}

// ------------------------------------------------------------------ $read: resolving

#[test]
fn resolve_params_takes_a_fresh_value_the_way_it_takes_a_context_value() {
    let definition = config();
    let (_, target) = &definition.update[0];
    let reads = fresh_reads(&definition, "main");
    assert_eq!(
        reads,
        [ReadRef {
            source: "draft".to_owned(),
            pointer: "/draftHash".to_owned()
        }]
    );
    let values = [fresh("draft", "/draftHash", Ok(json!("h-1")))];
    let context = ParamContext {
        id: Some("Main"),
        experience_id: Some("5"),
        fresh: &values,
        ..ParamContext::default()
    };
    let params = [("etag".to_owned(), target.fixed[0].1.value.clone())];
    let resolved = resolve_params(&params, &context).unwrap();
    assert_eq!(resolved["etag"], json!("h-1"));

    // The value is the one given, whatever its type.
    let values = [fresh("draft", "/draftHash", Ok(json!(7)))];
    let context = ParamContext {
        fresh: &values,
        ..context
    };
    assert_eq!(resolve_params(&params, &context).unwrap()["etag"], json!(7));
}

#[test]
fn an_unresolved_read_is_an_error_that_names_the_source_and_the_pointer() {
    let definition = config();
    let params = [(
        "etag".to_owned(),
        definition.update[0].1.fixed[0].1.value.clone(),
    )];
    let ids = ParamContext {
        id: Some("Main"),
        experience_id: Some("5"),
        ..ParamContext::default()
    };
    // Not read at all.
    let error = resolve_params(&params, &ids).unwrap_err();
    assert!(error.contains("$read.draft:/draftHash"), "{error}");
    // Read, and failed.
    let failed = [fresh("draft", "/draftHash", Err("HTTP 403: no"))];
    let error = resolve_params(
        &params,
        &ParamContext {
            fresh: &failed,
            ..ids
        },
    )
    .unwrap_err();
    assert!(error.contains("$read.draft:/draftHash"), "{error}");
    assert!(error.contains("HTTP 403: no"), "{error}");
    // Read, and null.
    let null = [fresh("draft", "/draftHash", Ok(Value::Null))];
    let error = resolve_params(
        &params,
        &ParamContext {
            fresh: &null,
            ..ids
        },
    )
    .unwrap_err();
    assert!(error.contains("$read.draft:/draftHash"), "{error}");
    assert!(error.contains("null"), "{error}");
    // A value for another pointer does not serve.
    let other = [fresh("draft", "/other", Ok(json!("x")))];
    assert!(
        resolve_params(
            &params,
            &ParamContext {
                fresh: &other,
                ..ids
            }
        )
        .is_err()
    );
}

#[test]
fn response_in_the_parameters_of_an_ordinary_call_is_not_resolved() {
    let params = [("x".to_owned(), ParamValue::Response("/a".to_owned()))];
    let error = resolve_params(&params, &ParamContext::default()).unwrap_err();
    assert!(error.contains("$response:/a"), "{error}");
}

#[test]
fn a_target_with_a_read_is_built_with_the_fresh_value_and_not_without_it() {
    let definition = config();
    let values = [fresh("draft", "/draftHash", Ok(json!("fresh-hash")))];
    let context = ParamContext {
        id: Some("Main"),
        experience_id: Some("5"),
        fresh: &values,
        ..ParamContext::default()
    };
    let call = plan_update_target(&definition, &changed(), "main", &context).unwrap();
    assert_eq!(
        json_body(&call),
        &json!({"draftHash": "fresh-hash", "entries": {"a": 1}})
    );
    assert_eq!(call.params["repository"], json!("Main"));

    let bare = ParamContext {
        fresh: &[],
        ..context
    };
    let error = plan_update_target(&definition, &changed(), "main", &bare).unwrap_err();
    assert!(error.contains("$read.draft:/draftHash"), "{error}");
    let failed = [fresh(
        "draft",
        "/draftHash",
        Err("the response was not JSON"),
    )];
    let error = plan_update_target(
        &definition,
        &changed(),
        "main",
        &ParamContext {
            fresh: &failed,
            ..context
        },
    )
    .unwrap_err();
    assert!(error.contains("$read.draft:/draftHash"), "{error}");
    assert!(error.contains("the response was not JSON"), "{error}");
}

#[test]
fn the_reads_a_target_needs_are_listed_without_repeats() {
    let text = config_with(
        "        /deploymentStrategy: Immediate\n",
        "        /deploymentStrategy: Immediate\n        /message: $read.draft:/draftHash\n",
    )
    .replace(
        "    fixed:\n      /draftHash: $read.draft:/draftHash\n",
        "    fixed:\n      /draftHash: $read.draft:/draftHash\n      /message: $read.draft:/draftHash\n",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    assert_eq!(fresh_reads(&definition, "main").len(), 1);
    assert!(fresh_reads(&definition, "create").is_empty());
    assert!(fresh_reads(&definition, "remove").is_empty());
    assert!(fresh_reads(&definition, "nowhere").is_empty());
    // The follow-up's own reads are listed from the carried call.
    let values = [fresh("draft", "/draftHash", Ok(json!("h")))];
    let context = ParamContext {
        id: Some("Main"),
        experience_id: Some("5"),
        fresh: &values,
        ..ParamContext::default()
    };
    let call = plan_update_target(&definition, &changed(), "main", &context).unwrap();
    let then = call.then.as_ref().unwrap();
    assert_eq!(then_reads(then).len(), 1);
}

// ------------------------------------------------------------------ the follow-up call

fn built() -> WriteCall {
    let definition = config();
    let values = [fresh("draft", "/draftHash", Ok(json!("old")))];
    let context = ParamContext {
        id: Some("Main"),
        experience_id: Some("5"),
        fresh: &values,
        ..ParamContext::default()
    };
    plan_update_target(&definition, &changed(), "main", &context).unwrap()
}

#[test]
fn the_follow_up_is_carried_with_everything_resolved_but_the_response_values() {
    let call = built();
    let then = call.then.as_ref().unwrap();
    assert_eq!(then.after_target, "main");
    assert!(then.after_op.starts_with("PUT "));
    assert!(then.op.ends_with("/publish"));
    assert_eq!(then.params["universeId"], json!("5"));
    assert_eq!(then.params["repository"], json!("Main"));
    assert!(then.late_params.is_empty());
    assert_eq!(
        then.fixed,
        [
            (
                "/draftHash".to_owned(),
                ThenField::Late(FixedValue {
                    value: ParamValue::Response("/draftHash".to_owned()),
                    integer: false
                })
            ),
            (
                "/deploymentStrategy".to_owned(),
                ThenField::Ready(json!("Immediate"))
            ),
        ]
    );
    assert!(then_reads(then).is_empty());
}

#[test]
fn finishing_the_follow_up_takes_the_value_from_the_response() {
    let call = built();
    let then = call.then.as_ref().unwrap();
    let finished = finish_then(then, &json!({"draftHash": "after"}), &[]).unwrap();
    assert_eq!(finished.target, "main.then");
    assert!(finished.op.ends_with("/publish"));
    assert_eq!(finished.params["repository"], json!("Main"));
    assert_eq!(
        json_body(&finished),
        &json!({"draftHash": "after", "deploymentStrategy": "Immediate"})
    );
    assert!(finished.properties.is_empty());
    assert!(finished.then.is_none());
}

#[test]
fn a_response_value_in_the_parameters_is_filled_in_too() {
    let text = config_with(
        "      params: { universeId: $experience.id, repository: $id }\n      body: json\n      fixed:\n        /draftHash: $response",
        "      params: { universeId: $experience.id, repository: $id, extra: $response:/draftHash }\n      body: json\n      fixed:\n        /draftHash: $response",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let values = [fresh("draft", "/draftHash", Ok(json!("old")))];
    let context = ParamContext {
        id: Some("Main"),
        experience_id: Some("5"),
        fresh: &values,
        ..ParamContext::default()
    };
    let call = plan_update_target(&definition, &changed(), "main", &context).unwrap();
    let then = call.then.as_ref().unwrap();
    assert_eq!(then.late_params.len(), 1);
    assert!(!then.params.contains_key("extra"));
    let finished = finish_then(then, &json!({"draftHash": "after"}), &[]).unwrap();
    assert_eq!(finished.params["extra"], json!("after"));
}

#[test]
fn integer_applies_to_a_response_value_in_fixed() {
    let text = config_with(
        "        /draftHash: $response:/draftHash\n",
        "        /message: { value: $response:/count, type: integer }\n        /draftHash: $response:/draftHash\n",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let call = plan_update_target(
        &definition,
        &changed(),
        "main",
        &ParamContext {
            id: Some("Main"),
            experience_id: Some("5"),
            fresh: &[fresh("draft", "/draftHash", Ok(json!("old")))],
            ..ParamContext::default()
        },
    )
    .unwrap();
    let then = call.then.as_ref().unwrap();
    // A number or an ID of digits is sent as a number.
    for (count, sent) in [(json!("123"), json!(123)), (json!(45), json!(45))] {
        let finished = finish_then(then, &json!({"draftHash": "h", "count": count}), &[]).unwrap();
        assert_eq!(json_body(&finished)["message"], sent);
    }
    // Anything else is an error that says so.
    let error = finish_then(then, &json!({"draftHash": "h", "count": "abc"}), &[]).unwrap_err();
    assert!(error.contains("/message"), "{error}");
}

#[test]
fn a_missing_response_value_is_an_error_that_names_the_pointer() {
    let call = built();
    let then = call.then.as_ref().unwrap();
    for response in [
        json!({}),
        json!({"draftHash": null}),
        json!(null),
        json!({"other": 1}),
    ] {
        let error = finish_then(then, &response, &[]).unwrap_err();
        assert!(
            error.contains("$response:/draftHash"),
            "{response}: {error}"
        );
    }
}

#[test]
fn a_read_in_the_follow_up_is_taken_when_it_is_finished() {
    let text = config_with("$response:/draftHash", "$read.draft:/draftHash");
    let definition = Definition::from_yaml_str(&text).unwrap();
    // Building the first call needs only the reads of the first call.
    let first = [fresh("draft", "/draftHash", Ok(json!("before")))];
    let context = ParamContext {
        id: Some("Main"),
        experience_id: Some("5"),
        fresh: &first,
        ..ParamContext::default()
    };
    let call = plan_update_target(&definition, &changed(), "main", &context).unwrap();
    let then = call.then.as_ref().unwrap();
    assert_eq!(then_reads(then).len(), 1);
    let later = [fresh("draft", "/draftHash", Ok(json!("between")))];
    let finished = finish_then(then, &json!({}), &later).unwrap();
    assert_eq!(json_body(&finished)["draftHash"], json!("between"));
    let error = finish_then(
        then,
        &json!({}),
        &[fresh("draft", "/draftHash", Err("HTTP 500: down"))],
    )
    .unwrap_err();
    assert!(error.contains("$read.draft:/draftHash"), "{error}");
    assert!(error.contains("HTTP 500: down"), "{error}");
}

// ------------------------------------------------------------------ calls one at a time

#[test]
fn update_targets_lists_the_calls_in_the_order_of_the_definition() {
    let definition = config();
    let (targets, left) = update_targets(&definition, &changed()).unwrap();
    assert_eq!(targets, ["main"]);
    assert!(left.is_empty());
    let (calls, left) = plan_update(
        &definition,
        &changed(),
        &ParamContext {
            id: Some("Main"),
            experience_id: Some("5"),
            fresh: &[fresh("draft", "/draftHash", Ok(json!("h")))],
            ..ParamContext::default()
        },
    )
    .unwrap();
    assert_eq!(calls.len(), 1);
    assert!(left.is_empty());
    assert!(calls[0].then.is_some());
    // A target that does not exist is an error, not a panic.
    let error = plan_update_target(&definition, &changed(), "nowhere", &ParamContext::default())
        .unwrap_err();
    assert!(error.contains("nowhere"), "{error}");
}

#[test]
fn the_follow_up_of_a_create_is_carried_with_the_label_as_its_id() {
    let text = config_yaml().replace(
        "update:\n",
        &format!(
            "create:\n  op: PUT {PREFIX}/draft:overwrite\n  params: {{ universeId: $experience.id, repository: $id }}\n  body: json\n  then:\n    op: POST {PREFIX}/publish\n    params: {{ universeId: $experience.id, repository: $id }}\n    body: json\n    fixed:\n      /draftHash: $response:/draftHash\nupdate:\n"
        ),
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let context = ParamContext {
        id: Some("Fresh-Name"),
        experience_id: Some("5"),
        ..ParamContext::default()
    };
    let (call, left) = plan_create(&definition, &changed(), &context).unwrap();
    // The draft is written by the update target, after the item exists.
    assert_eq!(left, ["entries"]);
    assert!(call.id_pointer.is_none());
    assert_eq!(call.params["repository"], json!("Fresh-Name"));
    let then = call.then.as_ref().unwrap();
    assert_eq!(then.params["repository"], json!("Fresh-Name"));
    assert_eq!(then.after_target, "create");
}
