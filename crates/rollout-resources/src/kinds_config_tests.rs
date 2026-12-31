//! Offline contract and planning tests for the config definition, not registered as a builtin.

use rbx_web::lenient::Warnings;
use rbx_web::spec::{ParamLocation, Spec};
use serde_json::{Value, json};

use super::*;

const PREFIX: &str =
    "apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}";
const REPOSITORIES: [&str; 9] = [
    "InExperienceConfig",
    "RecommendationServicesConfig",
    "DataStoresConfig",
    "ExtendedServicesConfig",
    "LeaderboardsConfig",
    "ExperienceUserConfig",
    "JourneysConfig",
    "AntiCheatConfig",
    "DataCaptureConfig",
];

fn config() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/config.yml")).unwrap()
}

fn context() -> ParamContext<'static> {
    ParamContext {
        id: Some("InExperienceConfig"),
        experience_id: Some("123456789"),
        ..ParamContext::default()
    }
}

fn entries() -> Value {
    json!({
        "welcomeMessage": "Welcome back!",
        "dailyReward": 25,
        "rewardMultiplier": 1.5,
        "eventEnabled": true,
        "spawn": {"position": [10, 0, -5], "settings": {"safe": true}},
        "modes": ["solo", "teams"]
    })
}

fn rules() -> Value {
    // LiteralValueDto is a typed object, not the arbitrary JSON stated in the survey.
    json!({
        "highLevel": {"tokens": [
            {"operand": {"attributeReference": "level"}},
            {"operand": {"literalValue": {"integerValue": 10}}},
            {"operator": "OPERATOR_GTE"}
        ]},
        "englishLocale": {"tokens": [
            {"operand": {"attributeReference": "locale"}},
            {"operand": {"literalValue": {"stringValue": "en-us"}}},
            {"operator": "OPERATOR_EQ"}
        ]}
    })
}

fn rules_order() -> Value {
    json!(["highLevel", "englishLocale"])
}

fn published_body() -> Value {
    json!({
        "metadata": {"configVersion": 42},
        "entries": entries(),
        "conditionalRules": {"rules": rules(), "rulesOrder": rules_order()}
    })
}

