//! Tests for the `localizedThumbnail` definition: the experience's thumbnails in its other supported
//! languages. It is read from a list that holds each language's thumbnails in a group, so every
//! language but the source language is listed, each thumbnail keeps its language, and the language
//! is in the path of every call.

use std::collections::BTreeSet;

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const LIST: &str = "GET gameinternationalization/v1/game-thumbnails/games/{gameId}/images";
const LANGUAGE: &str = "GET gameinternationalization/v1/source-language/games/{gameId}";
const UPLOAD: &str = "POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/image";
const ALT: &str = "POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/alt-text";
const REMOVE: &str = "DELETE gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/{imageId}";
const DOWNLOAD: &str = "GET apis/asset-delivery-api/v1/assetId/{assetId}";

fn thumbnails() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/localized-thumbnail.yml")).unwrap()
}

fn context<'a>(id: Option<&'a str>, properties: &'a ContextValues) -> ParamContext<'a> {
    ParamContext {
        id,
        experience_id: Some("5"),
        parent_id: Some("5"),
        value: None,
        context: properties,
        fresh: &[],
    }
}

/// What the list reader makes of one thumbnail of a group: the thumbnail, and its language.
fn row(language: &str, id: &str, alt: &str) -> Value {
    json!({
        "mediaAssetId": id,
        "mediaAssetAltText": alt,
        "state": "Approved",
        "mediaAssetUrl": format!("https://example.invalid/{id}.png"),
        "language": language
    })
}

fn sources(item: Value) -> Sources {
    let mut sources = Sources::new();
    sources.insert("item", item);
    sources
}

fn language(code: &str) -> ContextValues {
    vec![("language".to_owned(), Ok(code.to_owned()))]
}

#[test]
fn the_definition_matches_the_pinned_spec_including_required_fields() {
    assert_eq!(validate(&thumbnails(), &Spec::embedded().unwrap()), []);
}

#[test]
fn it_is_the_built_in_kind_of_that_name() {
    assert_eq!(
        builtin_definition("localizedThumbnail").unwrap().unwrap(),
        thumbnails()
    );
}

#[test]
fn the_shape_is_a_kind_of_the_experience_listed_by_language_group() {
    let definition = thumbnails();
    assert_eq!(definition.kind, "localizedThumbnail");
    assert_eq!(definition.section.as_deref(), Some("localizedThumbnails"));
    assert_eq!(definition.parent.as_deref(), Some("experience"));
    assert!(!definition.singleton);
    // Roblox gives each thumbnail an ID, so it is not named by its label.
    assert!(!definition.id_is_label());
    assert_eq!(definition.example_label, None);
    // The order of a language's thumbnails is written by one call for each language, which
    // `order` cannot say.
    assert!(definition.order.is_none());
    assert_eq!(
        definition.label.as_ref().unwrap().from,
        Some(ReadRef {
            source: "item".to_owned(),
            pointer: "/mediaAssetAltText".to_owned(),
        })
    );
    assert!(definition.label.as_ref().unwrap().fixed.is_empty());
}

#[test]
fn the_list_is_every_language_but_the_source_language_with_each_thumbnail_keeping_its_language() {
    let definition = thumbnails();
    let list = definition.list.as_ref().unwrap();
    assert_eq!(list.op, LIST);
    assert!(!list.anonymous);
    assert_eq!(list.groups.as_deref(), Some("/data"));
    assert_eq!(list.items, "/mediaAssets");
    assert_eq!(
        list.keep,
        [("language".to_owned(), "/languageCode".to_owned())]
    );
    assert_eq!(list.id, "/mediaAssetId");
    assert!(list.page.is_none());
    assert!(list.filters.is_empty());
    assert_eq!(
        list.except,
        [("/language".to_owned(), json!("$context.language"))]
    );
    let resolved = resolve_params(&list.params, &context(None, &vec![])).unwrap();
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved.get("gameId"), Some(&json!("5")));
    // A row is a thumbnail with its language: the source language's are left out, and no other.
    let rows = [
        row("en", "1", "Harbor"),
        row("es", "2", "Puerto"),
        row("fr", "3", "Port"),
    ];
    for (source, expected) in [("en", ["2", "3"]), ("fr", ["1", "2"])] {
        let kept: Vec<&str> = rows
            .iter()
            .filter(|item| list_item_matches(list, item, &language(source)).unwrap())
            .map(|item| {
                item.pointer(list.id.as_pointer().unwrap())
                    .unwrap()
                    .as_str()
                    .unwrap()
            })
            .collect();
        assert_eq!(kept, expected, "source language {source}");
    }
    // A source language that cannot be read leaves nothing to say of any row.
    let unreadable = vec![("language".to_owned(), Err("HTTP 403".to_owned()))];
    assert!(list_item_matches(list, &rows[0], &unreadable).is_err());
}

