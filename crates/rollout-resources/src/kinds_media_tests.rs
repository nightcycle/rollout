//! Tests for the thumbnail definition: an image shown on an experience's page, in order.

use std::collections::BTreeSet;

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const LIST_OP: &str = "GET gameinternationalization/v1/game-thumbnails/games/{gameId}/images";
const BASE: &str =
    "gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}";

fn thumbnail() -> Definition {
    Definition::from_yaml_str(include_str!("../fixtures/writable-thumbnail.yml")).unwrap()
}

fn language() -> ContextValues {
    vec![("language".to_owned(), Ok("en-us".to_owned()))]
}

fn context(language: &ContextValues) -> ParamContext<'_> {
    ParamContext {
        id: Some("777"),
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: language,
        fresh: &[],
    }
}

fn item(id: &str, alt: &str) -> Value {
    json!({
        "mediaAssetId": id,
        "mediaAssetAltText": alt,
        "state": "Approved",
        "mediaAssetUrl": "https://example.invalid/t.png"
    })
}

fn sources(value: Value) -> Sources {
    let mut s = Sources::new();
    s.insert("item", value);
    s
}

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

#[test]
fn it_matches_the_pinned_spec() {
    assert_eq!(validate(&thumbnail(), &Spec::embedded().unwrap()), []);
}

#[test]
fn shape() {
    let d = thumbnail();
    assert_eq!(d.kind, "thumbnail");
    assert_eq!(d.section.as_deref(), Some("thumbnails"));
    assert_eq!(d.parent.as_deref(), Some("experience"));
    assert!(!d.singleton);
    let sources: Vec<&str> = d.read.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(sources, ["language"]);
    assert_eq!(d.context.len(), 1);
    let names: Vec<&str> = d.update.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["alt"]);
    assert!(d.create.is_some());
    let RemoveDef::Call(remove) = &d.remove else {
        panic!("removal is a call, found {:?}", d.remove);
    };
    assert_eq!(remove.op, format!("DELETE {BASE}/images/{{imageId}}"));
    assert_eq!(remove.body, BodyKind::None);
    let list = d.list.as_ref().unwrap();
    assert_eq!(list.op, LIST_OP);
    assert_eq!(
        list.items,
        "/data/[languageCode=$context.language]/mediaAssets"
    );
    assert_eq!(list.id, "/mediaAssetId");
    assert!(list.page.is_none());
    assert!(list.filters.is_empty());
    assert!(reads_item(&d, None));
}

#[test]
fn the_image_is_replaced_and_the_kind_has_an_order() {
    let d = thumbnail();
    let image = d.property("image").unwrap();
    assert!(image.recreate);
    assert!(matches!(image.kind, PropertyKind::File { .. }));
    assert!(!d.property("altText").unwrap().recreate);
    let order = d.order.as_ref().unwrap();
    assert_eq!(order.op, format!("POST {BASE}/images/order"));
    assert_eq!(order.ids, "/mediaAssetIds");
    assert!(order.integer);
}

#[test]
fn every_writable_property_has_a_write() {
    for (name, property) in &thumbnail().properties {
        assert!(
            property.read_only || !property.write.is_empty(),
            "`{name}` is neither read-only nor written"
        );
    }
    // `state` is set by Roblox's review and is read-only.
    assert!(thumbnail().property("state").unwrap().read_only);
}

#[test]
fn label_is_the_alt_text_or_the_kind_name_with_a_number() {
    let d = thumbnail();
    let mut taken = BTreeSet::new();
    assert_eq!(
        suggest_label(&d, &sources(item("1", "Boss fight")), &taken),
        "bossFight"
    );
    assert_eq!(
        suggest_label(&d, &sources(item("2", "")), &taken),
        "thumbnail"
    );
    taken.insert("thumbnail".to_owned());
    assert_eq!(
        suggest_label(&d, &sources(item("3", "")), &taken),
        "thumbnail2"
    );
}

#[test]
fn observing_a_list_item_gives_the_image_identity_and_the_alt_text() {
    let mut warnings = Warnings::new();
    let out = observe(
        &thumbnail(),
        &sources(item("9001", "A castle")),
        "test",
        &mut warnings,
    );
    assert!(warnings.is_empty());
    assert_eq!(
        out,
        [
            ("image".to_owned(), Observed::Known(json!("9001"))),
            ("altText".to_owned(), Observed::Known(json!("A castle"))),
            ("state".to_owned(), Observed::Known(json!("approved"))),
        ]
    );
}

#[test]
fn the_list_selects_the_source_language_and_a_list_without_where_keeps_every_item() {
    let d = thumbnail();
    let list = d.list.as_ref().unwrap();
    let values = language();
    let pointer = resolve_pointer(&list.items, &values).unwrap();
    assert_eq!(pointer, "/data/[languageCode=en-us]/mediaAssets");
    // The response nests every language's images; only the source language's are items.
    let response = json!({"data": [
        {"languageCode": "fr", "mediaAssets": [item("1", "fr")]},
        {"languageCode": "en-us", "mediaAssets": [item("2", "en"), item("3", "en2")]}
    ]});
    let ids: Vec<&Value> = ["/data/1/mediaAssets/0", "/data/1/mediaAssets/1"]
        .iter()
        .filter_map(|p| response.pointer(p))
        .collect();
    assert!(ids.iter().all(|i| list_item_matches(list, i, &[]).unwrap()));
    // A list that mixed in videos would need `where`; this one does not.
    assert!(list_item_matches(list, &json!({"mediaAssetId": "4"}), &[]).unwrap());
}

