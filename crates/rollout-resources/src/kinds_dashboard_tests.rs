//! Tests for the `dashboard` definition, loaded from its file until it is a built-in kind.

use std::collections::BTreeSet;

use rbx_web::lenient::Warnings;
use rbx_web::spec::{ParamLocation, Spec};
use serde_json::{Value, json};

use super::*;

const PREFIX: &str = "apis/analytics-custom-dashboards/v1/universes/{universeId}/custom-dashboards";
const ETAG_POINTER: &str = "/dashboard/metadata/headEtag";

fn dashboard() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/dashboard.yml")).unwrap()
}

fn context() -> ParamContext<'static> {
    ParamContext {
        id: Some("dashboard-123"),
        experience_id: Some("123456789"),
        ..ParamContext::default()
    }
}

fn fresh(value: Result<Value, String>) -> FreshValue {
    FreshValue {
        source: "dashboard".to_owned(),
        pointer: ETAG_POINTER.to_owned(),
        value,
    }
}

fn document() -> Value {
    // An untabbed authoring document; schemaVersion is an int32, not a decimal string.
    json!({
        "schemaVersion": 1,
        "config": {"page": {"untabbed": {
            "metadata": {"titleKey": "Analytics.Overview"},
            "surface": {
                "resourceTypeKeys": ["DASHBOARD_RESOURCE_TYPE_KEY_UNIVERSE"],
                "controls": {
                    "filterDimensionKeys": [], "defaultFilters": [],
                    "breakdownDimensionKeys": [], "defaultBreakdownDimensionKeys": []
                },
                "bodyNodes": []
            }
        }}}
    })
}

fn metadata() -> Value {
    json!({
        "dashboardId": "dashboard-123", "universeId": "123456789",
        "name": "Player Overview", "description": "Experience analytics", "isPinned": true,
        "lifecycleState": "DASHBOARD_LIFECYCLE_STATE_ACTIVE",
        "headEtag": "head-from-plan", "latestPublishedVersion": "7"
    })
}

fn snapshot() -> Value {
    json!({"dashboard": {
        "metadata": metadata(), "document": document()
    }})
}