#[test]
fn the_source_language_is_the_one_context_value_and_is_read_by_its_own_source() {
    let definition = thumbnails();
    let names: Vec<&str> = definition.read.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["language"]);
    let source = definition.source("language").unwrap();
    assert_eq!(source.op, LANGUAGE);
    assert!(!source.optional);
    assert!(!source.anonymous);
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
    // Every property is read from the list, so the source language is the only other read.
    assert!(reads_item(&definition, None));
    assert!(sources_needed(&definition, None).is_empty());
}

#[test]
fn the_calls_name_the_language_the_experience_and_the_thumbnail() {
    let definition = thumbnails();
    let property = ParamValue::Property("language".to_owned());
    let create = definition.create.as_ref().unwrap();
    assert_eq!(create.op, UPLOAD);
    assert_eq!(create.body, BodyKind::Multipart);
    assert_eq!(create.id.as_deref(), Some("/mediaAssetId"));
    // The ID the upload answers with is the thumbnail's ID in the list, which is not settled:
    // nothing is recorded as the file's identity from the answer.
    assert_eq!(create.identity, None);
    assert!(!create.costs_robux && !create.spends_money);
    assert_eq!(
        create.params,
        [
            ("gameId".to_owned(), ParamValue::ExperienceId),
            ("languageCode".to_owned(), property.clone()),
        ]
    );
    assert_eq!(definition.update.len(), 1);
    let (name, alt) = &definition.update[0];
    assert_eq!(name, "alt");
    assert_eq!(alt.op, ALT);
    assert_eq!(alt.body, BodyKind::Json);
    assert_eq!(
        alt.params,
        [
            ("gameId".to_owned(), ParamValue::ExperienceId),
            ("languageCode".to_owned(), property.clone()),
        ]
    );
    assert_eq!(alt.fixed.len(), 1);
    assert_eq!(alt.fixed[0].0, "/thumbnailId");
    assert_eq!(alt.fixed[0].1.value, ParamValue::Id);
    // The thumbnail's ID is text in the list and a number in this body.
    assert!(alt.fixed[0].1.integer);
    let RemoveDef::Call(remove) = &definition.remove else {
        panic!("expected a removal call, got {:?}", definition.remove);
    };
    assert_eq!(remove.op, REMOVE);
    assert_eq!(remove.body, BodyKind::None);
    assert_eq!(
        remove.params,
        [
            ("gameId".to_owned(), ParamValue::ExperienceId),
            ("languageCode".to_owned(), property),
            ("imageId".to_owned(), ParamValue::Id),
        ]
    );
    assert_eq!(remove.not_found_is_not_gone, None);
}

#[test]
fn removal_says_that_the_document_does_not_say_it_can_be_undone() {
    let RemoveDef::Call(remove) = &thumbnails().remove else {
        panic!("expected a removal call");
    };
    assert_eq!(
        remove.caution.as_deref(),
        Some("Roblox's document does not say whether a deleted thumbnail can be recovered.")
    );
}

