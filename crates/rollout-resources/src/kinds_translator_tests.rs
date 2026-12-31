//! Tests for the three translator definitions, loaded from their files until they are built-in kinds.

use rbx_web::lenient::Warnings;
use rbx_web::spec::{ParamLocation, Spec};
use serde_json::{Value, json};

use super::*;

const LIST: &str =
    "GET translationroles/v1/game-localization-roles/games/{gameId}/roles/{role}/assignees";
const ASSIGN: &str = "PATCH translationroles/v1/game-localization-roles/games/{gameId}";

fn definitions() -> [(Definition, &'static str, &'static str, &'static str); 3] {
    [
        (
            Definition::from_yaml_str(include_str!("../../../resources/translator.yml")).unwrap(),
            "translator",
            "translators",
            "user",
        ),
        (
            Definition::from_yaml_str(include_str!("../../../resources/translator-group.yml"))
                .unwrap(),
            "translatorGroup",
            "translatorGroups",
            "group",
        ),
        (
            Definition::from_yaml_str(include_str!("../../../resources/translator-group-role.yml"))
                .unwrap(),
            "translatorGroupRole",
            "translatorGroupRoles",
            "groupRole",
        ),
    ]
}

fn context(id: &str) -> ParamContext<'_> {
    ParamContext {
        id: Some(id),
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn body(call: &WriteCall) -> &Value {
    let WriteBody::Json(body) = &call.body else {
        panic!("expected a JSON body, got {:?}", call.body);
    };
    body
}

fn operation_document<'a>(spec: &'a Spec, id: &str) -> &'a Value {
    let operation = spec.operation(id).unwrap();
    assert_eq!(operation.id, id);
    assert_eq!(operation.transports.len(), 1);
    spec.pointer(&operation.transports[0].pointer).unwrap()
}

#[test]
fn all_three_definitions_match_the_pinned_spec_including_required_fields() {
    let spec = Spec::embedded().unwrap();
    for (definition, kind, _, _) in definitions() {
        assert_eq!(validate(&definition, &spec), [], "{kind}");
    }
}

#[test]
fn the_indexed_operations_accept_keys_and_cookies_with_localization_scopes_and_no_oauth() {
    let spec = Spec::embedded().unwrap();
    for (id, scope, parameters) in [
        (LIST, "universe.localization:read", vec!["gameId", "role"]),
        (ASSIGN, "universe.localization:write", vec!["gameId"]),
    ] {
        let operation = spec.operation(id).unwrap();
        assert_eq!(operation.id, id);
        assert_eq!(operation.stability.as_deref(), Some("EXPERIMENTAL"));
        assert_eq!(operation.transports.len(), 1);
        let transport = &operation.transports[0];
        assert_eq!(transport.base_url, "https://translationroles.roblox.com");
        assert!(transport.auth.api_key);
        assert!(transport.auth.cookie);
        // The pin of creator-docs 1527460 marks the scope first-party OAuth only and no longer
        // lists OAuth 2 for these operations.
        assert!(!transport.auth.oauth2);
        assert_eq!(transport.scopes, [scope]);
        assert_eq!(
            transport
                .parameters
                .iter()
                .map(|parameter| (
                    parameter.name.as_str(),
                    parameter.location,
                    parameter.required
                ))
                .collect::<Vec<_>>(),
            parameters
                .into_iter()
                .map(|name| (name, ParamLocation::Path, true))
                .collect::<Vec<_>>()
        );
        let raw = operation_document(&spec, id);
        assert_eq!(raw["parameters"][0]["schema"]["type"], "integer");
        assert_eq!(raw["parameters"][0]["schema"]["format"], "int64");
        assert_eq!(
            raw["security"],
            json!([
                {"roblox-legacy-cookie": []},
                {"roblox-api-key": []},
            ])
        );
    }
}

