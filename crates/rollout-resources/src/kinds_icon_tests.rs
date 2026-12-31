//! Tests for the `icon` definition, loaded from its file until it is a built-in kind.

use std::collections::BTreeSet;

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const LIST: &str = "GET gameinternationalization/v1/game-icon/games/{gameId}";
const LANGUAGE: &str = "GET gameinternationalization/v1/source-language/games/{gameId}";
const UPLOAD: &str =
    "POST gameinternationalization/v1/game-icon/games/{gameId}/language-codes/{languageCode}";
const REMOVE: &str =
    "DELETE gameinternationalization/v1/game-icon/games/{gameId}/language-codes/{languageCode}";
const DOWNLOAD: &str = "GET apis/asset-delivery-api/v1/assetId/{assetId}";

fn icon() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/icon.yml")).unwrap()
}

fn context() -> ParamContext<'static> {
    ParamContext {
        id: Some("es"),
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn item(language: &str, image_id: &str) -> Value {
    // GetGameIconResponse types both IDs and the rendered URL as strings.
    json!({
        "languageCode": language,
        "imageId": image_id,
        "imageUrl": format!("https://example.invalid/{language}.png"),
        "state": "Approved"
    })
}

fn sources(item: Value) -> Sources {
    let mut sources = Sources::new();
    sources.insert("item", item);
    sources
}

fn desired_image() -> Vec<(String, Value)> {
    vec![("image".to_owned(), json!("art/icon-es.png"))]
}

#[test]
fn the_definition_matches_the_pinned_spec_including_required_fields() {
    assert_eq!(validate(&icon(), &Spec::embedded().unwrap()), []);
}

#[test]
fn the_shape_identifies_icons_by_language_and_excludes_the_source_language() {
    let definition = icon();
    assert_eq!(definition.kind, "icon");
    assert_eq!(definition.section.as_deref(), Some("icons"));
    assert_eq!(definition.parent.as_deref(), Some("experience"));
    assert!(definition.id_is_label());
    assert_eq!(definition.example_label.as_deref(), Some("es"));
    assert!(!definition.singleton);
    assert!(definition.order.is_none());
    assert_eq!(
        definition.label.as_ref().unwrap().from,
        Some(ReadRef {
            source: "item".to_owned(),
            pointer: "/languageCode".to_owned(),
        })
    );

    let list = definition.list.as_ref().unwrap();
    assert_eq!(list.op, LIST);
    assert_eq!(list.items, "/data");
    assert_eq!(list.id, "/languageCode");
    assert!(list.page.is_none());
    assert!(list.filters.is_empty());
    assert!(!list.anonymous);
    assert_eq!(
        list.except,
        [("/languageCode".to_owned(), json!("$context.language"))]
    );
    let names: Vec<&str> = definition.read.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["language"]);
    let language = definition.source("language").unwrap();
    assert_eq!(language.op, LANGUAGE);
    assert!(!language.optional);
    assert!(!language.anonymous);
    assert!(definition.source_is_shared("language"));
    assert_eq!(
        definition.context,
        [(
            "language".to_owned(),
            ReadRef {
                source: "language".to_owned(),
                pointer: "/languageCode".to_owned(),
            }
        )]
    );
    assert!(listing_uses_context(&definition));
    assert_eq!(context_sources(&definition), ["language"]);
    assert!(reads_item(&definition, None));
    assert!(sources_needed(&definition, None).is_empty());
    for params in [&list.params, &language.params] {
        let resolved = resolve_params(params, &context()).unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved.get("gameId"), Some(&json!("5")));
    }

    let updates: Vec<(&str, &str, BodyKind)> = definition
        .update
        .iter()
        .map(|(name, target)| (name.as_str(), target.op.as_str(), target.body))
        .collect();
    assert_eq!(updates, [("icon", UPLOAD, BodyKind::Multipart)]);
    let create = definition.create.as_ref().unwrap();
    assert_eq!(create.op, UPLOAD);
    assert_eq!(create.body, BodyKind::Multipart);
    assert!(create.id.is_none());
    assert!(create.identity.is_none());
    let RemoveDef::Call(remove) = &definition.remove else {
        panic!("expected a removal call, got {:?}", definition.remove);
    };
    assert_eq!(remove.op, REMOVE);
    assert_eq!(remove.body, BodyKind::None);
}