#[test]
fn the_properties_are_the_language_the_image_the_alt_text_and_the_moderation_state() {
    let definition = thumbnails();
    let names: Vec<&str> = definition
        .properties
        .iter()
        .map(|(n, _)| n.as_str())
        .collect();
    assert_eq!(names, ["language", "image", "altText", "moderation"]);
    for (name, property) in &definition.properties {
        // The language, the image and the alt text passed live on the sandbox on 2026-12-02; the
        // moderation state is only reported.
        let expected = if name == "moderation" {
            Verified::Documented
        } else {
            Verified::Verified
        };
        assert_eq!(property.verified, expected, "{name}");
        assert!(!property.omitted_when_unset, "{name}");
        assert_eq!(property.omitted_at, None, "{name}");
        assert!(!property.undocumented, "{name}");
        assert!(property.read_only || property.is_written(), "{name}");
    }
    let language = definition.property("language").unwrap();
    assert_eq!(language.kind, PropertyKind::String);
    assert_eq!(
        language.read,
        [ReadRef {
            source: "item".to_owned(),
            pointer: "/language".to_owned(),
        }]
    );
    // Roblox cannot move a thumbnail to another language: another is a new thumbnail.
    assert!(language.recreate);
    assert!(language.in_create_params);
    assert!(language.write.is_empty());
    assert_eq!(language.default, None);
    let image = definition.property("image").unwrap();
    assert!(image.recreate);
    assert_eq!(
        image.write,
        [WriteRef {
            target: "create".to_owned(),
            pointer: "/Files".to_owned(),
        }]
    );
    let alt = definition.property("altText").unwrap();
    assert!(!alt.recreate);
    assert_eq!(alt.default, Some(json!("")));
    assert_eq!(
        alt.write,
        [WriteRef {
            target: "alt".to_owned(),
            pointer: "/altText".to_owned(),
        }]
    );
    let moderation = definition.property("moderation").unwrap();
    assert!(moderation.read_only);
    let PropertyKind::Enum { values } = &moderation.kind else {
        panic!("moderation must be an enum");
    };
    let wires: Vec<&str> = values.iter().map(|v| v.wire.as_str()).collect();
    assert_eq!(
        wires,
        [
            "Approved",
            "PendingReview",
            "UnAvailable",
            "Rejected",
            "Error"
        ]
    );
}

#[test]
fn each_write_says_what_the_document_leaves_unclear() {
    let definition = thumbnails();
    let doubt = |name: &str| definition.property(name).unwrap().doubt.clone().unwrap();
    let language = doubt("language");
    assert!(language.contains("53"), "{language}");
    assert!(
        language.contains("Language is not supported for the game"),
        "{language}"
    );
    // Seen live on 2026-12-02: the upload answers with the ID the list gives the thumbnail.
    assert_eq!(definition.property("image").unwrap().doubt, None);
    let alt = doubt("altText");
    assert!(alt.contains("19") && alt.contains("20"), "{alt}");
    assert!(alt.contains("moderated"), "{alt}");
    // The state is only reported, and no property has a caution of its own.
    assert_eq!(definition.property("moderation").unwrap().doubt, None);
    assert!(
        definition
            .properties
            .iter()
            .all(|(_, p)| p.caution.is_none())
    );
}

#[test]
fn a_second_language_with_the_same_alt_text_is_told_apart_by_the_number_label_import_appends() {
    let definition = thumbnails();
    // What a list of two languages looks like: the same alt text in both, and another beside it.
    let items = [
        row("es", "555", "Hero"),
        row("fr", "556", "Hero"),
        row("fr", "557", "Quai du port"),
        row("es", "558", ""),
        row("fr", "559", ""),
    ];
    let mut taken = BTreeSet::new();
    let mut labels = Vec::new();
    for item in &items {
        let label = suggest_label(&definition, &sources(item.clone()), &taken);
        taken.insert(label.clone());
        labels.push(label);
    }
    // The existing rules already give each a name of its own: the second `hero` is `hero2`, and
    // what has no alt text is named for the kind.
    assert_eq!(
        labels,
        [
            "hero",
            "hero2",
            "quaiDuPort",
            "localizedThumbnail",
            "localizedThumbnail2"
        ]
    );
    // A label already taken in the project is skipped over the same way.
    let taken: BTreeSet<String> = ["hero".to_owned(), "hero2".to_owned()].into();
    assert_eq!(
        suggest_label(&definition, &sources(row("es", "560", "Hero")), &taken),
        "hero3"
    );
}