#[test]
fn a_where_filter_would_keep_an_image_and_drop_a_video() {
    // The default media list mixes both, which is why the definition does not use it.
    let mut list = thumbnail().list.unwrap();
    list.filters = vec![("/assetType".to_owned(), json!("Image"))];
    assert!(list_item_matches(&list, &json!({"assetType": "Image", "imageId": 1}), &[]).unwrap());
    assert!(
        !list_item_matches(
            &list,
            &json!({"assetType": "YouTubeVideo", "videoHash": "h"}),
            &[]
        )
        .unwrap()
    );
}

#[test]
fn update_alt_text_carries_the_thumbnail_id_as_a_number() {
    let values = language();
    let (calls, left) = plan_update(
        &thumbnail(),
        &desired(&[("altText", json!("A castle"))]),
        &context(&values),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "alt");
    assert_eq!(call.op, format!("POST {BASE}/alt-text"));
    assert_eq!(call.params.get("gameId"), Some(&json!("5")));
    assert_eq!(call.params.get("languageCode"), Some(&json!("en-us")));
    assert_eq!(call.params.len(), 2);
    assert_eq!(
        call.body,
        WriteBody::Json(json!({"thumbnailId": 777, "altText": "A castle"}))
    );
    assert_eq!(call.properties, ["altText"]);
}

#[test]
fn create_uploads_the_file_and_reads_the_new_id() {
    let values = language();
    let (call, left) = plan_create(
        &thumbnail(),
        &desired(&[("image", json!("art/hero.png"))]),
        &context(&values),
    )
    .unwrap();
    // The alt text is written afterwards by the update target.
    assert!(left.is_empty());
    assert_eq!(call.target, "create");
    assert_eq!(call.op, format!("POST {BASE}/image"));
    assert_eq!(call.params.get("gameId"), Some(&json!("5")));
    assert_eq!(call.params.get("languageCode"), Some(&json!("en-us")));
    assert_eq!(call.id_pointer.as_deref(), Some("/mediaAssetId"));
    assert!(!call.costs_robux);
    assert_eq!(
        call.body,
        WriteBody::Multipart {
            fields: vec![],
            files: vec![FilePart {
                field: "Files".into(),
                property: "image".into(),
                path: "art/hero.png".into(),
            }],
        }
    );
    assert_eq!(call.properties, ["image"]);
}

#[test]
fn create_with_alt_text_leaves_it_for_the_update_target() {
    let values = language();
    let (call, left) = plan_create(
        &thumbnail(),
        &desired(&[("image", json!("a.png")), ("altText", json!("Hi"))]),
        &context(&values),
    )
    .unwrap();
    assert_eq!(call.properties, ["image"]);
    assert_eq!(left, ["altText"]);
}

#[test]
fn remove_deletes_by_id_in_the_path() {
    let values = language();
    let call = plan_remove(&thumbnail(), &context(&values))
        .unwrap()
        .unwrap();
    assert_eq!(call.target, "remove");
    assert_eq!(call.op, format!("DELETE {BASE}/images/{{imageId}}"));
    assert_eq!(call.params.get("gameId"), Some(&json!("5")));
    assert_eq!(call.params.get("languageCode"), Some(&json!("en-us")));
    assert_eq!(call.params.get("imageId"), Some(&json!("777")));
    assert_eq!(call.params.len(), 3);
    assert_eq!(call.body, WriteBody::None);
}

#[test]
fn order_sends_the_ids_as_numbers_with_the_language_from_context() {
    let values = language();
    let wanted = vec!["30".to_owned(), "10".to_owned(), "20".to_owned()];
    let call = plan_order(&thumbnail(), &wanted, &context(&values))
        .unwrap()
        .unwrap();
    assert_eq!(call.target, "order");
    assert_eq!(call.op, format!("POST {BASE}/images/order"));
    assert_eq!(call.params.get("gameId"), Some(&json!("5")));
    assert_eq!(call.params.get("languageCode"), Some(&json!("en-us")));
    assert_eq!(
        call.body,
        WriteBody::Json(json!({"mediaAssetIds": [30, 10, 20]}))
    );
}

#[test]
fn order_without_the_language_says_which_value_is_missing() {
    let none: ContextValues = vec![("language".to_owned(), Err("no language".to_owned()))];
    let error = plan_order(&thumbnail(), &["1".to_owned()], &context(&none)).unwrap_err();
    assert!(error.contains("language"), "{error}");
}

#[test]
fn the_thumbnail_image_can_also_be_imported_from_the_url_the_list_gives() {
    let d = thumbnail();
    assert_eq!(validate(&d, &Spec::embedded().unwrap()), []);
    let (_, property) = d.properties.iter().find(|(n, _)| n == "image").unwrap();
    let PropertyKind::File { import, .. } = &property.kind else {
        panic!("image is not a file");
    };
    assert_eq!(import.len(), 2);
    assert!(!import[0].op.is_empty());
    assert!(import[0].url.is_none());
    assert!(!import[0].lossy);
    assert!(import[1].op.is_empty());
    assert!(import[1].lossy);
    let url = import[1].url.as_ref().expect("a url entry");
    assert_eq!(url.source, "item");
    assert_eq!(url.pointer, "/mediaAssetUrl");
}