#[test]
fn the_image_is_the_only_written_property_and_has_both_create_and_update_writes() {
    let definition = icon();
    let names: Vec<&str> = definition
        .properties
        .iter()
        .map(|(n, _)| n.as_str())
        .collect();
    // The moderation state is the other, and is only reported.
    assert_eq!(names, ["image", "moderation"]);
    for (name, property) in &definition.properties {
        assert!(
            property.read_only || !property.write.is_empty(),
            "{name} has no write and is not read-only"
        );
    }
    let image = definition.property("image").unwrap();
    assert!(!image.read_only);
    assert!(!image.omitted_when_unset);
    assert!(!image.undocumented);
    assert!(!image.recreate);
    assert_eq!(image.verified, Verified::Documented);
    assert_eq!(
        image.read,
        [ReadRef {
            source: "item".to_owned(),
            pointer: "/imageId".to_owned(),
        }]
    );
    assert_eq!(
        image.write,
        [
            WriteRef {
                target: "create".to_owned(),
                pointer: "/Files".to_owned(),
            },
            WriteRef {
                target: "icon".to_owned(),
                pointer: "/Files".to_owned(),
            },
        ]
    );
}

#[test]
fn the_list_uses_the_read_source_language_and_keeps_every_other_language() {
    let definition = icon();
    let list = definition.list.as_ref().unwrap();
    let response = json!({"data": [item("en", "100"), item("es", "200"), item("fr", "300")]});
    for (source_language, expected) in [("en", ["es", "fr"]), ("fr", ["en", "es"])] {
        let mut sources = Sources::new();
        sources.insert(
            "language",
            json!({"languageCode": source_language, "name": "Language", "nativeName": "Language"}),
        );
        let mut warnings = Warnings::new();
        let context = resolve_context(&definition, &sources, &mut warnings);
        assert!(warnings.is_empty());
        assert_eq!(
            context,
            [("language".to_owned(), Ok(source_language.to_owned()))]
        );
        let codes: Vec<&str> = response
            .pointer(&list.items)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| list_item_matches(list, item, &context).unwrap())
            .map(|item| {
                item.pointer(list.id.as_pointer().unwrap())
                    .unwrap()
                    .as_str()
                    .unwrap()
            })
            .collect();
        assert_eq!(codes, expected);
    }
}

#[test]
fn a_missing_source_language_cannot_silently_include_the_source_icon() {
    let definition = icon();
    let mut sources = Sources::new();
    sources.insert_failure("language", "source language unavailable");
    let mut warnings = Warnings::new();
    let context = resolve_context(&definition, &sources, &mut warnings);
    let error = list_item_matches(
        definition.list.as_ref().unwrap(),
        &item("en", "100"),
        &context,
    )
    .unwrap_err();
    assert!(error.contains("language"), "{error}");
}

#[test]
fn label_and_observation_use_the_language_and_image_identity_of_the_list_item() {
    let definition = icon();
    let sources = sources(item("es", "200"));
    assert_eq!(suggest_label(&definition, &sources, &BTreeSet::new()), "es");
    let mut warnings = Warnings::new();
    assert_eq!(
        observe(&definition, &sources, "icons.es", &mut warnings),
        [
            ("image".to_owned(), Observed::Known(json!("200"))),
            ("moderation".to_owned(), Observed::Known(json!("approved"))),
        ]
    );
    assert!(warnings.is_empty());
}

#[test]
fn a_missing_or_malformed_image_identity_is_unknown_with_a_warning() {
    for image_id in [None, Some(json!({"renamed": "200"}))] {
        let mut value = item("es", "200");
        value.as_object_mut().unwrap().remove("imageId");
        if let Some(image_id) = image_id {
            value["imageId"] = image_id;
        }
        let mut warnings = Warnings::new();
        assert_eq!(
            observe(&icon(), &sources(value), "icons.es", &mut warnings),
            [
                ("image".to_owned(), Observed::Unknown),
                ("moderation".to_owned(), Observed::Known(json!("approved"))),
            ]
        );
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings.iter().next().unwrap().pointer, "/imageId");
    }
}