#[test]
fn observation_reads_the_language_the_image_identity_the_alt_text_and_the_moderation_state() {
    let definition = thumbnails();
    let mut warnings = Warnings::new();
    assert_eq!(
        observe(
            &definition,
            &sources(row("es", "555", "Puerto")),
            "localizedThumbnails.hero",
            &mut warnings
        ),
        [
            ("language".to_owned(), Observed::Known(json!("es"))),
            ("image".to_owned(), Observed::Known(json!("555"))),
            ("altText".to_owned(), Observed::Known(json!("Puerto"))),
            ("moderation".to_owned(), Observed::Known(json!("approved"))),
        ]
    );
    assert!(warnings.is_empty());
    // A thumbnail with no alt text reads as the empty text.
    let mut item = row("es", "555", "");
    item["mediaAssetAltText"] = Value::Null;
    let mut warnings = Warnings::new();
    let observed = observe(
        &definition,
        &sources(item),
        "localizedThumbnails.hero",
        &mut warnings,
    );
    assert_eq!(
        observed[2],
        ("altText".to_owned(), Observed::Known(json!("")))
    );
    // A row that lost its language (the group had none) leaves the language unknown, with a
    // warning, and nothing else is affected.
    let mut item = row("es", "555", "Puerto");
    item.as_object_mut().unwrap().remove("language");
    let mut warnings = Warnings::new();
    let observed = observe(
        &definition,
        &sources(item),
        "localizedThumbnails.hero",
        &mut warnings,
    );
    assert_eq!(observed[0], ("language".to_owned(), Observed::Unknown));
    assert_eq!(
        observed[1],
        ("image".to_owned(), Observed::Known(json!("555")))
    );
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings.iter().next().unwrap().pointer, "/language");
}

#[test]
fn import_tries_asset_delivery_then_the_thumbnails_own_url() {
    let definition = thumbnails();
    let PropertyKind::File {
        extension, import, ..
    } = &definition.property("image").unwrap().kind
    else {
        panic!("image must be a file");
    };
    assert_eq!(extension.as_deref(), Some("png"));
    assert_eq!(import.len(), 2);
    assert_eq!(import[0].op, DOWNLOAD);
    assert_eq!(import[0].location.as_deref(), Some("/location"));
    assert!(!import[0].lossy);
    let identity = json!("555");
    let holder = vec![];
    let mut found = context(None, &holder);
    found.value = Some(&identity);
    let params = resolve_params(&import[0].params, &found).unwrap();
    assert_eq!(params.get("assetId"), Some(&json!("555")));
    let url = import[1].url.as_ref().unwrap();
    assert_eq!(
        (url.source.as_str(), url.pointer.as_str()),
        ("item", "/mediaAssetUrl")
    );
    assert!(import[1].lossy);
}

fn desired(image: &str) -> Vec<(String, Value)> {
    vec![
        ("language".to_owned(), json!("es")),
        ("image".to_owned(), json!(image)),
    ]
}

#[test]
fn create_uploads_the_file_to_the_language_in_the_path() {
    let definition = thumbnails();
    let properties = vec![property_value(&definition, "language", &json!("es"))];
    let (call, left) = plan_create(
        &definition,
        &desired("art/hero.png"),
        &context(None, &properties),
    )
    .unwrap();
    assert_eq!(call.target, "create");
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
                path: "art/hero.png".to_owned(),
            }],
        }
    );
    // The language is in the call's path, and nothing is left for a later call.
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(call.properties, ["language", "image"]);
    assert_eq!(call.id_pointer.as_deref(), Some("/mediaAssetId"));
    assert!(call.identity_pointer.is_none());
    assert!(!call.costs_robux);
    assert!(!call.spends_money);
    assert_eq!(missing_required(&call, &Spec::embedded().unwrap()), []);
}