fn observed(body: Value) -> Vec<(String, Observed)> {
    let mut sources = Sources::new();
    sources.insert("dashboard", body);
    let mut warnings = Warnings::new();
    let values = observe(
        &dashboard(),
        &sources,
        "dashboards.playerOverview",
        &mut warnings,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    values
}

#[test]
fn dashboard_validates_including_required_fields_and_has_the_expected_shape() {
    let definition = dashboard();
    assert_eq!(validate(&definition, &Spec::embedded().unwrap()), []);
    assert_eq!(definition.kind, "dashboard");
    assert_eq!(definition.section.as_deref(), Some("dashboards"));
    assert_eq!(definition.parent.as_deref(), Some("experience"));
    assert!(!definition.singleton);
    assert!(!definition.id_is_label());
    assert!(definition.context.is_empty());
    assert!(definition.order.is_none());
    assert_eq!(
        definition
            .read
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["dashboard"]
    );
    let source = definition.source("dashboard").unwrap();
    assert_eq!(source.op, format!("GET {PREFIX}/{{dashboardId}}"));
    assert!(!source.optional && !source.anonymous);
    assert_eq!(
        definition
            .update
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["metadata", "publish"]
    );
    let create = definition.create.as_ref().unwrap();
    assert_eq!(create.op, format!("POST {PREFIX}"));
    assert_eq!(
        create.id.as_deref(),
        Some("/dashboard/metadata/dashboardId")
    );
    assert!(create.then.is_none());
    assert!(create.fixed.is_empty());
    assert!(!create.costs_robux);
    for (_, target) in &definition.update {
        assert!(target.mask.is_none() && target.then.is_none() && target.wait.is_none());
        assert!(!target.costs_robux);
    }
    assert!(!definition.update[0].1.whole);
    assert!(definition.update[1].1.whole);
    assert!(matches!(&definition.remove, RemoveDef::Call(target)
        if target.op == format!("POST {PREFIX}/{{dashboardId}}/delete")
            && target.body == BodyKind::Json));
}

#[test]
fn used_operations_accept_keys_cookies_and_oauth_with_ids_in_the_path() {
    let spec = Spec::embedded().unwrap();
    for (method, suffix, scope) in [
        ("GET", "", "read"),
        ("GET", "/{dashboardId}", "read"),
        ("POST", "", "write"),
        ("PATCH", "/{dashboardId}/metadata", "write"),
        ("POST", "/{dashboardId}/publish", "write"),
        ("POST", "/{dashboardId}/delete", "write"),
    ] {
        let id = format!("{method} {PREFIX}{suffix}");
        let operation = spec.operation(&id).unwrap();
        assert_eq!(operation.id, id);
        assert_eq!(operation.stability.as_deref(), Some("BETA"));
        assert_eq!(operation.transports.len(), 1);
        let transport = &operation.transports[0];
        assert!(transport.auth.api_key && transport.auth.cookie && transport.auth.oauth2);
        assert_eq!(
            transport.scopes,
            [format!("universe.analytics.dashboard:{scope}")]
        );
        let path_parameters: Vec<&str> = transport
            .parameters
            .iter()
            .filter(|parameter| parameter.location == ParamLocation::Path)
            .map(|parameter| {
                assert!(parameter.required);
                parameter.name.as_str()
            })
            .collect();
        let expected = if suffix.is_empty() {
            vec!["universeId"]
        } else {
            vec!["universeId", "dashboardId"]
        };
        assert_eq!(path_parameters, expected);
        let operation_schema = spec.pointer(&transport.pointer).unwrap();
        assert_eq!(
            operation_schema["parameters"][0]["schema"]["type"],
            "integer"
        );
        if !suffix.is_empty() {
            assert_eq!(
                operation_schema["parameters"][1]["schema"]["type"],
                "string"
            );
        }
    }
}

#[test]
fn lists_metadata_with_cursor_paging_and_suggests_a_readable_label() {
    let definition = dashboard();
    let list = definition.list.as_ref().unwrap();
    assert_eq!(list.op, format!("GET {PREFIX}"));
    assert_eq!(list.items, "/dashboards");
    assert_eq!(list.id, "/dashboardId");
    assert_eq!(list.page.as_ref().unwrap().param, "pageToken");
    assert_eq!(list.page.as_ref().unwrap().next, "/nextPageToken");
    assert_eq!(
        resolve_params(&list.params, &context()).unwrap(),
        json!({"universeId": "123456789"})
            .as_object()
            .unwrap()
            .clone()
    );
    let response = json!({"dashboards": [metadata()], "nextPageToken": "page-two"});
    let item = &response.pointer(&list.items).unwrap()[0];
    assert_eq!(
        item.pointer(list.id.as_pointer().unwrap()).unwrap(),
        "dashboard-123"
    );
    assert_eq!(
        response.pointer(&list.page.as_ref().unwrap().next).unwrap(),
        "page-two"
    );
    let mut sources = Sources::new();
    sources.insert("item", item.clone());
    assert_eq!(
        suggest_label(&definition, &sources, &BTreeSet::new()),
        "playerOverview"
    );
    assert_eq!(
        suggest_label(
            &definition,
            &sources,
            &BTreeSet::from(["playerOverview".to_owned()])
        ),
        "playerOverview2"
    );
    assert_eq!(
        resolve_params(&definition.read[0].1.params, &context()).unwrap(),
        json!({"universeId": "123456789", "dashboardId": "dashboard-123"})
            .as_object()
            .unwrap()
            .clone()
    );
}

#[test]
fn list_excludes_deleted_dashboards_but_keeps_active_and_missing_lifecycle_states() {
    let definition = dashboard();
    let list = definition.list.as_ref().unwrap();
    assert!(list.filters.is_empty());
    assert_eq!(
        list.except,
        [(
            "/lifecycleState".to_owned(),
            json!("DASHBOARD_LIFECYCLE_STATE_DELETED")
        )]
    );
    let spec = Spec::embedded().unwrap();
    let operation = spec.operation(&list.op).unwrap();
    let response = &spec.pointer(&operation.transports[0].pointer).unwrap()["responses"]["200"]["content"]
        ["application/json"]["schema"];
    assert_eq!(
        response["$ref"],
        "#/components/schemas/ListDashboardsResponse"
    );
    let schemas = &spec.document()["components"]["schemas"];
    assert_eq!(
        schemas["ListDashboardsResponse"]["properties"]["dashboards"]["items"]["$ref"],
        "#/components/schemas/DashboardMetadata"
    );
    assert!(
        schemas["DashboardMetadata"]["properties"]["lifecycleState"]["anyOf"][0]["oneOf"][0]
            ["enum"]
            .as_array()
            .unwrap()
            .contains(&list.except[0].1)
    );
    let response = json!({"dashboards": [
        {"dashboardId": "active", "lifecycleState": "DASHBOARD_LIFECYCLE_STATE_ACTIVE"},
        {"dashboardId": "deleted", "lifecycleState": "DASHBOARD_LIFECYCLE_STATE_DELETED"},
        {"dashboardId": "missing-state"}
    ]});
    let ids: Vec<&str> = response
        .pointer(&list.items)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| list_item_matches(list, item, &[]).unwrap())
        .map(|item| {
            item.pointer(list.id.as_pointer().unwrap())
                .unwrap()
                .as_str()
                .unwrap()
        })
        .collect();
    assert_eq!(ids, ["active", "missing-state"]);
}