fn observed(definition: &Definition, sources: &Sources) -> Vec<(String, Observed)> {
    let mut warnings = Warnings::new();
    let values = observe(
        definition,
        sources,
        "configs.InExperienceConfig",
        &mut warnings,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    values
}

fn desired() -> Vec<(String, Value)> {
    vec![
        ("entries".to_owned(), entries()),
        ("conditionalRules.rules".to_owned(), rules()),
        ("conditionalRules.rulesOrder".to_owned(), rules_order()),
    ]
}

fn planned_entries() -> WriteCall {
    let (mut calls, left) =
        plan_update(&config(), &[("entries".to_owned(), entries())], &context()).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    calls.remove(0)
}

#[test]
fn config_matches_the_pinned_spec_and_is_named_by_the_project() {
    let definition = config();
    assert_eq!(validate(&definition, &Spec::embedded().unwrap()), []);
    assert_eq!(definition.kind, "config");
    assert_eq!(definition.section.as_deref(), Some("configs"));
    assert_eq!(definition.parent.as_deref(), Some("experience"));
    assert!(!definition.singleton);
    assert!(definition.id_is_label());
    assert_eq!(definition.id.as_deref(), Some("label"));
    // There is no repository-list operation: no list fixture or suggest_label test applies.
    assert!(definition.list.is_none());
    assert!(definition.label.is_none());
    assert!(definition.order.is_none());
    assert!(!reads_item(&definition, None));
    assert_eq!(
        definition
            .read
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["published", "draft"]
    );
    // Published state decides existence; a missing draft must not mean a missing repository.
    let published = definition.source("published").unwrap();
    assert!(!published.optional);
    assert!(!published.anonymous);
    assert_eq!(published.op, format!("GET {PREFIX}"));
    assert_eq!(
        resolve_params(&published.params, &context()).unwrap(),
        json!({"universeId": "123456789", "repository": "InExperienceConfig"})
            .as_object()
            .unwrap()
            .clone()
    );
    assert_eq!(
        definition
            .update
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["overwrite", "patch"]
    );
    // A repository with nothing published answers 404 to every read (seen live), so its first
    // publish is planned as a create: the same overwrite and follow-up as an update.
    let create = definition.create.as_ref().unwrap();
    assert_eq!(create.op, definition.update[0].1.op);
    assert!(create.id.is_none() && create.then.is_some());
    assert!(matches!(definition.remove, RemoveDef::None));
    let (call, left) = plan_create(&definition, &desired(), &context()).unwrap();
    assert!(left.is_empty());
    assert_eq!(
        call.body,
        WriteBody::Json(json!({
            "entries": entries(),
            "conditionalRules": {"rules": rules(), "rulesOrder": rules_order()}
        }))
    );
    assert!(call.then.is_some());
    assert!(plan_remove(&definition, &context()).unwrap().is_none());
}

#[test]
fn operation_auth_paths_and_repository_names_are_taken_from_the_spec() {
    let spec = Spec::embedded().unwrap();
    assert_eq!(
        spec.pointer("/components/schemas/Repository/enum").unwrap(),
        &json!(REPOSITORIES)
    );
    let definition = config();
    for repository in REPOSITORIES {
        assert!(include_str!("../../../resources/config.yml").contains(repository));
        let params = resolve_params(
            &definition.read[0].1.params,
            &ParamContext {
                id: Some(repository),
                ..context()
            },
        )
        .unwrap();
        assert_eq!(params["repository"], json!(repository));
    }
    for (id, scope) in [
        (format!("GET {PREFIX}"), "universe:read"),
        (format!("PUT {PREFIX}/draft:overwrite"), "universe:write"),
        (format!("POST {PREFIX}/publish"), "universe:write"),
    ] {
        let operation = spec.operation(&id).unwrap();
        assert_eq!(operation.id, id);
        assert_eq!(operation.transports.len(), 1);
        let transport = &operation.transports[0];
        assert!(transport.auth.api_key);
        assert!(transport.auth.cookie);
        assert!(transport.auth.oauth2);
        assert_eq!(transport.scopes, [scope]);
        assert_eq!(transport.parameters.len(), 2);
        for (parameter, name) in transport
            .parameters
            .iter()
            .zip(["universeId", "repository"])
        {
            assert_eq!(parameter.name, name);
            assert_eq!(parameter.location, ParamLocation::Path);
            assert!(parameter.required);
        }
    }
}

#[test]
fn properties_have_matching_read_and_write_bindings() {
    let definition = config();
    assert_eq!(
        definition
            .properties
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        [
            "entries",
            "conditionalRules.rules",
            "conditionalRules.rulesOrder",
            "configVersion"
        ]
    );
    for (name, pointer) in [
        ("entries", "/entries"),
        ("conditionalRules.rules", "/conditionalRules/rules"),
        (
            "conditionalRules.rulesOrder",
            "/conditionalRules/rulesOrder",
        ),
    ] {
        let property = definition.property(name).unwrap();
        assert_eq!(property.kind, PropertyKind::Json);
        assert!(!property.read_only);
        assert_eq!(
            property.read,
            [ReadRef {
                source: "published".to_owned(),
                pointer: pointer.to_owned()
            }]
        );
        let mut written = vec![
            WriteRef {
                target: "create".to_owned(),
                pointer: pointer.to_owned(),
            },
            WriteRef {
                target: "overwrite".to_owned(),
                pointer: pointer.to_owned(),
            },
        ];
        // Round 43: only the entries have a partial call (`blocked-by`); the rules are held while an experiment runs.
        if name == "entries" {
            written.push(WriteRef {
                target: "patch".to_owned(),
                pointer: pointer.to_owned(),
            });
        }
        assert_eq!(property.write, written);
    }
    let version = definition.property("configVersion").unwrap();
    assert_eq!(version.kind, PropertyKind::Integer);
    assert_eq!(
        version.read,
        [ReadRef {
            source: "published".to_owned(),
            pointer: "/metadata/configVersion".to_owned()
        }]
    );
    assert!(version.read_only);
    assert!(version.write.is_empty());
    for (name, property) in &definition.properties {
        assert!(
            property.read_only || !property.write.is_empty(),
            "{name} has no write"
        );
        assert!(!property.omitted_when_unset);
        assert!(!property.undocumented);
        assert_eq!(
            property.verified,
            if property.read_only {
                Verified::Documented
            } else {
                Verified::Verified
            }
        );
    }
}

#[test]
fn observes_published_values_not_the_wrapped_unpublished_draft() {
    let definition = config();
    let mut sources = Sources::new();
    sources.insert("published", published_body());
    // A realistic ConfigRepositoryDraft is intentionally not a source of managed values.
    sources.insert(
        "draft",
        json!({
            "draftHash": "draft-before-publish",
            "entries": {"dailyReward": {"value": 99, "description": "Unpublished reward"}},
            "conditionalRules": {"rules": {}, "rulesOrder": []}
        }),
    );
    assert_eq!(
        observed(&definition, &sources),
        [
            ("entries".to_owned(), Observed::Known(entries())),
            (
                "conditionalRules.rules".to_owned(),
                Observed::Known(rules())
            ),
            (
                "conditionalRules.rulesOrder".to_owned(),
                Observed::Known(rules_order())
            ),
            ("configVersion".to_owned(), Observed::Known(json!(42))),
        ]
    );
}

#[test]
fn published_entries_and_rules_have_the_overwrite_shape() {
    let spec = Spec::embedded().unwrap();
    let schemas = &spec.document()["components"]["schemas"];
    let published = &schemas["ConfigRepositoryValues"]["properties"];
    let overwrite = &schemas["UpdateDraftRequest"]["properties"];
    assert_eq!(published["entries"]["type"], json!("object"));
    assert_eq!(
        published["entries"]["additionalProperties"],
        json!({"nullable": true})
    );
    assert_eq!(
        published["entries"]["additionalProperties"],
        overwrite["entries"]["additionalProperties"]
    );
    assert_eq!(
        published["conditionalRules"]["allOf"],
        overwrite["conditionalRules"]["allOf"]
    );
    assert_eq!(
        published["conditionalRules"]["allOf"],
        json!([{"$ref": "#/components/schemas/ConditionalRulesPayload"}])
    );
    assert_eq!(
        schemas["ConfigRepositoryDraft"]["properties"]["entries"]["additionalProperties"],
        json!({"$ref": "#/components/schemas/ConfigDraftEntry"})
    );
    assert_eq!(
        schemas["ConfigRepositoryFull"]["properties"]["entries"]["additionalProperties"],
        json!({"$ref": "#/components/schemas/ConfigValueFull"})
    );
    assert_eq!(
        schemas["LiteralValueDto"]["properties"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["booleanValue", "integerValue", "doubleValue", "stringValue"]
    );
}

#[test]
fn entries_update_overwrites_the_whole_map_without_an_optional_hash() {
    let definition = config();
    let call = planned_entries();
    assert_eq!(call.target, "overwrite");
    assert_eq!(call.op, format!("PUT {PREFIX}/draft:overwrite"));
    assert_eq!(call.params.len(), 2);
    assert_eq!(call.params["universeId"], json!("123456789"));
    // The case-sensitive repository name is the project label verbatim, not lower camel case.
    assert_eq!(call.params["repository"], json!("InExperienceConfig"));
    assert_eq!(call.body, WriteBody::Json(json!({"entries": entries()})));
    assert_eq!(call.properties, ["entries"]);
    assert!(call.id_pointer.is_none());
    assert!(!call.costs_robux);
    assert!(call.then.is_some());
    // Overwrite's optional hash is omitted as instructed; $read and missing-fresh-read tests do not apply.
    // The draft is read only for the partial call (round 43), which no property reads from.
    assert!(definition.source("draft").is_some());
    assert!(
        definition
            .properties
            .iter()
            .all(|(_, p)| p.read.iter().all(|r| r.source != "draft"))
    );
    assert!(definition.update[0].1.fixed.is_empty());
    assert!(fresh_reads(&definition, "overwrite").is_empty());
    assert!(then_reads(call.then.as_ref().unwrap()).is_empty());
}

#[test]
fn overwrite_hash_is_optional_but_publish_prose_requires_its_response_hash() {
    let spec = Spec::embedded().unwrap();
    let overwrite = spec
        .operation(&format!("PUT {PREFIX}/draft:overwrite"))
        .unwrap();
    let publish = spec.operation(&format!("POST {PREFIX}/publish")).unwrap();
    let overwrite_doc = spec.pointer(&overwrite.transports[0].pointer).unwrap();
    let publish_doc = spec.pointer(&publish.transports[0].pointer).unwrap();
    assert!(
        overwrite_doc["description"]
            .as_str()
            .unwrap()
            .contains("If draftHash is provided")
    );
    assert!(
        publish_doc["description"]
            .as_str()
            .unwrap()
            .contains("Requires a draft hash")
    );
    // Publish's schema disagrees with its operation prose: nullable, no required list, "If provided".
    for schema in ["UpdateDraftRequest", "PublishDraftRequest"] {
        let model = &spec.document()["components"]["schemas"][schema];
        assert!(model.get("required").is_none());
        assert_eq!(model["properties"]["draftHash"]["nullable"], json!(true));
        assert!(
            model["properties"]["draftHash"]["description"]
                .as_str()
                .unwrap()
                .contains("If provided")
        );
    }
    let call = planned_entries();
    let then = call.then.as_ref().unwrap();
    assert_eq!(then.after_target, "overwrite");
    assert_eq!(then.after_op, call.op);
    assert_eq!(then.op, format!("POST {PREFIX}/publish"));
    assert_eq!(then.params, call.params);
    assert!(then.late_params.is_empty());
    let publish = finish_then(then, &json!({"draftHash": "draft-after-overwrite"}), &[]).unwrap();
    assert_eq!(publish.op, format!("POST {PREFIX}/publish"));
    assert_eq!(publish.target, "overwrite.then");
    assert_eq!(publish.params, call.params);
    assert_eq!(
        publish.body,
        WriteBody::Json(json!({
            "draftHash": "draft-after-overwrite",
            "deploymentStrategy": "Immediate",
            "message": "Published by rollout"
        }))
    );
    assert!(publish.properties.is_empty());
    assert!(publish.then.is_none());
    assert!(!publish.costs_robux);
}

#[test]
fn publish_fails_if_overwrite_did_not_return_a_usable_hash() {
    let call = planned_entries();
    for response in [json!({}), json!({"draftHash": null}), Value::Null] {
        let error = finish_then(call.then.as_ref().unwrap(), &response, &[]).unwrap_err();
        assert!(error.contains("$response:/draftHash"), "{error}");
    }
}

#[test]
fn all_writable_values_can_be_sent_as_one_authoritative_configuration() {
    let (calls, left) = plan_update(&config(), &desired(), &context()).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].properties,
        [
            "entries",
            "conditionalRules.rules",
            "conditionalRules.rulesOrder"
        ]
    );
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({
            "entries": entries(),
            "conditionalRules": {"rules": rules(), "rulesOrder": rules_order()}
        }))
    );
}

