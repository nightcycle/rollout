//! Tests for the two kinds of the homepage thumbnail API, loaded from their files: the thumbnails
//! an experience has, and the personalization configuration that chooses which of them Roblox
//! shows.
//!
//! No operation reads one thumbnail or one configuration, so both are listed and read from the
//! list's item. A thumbnail is the project's own label with the ID Roblox gave it in state: it is made
//! by an upload of one image (one form part, then a poll that lists the finished operations by ID),
//! replaced by another upload when the image changes, and removed by a delete whose answer says per ID
//! whether it was removed. A configuration is named by the ID Roblox gives (`id: label`), and its
//! thumbnails are replaced by the update call, which keeps its ID and statistics; a create would
//! deactivate the active configuration and its ID is Roblox's to give, so there is none.

use std::collections::BTreeSet;

use rbx_web::lenient::Warnings;
use rbx_web::spec::{AuthSet, ParamLocation, Period, RateLimit, Spec};
use serde_json::{Value, json};

use super::*;

const LIST_THUMBNAILS: &str =
    "GET apis/thumbnail-personalization-api/v1/universes/{universeId}/thumbnails";
const LIST_CONFIGS: &str =
    "GET apis/thumbnail-personalization-api/v1/universes/{universeId}/personalization";
const UPDATE_CONFIG: &str =
    "POST apis/thumbnail-personalization-api/v1/universes/{universeId}/personalization/update";

fn thumbnail() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/homepage-thumbnail.yml")).unwrap()
}

fn personalization() -> Definition {
    Definition::from_yaml_str(include_str!(
        "../../../resources/homepage-personalization.yml"
    ))
    .unwrap()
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

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn names(definition: &Definition) -> Vec<&str> {
    definition
        .properties
        .iter()
        .map(|(name, _)| name.as_str())
        .collect()
}

fn keys(value: &Value) -> BTreeSet<String> {
    value.as_object().unwrap().keys().cloned().collect()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

fn operation_document<'a>(spec: &'a Spec, id: &str) -> &'a Value {
    let operation = spec.operation(id).unwrap();
    assert_eq!(operation.id, id);
    assert_eq!(operation.transports.len(), 1);
    spec.pointer(&operation.transports[0].pointer).unwrap()
}

/// The schema of the elements of the array at `field` in an operation's 200 response.
fn response_element<'a>(spec: &'a Spec, id: &str, field: &str) -> &'a Value {
    let raw = operation_document(spec, id);
    let response = spec.resolve(&raw["responses"]["200"]["content"]["application/json"]["schema"]);
    let array = spec.resolve(&response["properties"][field]);
    assert_eq!(array["type"], "array");
    spec.resolve(&array["items"])
}