#[test]
fn properties_are_exactly_the_supported_fields_in_order() {
    assert_eq!(
        dashboard()
            .properties
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        [
            "name",
            "description",
            "isPinned",
            "document",
            "latestPublishedVersion"
        ]
    );
}

#[test]
fn every_desired_property_has_the_right_read_and_write_bindings() {
    let definition = dashboard();
    for (name, kind, read, writes) in [
        (
            "name",
            PropertyKind::String,
            "/dashboard/metadata/name",
            vec![("create", "/name"), ("metadata", "/patch/name")],
        ),
        (
            "description",
            PropertyKind::String,
            "/dashboard/metadata/description",
            vec![
                ("create", "/description"),
                ("metadata", "/patch/description"),
            ],
        ),
        (
            "isPinned",
            PropertyKind::Boolean,
            "/dashboard/metadata/isPinned",
            vec![("metadata", "/patch/isPinned")],
        ),
        (
            "document",
            PropertyKind::Json,
            "/dashboard/document",
            vec![("create", "/document"), ("publish", "/document")],
        ),
    ] {
        let property = definition.property(name).unwrap();
        assert_eq!(property.kind, kind);
        assert!(!property.read_only);
        assert_eq!(
            property.read,
            [ReadRef {
                source: "dashboard".to_owned(),
                pointer: read.to_owned()
            }]
        );
        assert_eq!(
            property.write,
            writes
                .into_iter()
                .map(|(target, pointer)| WriteRef {
                    target: target.to_owned(),
                    pointer: pointer.to_owned()
                })
                .collect::<Vec<_>>()
        );
        assert!(written_together(&definition, name).is_empty());
    }
    for (name, property) in &definition.properties {
        assert!(!property.omitted_when_unset && !property.undocumented);
        assert_eq!(property.verified, Verified::Documented);
        assert!(property.default.is_none());
        if name == "latestPublishedVersion" {
            assert!(property.read_only, "{name}");
            assert!(property.write.is_empty(), "{name}");
            assert_eq!(property.kind, PropertyKind::String, "{name}");
            assert_eq!(
                property.read,
                [ReadRef {
                    source: "dashboard".to_owned(),
                    pointer: "/dashboard/metadata/latestPublishedVersion".to_owned()
                }]
            );
        } else {
            assert!(!property.write.is_empty(), "{name}");
        }
    }
}

#[test]
fn observes_the_document_metadata_and_latest_published_version_with_the_spec_types() {
    let expected = [
        ("name", json!("Player Overview")),
        ("description", json!("Experience analytics")),
        ("isPinned", json!(true)),
        ("document", document()),
        ("latestPublishedVersion", json!("7")),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), Observed::Known(value)))
    .collect::<Vec<_>>();
    assert_eq!(observed(snapshot()), expected);
}

#[test]
fn missing_fields_remain_unknown_and_do_not_acquire_spec_defaults() {
    let mut sources = Sources::new();
    sources.insert(
        "dashboard",
        json!({"dashboard": {"metadata": {}, "version": {}}}),
    );
    let mut warnings = Warnings::new();
    let values = observe(
        &dashboard(),
        &sources,
        "dashboards.playerOverview",
        &mut warnings,
    );
    assert_eq!(values.len(), 5);
    assert!(values.iter().all(|(_, value)| *value == Observed::Unknown));
    assert!(!warnings.is_empty());
}

#[test]
fn each_metadata_property_uses_only_the_patch_and_a_fresh_etag() {
    let definition = dashboard();
    let values = [fresh(Ok(json!("head-before-metadata")))];
    let context = ParamContext {
        fresh: &values,
        ..context()
    };
    for (name, value) in [
        ("name", json!("Revenue Overview")),
        ("description", json!("")),
        ("isPinned", json!(false)),
    ] {
        let (calls, left) =
            plan_update(&definition, &[(name.to_owned(), value.clone())], &context).unwrap();
        assert!(left.is_empty());
        assert_eq!(calls.len(), 1);
        let call = &calls[0];
        assert_eq!(call.target, "metadata");
        assert_eq!(call.op, format!("PATCH {PREFIX}/{{dashboardId}}/metadata"));
        assert_eq!(
            call.params,
            json!({"universeId": "123456789", "dashboardId": "dashboard-123"})
                .as_object()
                .unwrap()
                .clone()
        );
        assert_eq!(
            call.body,
            WriteBody::Json(json!({
                "expectedHeadEtag": "head-before-metadata", "patch": {(name): value}
            }))
        );
        assert_eq!(call.properties, [name]);
        assert!(call.id_pointer.is_none() && call.then.is_none());
        assert!(!call.costs_robux);
        assert!(missing_required(call, &Spec::embedded().unwrap()).is_empty());
    }
}

