//! Tests for the definitions of analytics alerts and log attribute rules.

use std::collections::BTreeSet;

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

fn alert() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/analytics-alert.yml")).unwrap()
}

fn rule() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/log-attribute-rule.yml")).unwrap()
}

fn context() -> ParamContext<'static> {
    ParamContext {
        id: Some("81234001"),
        experience_id: Some("1357924680"),
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn item_sources(definition: &Definition, body: &Value) -> Sources {
    let list = definition.list.as_ref().unwrap();
    let items = body.pointer(&list.items).unwrap().as_array().unwrap();
    let mut sources = Sources::new();
    sources.insert("item", items[0].clone());
    sources
}

fn observed(definition: &Definition, sources: &Sources) -> Vec<(String, Observed)> {
    let mut warnings = Warnings::new();
    let values = observe(definition, sources, "test", &mut warnings);
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    values
}

fn known(items: &[(&str, Value)]) -> Vec<(String, Observed)> {
    desired(items)
        .into_iter()
        .map(|(name, value)| (name, Observed::Known(value)))
        .collect()
}

fn alert_body() -> Value {
    // AlertDetailResponse: IDs and enums are strings, count/offset are integers.
    json!([{
        "alertId": "81234001",
        "resourceType": "Universe",
        "resourceId": "1357924680",
        "name": "Daily Active Users Drop",
        "metric": "dau",
        "description": "Watch the daily audience",
        "severity": "SEV_1",
        "interval": "OneDay",
        "consecutiveOccurrences": 2,
        "condition": {
            "operator": "Lt",
            "threshold": 12.5,
            "evaluationMode": "PeriodOverPeriod",
            "periodOffsetMultiplier": 7
        },
        "configState": "Enabled",
        "filter": [{"dimension": "platform", "values": ["Mobile"]}],
        "breakdown": [{"dimensions": ["platform", "age_bracket"]}],
        "webhookReceiverConfig": {
            "receivers": [{"webhookConfigurationId": "b2129520-6e90-4e1d-8834-d9b0bb9b945b"}]
        },
        "firingStatus": "Firing",
        "lastFiredAt": "2026-11-30T12:00:00Z",
        "createdAt": "2026-11-28T12:00:00Z",
        "lastModifiedAt": "2026-11-29T12:00:00Z",
        "lastModifiedBy": "24680"
    }])
}

fn rule_body() -> Value {
    // UniverseRegexHttpResponse: both IDs, order and matchedCount are integers.
    json!({"universeRegexes": [{
        "id": 81234001,
        "universeId": 1357924680,
        "regexStatus": "CreatorCreated",
        "pattern": "^Inventory timeout:.*$",
        "output": "Inventory timeout",
        "order": 2,
        "regexOperation": "Group",
        "createdTime": "2026-11-28T12:00:00Z",
        "updatedTime": "2026-11-29T12:00:00Z",
        "matchedCount": 42,
        "sampleMessage": "Inventory timeout: request expired"
    }]})
}

#[test]
fn ops_definitions_match_the_pinned_spec() {
    let spec = Spec::embedded().unwrap();
    assert_eq!(validate(&alert(), &spec), []);
    assert_eq!(validate(&rule(), &spec), []);
}

#[test]
fn ops_definitions_use_documented_item_reads_and_writes() {
    for definition in [alert(), rule()] {
        assert_eq!(definition.parent.as_deref(), Some("experience"));
        assert!(!definition.singleton);
        assert!(definition.read.is_empty());
        assert!(sources_needed(&definition, None).is_empty());
        assert!(reads_item(&definition, None));
        for (name, property) in &definition.properties {
            assert_eq!(property.read.len(), 1, "{}.{name}", definition.kind);
            assert_eq!(property.read[0].source, "item");
            assert!(!property.omitted_when_unset);
            assert!(!property.undocumented);
            assert_eq!(property.verified, Verified::Documented);
            assert!(
                property.read_only || !property.write.is_empty() || !property.write_when.is_empty(),
                "{}.{name} has no supported write",
                definition.kind
            );
        }
    }
    // Status is reported, not set: ignoring a rule takes it out of the list the kind reads.
    let status = rule();
    let status = status.property("regexStatus").unwrap();
    assert!(status.read_only && status.write.is_empty() && status.write_when.is_empty());
    let read_only = |definition: Definition| {
        definition
            .properties
            .into_iter()
            .filter(|(_, property)| property.read_only)
            .map(|(name, _)| name)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        read_only(alert()),
        [
            "firingStatus",
            "lastFiredAt",
            "createdAt",
            "lastModifiedAt",
            "lastModifiedBy"
        ]
    );
    assert_eq!(
        read_only(rule()),
        [
            "regexStatus",
            "matchedCount",
            "sampleMessage",
            "createdTime",
            "updatedTime"
        ]
    );
}

#[test]
fn alert_shape_and_list_parameters() {
    let definition = alert();
    assert_eq!(definition.kind, "analyticsAlert");
    assert_eq!(definition.section.as_deref(), Some("analyticsAlerts"));
    assert_eq!(
        definition
            .update
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["main"]
    );
    assert!(definition.create.is_some());
    assert!(matches!(&definition.remove, RemoveDef::Call(target)
        if target.op == "DELETE apis/analytics-alert-control-plane/v1/resource/{resourceType}/id/{resourceId}/alerts/{alertId}"
        && target.body == BodyKind::None));
    let list = definition.list.as_ref().unwrap();
    assert_eq!(
        list.op,
        "GET apis/analytics-alert-control-plane/v1/resource/{resourceType}/id/{resourceId}/alerts"
    );
    assert_eq!(list.items, "");
    assert_eq!(list.id, "/alertId");
    assert!(list.page.is_none());
    assert!(!list.anonymous);
    assert_eq!(
        Value::Object(resolve_params(&list.params, &context()).unwrap()),
        json!({"resourceType": "Universe", "resourceId": "1357924680"})
    );
}

#[test]
fn rule_shape_and_list_parameters() {
    let definition = rule();
    assert_eq!(definition.kind, "logAttributeRule");
    assert_eq!(definition.section.as_deref(), Some("logAttributeRules"));
    assert_eq!(
        definition
            .update
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["main", "order"]
    );
    assert!(definition.create.is_none());
    assert!(matches!(&definition.remove, RemoveDef::Call(target)
        if target.op == "DELETE apis/log-attribute-http-service/v1/universe-regexes/{id}"
        && target.body == BodyKind::None));
    let list = definition.list.as_ref().unwrap();
    assert_eq!(
        list.op,
        "GET apis/log-attribute-http-service/v1/universe-regexes"
    );
    assert_eq!(list.items, "/universeRegexes");
    assert_eq!(list.id, "/id");
    assert!(list.page.is_none());
    assert!(!list.anonymous);
    // Query and path parameters resolve to text; integer conversion is only needed in JSON bodies.
    assert_eq!(
        Value::Object(resolve_params(&list.params, &context()).unwrap()),
        json!({"universeId": "1357924680", "status": "CreatorCreated"})
    );
}

#[test]
fn alert_label_and_every_observed_property() {
    let definition = alert();
    let sources = item_sources(&definition, &alert_body());
    assert_eq!(
        suggest_label(&definition, &sources, &BTreeSet::new()),
        "dailyActiveUsersDrop"
    );
    assert_eq!(
        observed(&definition, &sources),
        known(&[
            ("name", json!("Daily Active Users Drop")),
            ("metric", json!("dau")),
            ("description", json!("Watch the daily audience")),
            ("severity", json!("SEV_1")),
            ("interval", json!("OneDay")),
            ("consecutiveOccurrences", json!(2)),
            ("condition.operator", json!("Lt")),
            ("condition.threshold", json!(12.5)),
            ("condition.evaluationMode", json!("PeriodOverPeriod")),
            ("condition.periodOffsetMultiplier", json!(7)),
            ("configState", json!("Enabled")),
            (
                "filter",
                json!([{"dimension": "platform", "values": ["Mobile"]}])
            ),
            (
                "breakdown",
                json!([{"dimensions": ["platform", "age_bracket"]}])
            ),
            (
                "webhookReceiverConfig",
                json!({
                    "receivers": [{"webhookConfigurationId": "b2129520-6e90-4e1d-8834-d9b0bb9b945b"}]
                })
            ),
            ("firingStatus", json!("Firing")),
            ("lastFiredAt", json!("2026-11-30T12:00:00Z")),
            ("createdAt", json!("2026-11-28T12:00:00Z")),
            ("lastModifiedAt", json!("2026-11-29T12:00:00Z")),
            ("lastModifiedBy", json!("24680")),
        ])
    );
}

#[test]
fn rule_label_and_every_observed_property() {
    let definition = rule();
    let sources = item_sources(&definition, &rule_body());
    assert_eq!(
        suggest_label(&definition, &sources, &BTreeSet::new()),
        "inventoryTimeout"
    );
    assert_eq!(
        suggest_label(
            &definition,
            &sources,
            &BTreeSet::from(["inventoryTimeout".to_owned()])
        ),
        "inventoryTimeout2"
    );
    assert_eq!(
        observed(&definition, &sources),
        known(&[
            ("pattern", json!("^Inventory timeout:.*$")),
            ("output", json!("Inventory timeout")),
            ("regexOperation", json!("Group")),
            ("order", json!(2)),
            ("regexStatus", json!("CreatorCreated")),
            ("matchedCount", json!(42)),
            ("sampleMessage", json!("Inventory timeout: request expired")),
            ("createdTime", json!("2026-11-28T12:00:00Z")),
            ("updatedTime", json!("2026-11-29T12:00:00Z")),
        ])
    );
}

#[test]
fn nullable_fields_are_absent_but_missing_fields_stay_unknown() {
    for (definition, original, pointers) in [
        (
            alert(),
            alert_body(),
            vec![
                "/description",
                "/condition/periodOffsetMultiplier",
                "/lastFiredAt",
                "/lastModifiedBy",
                "/filter",
                "/breakdown",
                "/webhookReceiverConfig",
            ],
        ),
        (
            rule(),
            rule_body(),
            vec!["/pattern", "/output", "/matchedCount", "/sampleMessage"],
        ),
    ] {
        let list = definition.list.as_ref().unwrap();
        let original_item = &original.pointer(&list.items).unwrap()[0];
        for pointer in pointers {
            let (name, property) = definition
                .properties
                .iter()
                .find(|(_, property)| property.read[0].pointer == pointer)
                .unwrap();
            let mut item = original_item.clone();
            *item.pointer_mut(pointer).unwrap() = Value::Null;
            let mut sources = Sources::new();
            sources.insert("item", item.clone());
            let mut warnings = Warnings::new();
            assert_eq!(
                observe_property(name, property, &sources, "test", &mut warnings),
                Observed::Absent
            );
            assert!(warnings.is_empty());

            let (parent, field) = pointer.rsplit_once('/').unwrap();
            item.pointer_mut(parent)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(field);
            sources.insert("item", item);
            assert_eq!(
                observe_property(name, property, &sources, "test", &mut warnings),
                Observed::Unknown
            );
            assert!(!warnings.is_empty());
        }
    }
}

#[test]
fn alert_whole_values_have_matching_read_and_write_shapes() {
    let spec = Spec::embedded().unwrap();
    let definition = alert();
    let read = spec
        .operation(&definition.list.as_ref().unwrap().op)
        .unwrap();
    for (name, kind) in [
        ("filter", "array"),
        ("breakdown", "array"),
        ("webhookReceiverConfig", "object"),
    ] {
        let pointer = format!("/{name}");
        let subtree = |fields: std::collections::BTreeMap<String, String>, prefix: &str| {
            fields
                .into_iter()
                .filter_map(|(path, kind)| {
                    path.strip_prefix(prefix)
                        .map(|path| (path.to_owned(), kind))
                })
                .filter(|(path, _)| path == &pointer || path.starts_with(&format!("{pointer}/")))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let expected = subtree(
            rbx_web::spec::response_fields(&spec, &read.transports[0]),
            "/[]",
        );
        assert_eq!(expected.get(&pointer).map(String::as_str), Some(kind));
        for transport in &read.transports {
            assert_eq!(
                subtree(rbx_web::spec::response_fields(&spec, transport), "/[]"),
                expected
            );
        }
        for target in [definition.create.as_ref().unwrap(), &definition.update[0].1] {
            for transport in &spec.operation(&target.op).unwrap().transports {
                assert_eq!(
                    subtree(rbx_web::spec::request_fields(&spec, transport), ""),
                    expected
                );
            }
        }
    }
}

#[test]
fn alert_whole_values_compare_and_write_alongside_a_scalar() {
    let definition = alert();
    let body = alert_body();
    let live = observed(&definition, &item_sources(&definition, &body));
    for (name, reordered, empty) in [
        (
            "filter",
            json!([{"values": ["Mobile"], "dimension": "platform"}]),
            json!([]),
        ),
        // These schemas have just one key per object, so no key permutation is possible.
        ("breakdown", body[0]["breakdown"].clone(), json!([])),
        (
            "webhookReceiverConfig",
            body[0]["webhookReceiverConfig"].clone(),
            json!({"receivers": []}),
        ),
    ] {
        let property = definition.property(name).unwrap();
        assert_eq!(property.kind, PropertyKind::Json);
        assert!(!property.read_only);
        assert!(!property.omitted_when_unset);
        assert!(property.default.is_none());
        assert_eq!(property.read.len(), 1);
        assert_eq!(property.read[0].source, "item");
        assert_eq!(property.read[0].pointer, format!("/{name}"));
        let observed = &live.iter().find(|(key, _)| key == name).unwrap().1;
        assert_eq!(compare(property, &reordered, observed), Difference::Same);

        // Check literal serialization of an empty list without claiming live clearing behavior.
        for value in [body[0][name].clone(), empty] {
            let value = normalize_desired(name, property, &value).unwrap();
            let values = desired(&[
                (name, value.clone()),
                ("name", json!("Daily Active Users Drop")),
            ]);
            let (create, left) = plan_create(&definition, &values, &context()).unwrap();
            assert!(left.is_empty());
            let (updates, left) = plan_update(&definition, &values, &context()).unwrap();
            assert!(left.is_empty());
            assert_eq!(updates.len(), 1);
            assert_eq!(create.target, "create");
            assert_eq!(updates[0].target, "main");
            for call in [&create, &updates[0]] {
                assert_eq!(
                    call.body,
                    WriteBody::Json(json!({name: value, "name": "Daily Active Users Drop"}))
                );
                assert_eq!(call.properties, ["name", name]);
            }
        }
    }
}

#[test]
fn alert_webhook_null_disable_is_not_expressible_as_desired_json() {
    let definition = alert();
    assert_eq!(
        normalize_desired(
            "webhookReceiverConfig",
            definition.property("webhookReceiverConfig").unwrap(),
            &Value::Null
        ),
        Err("expected a non-null JSON value; found null".to_owned())
    );
}

#[test]
fn alert_threshold_update_is_a_partial_nested_patch() {
    let definition = alert();
    let (calls, left) = plan_update(
        &definition,
        &desired(&[("condition.threshold", json!(8.5))]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "main");
    assert_eq!(
        call.op,
        "PATCH apis/analytics-alert-control-plane/v1/resource/{resourceType}/id/{resourceId}/alerts/{alertId}"
    );
    assert_eq!(
        Value::Object(call.params.clone()),
        json!({"resourceType": "Universe", "resourceId": "1357924680", "alertId": "81234001"})
    );
    assert_eq!(
        call.body,
        WriteBody::Json(json!({"condition": {"threshold": 8.5}}))
    );
    assert_eq!(call.properties, ["condition.threshold"]);
    assert!(!call.costs_robux);
    assert!(written_together(&definition, "condition.threshold").is_empty());
}

#[test]
fn alert_create_carries_every_creatable_property_and_defers_config_state() {
    let definition = alert();
    let values = desired(&[
        ("name", json!("Daily Active Users Drop")),
        ("metric", json!("dau")),
        ("description", json!("Watch the daily audience")),
        ("severity", json!("SEV_1")),
        ("interval", json!("OneDay")),
        ("consecutiveOccurrences", json!(2)),
        ("condition.operator", json!("Lt")),
        ("condition.threshold", json!(12.5)),
        ("condition.evaluationMode", json!("PeriodOverPeriod")),
        ("condition.periodOffsetMultiplier", json!(7)),
        ("filter", alert_body()[0]["filter"].clone()),
        ("breakdown", alert_body()[0]["breakdown"].clone()),
        (
            "webhookReceiverConfig",
            alert_body()[0]["webhookReceiverConfig"].clone(),
        ),
        ("configState", json!("Disabled")),
    ]);
    let create_context = ParamContext {
        id: None,
        ..context()
    };
    let (call, left) = plan_create(&definition, &values, &create_context).unwrap();
    assert_eq!(left, ["configState"]);
    assert_eq!(call.target, "create");
    assert_eq!(
        call.op,
        "POST apis/analytics-alert-control-plane/v1/resource/{resourceType}/id/{resourceId}/alerts"
    );
    assert_eq!(
        Value::Object(call.params),
        json!({"resourceType": "Universe", "resourceId": "1357924680"})
    );
    assert_eq!(call.id_pointer.as_deref(), Some("/alertId"));
    assert!(!call.costs_robux);
    assert_eq!(
        call.properties,
        [
            "name",
            "metric",
            "description",
            "severity",
            "interval",
            "consecutiveOccurrences",
            "condition.operator",
            "condition.threshold",
            "condition.evaluationMode",
            "condition.periodOffsetMultiplier",
            "filter",
            "breakdown",
            "webhookReceiverConfig"
        ]
    );
    assert_eq!(
        call.body,
        WriteBody::Json(json!({
            "name": "Daily Active Users Drop", "metric": "dau", "description": "Watch the daily audience",
            "severity": "SEV_1", "interval": "OneDay", "consecutiveOccurrences": 2,
            "condition": {"operator": "Lt", "threshold": 12.5, "evaluationMode": "PeriodOverPeriod", "periodOffsetMultiplier": 7},
            "filter": [{"dimension": "platform", "values": ["Mobile"]}],
            "breakdown": [{"dimensions": ["platform", "age_bracket"]}],
            "webhookReceiverConfig": {
                "receivers": [{"webhookConfigurationId": "b2129520-6e90-4e1d-8834-d9b0bb9b945b"}]
            }
        }))
    );
    let (calls, left) = plan_update(
        &definition,
        &desired(&[("configState", json!("Disabled"))]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({"configState": "Disabled"}))
    );
}

#[test]
fn rule_update_binds_output_to_the_existing_rule() {
    let (calls, left) = plan_update(
        &rule(),
        &desired(&[("output", json!("Inventory service timeout"))]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "main");
    assert_eq!(
        call.op,
        "PUT apis/log-attribute-http-service/v1/universe-regexes/{id}"
    );
    assert_eq!(
        Value::Object(call.params.clone()),
        json!({"id": "81234001"})
    );
    assert_eq!(
        call.body,
        WriteBody::Json(json!({"output": "Inventory service timeout"}))
    );
    assert_eq!(call.properties, ["output"]);
    assert!(!call.costs_robux);
}

#[test]
fn rule_updates_run_main_then_order_with_separate_bodies() {
    let (calls, left) = plan_update(
        &rule(),
        &desired(&[
            ("order", json!(1)),
            ("regexOperation", json!("Group")),
            ("output", json!("Inventory timeout")),
            ("pattern", json!("^Inventory timeout:.*$")),
        ]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(
        calls
            .iter()
            .map(|call| call.target.as_str())
            .collect::<Vec<_>>(),
        ["main", "order"]
    );
    assert_eq!(
        calls[0].body,
        WriteBody::Json(
            json!({"pattern": "^Inventory timeout:.*$", "output": "Inventory timeout", "regexOperation": "Group"})
        )
    );
    assert_eq!(
        calls[1].op,
        "PUT apis/log-attribute-http-service/v1/universe-regexes/{id}/reorder"
    );
    assert_eq!(calls[1].body, WriteBody::Json(json!({"order": 1})));
    assert_eq!(calls[1].properties, ["order"]);
    for call in calls {
        assert_eq!(Value::Object(call.params), json!({"id": "81234001"}));
        assert!(!call.costs_robux);
    }
}

#[test]
fn rule_status_is_never_written() {
    for status in ["CreatorCreated", "AutoGenerated", "CreatorIgnored"] {
        let (calls, left) = plan_update(
            &rule(),
            &desired(&[("regexStatus", json!(status))]),
            &context(),
        )
        .unwrap();
        assert!(calls.is_empty());
        assert_eq!(left, ["regexStatus"]);
    }
}

#[test]
fn rule_create_cannot_recover_an_id_from_order() {
    assert_eq!(
        plan_create(&rule(), &[], &context()).unwrap_err(),
        "`logAttributeRule` has no `create`"
    );
    let spec = Spec::embedded().unwrap();
    let operation = spec
        .operation("POST apis/log-attribute-http-service/v1/universe-regexes")
        .unwrap();
    let fields = rbx_web::spec::response_fields(&spec, &operation.transports[0]);
    assert_eq!(
        fields.get("/order").map(String::as_str),
        Some("integer(int32)")
    );
    assert!(!fields.contains_key("/id"));
}

#[test]
fn alert_and_rule_removal_use_ids_in_paths_and_no_body() {
    for (definition, operation, params) in [
        (
            alert(),
            "DELETE apis/analytics-alert-control-plane/v1/resource/{resourceType}/id/{resourceId}/alerts/{alertId}",
            json!({"resourceType": "Universe", "resourceId": "1357924680", "alertId": "81234001"}),
        ),
        (
            rule(),
            "DELETE apis/log-attribute-http-service/v1/universe-regexes/{id}",
            json!({"id": "81234001"}),
        ),
    ] {
        let call = plan_remove(&definition, &context()).unwrap().unwrap();
        assert_eq!(call.target, "remove");
        assert_eq!(call.op, operation);
        assert_eq!(Value::Object(call.params), params);
        assert_eq!(call.body, WriteBody::None);
        assert!(call.properties.is_empty());
        assert!(call.id_pointer.is_none());
        assert!(!call.costs_robux);
    }
}

#[test]
fn ops_credentials_and_scopes_come_from_the_pinned_spec() {
    let spec = Spec::embedded().unwrap();
    for (definition, scope_prefix) in [
        (alert(), "universe.analytics.alert"),
        (rule(), "universe.analytics"),
    ] {
        let list = definition.list.as_ref().unwrap();
        let mut operations = vec![(list.op.as_str(), "read")];
        operations.extend(
            definition
                .create
                .iter()
                .map(|target| (target.op.as_str(), "write")),
        );
        operations.extend(
            definition
                .update
                .iter()
                .map(|(_, target)| (target.op.as_str(), "write")),
        );
        if let RemoveDef::Call(target) = &definition.remove {
            operations.push((target.op.as_str(), "write"));
        }
        for (id, access) in operations {
            let operation = spec.operation(id).unwrap();
            assert!(
                operation
                    .transports
                    .iter()
                    .any(|transport| transport.auth.api_key)
            );
            assert!(
                operation
                    .transports
                    .iter()
                    .any(|transport| transport.auth.cookie)
            );
            assert!(
                operation
                    .transports
                    .iter()
                    .any(|transport| transport.auth.oauth2)
            );
            assert!(
                !operation
                    .transports
                    .iter()
                    .any(|transport| transport.auth.is_public())
            );
            let key_transport = operation
                .transports
                .iter()
                .find(|transport| transport.auth.api_key)
                .unwrap();
            assert_eq!(key_transport.scopes, [format!("{scope_prefix}:{access}")]);
        }
    }
}

#[test]
fn ops_enums_use_exact_spec_strings_without_guessed_numeric_values() {
    let spec = Spec::embedded().unwrap();
    for (definition, properties) in [
        (
            alert(),
            vec![
                ("severity", "AlertStorage.Severity"),
                ("interval", "AlertStorage.AlertInterval"),
                ("condition.operator", "AlertStorage.ConditionOperator"),
                ("condition.evaluationMode", "AlertStorage.EvaluationMode"),
                ("configState", "AlertStorage.AlertConfigState"),
                ("firingStatus", "AlertStorage.FiringStatus"),
            ],
        ),
        (
            rule(),
            vec![
                ("regexOperation", "RegexOperation"),
                ("regexStatus", "RegexStatus"),
            ],
        ),
    ] {
        for (name, schema) in properties {
            let PropertyKind::Enum { values } = &definition.property(name).unwrap().kind else {
                panic!("{name} must be an enum");
            };
            let expected = spec
                .pointer(&format!("/components/schemas/{schema}/enum"))
                .unwrap();
            assert_eq!(
                json!(
                    values
                        .iter()
                        .map(|value| value.name.as_str())
                        .collect::<Vec<_>>()
                ),
                *expected
            );
            assert!(
                values
                    .iter()
                    .all(|value| value.name == value.wire && value.number.is_none())
            );
        }
    }
}