#[test]
fn create_leaves_the_alt_text_for_the_call_that_follows_it() {
    let definition = thumbnails();
    let mut values = desired("art/hero.png");
    values.push(("altText".to_owned(), json!("Puerto")));
    let properties = vec![property_value(&definition, "language", &json!("es"))];
    let (call, left) = plan_create(&definition, &values, &context(None, &properties)).unwrap();
    assert_eq!(left, ["altText"]);
    assert_eq!(call.properties, ["language", "image"]);
}

#[test]
fn update_changes_the_alt_text_in_the_items_language_with_the_thumbnail_as_a_number() {
    let definition = thumbnails();
    let properties = vec![property_value(&definition, "language", &json!("fr"))];
    let changed = vec![("altText".to_owned(), json!("Quai du port"))];
    let (calls, left) =
        plan_update(&definition, &changed, &context(Some("556"), &properties)).unwrap();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "alt");
    assert_eq!(call.op, ALT);
    assert_eq!(call.params.len(), 2);
    assert_eq!(call.params.get("gameId"), Some(&json!("5")));
    assert_eq!(call.params.get("languageCode"), Some(&json!("fr")));
    assert_eq!(
        call.body,
        WriteBody::Json(json!({"thumbnailId": 556, "altText": "Quai du port"}))
    );
    assert_eq!(call.properties, ["altText"]);
    assert!(!call.costs_robux);
    assert_eq!(missing_required(call, &Spec::embedded().unwrap()), []);
}

#[test]
fn neither_the_language_nor_the_image_is_changed_by_an_update() {
    let definition = thumbnails();
    for name in ["language", "image"] {
        let changed = vec![(name.to_owned(), json!("x"))];
        let (targets, left) = update_targets(&definition, &changed).unwrap();
        assert!(targets.is_empty(), "{name}: {targets:?}");
        assert_eq!(left, [name]);
    }
}

#[test]
fn remove_deletes_the_thumbnail_from_the_items_language_with_no_body() {
    let definition = thumbnails();
    let properties = vec![property_value(&definition, "language", &json!("es"))];
    let call = plan_remove(&definition, &context(Some("555"), &properties))
        .unwrap()
        .unwrap();
    assert_eq!(call.target, "remove");
    assert_eq!(call.op, REMOVE);
    assert_eq!(call.params.len(), 3);
    assert_eq!(call.params.get("gameId"), Some(&json!("5")));
    assert_eq!(call.params.get("languageCode"), Some(&json!("es")));
    assert_eq!(call.params.get("imageId"), Some(&json!("555")));
    assert_eq!(call.body, WriteBody::None);
    assert!(call.properties.is_empty());
    assert_eq!(missing_required(&call, &Spec::embedded().unwrap()), []);
}

#[test]
fn a_call_without_the_language_cannot_be_built() {
    let definition = thumbnails();
    let error = plan_remove(&definition, &context(Some("555"), &vec![])).unwrap_err();
    assert!(error.contains("`$property.language`"), "{error}");
}

#[test]
fn the_operations_accept_the_credentials_and_scopes_advertised_by_the_spec() {
    let spec = Spec::embedded().unwrap();
    // The writes take an API key with this scope, and the cookie too. The list is read with the
    // cookie: a built-in patch file takes the key out of it (the README says so).
    for id in [UPLOAD, ALT, REMOVE] {
        let operation = spec.operation(id).unwrap();
        let key = operation
            .transports
            .iter()
            .find(|t| t.auth.api_key)
            .unwrap();
        assert!(key.auth.oauth2, "{id}");
        assert_eq!(key.scopes, ["legacy-universe:manage"], "{id}");
        assert!(operation.transports.iter().any(|t| t.auth.cookie), "{id}");
        assert!(
            !operation.transports.iter().any(|t| t.auth.is_public()),
            "{id}"
        );
    }
    for id in [LIST, LANGUAGE] {
        let operation = spec.operation(id).unwrap();
        let key = operation
            .transports
            .iter()
            .find(|t| t.auth.api_key)
            .unwrap();
        assert_eq!(key.scopes, ["universe.localization:read"], "{id}");
        assert!(
            !operation.transports.iter().any(|t| t.auth.is_public()),
            "{id}"
        );
    }
}