#[test]
fn a_document_change_publishes_the_entire_document_with_a_fresh_etag() {
    let definition = dashboard();
    let values = [fresh(Ok(json!("head-before-publish")))];
    let mut changed = document();
    changed["config"]["page"]["untabbed"]["metadata"]["titleKey"] = json!("Analytics.NewTitle");
    let (calls, left) = plan_update(
        &definition,
        &[("document".to_owned(), changed.clone())],
        &ParamContext {
            fresh: &values,
            ..context()
        },
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "publish");
    assert_eq!(call.op, format!("POST {PREFIX}/{{dashboardId}}/publish"));
    assert_eq!(
        call.params,
        json!({"universeId": "123456789", "dashboardId": "dashboard-123"})
            .as_object()
            .unwrap()
            .clone()
    );
    assert_eq!(
        call.body,
        WriteBody::Json(json!({
            "expectedHeadEtag": "head-before-publish", "document": changed
        }))
    );
    assert_eq!(call.properties, ["document"]);
    assert!(call.then.is_none() && call.id_pointer.is_none());
    assert!(!call.costs_robux);
    assert!(missing_required(call, &Spec::embedded().unwrap()).is_empty());
}

#[test]
fn combined_changes_run_metadata_before_publish_and_require_a_read_for_each() {
    let definition = dashboard();
    // Desired property order must not decide call order.
    let desired = vec![
        ("document".to_owned(), document()),
        ("name".to_owned(), json!("New name")),
    ];
    let (targets, left) = update_targets(&definition, &desired).unwrap();
    assert!(left.is_empty());
    assert_eq!(targets, ["metadata", "publish"]);
    let required_read = ReadRef {
        source: "dashboard".to_owned(),
        pointer: ETAG_POINTER.to_owned(),
    };
    for target in ["metadata", "publish", "remove"] {
        assert_eq!(
            fresh_reads(&definition, target),
            std::slice::from_ref(&required_read)
        );
    }
    assert!(fresh_reads(&definition, "create").is_empty());
    // Simulate the executor supplying the read made immediately before each target, per docs/13.
    for (target, etag) in [
        ("metadata", "head-before-metadata"),
        ("publish", "head-after-metadata"),
    ] {
        let values = [fresh(Ok(json!(etag)))];
        let call = plan_update_target(
            &definition,
            &desired,
            target,
            &ParamContext {
                fresh: &values,
                ..context()
            },
        )
        .unwrap();
        let WriteBody::Json(body) = call.body else {
            panic!("expected JSON")
        };
        assert_eq!(body["expectedHeadEtag"], etag);
        assert_ne!(body["expectedHeadEtag"], metadata()["headEtag"]);
    }
}

#[test]
fn updates_and_removal_fail_without_a_usable_fresh_etag() {
    let definition = dashboard();
    let desired = vec![
        ("name".to_owned(), json!("New name")),
        ("document".to_owned(), document()),
    ];
    for fresh_values in [
        vec![],
        vec![fresh(Ok(Value::Null))],
        vec![fresh(Err("dashboard read failed".to_owned()))],
    ] {
        let context = ParamContext {
            fresh: &fresh_values,
            ..context()
        };
        for target in ["metadata", "publish"] {
            let error = plan_update_target(&definition, &desired, target, &context).unwrap_err();
            assert!(
                error.contains("$read.dashboard:/dashboard/metadata/headEtag"),
                "{error}"
            );
        }
        let error = plan_remove(&definition, &context).unwrap_err();
        assert!(
            error.contains("$read.dashboard:/dashboard/metadata/headEtag"),
            "{error}"
        );
    }
}