/// The values of the enum a property of `schema` refers to through `allOf`.
fn enum_of(spec: &Spec, schema: &Value, field: &str) -> Vec<String> {
    let property = spec.resolve(&schema["properties"][field]);
    let target = spec.resolve(&property["allOf"][0]);
    target["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap().to_owned())
        .collect()
}

fn wires(definition: &Definition, property: &str) -> Vec<String> {
    let PropertyKind::Enum { values } = &definition.property(property).unwrap().kind else {
        panic!("{property} is not an enum");
    };
    values.iter().map(|value| value.wire.clone()).collect()
}

/// A homepage thumbnail as the list gives it: every field of the spec's `HomepageThumbnail`.
fn thumbnail_item(id: &str, asset: u64, moderation: &str, status: &str, config: &str) -> Value {
    json!({
        "homepageThumbnailId": id,
        "assetId": asset,
        "moderationStatus": moderation,
        "personalizedConfigStatus": config,
        "homepageThumbnailStatus": status,
    })
}

/// A personalization configuration as the list gives it: every field of the spec's
/// `ThumbnailPersonalizedConfig`, each thumbnail with every field of `PersonalizedThumbnail`.
fn config_item(id: &str, status: &str, thumbnails: &[&str]) -> Value {
    let shown: Vec<Value> = thumbnails
        .iter()
        .enumerate()
        .map(|(index, thumbnail)| {
            json!({
                "homepageThumbnailId": thumbnail,
                "assetId": 9_000_000_000u64 + index as u64,
                "personalizedThumbnailStatus": "Active",
                "homepageThumbnailStatus": "Active",
            })
        })
        .collect();
    json!({
        "id": id,
        "personalizedConfigStatus": status,
        "createdUtc": "2026-11-20T08:30:00Z",
        "thumbnails": shown,
        "lastServedUtc": "2026-11-21T09:00:00Z",
    })
}

fn read_item(definition: &Definition, item: Value) -> (Vec<(String, Observed)>, Warnings) {
    let mut sources = Sources::new();
    sources.insert("item", item);
    let mut warnings = Warnings::new();
    let out = observe(definition, &sources, "label", &mut warnings);
    (out, warnings)
}

fn known(definition: &Definition, item: Value) -> Vec<(String, Value)> {
    let (out, warnings) = read_item(definition, item);
    assert!(warnings.is_empty(), "{warnings:?}");
    out.into_iter()
        .map(|(name, observed)| match observed {
            Observed::Known(value) => (name, value),
            other => panic!("{name} was {other:?}"),
        })
        .collect()
}

fn json_body(call: &WriteCall) -> &Value {
    match &call.body {
        WriteBody::Json(value) => value,
        other => panic!("expected a JSON body, got {other:?}"),
    }
}

// ------------------------------------------------------------------ the spec

#[test]
fn both_match_the_pinned_spec_including_required_fields() {
    let spec = Spec::embedded().unwrap();
    assert_eq!(validate(&thumbnail(), &spec), []);
    assert_eq!(validate(&personalization(), &spec), []);
}

#[test]
fn they_are_built_in_in_this_order_and_are_these_files() {
    let all = builtin().unwrap();
    let at = |kind: &str| all.iter().position(|d| d.kind == kind).unwrap();
    assert!(at("homepageThumbnail") > at("adCampaign"));
    assert!(at("homepagePersonalization") > at("homepageThumbnail"));
    assert_eq!(all[at("homepageThumbnail")], thumbnail());
    assert_eq!(all[at("homepagePersonalization")], personalization());
    assert_eq!(
        builtin_definition("homepageThumbnail").unwrap().unwrap(),
        thumbnail()
    );
    assert_eq!(
        builtin_definition("homepagePersonalization")
            .unwrap()
            .unwrap(),
        personalization()
    );
}

#[test]
fn every_operation_accepts_a_key_or_a_cookie_and_none_is_cookie_only() {
    let spec = Spec::embedded().unwrap();
    for (id, scope, rate) in [
        (LIST_THUMBNAILS, "universe.thumbnail:read", 100),
        (LIST_CONFIGS, "universe.thumbnail:read", 100),
        (UPDATE_CONFIG, "universe.thumbnail:write", 50),
    ] {
        let operation = spec.operation(id).unwrap();
        assert_eq!(operation.stability.as_deref(), Some("EXPERIMENTAL"), "{id}");
        assert_eq!(operation.transports.len(), 1, "{id}");
        let transport = &operation.transports[0];
        assert_eq!(transport.base_url, "https://apis.roblox.com", "{id}");
        assert_eq!(
            transport.auth,
            AuthSet {
                api_key: true,
                cookie: true,
                oauth2: false,
            },
            "{id}"
        );
        assert_eq!(transport.scopes, [scope], "{id}");
        assert_eq!(
            transport.rate_limit,
            Some(RateLimit {
                max: rate,
                period: Period::Minute,
            }),
            "{id}"
        );
        // The key comes second in the document's list, and the scope is one Roblox gives only to
        // first-party OAuth apps: only a live call can say whether a key can have it.
        let raw = operation_document(&spec, id);
        assert_eq!(
            raw["security"],
            json!([{"roblox-legacy-cookie": []}, {"roblox-api-key": []}]),
            "{id}"
        );
        assert_eq!(
            raw["x-roblox-scopes"][0]["firstPartyOAuthOnly"], true,
            "{id}"
        );
    }
}

// ------------------------------------------------------------------ the thumbnails

#[test]
fn the_thumbnail_list_takes_the_cursor_under_the_name_the_definition_sends() {
    let spec = Spec::embedded().unwrap();
    let operation = spec.operation(LIST_THUMBNAILS).unwrap();
    let transport = &operation.transports[0];
    let parameters: Vec<(&str, ParamLocation, bool)> = transport
        .parameters
        .iter()
        .map(|parameter| {
            (
                parameter.name.as_str(),
                parameter.location,
                parameter.required,
            )
        })
        .collect();
    assert_eq!(
        parameters,
        [
            ("universeId", ParamLocation::Path, true),
            ("limit", ParamLocation::Query, false),
            ("nextCursor", ParamLocation::Query, false),
        ]
    );
    // The list sends no `limit`: the document gives it no range, so a page is whatever size
    // Roblox chooses and the cursor does the rest.
    assert!(
        thumbnail()
            .list
            .unwrap()
            .params
            .iter()
            .all(|(name, _)| name != "limit")
    );
    let raw = operation_document(&spec, LIST_THUMBNAILS);
    let response = spec.resolve(&raw["responses"]["200"]["content"]["application/json"]["schema"]);
    assert_eq!(response["required"], json!(["homepageThumbnails"]));
    assert_eq!(response["properties"]["nextCursor"]["type"], "string");
    assert_eq!(response["properties"]["nextCursor"]["nullable"], true);
}

#[test]
fn the_definition_reads_every_field_of_a_listed_thumbnail() {
    let spec = Spec::embedded().unwrap();
    let element = response_element(&spec, LIST_THUMBNAILS, "homepageThumbnails");
    let fields: BTreeSet<String> = element["properties"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(
        fields,
        set(&[
            "homepageThumbnailId",
            "assetId",
            "moderationStatus",
            "personalizedConfigStatus",
            "homepageThumbnailStatus",
        ])
    );
    // The document requires all five, so a listed thumbnail always has them.
    let required: BTreeSet<String> = element["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(required, fields);
    // The fake items of these tests are made of exactly these fields.
    assert_eq!(
        keys(&thumbnail_item("a", 1, "Approved", "Active", "Active")),
        fields
    );

    let d = thumbnail();
    let mut read: BTreeSet<String> = d
        .properties
        .iter()
        .flat_map(|(_, property)| property.read.iter())
        .map(|reference| {
            assert_eq!(reference.source, "item");
            reference.pointer.trim_start_matches('/').to_owned()
        })
        .collect();
    read.insert(
        d.list
            .as_ref()
            .unwrap()
            .id
            .as_pointer()
            .unwrap()
            .trim_start_matches('/')
            .to_owned(),
    );
    assert_eq!(read, fields, "no field of a thumbnail is left out");
}

#[test]
fn the_enum_values_are_the_spelling_the_spec_gives_and_nothing_else() {
    let spec = Spec::embedded().unwrap();
    let element = response_element(&spec, LIST_THUMBNAILS, "homepageThumbnails");
    let d = thumbnail();
    for (property, field) in [
        ("moderation", "moderationStatus"),
        ("status", "homepageThumbnailStatus"),
        ("personalizationStatus", "personalizedConfigStatus"),
    ] {
        assert_eq!(
            wires(&d, property),
            enum_of(&spec, element, field),
            "{property}"
        );
        let PropertyKind::Enum { values } = &d.property(property).unwrap().kind else {
            panic!("{property} is not an enum");
        };
        // Each name is the wire value with its first letter lowered, and none is read-only.
        for value in values {
            let mut chars = value.wire.chars();
            let first = chars.next().unwrap().to_lowercase().to_string();
            assert_eq!(value.name, format!("{first}{}", chars.as_str()));
            assert!(!value.read_only);
            assert!(value.number.is_none());
        }
    }
}

const UPLOAD: &str =
    "POST apis/thumbnail-personalization-api/v1/universes/{universeId}/thumbnails/uploads";
const POLL: &str =
    "GET apis/thumbnail-personalization-api/v1/universes/{universeId}/thumbnails/uploads/status";
const DELETE: &str =
    "DELETE apis/thumbnail-personalization-api/v1/universes/{universeId}/thumbnails";

fn no_id_context<'a>() -> ParamContext<'a> {
    ParamContext {
        id: None,
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    }
}

#[test]
fn a_thumbnail_is_the_projects_own_label_and_is_listed_by_the_cursor_the_spec_names() {
    let d = thumbnail();
    assert_eq!(d.kind, "homepageThumbnail");
    assert_eq!(d.section.as_deref(), Some("homepageThumbnails"));
    assert_eq!(d.parent.as_deref(), Some("experience"));
    assert!(!d.singleton);
    // Roblox gives the ID when an upload finishes, so the label is the project's, state holds the ID,
    // and the reference needs no example label (a label is any name).
    assert!(!d.id_is_label());
    assert!(!d.id_is_pieces());
    assert!(d.example_label.is_none());
    // Import names one after an asset ID, which is a number, so it is named after the kind.
    let rule = d.label.as_ref().unwrap();
    assert!(rule.fixed.is_empty());
    assert_eq!(
        rule.from,
        Some(ReadRef {
            source: "item".to_owned(),
            pointer: "/assetId".to_owned(),
        })
    );
    assert!(d.context.is_empty());
    assert!(d.order.is_none());

    // No operation reads one thumbnail: every property reads from the list's item.
    assert!(d.read.is_empty());
    assert!(reads_item(&d, None));
    assert!(sources_needed(&d, None).is_empty());

    let list = d.list.as_ref().unwrap();
    assert_eq!(list.op, LIST_THUMBNAILS);
    assert_eq!(
        list.params,
        [("universeId".to_owned(), ParamValue::ExperienceId)]
    );
    assert!(!list.anonymous);
    assert_eq!(list.items, "/homepageThumbnails");
    assert_eq!(list.id, "/homepageThumbnailId");
    assert_eq!(
        list.page,
        Some(PageDef {
            param: "nextCursor".to_owned(),
            next: "/nextCursor".to_owned(),
        })
    );
    assert!(list.filters.is_empty());
    assert!(list.except.is_empty());
    assert_eq!(
        resolve_params(&list.params, &context("ignored")).unwrap(),
        json!({"universeId": "5"}).as_object().unwrap().clone()
    );
    for item in [
        thumbnail_item("a", 1, "Approved", "Active", "Active"),
        json!({"homepageThumbnailId": "b"}),
    ] {
        assert!(list_item_matches(list, &item, &[]).unwrap());
    }
}

#[test]
fn a_thumbnail_has_an_image_that_replaces_it_and_four_properties_roblox_reports() {
    let d = thumbnail();
    assert_eq!(
        names(&d),
        [
            "image",
            "assetId",
            "moderation",
            "status",
            "personalizationStatus"
        ]
    );
    // The image is the one thing a project writes: through the upload, as a form file part, and a
    // change to it is a new thumbnail, since Roblox has no call that changes an image.
    let image = d.property("image").unwrap();
    assert!(matches!(image.kind, PropertyKind::File { .. }));
    assert_eq!(
        image.write,
        [WriteRef {
            target: "create".to_owned(),
            pointer: "/files".to_owned(),
        }]
    );
    assert!(image.recreate);
    assert!(!image.read_only);
    assert_eq!(
        image.read,
        [ReadRef {
            source: "item".to_owned(),
            pointer: "/assetId".to_owned(),
        }]
    );
    assert_eq!(image.grade(), Grade::Identity);
    // An upload, a replacement and a removal ran on the sandbox on 2026-12-03, and the document leaves a
    // good deal open still.
    assert_eq!(image.verified, Verified::Verified);
    assert!(image.doubt.as_deref().is_some_and(|d| {
        d.contains("1920 by 1080 PNG")
            && d.contains("which other image types or sizes")
            && d.contains("failed state")
    }));
    for name in ["assetId", "moderation", "status", "personalizationStatus"] {
        let property = d.property(name).unwrap();
        assert!(property.read_only, "{name}");
        assert!(property.write.is_empty(), "{name}");
        assert!(!property.recreate, "{name}");
        assert_eq!(property.verified, Verified::Documented, "{name}");
        assert!(property.doubt.is_none(), "{name}");
    }
    assert_eq!(d.property("assetId").unwrap().kind, PropertyKind::Integer);
    for (name, field) in [
        ("assetId", "/assetId"),
        ("moderation", "/moderationStatus"),
        ("status", "/homepageThumbnailStatus"),
        ("personalizationStatus", "/personalizedConfigStatus"),
    ] {
        assert_eq!(
            d.property(name).unwrap().read,
            [ReadRef {
                source: "item".to_owned(),
                pointer: field.to_owned(),
            }],
            "{name}"
        );
    }
}

#[test]
fn an_upload_is_one_create_with_a_wait_that_reads_the_finished_operation_and_a_delete() {
    let d = thumbnail();
    let create = d.create.as_ref().unwrap();
    assert_eq!(create.op, UPLOAD);
    assert_eq!(create.body, BodyKind::Multipart);
    assert_eq!(
        create.params,
        [("universeId".to_owned(), ParamValue::ExperienceId)]
    );
    // The upload answers with a map from the file's name to its operation: the operation is the
    // map's only member, and the poll lists the finished operations by ID.
    let wait = create.wait.as_ref().unwrap();
    assert_eq!(wait.op, POLL);
    assert_eq!(wait.operation, "/fileToOperationIdDict/$only");
    assert_eq!(wait.param, "operationIds");
    assert_eq!(
        wait.done,
        Done::Member("/uploadThumbnailStatusDict".to_owned())
    );
    assert!(wait.failed.is_none());
    // The ID is read from the operation's member, not from the top of the poll's answer.
    assert_eq!(create.id.as_deref(), Some("/homepageThumbnailId"));
    assert!(create.replace_after_listed);
    assert!(create.then.is_none() && create.failed.is_none());
    assert!(d.update.is_empty());

    let RemoveDef::Call(remove) = &d.remove else {
        panic!("expected a remove call");
    };
    assert_eq!(remove.op, DELETE);
    assert_eq!(remove.body, BodyKind::None);
    assert_eq!(remove.confirmed_by.as_deref(), Some("/$id"));
    assert!(remove.caution.as_deref().is_some_and(|c| {
        c.contains("active personalization configuration") && c.contains("recovered")
    }));
    // A 404 is a thumbnail that is gone, as for any removal.
    assert!(remove.not_found_is_not_gone.is_none());
}

#[test]
fn the_create_sends_the_file_as_one_form_part_named_files_and_nothing_else() {
    let d = thumbnail();
    let (call, left) = plan_create(
        &d,
        &desired(&[("image", json!("art/hero.png"))]),
        &no_id_context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(call.op, UPLOAD);
    assert_eq!(
        call.params,
        json!({"universeId": "5"}).as_object().unwrap().clone()
    );
    let WriteBody::Multipart { fields, files } = &call.body else {
        panic!("expected a form, got {:?}", call.body);
    };
    // The spec's field is `files`, in lower case, and it is the form's only part.
    assert!(fields.is_empty());
    assert_eq!(
        files,
        &[FilePart {
            field: "files".to_owned(),
            property: "image".to_owned(),
            path: "art/hero.png".to_owned(),
        }]
    );
    // The wait is carried with the universe resolved, and the operation's parameter left to the poll.
    let wait = call.wait.as_ref().unwrap();
    assert_eq!(wait.op, POLL);
    assert_eq!(
        wait.params,
        json!({"universeId": "5"}).as_object().unwrap().clone()
    );
    assert_eq!(wait.param, "operationIds");
    assert_eq!(call.id_pointer.as_deref(), Some("/homepageThumbnailId"));

    // The image is what Roblox requires, and it is the project's to give.
    let (without, _) = plan_create(&d, &[], &no_id_context()).unwrap();
    assert_eq!(
        missing_required(&without, &Spec::embedded().unwrap())
            .iter()
            .map(|m| m.pointer.as_str())
            .collect::<Vec<_>>(),
        ["/files"]
    );
}

#[test]
fn the_delete_names_the_item_in_the_query_and_has_no_body() {
    let d = thumbnail();
    let call = plan_remove(&d, &context("0f8fad5b-d9cb-469f-a165-70867728950e"))
        .unwrap()
        .unwrap();
    assert_eq!(call.op, DELETE);
    assert_eq!(
        call.params,
        json!({"universeId": "5", "homepageThumbnailIds": "0f8fad5b-d9cb-469f-a165-70867728950e"})
            .as_object()
            .unwrap()
            .clone()
    );
    assert_eq!(call.body, WriteBody::None);
    // The spec takes the IDs as a list in the query, and requires them.
    let spec = Spec::embedded().unwrap();
    let delete = spec.operation(DELETE).unwrap();
    assert!(
        delete.transports[0]
            .parameters
            .iter()
            .any(|p| p.name == "homepageThumbnailIds" && p.required)
    );
    // The answer is a map from each ID to whether it was removed.
    let raw = operation_document(&spec, DELETE);
    let answer = spec.resolve(&raw["responses"]["200"]["content"]["application/json"]["schema"]);
    assert_eq!(answer["type"], "object");
    assert_eq!(answer["additionalProperties"]["type"], "boolean");
}

#[test]
fn observe_reads_every_property_of_a_listed_thumbnail() {
    let d = thumbnail();
    assert_eq!(
        known(
            &d,
            thumbnail_item(
                "0f8fad5b-d9cb-469f-a165-70867728950e",
                12_345_678_901,
                "Approved",
                "Active",
                "Inactive"
            )
        ),
        [
            // A file's identity is text, whatever the field holds.
            ("image".to_owned(), json!("12345678901")),
            ("assetId".to_owned(), json!(12_345_678_901u64)),
            ("moderation".to_owned(), json!("approved")),
            ("status".to_owned(), json!("active")),
            ("personalizationStatus".to_owned(), json!("inactive")),
        ]
    );
    assert_eq!(
        known(&d, thumbnail_item("b", 7, "Rejected", "Spammy", "Active")),
        [
            ("image".to_owned(), json!("7")),
            ("assetId".to_owned(), json!(7)),
            ("moderation".to_owned(), json!("rejected")),
            ("status".to_owned(), json!("spammy")),
            ("personalizationStatus".to_owned(), json!("active")),
        ]
    );
    for (wire, name) in [
        ("Reviewing", "reviewing"),
        ("Rejected", "rejected"),
        ("Approved", "approved"),
        ("Unspecified", "unspecified"),
    ] {
        let read = known(&d, thumbnail_item("c", 1, wire, "Active", "Active"));
        assert_eq!(read[2], ("moderation".to_owned(), json!(name)));
    }
}

#[test]
fn a_missing_or_mistyped_field_makes_only_that_thumbnail_property_unknown() {
    let d = thumbnail();
    let good = thumbnail_item("a", 12, "Approved", "Active", "Inactive");
    // The asset ID feeds two properties, the image's identity and `assetId`. The identity of a file is
    // text, so the image still reads where the asset ID is text.
    for (field, properties) in [
        ("assetId", &["image", "assetId"][..]),
        ("moderationStatus", &["moderation"][..]),
        ("homepageThumbnailStatus", &["status"][..]),
        ("personalizedConfigStatus", &["personalizationStatus"][..]),
    ] {
        for how in ["missing", "object", "text"] {
            let mut row = good.clone();
            match how {
                "missing" => {
                    row.as_object_mut().unwrap().remove(field);
                }
                "object" => row[field] = json!({"unexpected": true}),
                // An integer that is text, and an enum that is a value Roblox does not list.
                _ => {
                    row[field] = if field == "assetId" {
                        json!("not a number")
                    } else {
                        json!("Quarantined")
                    }
                }
            }
            let (out, warnings) = read_item(&d, row);
            assert_eq!(out.len(), 5);
            for (name, observed) in out {
                if name == "image" && field == "assetId" && how == "text" {
                    assert_eq!(
                        observed,
                        Observed::Known(json!("not a number")),
                        "{field} {how}"
                    );
                } else if properties.contains(&name.as_str()) {
                    assert_eq!(observed, Observed::Unknown, "{field} {how}");
                } else {
                    assert!(
                        matches!(observed, Observed::Known(_)),
                        "{name}: {field} {how}"
                    );
                }
            }
            assert!(!warnings.is_empty(), "{field} {how}");
            assert!(
                warnings
                    .iter()
                    .all(|warning| warning.pointer == format!("/{field}")),
                "{field} {how}: {warnings:?}"
            );
        }
    }
}

// ------------------------------------------------------------------ the configurations

#[test]
fn a_configuration_is_named_by_its_id_and_only_the_active_one_is_listed() {
    let d = personalization();
    assert_eq!(d.kind, "homepagePersonalization");
    assert_eq!(d.section.as_deref(), Some("homepagePersonalizations"));
    assert_eq!(d.parent.as_deref(), Some("experience"));
    assert!(!d.singleton);
    // A configuration has no name, so its ID is its label.
    assert!(d.id_is_label());
    assert!(d.label.is_none());
    assert_eq!(
        d.example_label.as_deref(),
        Some("7c9e6679-7425-40de-944b-e07fc1f90ae7")
    );
    assert!(d.context.is_empty());
    assert!(d.order.is_none());
    assert!(d.read.is_empty());
    assert!(reads_item(&d, None));
    assert!(sources_needed(&d, None).is_empty());

    let list = d.list.as_ref().unwrap();
    assert_eq!(list.op, LIST_CONFIGS);
    // The document requires `status`, and one call asks for one status.
    assert_eq!(
        list.params,
        [
            ("universeId".to_owned(), ParamValue::ExperienceId),
            ("status".to_owned(), ParamValue::Literal(json!("Active"))),
        ]
    );
    assert_eq!(
        resolve_params(&list.params, &context("ignored")).unwrap(),
        json!({"universeId": "5", "status": "Active"})
            .as_object()
            .unwrap()
            .clone()
    );
    assert!(!list.anonymous);
    assert_eq!(list.items, "/personalizedConfigs");
    assert_eq!(list.id, "/id");
    assert_eq!(
        list.page,
        Some(PageDef {
            param: "cursor".to_owned(),
            next: "/nextCursor".to_owned(),
        })
    );
    assert!(list.filters.is_empty());
    assert!(list.except.is_empty());

    let spec = Spec::embedded().unwrap();
    let operation = spec.operation(LIST_CONFIGS).unwrap();
    let parameters: Vec<(&str, ParamLocation, bool)> = operation.transports[0]
        .parameters
        .iter()
        .map(|p| (p.name.as_str(), p.location, p.required))
        .collect();
    assert_eq!(
        parameters,
        [
            ("universeId", ParamLocation::Path, true),
            ("status", ParamLocation::Query, true),
            ("limit", ParamLocation::Query, false),
            ("cursor", ParamLocation::Query, false),
        ]
    );
    let raw = operation_document(&spec, LIST_CONFIGS);
    let status = spec.resolve(&raw["parameters"][1]);
    assert_eq!(status["name"], "status");
    let status = spec.resolve(&status["schema"]["allOf"][0]);
    assert_eq!(status["enum"], json!(["Active", "Inactive"]));
}

#[test]
fn the_definition_reads_what_a_configuration_shows_and_leaves_out_what_is_not_a_setting() {
    let spec = Spec::embedded().unwrap();
    let element = response_element(&spec, LIST_CONFIGS, "personalizedConfigs");
    let fields: BTreeSet<String> = element["properties"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(
        fields,
        set(&[
            "id",
            "personalizedConfigStatus",
            "createdUtc",
            "thumbnails",
            "lastServedUtc",
        ])
    );
    // The document makes `lastServedUtc` optional ("when available"), and which responses leave it
    // out is known only from a live one, so it is not read.
    let required: BTreeSet<String> = element["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        required,
        set(&["id", "personalizedConfigStatus", "createdUtc", "thumbnails"])
    );
    assert_eq!(
        keys(&config_item("c", "Active", &["a"])),
        fields,
        "the fake items are made of exactly these fields"
    );
    let shown = spec.resolve(&element["properties"]["thumbnails"]["items"]);
    let shown_fields: BTreeSet<String> = shown["properties"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(
        shown_fields,
        set(&[
            "homepageThumbnailId",
            "assetId",
            "personalizedThumbnailStatus",
            "homepageThumbnailStatus",
        ])
    );
    assert_eq!(
        keys(&config_item("c", "Active", &["a"])["thumbnails"][0]),
        shown_fields
    );

    let d = personalization();
    let read: BTreeSet<String> = d
        .properties
        .iter()
        .flat_map(|(_, property)| property.read.iter())
        .map(|reference| reference.pointer.trim_start_matches('/').to_owned())
        .chain([d
            .list
            .as_ref()
            .unwrap()
            .id
            .as_pointer()
            .unwrap()
            .trim_start_matches('/')
            .to_owned()])
        .collect();
    let mut left_out = fields.clone();
    left_out.retain(|field| !read.contains(field));
    assert_eq!(left_out, set(&["lastServedUtc"]));
    // Of each thumbnail only the ID is read, and the ID is all an update takes.
    assert_eq!(
        d.property("thumbnails").unwrap().each.as_deref(),
        Some("/homepageThumbnailId")
    );
    // The statuses are the spec's.
    assert_eq!(
        wires(&d, "status"),
        enum_of(&spec, element, "personalizedConfigStatus")
    );
}

#[test]
fn a_configuration_has_a_status_its_thumbnails_and_when_it_was_made() {
    let d = personalization();
    assert_eq!(names(&d), ["status", "thumbnails", "created"]);
    let status = d.property("status").unwrap();
    assert!(status.read_only && status.write.is_empty());
    assert_eq!(
        status.read,
        [ReadRef {
            source: "item".to_owned(),
            pointer: "/personalizedConfigStatus".to_owned(),
        }]
    );
    let created = d.property("created").unwrap();
    assert_eq!(created.kind, PropertyKind::Time);
    assert!(created.read_only && created.write.is_empty());
    assert_eq!(
        created.read,
        [ReadRef {
            source: "item".to_owned(),
            pointer: "/createdUtc".to_owned(),
        }]
    );
    let thumbnails = d.property("thumbnails").unwrap();
    assert_eq!(thumbnails.kind, PropertyKind::Json);
    assert!(!thumbnails.read_only);
    assert_eq!(
        thumbnails.read,
        [ReadRef {
            source: "item".to_owned(),
            pointer: "/thumbnails".to_owned(),
        }]
    );
    assert_eq!(
        thumbnails.write,
        [WriteRef {
            target: "main".to_owned(),
            pointer: "/homepageThumbnailIds".to_owned(),
        }]
    );
    // An empty list is a value, and the reference shows a list for the example.
    assert_eq!(thumbnails.default, Some(json!([])));
    assert!(!thumbnails.add_only);
    assert!(thumbnails.write_when.is_empty());
    assert!(thumbnails.sent_with.is_empty());
    assert!(thumbnails.caution.is_none());
    assert_eq!(
        thumbnails.doubt.as_deref(),
        Some(
            "Roblox's document says the update replaces the thumbnails of an active configuration, that up to five are supported, and lists a 404 for it without a reason, and it gives each thumbnail of a configuration a status of its own, Active or Inactive; it does not say whether the thumbnails must be approved, whether an empty list is accepted, whether their order is kept, or whether a thumbnail the update takes out stays listed as Inactive."
        )
    );
    for (name, property) in &d.properties {
        assert_eq!(property.verified, Verified::Documented, "{name}");
        assert!(!property.omitted_when_unset, "{name}");
        assert!(property.omitted_at.is_none(), "{name}");
        assert!(!property.undocumented, "{name}");
        // Every property that is not read-only has a write: none needs an exemption.
        assert!(property.read_only || !property.write.is_empty(), "{name}");
    }
    assert!(written_together(&d, "thumbnails").is_empty());
}

#[test]
fn observe_reads_a_configuration_with_its_thumbnail_ids_in_the_order_roblox_lists_them() {
    let d = personalization();
    assert_eq!(
        known(
            &d,
            config_item("7c9e6679", "Active", &["t-3", "t-1", "t-2"])
        ),
        [
            ("status".to_owned(), json!("active")),
            ("thumbnails".to_owned(), json!(["t-3", "t-1", "t-2"])),
            ("created".to_owned(), json!("2026-11-20T08:30:00Z")),
        ]
    );
    // Five is the most Roblox supports, and none is a different case.
    let five = ["a", "b", "c", "d", "e"];
    assert_eq!(
        known(&d, config_item("c", "Inactive", &five))[..2],
        [
            ("status".to_owned(), json!("inactive")),
            ("thumbnails".to_owned(), json!(five)),
        ]
    );
    // None shown is an empty list, and so is a null.
    for none in [json!([]), Value::Null] {
        let mut item = config_item("c", "Active", &[]);
        item["thumbnails"] = none;
        assert_eq!(
            known(&d, item)[1],
            ("thumbnails".to_owned(), json!([])),
            "a list with nothing in it reads as an empty list"
        );
    }
}

#[test]
fn a_thumbnail_without_an_id_or_a_field_that_is_not_a_list_makes_thumbnails_unknown() {
    let d = personalization();
    let mut missing = config_item("c", "Active", &["a", "b"]);
    missing["thumbnails"][1]
        .as_object_mut()
        .unwrap()
        .remove("homepageThumbnailId");
    let mut null = config_item("c", "Active", &["a", "b"]);
    null["thumbnails"][0]["homepageThumbnailId"] = Value::Null;
    let mut not_a_list = config_item("c", "Active", &["a"]);
    not_a_list["thumbnails"] = json!("a");
    let mut absent = config_item("c", "Active", &["a"]);
    absent.as_object_mut().unwrap().remove("thumbnails");
    for (item, why) in [
        (missing, "no ID in the second thumbnail"),
        (null, "a null ID"),
        (not_a_list, "text where a list should be"),
        (absent, "no thumbnails field"),
    ] {
        let (out, warnings) = read_item(&d, item);
        let thumbnails = out.iter().find(|(name, _)| name == "thumbnails").unwrap();
        assert_eq!(thumbnails.1, Observed::Unknown, "{why}");
        assert_eq!(warnings.len(), 1, "{why}: {warnings:?}");
        // The rest is still read.
        for (name, observed) in &out {
            if name != "thumbnails" {
                assert!(matches!(observed, Observed::Known(_)), "{name}: {why}");
            }
        }
    }
    let mut odd = config_item("c", "Active", &["a"]);
    odd["personalizedConfigStatus"] = json!("Paused");
    let (out, warnings) = read_item(&d, odd);
    assert_eq!(out[0], ("status".to_owned(), Observed::Unknown));
    assert_eq!(warnings.len(), 1);
    assert_eq!(
        warnings.iter().next().unwrap().pointer,
        "/personalizedConfigStatus"
    );
}

#[test]
fn the_update_replaces_the_thumbnails_and_names_the_configuration_as_text() {
    let d = personalization();
    let spec = Spec::embedded().unwrap();
    assert_eq!(
        d.update
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["main"]
    );
    let target = &d.update[0].1;
    assert_eq!(target.op, UPDATE_CONFIG);
    assert_eq!(
        target.params,
        [("universeId".to_owned(), ParamValue::ExperienceId)]
    );
    assert_eq!(target.body, BodyKind::Json);
    assert!(target.mask.is_none());
    assert!(!target.whole && !target.costs_robux && !target.spends_money);
    assert!(target.wait.is_none() && target.then.is_none() && target.failed.is_none());
    // The spec types the configuration's ID as text, so it is sent as text.
    assert_eq!(
        target.fixed,
        [(
            "/id".to_owned(),
            FixedValue {
                value: ParamValue::Id,
                integer: false,
            }
        )]
    );
    let raw = operation_document(&spec, UPDATE_CONFIG);
    let request =
        spec.resolve(&raw["requestBody"]["content"]["application/json"]["schema"]["allOf"][0]);
    let required: BTreeSet<String> = request["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(required, set(&["homepageThumbnailIds", "id"]));
    assert_eq!(request["properties"]["id"]["type"], "string");
    assert_eq!(request["properties"]["id"]["minLength"], 1);
    assert_eq!(
        request["properties"]["homepageThumbnailIds"]["type"],
        "array"
    );
    assert_eq!(
        request["properties"]["homepageThumbnailIds"]["items"]["type"],
        "string"
    );
    // The response is one bare string; nothing in it is read.
    assert_eq!(
        raw["responses"]["200"]["content"]["application/json"]["schema"],
        json!({"type": "string"})
    );
    assert_eq!(request["additionalProperties"], false);
}

#[test]
fn changing_the_thumbnails_sends_the_id_and_the_list_in_one_call() {
    let d = personalization();
    let spec = Spec::embedded().unwrap();
    for (id, thumbnails) in [
        ("7c9e6679-7425-40de-944b-e07fc1f90ae7", json!(["a", "b"])),
        // A label of digits is still text in the body.
        ("123456", json!(["only"])),
        ("cfg", json!(["a", "b", "c", "d", "e"])),
        ("cfg", json!([])),
    ] {
        let (calls, left) = plan_update(
            &d,
            &desired(&[("thumbnails", thumbnails.clone())]),
            &context(id),
        )
        .unwrap();
        assert!(left.is_empty());
        assert_eq!(calls.len(), 1);
        let call = &calls[0];
        assert_eq!(call.target, "main");
        assert_eq!(call.op, UPDATE_CONFIG);
        assert_eq!(
            call.params,
            json!({"universeId": "5"}).as_object().unwrap().clone()
        );
        assert_eq!(
            json_body(call),
            &json!({"id": id, "homepageThumbnailIds": thumbnails})
        );
        assert!(json_body(call)["id"].is_string());
        assert_eq!(call.properties, ["thumbnails"]);
        assert!(!call.costs_robux && !call.spends_money && !call.masked);
        assert!(call.wait.is_none() && call.then.is_none());
        assert!(call.id_pointer.is_none() && call.identity_pointer.is_none());
        assert!(call.idempotency.is_none() && call.failed.is_none());
        assert!(missing_required(call, &spec).is_empty());
    }
}

#[test]
fn a_status_or_a_creation_time_cannot_be_written() {
    let d = personalization();
    for (name, value) in [
        ("status", json!("inactive")),
        ("created", json!("2026-01-01T00:00:00Z")),
    ] {
        let (calls, left) = plan_update(&d, &desired(&[(name, value)]), &context("c")).unwrap();
        assert!(calls.is_empty());
        assert_eq!(left, [name]);
    }
}

#[test]
fn a_configuration_has_no_create_and_no_delete() {
    let d = personalization();
    assert!(d.create.is_none());
    assert!(
        plan_create(&d, &[], &context("c"))
            .unwrap_err()
            .contains("no `create`")
    );
    assert!(matches!(d.remove, RemoveDef::None));
    assert!(plan_remove(&d, &context("c")).unwrap().is_none());

    // The spec's create answers with a bare string, and says it deactivates the active
    // configuration. The ID it returns would have to be the label, which it is not given in advance.
    let spec = Spec::embedded().unwrap();
    let create = operation_document(
        &spec,
        "POST apis/thumbnail-personalization-api/v1/universes/{universeId}/personalization/create",
    );
    // The document's line break is a carriage return and a line feed.
    assert_eq!(
        create["summary"].as_str().unwrap().replace("\r\n", "\n"),
        "Creates a new active thumbnail personalization configuration for a universe.\nThis deactivates the current active configuration, and the new configuration starts its own statistics."
    );
    assert_eq!(
        create["responses"]["200"]["content"]["application/json"]["schema"],
        json!({"type": "string"})
    );
    // No operation of this API deletes a configuration.
    let deleting: Vec<&str> = spec
        .operations()
        .filter(|op| {
            op.path.contains("thumbnail-personalization-api")
                && op.method == rbx_web::spec::Method::Delete
        })
        .map(|op| op.id.as_str())
        .collect();
    assert_eq!(
        deleting,
        ["DELETE apis/thumbnail-personalization-api/v1/universes/{universeId}/thumbnails"]
    );
}