#[test]
fn the_spec_uses_string_enums_despite_capitalized_names_in_the_type_description() {
    let spec = Spec::embedded().unwrap();
    let list = operation_document(&spec, LIST);
    assert_eq!(list["parameters"][1]["schema"]["type"], "string");
    assert_eq!(
        list["parameters"][1]["schema"]["enum"],
        json!(["translator"])
    );
    let response = spec.resolve(&list["responses"]["200"]["content"]["application/json"]["schema"]);
    assert_eq!(response["properties"].as_object().unwrap().len(), 1);
    assert_eq!(response["properties"]["data"]["type"], "array");
    let item = spec.resolve(&response["properties"]["data"]["items"]);
    assert_eq!(item["properties"].as_object().unwrap().len(), 3);
    assert_eq!(item["properties"]["id"]["type"], "integer");
    assert_eq!(item["properties"]["id"]["format"], "int64");
    assert_eq!(item["properties"]["name"]["type"], "string");
    assert_eq!(item["properties"]["type"]["type"], "string");
    assert_eq!(
        item["properties"]["type"]["description"],
        " ['User' = 0, 'Group' = 1, 'GroupRole' = 2]"
    );
    let types = json!(["user", "group", "groupRole"]);
    assert_eq!(item["properties"]["type"]["enum"], types);

    let assign = operation_document(&spec, ASSIGN);
    let request = spec.resolve(&assign["requestBody"]["content"]["application/json"]["schema"]);
    assert_eq!(request["properties"].as_object().unwrap().len(), 4);
    // The pinned schema has no required body fields; all four are sent anyway.
    assert!(request.get("required").is_none());
    assert_eq!(request["properties"]["assigneeId"]["type"], "integer");
    assert_eq!(request["properties"]["assigneeId"]["format"], "int64");
    assert_eq!(request["properties"]["assigneeType"]["type"], "string");
    assert_eq!(request["properties"]["assigneeType"]["enum"], types);
    assert_eq!(request["properties"]["role"]["type"], "string");
    assert_eq!(request["properties"]["role"]["enum"], json!(["translator"]));
    assert_eq!(request["properties"]["revoke"]["type"], "boolean");
    let response =
        spec.resolve(&assign["responses"]["200"]["content"]["application/json"]["schema"]);
    assert_eq!(
        response,
        &json!({"type": "object", "additionalProperties": false})
    );
}

#[test]
fn each_kind_is_named_by_its_assignee_id_and_reads_only_the_list_item() {
    for (definition, kind, section, assignee_type) in definitions() {
        assert_eq!(definition.kind, kind);
        assert_eq!(definition.section.as_deref(), Some(section));
        assert_eq!(definition.parent.as_deref(), Some("experience"));
        assert!(definition.id_is_label());
        assert!(!definition.singleton);
        assert!(definition.label.is_none());
        assert!(definition.context.is_empty());
        assert!(definition.read.is_empty());
        assert!(sources_needed(&definition, None).is_empty());
        assert!(reads_item(&definition, None));
        assert!(definition.update.is_empty());
        assert!(definition.order.is_none());

        let list = definition.list.as_ref().unwrap();
        assert_eq!(list.op, LIST);
        assert_eq!(list.items, "/data");
        assert_eq!(list.id, "/id");
        assert!(list.page.is_none());
        assert!(!list.anonymous);
        assert!(list.except.is_empty());
        assert_eq!(list.filters, [("/type".to_owned(), json!(assignee_type))]);
        let params = resolve_params(&list.params, &context("156")).unwrap();
        assert_eq!(
            params,
            json!({"gameId": "5", "role": "translator"})
                .as_object()
                .unwrap()
                .clone()
        );

        let create = definition.create.as_ref().unwrap();
        let RemoveDef::Call(remove) = &definition.remove else {
            panic!("{kind} must revoke its assignment by a call");
        };
        for target in [create, remove] {
            assert_eq!(target.op, ASSIGN);
            assert_eq!(target.body, BodyKind::Json);
            assert!(target.id.is_none());
            assert!(!target.costs_robux);
            assert_eq!(
                target
                    .fixed
                    .iter()
                    .find(|(pointer, _)| pointer == "/assigneeId")
                    .unwrap()
                    .1,
                FixedValue {
                    value: ParamValue::Id,
                    integer: true
                }
            );
        }

        assert_eq!(definition.properties.len(), 1);
        let name = definition.property("name").unwrap();
        assert_eq!(name.kind, PropertyKind::String);
        assert_eq!(
            name.read,
            [ReadRef {
                source: "item".to_owned(),
                pointer: "/name".to_owned()
            }]
        );
        assert!(name.read_only);
        assert!(name.write.is_empty());
        assert!(name.default.is_none());
        assert!(!name.omitted_when_unset);
        assert_eq!(name.verified, Verified::Documented);
        for (name, property) in &definition.properties {
            assert!(
                property.read_only || !property.write.is_empty(),
                "{kind}.{name}"
            );
        }
    }
}