#[test]
fn create_sends_all_creatable_properties_and_leaves_pinning_for_the_metadata_target() {
    let definition = dashboard();
    let desired = vec![
        ("name".to_owned(), json!("Player Overview")),
        ("description".to_owned(), json!("Experience analytics")),
        ("document".to_owned(), document()),
        ("isPinned".to_owned(), json!(true)),
    ];
    let (call, left) = plan_create(
        &definition,
        &desired,
        &ParamContext {
            id: None,
            ..context()
        },
    )
    .unwrap();
    assert_eq!(left, ["isPinned"]);
    assert_eq!(call.target, "create");
    assert_eq!(call.op, format!("POST {PREFIX}"));
    assert_eq!(
        call.params,
        json!({"universeId": "123456789"})
            .as_object()
            .unwrap()
            .clone()
    );
    assert_eq!(
        call.body,
        WriteBody::Json(json!({
            "name": "Player Overview", "description": "Experience analytics", "document": document()
        }))
    );
    assert_eq!(call.properties, ["name", "description", "document"]);
    assert_eq!(
        call.id_pointer.as_deref(),
        Some("/dashboard/metadata/dashboardId")
    );
    assert_eq!(
        snapshot()
            .pointer(call.id_pointer.as_ref().unwrap())
            .unwrap(),
        "dashboard-123"
    );
    assert!(call.then.is_none() && call.wait.is_none());
    assert!(!call.costs_robux);
    assert!(missing_required(&call, &Spec::embedded().unwrap()).is_empty());
}

#[test]
fn removal_posts_the_current_etag_with_both_ids_in_the_path() {
    let values = [fresh(Ok(json!("head-before-delete")))];
    let call = plan_remove(
        &dashboard(),
        &ParamContext {
            fresh: &values,
            ..context()
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(call.target, "remove");
    assert_eq!(call.op, format!("POST {PREFIX}/{{dashboardId}}/delete"));
    assert_eq!(
        call.params,
        json!({"universeId": "123456789", "dashboardId": "dashboard-123"})
            .as_object()
            .unwrap()
            .clone()
    );
    assert_eq!(
        call.body,
        WriteBody::Json(json!({"expectedHeadEtag": "head-before-delete"}))
    );
    assert!(call.properties.is_empty());
    assert!(call.id_pointer.is_none() && call.then.is_none());
    assert!(!call.costs_robux);
    assert!(missing_required(&call, &Spec::embedded().unwrap()).is_empty());
}

#[test]
fn spec_explains_metadata_concurrency_local_drafts_and_the_limits_of_recovery() {
    let spec = Spec::embedded().unwrap();
    let metadata = spec
        .operation(&format!("PATCH {PREFIX}/{{dashboardId}}/metadata"))
        .unwrap();
    let request = &spec.pointer(&metadata.transports[0].pointer).unwrap()["requestBody"]["content"]
        ["application/json"]["schema"];
    let etag = request["properties"]["expectedHeadEtag"]["description"]
        .as_str()
        .unwrap();
    assert!(etag.contains("Enforced for name/description CAS"));
    assert!(etag.contains("Ignored for pin-only patches"));
    // Prose requires this token even though the schema has no `required` array.
    assert!(request.get("required").is_none());
    let schemas = &spec.document()["components"]["schemas"];
    assert!(
        schemas["CustomDashboardDocument"]["description"]
            .as_str()
            .unwrap()
            .contains("Draft edits remain local client state")
    );
    assert_eq!(
        schemas["CustomDashboardDocument"]["properties"]["schemaVersion"]["type"],
        "integer"
    );
    for field in ["universeId", "latestPublishedVersion"] {
        assert_eq!(
            schemas["DashboardMetadata"]["properties"][field]["type"],
            "string"
        );
    }
    assert!(
        schemas["DashboardCapabilities"]["properties"]["canDelete"]["description"]
            .as_str()
            .unwrap()
            .contains("soft-delete")
    );
    assert!(
        schemas["DashboardMetadata"]["properties"]["latestPublishedDocumentId"]["description"]
            .as_str()
            .unwrap()
            .contains("older document payloads are not exposed for backend restore")
    );
    let create = spec.operation(&format!("POST {PREFIX}")).unwrap();
    let create_schema = &spec.pointer(&create.transports[0].pointer).unwrap()["requestBody"]["content"]
        ["application/json"]["schema"];
    let key = create_schema["properties"]["idempotencyKey"]["description"]
        .as_str()
        .unwrap();
    assert!(key.contains("Reusing a key bound to a deleted dashboard"));
    assert!(key.contains("IDEMPOTENCY_KEY_CONSUMED"));
    assert!(
        !spec
            .operations()
            .any(|operation| operation.id.contains(PREFIX)
                && operation.id.to_lowercase().contains("restore"))
    );
    // No required-create workaround: the pinned create schema itself has no required list.
    assert!(create_schema.get("required").is_none());
}
