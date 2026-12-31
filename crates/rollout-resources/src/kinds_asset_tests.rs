//! Tests for the asset definition: an uploaded image, audio file, model or the like.
//!
//! An asset belongs to its creator, not to an experience, and Roblox has no dependable list of
//! them, so the definition has no `list`, no `label` and no `parent`. The list, label and
//! suggested-label checks of the other kinds' tests do not apply here and are not faked.

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

fn asset() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/asset.yml")).unwrap()
}

fn context() -> ParamContext<'static> {
    ParamContext {
        id: Some("123"),
        experience_id: None,
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

fn form(call: &WriteCall) -> (&[(String, String)], &[FilePart]) {
    match &call.body {
        WriteBody::Multipart { fields, files } => (fields, files),
        other => panic!("expected a multipart body, got {other:?}"),
    }
}

fn document(call: &WriteCall) -> Value {
    let (fields, _) = form(call);
    let requests: Vec<&(String, String)> = fields.iter().filter(|(n, _)| n == "request").collect();
    assert_eq!(requests.len(), 1, "exactly one `request` field");
    serde_json::from_str(&requests[0].1).unwrap()
}

#[test]
fn it_matches_the_pinned_spec() {
    assert_eq!(validate(&asset(), &Spec::embedded().unwrap()), []);
}

#[test]
fn it_is_an_unlisted_kind_with_no_parent() {
    let d = asset();
    assert_eq!(d.kind, "asset");
    assert_eq!(d.section.as_deref(), Some("assets"));
    assert!(d.list.is_none());
    assert!(d.label.is_none());
    assert!(d.parent.is_none());
    assert!(d.create.is_some());
    let reads: Vec<&str> = d.read.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(reads, ["main"]);
    let targets: Vec<&str> = d.update.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(targets, ["restore", "main", "archive"]);
    // Roblox cannot delete an asset, and archiving it would break experiences using it, so
    // removing the line only forgets it.
    assert!(matches!(d.remove, RemoveDef::None), "{:?}", d.remove);
    assert!(plan_remove(&d, &context()).unwrap().is_none());
}

#[test]
fn create_sends_one_document_a_file_and_waits_for_the_operation() {
    let values = desired(&[
        ("type", json!("decal")),
        ("name", json!("Logo")),
        ("description", json!("The logo")),
        ("creator.user", json!("42")),
        ("creator.group", json!("9")),
        ("file", json!("art/logo.png")),
    ]);
    let (call, left) = plan_create(&asset(), &values, &context()).unwrap();
    assert!(left.is_empty());
    assert_eq!(call.target, "create");
    assert_eq!(call.op, "POST apis/assets/v1/assets");
    assert!(call.params.is_empty());
    assert!(call.costs_robux);
    assert_eq!(call.id_pointer.as_deref(), Some("/response/assetId"));
    let wait = call.wait.as_ref().unwrap();
    assert_eq!(wait.op, "GET apis/assets/v1/operations/{operationId}");
    assert_eq!(wait.operation, "/operationId");
    assert_eq!(wait.param, "operationId");
    assert_eq!(wait.done, crate::Done::Flag("/done".to_owned()));
    assert_eq!(wait.failed.as_deref(), Some("/error/message"));
    let (fields, files) = form(&call);
    assert_eq!(fields.len(), 1);
    assert_eq!(
        document(&call),
        json!({
            "assetType": "Decal",
            "displayName": "Logo",
            "description": "The logo",
            "creationContext": {
                "creator": { "userId": "42", "groupId": "9" },
                "expectedPrice": 0
            }
        })
    );
    // The fixed price is a JSON number, so Roblox sees 0 and not "0".
    assert!(document(&call)["creationContext"]["expectedPrice"].is_u64());
    assert_eq!(
        files,
        [FilePart {
            field: "fileContent".to_owned(),
            property: "file".to_owned(),
            path: "art/logo.png".to_owned()
        }]
    );
}

#[test]
fn the_price_is_zero_even_when_nothing_else_is_given() {
    let (call, _) = plan_create(&asset(), &[], &context()).unwrap();
    assert_eq!(
        document(&call),
        json!({ "creationContext": { "expectedPrice": 0 } })
    );
}

#[test]
fn updating_the_name_sends_the_document_and_its_mask() {
    let (calls, left) = plan_update(
        &asset(),
        &desired(&[("name", json!("New name")), ("description", json!("d"))]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "main");
    assert_eq!(call.op, "PATCH apis/assets/v1/assets/{assetId}");
    assert_eq!(call.params.get("assetId"), Some(&json!("123")));
    assert_eq!(
        call.params.get("updateMask"),
        Some(&json!("displayName,description"))
    );
    assert_eq!(
        document(call),
        json!({ "assetId": "123", "displayName": "New name", "description": "d" })
    );
    assert!(call.wait.is_some());
    assert!(!call.costs_robux);
}

#[test]
fn updating_the_file_uploads_a_new_version_and_reads_its_identity() {
    let (calls, left) = plan_update(
        &asset(),
        &desired(&[("file", json!("art/logo.png"))]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "main");
    assert_eq!(
        call.identity_pointer.as_deref(),
        Some("/response/revisionId")
    );
    let wait = call.wait.as_ref().unwrap();
    assert_eq!(wait.op, "GET apis/assets/v1/operations/{operationId}");
    assert_eq!(wait.done, crate::Done::Flag("/done".to_owned()));
    let (_, files) = form(call);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].field, "fileContent");
    assert_eq!(files[0].path, "art/logo.png");
    // The form requires `request`, so a change to the file alone still names the asset, and
    // sends no mask, since no field of the asset changes.
    assert_eq!(document(call), json!({ "assetId": "123" }));
    assert_eq!(call.params.get("updateMask"), None);
}

#[test]
fn the_state_calls_the_archive_and_restore_operations_with_no_body() {
    for (value, target, op) in [
        (
            "archived",
            "archive",
            "POST apis/assets/v1/assets/{assetId}:archive",
        ),
        (
            "active",
            "restore",
            "POST apis/assets/v1/assets/{assetId}:restore",
        ),
    ] {
        let (calls, left) =
            plan_update(&asset(), &desired(&[("state", json!(value))]), &context()).unwrap();
        assert!(left.is_empty());
        assert_eq!(calls.len(), 1, "{value}");
        let call = &calls[0];
        assert_eq!(call.target, target);
        assert_eq!(call.op, op);
        assert_eq!(call.params.get("assetId"), Some(&json!("123")));
        assert_eq!(call.params.len(), 1);
        assert_eq!(call.body, WriteBody::None);
        assert!(call.wait.is_none());
    }
}

#[test]
fn the_calls_chosen_by_state_run_where_their_targets_are_written() {
    let edit = ("name", json!("N"));
    let (calls, _) = plan_update(
        &asset(),
        &desired(&[("state", json!("active")), edit.clone()]),
        &context(),
    )
    .unwrap();
    let order: Vec<&str> = calls.iter().map(|c| c.target.as_str()).collect();
    // An archived asset is restored before it is renamed.
    assert_eq!(order, ["restore", "main"]);
    let (calls, _) = plan_update(
        &asset(),
        &desired(&[("state", json!("archived")), edit]),
        &context(),
    )
    .unwrap();
    let order: Vec<&str> = calls.iter().map(|c| c.target.as_str()).collect();
    // An asset is renamed before it is archived.
    assert_eq!(order, ["main", "archive"]);
}

#[test]
fn observe_reads_every_property_from_one_asset() {
    let mut s = Sources::new();
    s.insert(
        "main",
        json!({
            "path": "assets/123",
            "revisionId": "4",
            "revisionCreateTime": "2026-01-01T00:00:00Z",
            "assetId": "123",
            "displayName": "Logo",
            "description": "The logo",
            "assetType": "Decal",
            "creationContext": {
                "creator": { "userId": "42", "groupId": null, "experienceId": null }
            },
            "moderationResult": { "moderationState": "Approved" },
            "state": "Archived",
            "isPublished": true
        }),
    );
    let mut warnings = Warnings::new();
    let out = observe(&asset(), &s, "assets.logo", &mut warnings);
    assert!(warnings.is_empty());
    assert_eq!(
        out,
        [
            ("type".to_owned(), Observed::Known(json!("decal"))),
            ("name".to_owned(), Observed::Known(json!("Logo"))),
            ("description".to_owned(), Observed::Known(json!("The logo"))),
            ("creator.user".to_owned(), Observed::Known(json!("42"))),
            ("creator.group".to_owned(), Observed::Absent),
            ("creator.experience".to_owned(), Observed::Absent),
            ("file".to_owned(), Observed::Known(json!("4"))),
            ("state".to_owned(), Observed::Known(json!("archived"))),
            ("published".to_owned(), Observed::Known(json!(true))),
            ("moderation".to_owned(), Observed::Known(json!("approved"))),
            (
                "revisionTime".to_owned(),
                Observed::Known(json!("2026-01-01T00:00:00Z"))
            ),
        ]
    );
}

#[test]
fn only_the_fields_the_spec_marks_nullable_may_be_missing() {
    let mut s = Sources::new();
    s.insert(
        "main",
        json!({
            "revisionId": "4", "displayName": "Logo", "assetType": "Model",
            "creationContext": { "creator": { "groupId": "9", "experienceId": null } },
            "moderationResult": { "moderationState": "Reviewing" }, "state": "Active",
            "isPublished": false, "revisionCreateTime": null
        }),
    );
    let mut warnings = Warnings::new();
    let out: std::collections::BTreeMap<_, _> = observe(&asset(), &s, "assets.logo", &mut warnings)
        .into_iter()
        .collect();
    assert_eq!(out["description"], Observed::Known(json!("")));
    assert_eq!(out["creator.user"], Observed::Absent);
    assert_eq!(out["creator.group"], Observed::Known(json!("9")));
    assert!(warnings.is_empty());
}

#[test]
fn every_property_that_is_not_read_only_has_a_write() {
    let d = asset();
    for (name, property) in &d.properties {
        let writable = !property.write.is_empty() || !property.write_when.is_empty();
        if property.read_only {
            assert!(!writable, "{name} is read-only and written");
        } else {
            // Nothing is exempt: the type and the creator are written to `create`.
            assert!(writable, "{name} has no write");
        }
    }
}

#[test]
fn the_type_lists_the_whole_spec_enum_without_unspecified() {
    let d = asset();
    let (_, property) = d.properties.iter().find(|(n, _)| n == "type").unwrap();
    let PropertyKind::Enum { values } = &property.kind else {
        panic!("type is not an enum");
    };
    // The spec does not say which types an upload accepts, so all of them are listed.
    assert_eq!(values.len(), 90);
    assert!(values.iter().all(|v| v.wire != "Unspecified"));
    assert!(
        values
            .iter()
            .any(|v| v.name == "model" && v.wire == "Model")
    );
}