#[test]
fn the_overwrite_replaces_everything_so_its_properties_go_together() {
    let definition = config();
    let overwrite = &definition.update[0].1;
    assert!(overwrite.whole && overwrite.mask.is_none());
    // Changing any one of the three names the other two as companions, so apply sends them
    // all, or skips the change when the project does not set them all.
    assert_eq!(
        written_together(&definition, "entries"),
        ["conditionalRules.rules", "conditionalRules.rulesOrder"]
    );
    assert_eq!(
        written_together(&definition, "conditionalRules.rules"),
        ["entries", "conditionalRules.rulesOrder"]
    );
    assert_eq!(
        written_together(&definition, "conditionalRules.rulesOrder"),
        ["entries", "conditionalRules.rules"]
    );
    assert!(written_together(&definition, "configVersion").is_empty());
    // With all three given, one call carries the whole configuration.
    let (calls, left) = plan_update(&definition, &desired(), &context()).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({
            "entries": entries(),
            "conditionalRules": {"rules": rules(), "rulesOrder": rules_order()}
        }))
    );
}

#[test]
fn entry_key_order_is_ignored_but_rule_evaluation_order_is_not() {
    let definition = config();
    let entries_property = definition.property("entries").unwrap();
    let live = json!({"reward": {"amount": 25, "enabled": true}, "modes": ["solo", "teams"]});
    let reordered = json!({"modes": ["solo", "teams"], "reward": {"enabled": true, "amount": 25}});
    assert_ne!(live.to_string(), reordered.to_string());
    let reordered = normalize_desired("entries", entries_property, &reordered).unwrap();
    assert_eq!(
        compare(entries_property, &reordered, &Observed::Known(live)),
        Difference::Same
    );
    assert!(matches!(
        compare(
            definition.property("conditionalRules.rulesOrder").unwrap(),
            &json!(["englishLocale", "highLevel"]),
            &Observed::Known(rules_order())
        ),
        Difference::Changed { .. }
    ));
}