fn mixed_assignees() -> Value {
    json!({"data": [
        {"id": 156, "type": "user", "name": "Builder"},
        {"id": 156, "type": "group", "name": "Translation Team"},
        {"id": 156, "type": "groupRole", "name": "Translators"},
        {"id": 210, "type": "user", "name": "Editor"},
        {"id": 211, "type": "group", "name": "French Team"},
        {"id": 212, "type": "groupRole", "name": "Reviewers"},
    ]})
}

#[test]
fn each_filter_keeps_only_its_type_even_when_all_three_share_an_id() {
    let response = mixed_assignees();
    for ((definition, kind, _, assignee_type), ids) in
        definitions()
            .into_iter()
            .zip([[156, 210], [156, 211], [156, 212]])
    {
        let list = definition.list.as_ref().unwrap();
        let kept: Vec<&Value> = response
            .pointer(&list.items)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| list_item_matches(list, item, &[]).unwrap())
            .collect();
        assert_eq!(kept.len(), 2, "{kind}");
        assert!(kept.iter().all(|item| item["type"] == assignee_type));
        assert_eq!(
            kept.iter()
                .map(|item| item.pointer(list.id.as_pointer().unwrap()).unwrap().clone())
                .collect::<Vec<_>>(),
            ids.map(|id| json!(id))
        );
    }
}

#[test]
fn filters_do_not_accept_capitalized_numeric_missing_or_unknown_types() {
    for (definition, _, _, _) in definitions() {
        let list = definition.list.as_ref().unwrap();
        for value in [
            json!("User"),
            json!("Group"),
            json!("GroupRole"),
            json!("other"),
            json!(0),
            json!(1),
            json!(2),
            Value::Null,
        ] {
            assert!(
                !list_item_matches(
                    list,
                    &json!({"id": 156, "name": "Name", "type": value}),
                    &[]
                )
                .unwrap()
            );
        }
        assert!(!list_item_matches(list, &json!({"id": 156, "name": "Name"}), &[]).unwrap());
    }
}

#[test]
fn each_name_is_observed_from_its_own_filtered_list_item() {
    let response = mixed_assignees();
    for (definition, _, section, _) in definitions() {
        let list = definition.list.as_ref().unwrap();
        for item in response["data"].as_array().unwrap() {
            if !list_item_matches(list, item, &[]).unwrap() {
                continue;
            }
            let mut sources = Sources::new();
            sources.insert("item", item.clone());
            let mut warnings = Warnings::new();
            assert_eq!(
                observe(
                    &definition,
                    &sources,
                    &format!("{section}.{}", item["id"]),
                    &mut warnings
                ),
                [("name".to_owned(), Observed::Known(item["name"].clone()))]
            );
            assert!(warnings.is_empty());
        }
    }
}