#[test]
fn import_tries_asset_delivery_then_the_list_items_rendered_image_url() {
    let definition = icon();
    let PropertyKind::File {
        extension, import, ..
    } = &definition.property("image").unwrap().kind
    else {
        panic!("image must be a file");
    };
    assert_eq!(extension.as_deref(), Some("png"));
    assert_eq!(import.len(), 2);
    let original = &import[0];
    assert_eq!(original.op, DOWNLOAD);
    assert_eq!(original.location.as_deref(), Some("/location"));
    assert!(!original.lossy);
    assert!(!original.anonymous);
    assert!(!original.body);
    assert!(original.url.is_none());
    let identity = json!("200");
    let mut context = context();
    context.value = Some(&identity);
    let params = resolve_params(&original.params, &context).unwrap();
    assert_eq!(params.len(), 1);
    assert_eq!(params.get("assetId"), Some(&json!("200")));

    let rendered = &import[1];
    assert!(rendered.op.is_empty());
    assert!(rendered.params.is_empty());
    assert!(rendered.location.is_none());
    assert!(rendered.lossy);
    assert!(!rendered.body);
    let url = rendered.url.as_ref().unwrap();
    assert_eq!(url.source, "item");
    assert_eq!(url.pointer, "/imageUrl");
    let sources = sources(item("es", "200"));
    assert_eq!(
        sources.get(&url.source).unwrap().pointer(&url.pointer),
        Some(&json!("https://example.invalid/es.png"))
    );
}

fn assert_upload(call: &WriteCall) {
    assert_eq!(call.op, UPLOAD);
    assert_eq!(call.params.len(), 2);
    assert_eq!(call.params.get("gameId"), Some(&json!("5")));
    assert_eq!(call.params.get("languageCode"), Some(&json!("es")));
    assert_eq!(
        call.body,
        WriteBody::Multipart {
            fields: vec![],
            files: vec![FilePart {
                field: "Files".to_owned(),
                property: "image".to_owned(),
                path: "art/icon-es.png".to_owned(),
            }],
        }
    );
    assert_eq!(call.properties, ["image"]);
    assert!(call.id_pointer.is_none());
    assert!(call.identity_pointer.is_none());
    assert!(!call.costs_robux);
    assert_eq!(missing_required(call, &Spec::embedded().unwrap()), []);
}

#[test]
fn create_uploads_for_the_label_without_expecting_an_id_from_the_empty_response() {
    let (call, left) = plan_create(&icon(), &desired_image(), &context()).unwrap();
    assert!(left.is_empty());
    assert_eq!(call.target, "create");
    assert_upload(&call);
}

#[test]
fn update_replaces_the_file_with_the_same_language_specific_upload() {
    let (calls, left) = plan_update(&icon(), &desired_image(), &context()).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target, "icon");
    assert_upload(&calls[0]);
}

#[test]
fn remove_deletes_only_the_labelled_language_without_a_body() {
    let call = plan_remove(&icon(), &context()).unwrap().unwrap();
    assert_eq!(call.target, "remove");
    assert_eq!(call.op, REMOVE);
    assert_eq!(call.params.len(), 2);
    assert_eq!(call.params.get("gameId"), Some(&json!("5")));
    assert_eq!(call.params.get("languageCode"), Some(&json!("es")));
    assert_eq!(call.body, WriteBody::None);
    assert!(call.properties.is_empty());
    assert!(!call.costs_robux);
    assert_eq!(missing_required(&call, &Spec::embedded().unwrap()), []);
}

#[test]
fn the_operations_accept_the_credentials_and_scopes_advertised_by_the_spec() {
    let spec = Spec::embedded().unwrap();
    // The language read's scope is first-party OAuth only in the pin of creator-docs 1527460, and
    // the document no longer lists OAuth 2 for the read.
    for (id, scope, cookie, oauth2) in [
        (LIST, "legacy-universe:manage", true, true),
        (UPLOAD, "legacy-universe:manage", true, true),
        (REMOVE, "legacy-universe:manage", true, true),
        (LANGUAGE, "universe.localization:read", false, false),
        (DOWNLOAD, "legacy-asset:manage", false, true),
    ] {
        let operation = spec.operation(id).unwrap();
        let key = operation
            .transports
            .iter()
            .find(|t| t.auth.api_key)
            .unwrap();
        assert_eq!(key.auth.oauth2, oauth2, "{id}");
        assert_eq!(key.scopes, [scope], "{id}");
        assert_eq!(
            operation.transports.iter().any(|t| t.auth.cookie),
            cookie,
            "{id}"
        );
        assert!(
            !operation.transports.iter().any(|t| t.auth.is_public()),
            "{id}"
        );
    }
}