#[test]
fn nullable_and_missing_fields_remain_distinct_without_omission_assumptions() {
    let definition = config();
    let mut sources = Sources::new();
    sources.insert(
        "published",
        json!({"entries": null, "conditionalRules": null, "metadata": null}),
    );
    assert_eq!(
        observed(&definition, &sources),
        [
            // `entries` has the default `{}`: a read of `null` is the empty map (round 51).
            ("entries".to_owned(), Observed::Known(json!({}))),
            (
                "conditionalRules.rules".to_owned(),
                Observed::Known(json!({}))
            ),
            (
                "conditionalRules.rulesOrder".to_owned(),
                Observed::Known(json!([]))
            ),
            ("configVersion".to_owned(), Observed::Absent),
        ]
    );
    for (name, empty) in [
        ("conditionalRules.rules", json!({})),
        ("conditionalRules.rulesOrder", json!([])),
    ] {
        let property = definition.property(name).unwrap();
        assert_eq!(property.default, Some(empty.clone()));
        assert_eq!(
            compare(property, &empty, &Observed::Absent),
            Difference::Same
        );
        assert_eq!(
            compare(property, &json!(null), &Observed::Known(empty)),
            Difference::Same
        );
    }
    sources.insert("published", json!({}));
    let mut warnings = Warnings::new();
    let values = observe(
        &definition,
        &sources,
        "configs.InExperienceConfig",
        &mut warnings,
    );
    assert!(values.iter().all(|(_, value)| *value == Observed::Unknown));
    assert!(!warnings.is_empty());
    // Nested JSON nulls are values as they are read; the API documents a top-level `null` as a deletion sentinel.
    let property = definition.property("entries").unwrap();
    let nested = json!({"obsolete": null, "settings": {"optional": null}});
    assert_eq!(
        normalize_desired("entries", property, &nested).unwrap(),
        nested
    );
    let (calls, _) = plan_update(
        &definition,
        &[("entries".to_owned(), nested.clone())],
        &context(),
    )
    .unwrap();
    // The overwrite sends the whole map: an entry named `null` is left out of it (the overwrite takes it away by lacking
    // it), and only the top level is judged, so a `null` inside a value still travels.
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({"entries": {"settings": {"optional": null}}}))
    );
    assert!(normalize_desired("entries", property, &Value::Null).is_err());
}