#[test]
fn creating_each_kind_grants_its_type_with_the_label_as_a_json_number() {
    let spec = Spec::embedded().unwrap();
    for (definition, _, _, assignee_type) in definitions() {
        for id in ["156", "5000000123"] {
            let (call, left) = plan_create(&definition, &[], &context(id)).unwrap();
            assert!(left.is_empty());
            assert_eq!(call.target, "create");
            assert_eq!(call.op, ASSIGN);
            assert_eq!(
                call.params,
                json!({"gameId": "5"}).as_object().unwrap().clone()
            );
            assert_eq!(
                body(&call),
                &json!({
                    "assigneeId": id.parse::<u64>().unwrap(),
                    "assigneeType": assignee_type,
                    "role": "translator",
                    "revoke": false,
                })
            );
            assert!(body(&call)["assigneeId"].is_u64());
            assert!(call.properties.is_empty());
            assert!(call.id_pointer.is_none());
            assert!(!call.costs_robux);
            assert!(missing_required(&call, &spec).is_empty());
        }
    }
}

#[test]
fn removing_each_kind_revokes_only_its_type_with_the_label_as_a_json_number() {
    let spec = Spec::embedded().unwrap();
    for (definition, _, _, assignee_type) in definitions() {
        let call = plan_remove(&definition, &context("156")).unwrap().unwrap();
        assert_eq!(call.target, "remove");
        assert_eq!(call.op, ASSIGN);
        assert_eq!(
            call.params,
            json!({"gameId": "5"}).as_object().unwrap().clone()
        );
        assert_eq!(
            body(&call),
            &json!({
                "assigneeId": 156,
                "assigneeType": assignee_type,
                "role": "translator",
                "revoke": true,
            })
        );
        assert!(body(&call)["assigneeId"].is_u64());
        assert!(call.properties.is_empty());
        assert!(call.id_pointer.is_none());
        assert!(!call.costs_robux);
        assert!(missing_required(&call, &spec).is_empty());
    }
}

#[test]
fn a_name_change_has_no_update_call_because_the_assignee_name_is_read_only() {
    for (definition, _, _, _) in definitions() {
        let (calls, left) = plan_update(
            &definition,
            &[("name".to_owned(), json!("Renamed"))],
            &context("156"),
        )
        .unwrap();
        assert!(calls.is_empty());
        assert_eq!(left, ["name"]);
    }
}

#[test]
fn nondigit_labels_are_rejected_with_the_exact_error_when_either_call_is_built() {
    for (definition, kind, _, _) in definitions() {
        for id in [
            "builder",
            "156a",
            "-156",
            "+156",
            "156.0",
            "1e3",
            " 156",
            "156 ",
            "",
            "１５６",
        ] {
            for (target, error) in [
                (
                    "create",
                    plan_create(&definition, &[], &context(id)).unwrap_err(),
                ),
                (
                    "remove",
                    plan_remove(&definition, &context(id)).unwrap_err(),
                ),
            ] {
                assert_eq!(
                    error,
                    format!(
                        "target `{target}`: fixed `/assigneeId`: expected an ID of digits to send as a number, found {}",
                        json!(id)
                    ),
                    "{kind}, {id:?}"
                );
            }
        }
    }
}

#[test]
fn the_contract_requires_integer_conversion_on_both_create_and_remove() {
    let spec = Spec::embedded().unwrap();
    for (definition, kind, _, _) in definitions() {
        for target_name in ["create", "remove"] {
            let mut invalid = definition.clone();
            let target = if target_name == "create" {
                invalid.create.as_mut().unwrap()
            } else {
                let RemoveDef::Call(target) = &mut invalid.remove else {
                    panic!("{kind} must remove by a call");
                };
                target
            };
            target
                .fixed
                .iter_mut()
                .find(|(pointer, _)| pointer == "/assigneeId")
                .unwrap()
                .1
                .integer = false;
            let problems = validate(&invalid, &spec);
            assert_eq!(problems.len(), 1, "{kind}: {problems:?}");
            assert_eq!(problems[0].kind, "bad-write");
            assert!(problems[0].location.starts_with(target_name));
            assert!(problems[0].message.contains("`/assigneeId` is integer"));
            assert!(problems[0].message.contains("an ID needs `type: integer`"));
        }
    }
}
