//! Tests for `list.where`, `order` and `recreate` ("Order", "Replacing an item" and the `list`
//! table in `docs/13`): parsing, the pure functions, and the contract check.

use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

/// A list that mixes images and videos, an image uploaded as a new item, and an order call.
const THUMBNAILS: &str = r#"
kind: thumbnail
section: thumbnails
parent: experience
label:
  from: item:/altText
list:
  op: GET games/v2/games/{universeId}/media
  params: { universeId: $experience.id }
  items: /data
  id: /imageId
  where: { /assetType: Image }
create:
  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/image
  params: { gameId: $experience.id, languageCode: en-us }
  body: multipart
  id: /mediaAssetId
update:
  alt:
    op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/alt-text
    params: { gameId: $experience.id, languageCode: en-us }
    body: json
    fixed: { /thumbnailId: { value: $id, type: integer } }
remove:
  op: DELETE gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/{imageId}
  params: { gameId: $experience.id, languageCode: en-us, imageId: $id }
  body: none
order:
  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/order
  params: { gameId: $experience.id, languageCode: en-us }
  ids: /mediaAssetIds
  type: integer
properties:
  image:
    type: file
    read: item:/imageId
    extension: png
    write: create:/Files
    recreate: true
  altText:
    type: string
    read: item:/altText
    write: alt:/altText
"#;

fn thumbnails() -> Definition {
    Definition::from_yaml_str(THUMBNAILS).unwrap()
}

fn spec() -> Spec {
    Spec::embedded().unwrap()
}

fn with(from: &str, to: &str) -> String {
    assert!(THUMBNAILS.contains(from), "{from}");
    THUMBNAILS.replacen(from, to, 1)
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn contract(text: &str) -> Vec<(String, String)> {
    validate(&Definition::from_yaml_str(text).unwrap(), &spec())
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect()
}

fn pair(kind: &str, location: &str) -> (String, String) {
    (kind.to_owned(), location.to_owned())
}

fn ctx() -> ParamContext<'static> {
    ParamContext {
        id: None,
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn ids(items: &[&str]) -> Vec<String> {
    items.iter().map(|i| (*i).to_owned()).collect()
}

fn body(call: &WriteCall) -> &Value {
    match &call.body {
        WriteBody::Json(value) => value,
        other => panic!("expected a json body, got {other:?}"),
    }
}

// ------------------------------------------------------------ parsing

#[test]
fn the_thumbnail_definition_parses_with_every_new_key() {
    let definition = thumbnails();
    let list = definition.list.as_ref().unwrap();
    assert_eq!(list.filters, [("/assetType".to_owned(), json!("Image"))]);
    let order = definition.order.as_ref().unwrap();
    assert_eq!(
        order.op,
        "POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/order"
    );
    assert_eq!(order.ids, "/mediaAssetIds");
    assert!(order.integer);
    assert_eq!(order.params.len(), 2);
    assert!(definition.property("image").unwrap().recreate);
    assert!(!definition.property("altText").unwrap().recreate);
}

#[test]
fn a_definition_without_the_new_keys_has_none_of_them() {
    // No built-in kind is ordered: Roblox refuses the writes that thumbnails offered for the source
    // language, so that definition is read and import only (`resources/thumbnail.yml`), and the
    // order call of the thumbnails of other languages is made once for each language, which
    // `order` cannot say (`resources/localized-thumbnail.yml`). The kinds that replace are that one,
    // since Roblox has no call that changes a thumbnail's image or moves it to another language, and
    // the custom signal, since Roblox has no call that renames a signal, the localization entry,
    // since Roblox has no call that changes an entry's table, key, context or source, and the homepage
    // thumbnail, since Roblox has no call that changes a thumbnail's image.
    // The supported languages, the three kinds of translator, the events a group hosts and the video
    // thumbnails (a report that keeps the videos of the media list) are the ones that filter their list with
    // `where`.
    for definition in builtin().unwrap() {
        assert!(definition.order.is_none(), "{}", definition.kind);
        assert!(
            definition.list.as_ref().is_none_or(|l| l.filters.is_empty()
                || definition.kind == "language"
                || definition.kind == "groupEvent"
                || definition.kind == "videoThumbnail"
                || definition.kind.starts_with("translator")),
            "{}",
            definition.kind
        );
        assert!(
            definition.properties.iter().all(|(_, p)| !p.recreate
                || definition.kind == "localizedThumbnail"
                || definition.kind == "customSignal"
                || definition.kind == "localizationEntry"
                || definition.kind == "homepageThumbnail"),
            "{}",
            definition.kind
        );
    }
}

#[test]
fn where_keeps_file_order_and_takes_text_numbers_and_booleans() {
    let text = with(
        "where: { /assetType: Image }",
        "where: { /assetType: Image, /approved: true, /assetTypeId: 1 }",
    );
    let list = Definition::from_yaml_str(&text).unwrap().list.unwrap();
    assert_eq!(
        list.filters,
        [
            ("/assetType".to_owned(), json!("Image")),
            ("/approved".to_owned(), json!(true)),
            ("/assetTypeId".to_owned(), json!(1)),
        ]
    );
}

#[test]
fn where_rejections_name_their_location() {
    for (replacement, location) in [
        ("where: Image", "list.where"),
        ("where: {}", "list.where"),
        ("where: { assetType: Image }", "list.where.assetType"),
        ("where: { /assetType: [Image] }", "list.where./assetType"),
        ("where: { /assetType: null }", "list.where./assetType"),
        ("where: { /assetType: { a: 1 } }", "list.where./assetType"),
        ("where: { '': Image }", "list.where."),
        ("where: { '/[a=b]': Image }", "list.where./[a=b]"),
    ] {
        let text = with("where: { /assetType: Image }", replacement);
        assert_eq!(parse_err(&text).0, location, "{replacement}");
    }
}

#[test]
fn order_rejections_name_their_location() {
    let order_start = "order:\n  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/order\n  params: { gameId: $experience.id, languageCode: en-us }\n  ids: /mediaAssetIds\n  type: integer\n";
    assert!(THUMBNAILS.contains(order_start));
    for (replacement, location) in [
        ("order: nope\n", "order"),
        ("order:\n  ids: /mediaAssetIds\n", "order.op"),
        ("order:\n  op: POST x/ID\n  params: {}\n", "order.ids"),
        (
            "order:\n  op: POST x/ID\n  ids: mediaAssetIds\n",
            "order.ids",
        ),
        ("order:\n  op: POST x/ID\n  ids: ''\n", "order.ids"),
        (
            "order:\n  op: POST x/ID\n  ids: /ids\n  type: string\n",
            "order.type",
        ),
        (
            "order:\n  op: POST x/ID\n  ids: /ids\n  type: 5\n",
            "order.type",
        ),
        (
            "order:\n  op: POST x/ID\n  ids: /ids\n  body: multipart\n",
            "order.body",
        ),
        (
            "order:\n  op: POST x/ID\n  ids: /ids\n  mask: updateMask\n",
            "order.mask",
        ),
        (
            "order:\n  op: POST x/ID\n  ids: /ids\n  anonymous: true\n",
            "order.anonymous",
        ),
        (
            "order:\n  op: POST x/ID\n  ids: /ids\n  fixed: { /a: $value }\n",
            "order.fixed./a",
        ),
        (
            "order:\n  op: POST x/ID\n  ids: /ids\n  fixed: [a]\n",
            "order.fixed",
        ),
    ] {
        let text = THUMBNAILS.replacen(order_start, replacement, 1);
        assert_eq!(parse_err(&text).0, location, "{replacement}");
    }
}

#[test]
fn order_accepts_a_json_body_key_and_fixed_values() {
    let order_start = "order:\n  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/order\n  params: { gameId: $experience.id, languageCode: en-us }\n  ids: /mediaAssetIds\n  type: integer\n";
    let text = THUMBNAILS.replacen(
        order_start,
        "order:\n  op: POST x/ID\n  body: json\n  ids: /nested/ids\n  fixed: { /scope: all }\n",
        1,
    );
    let order = Definition::from_yaml_str(&text).unwrap().order.unwrap();
    assert!(!order.integer);
    assert_eq!(order.ids, "/nested/ids");
    assert_eq!(order.fixed.len(), 1);
}

#[test]
fn recreate_must_be_a_boolean_and_cannot_be_read_only() {
    let text = with("    recreate: true\n", "    recreate: yes please\n");
    assert_eq!(parse_err(&text).0, "properties.image.recreate");
    let text = with(
        "    recreate: true\n",
        "    recreate: true\n    read-only: true\n",
    );
    let (location, message) = parse_err(&text);
    assert_eq!(location, "properties.image.recreate");
    assert!(message.contains("read-only"), "{message}");
}

#[test]
fn an_update_target_named_order_is_still_allowed() {
    // `order` is a top-level key, not a target name, and log-attribute-rule already has a target
    // of that name.
    let text = with(
        "update:\n  alt:",
        "update:\n  order:\n    op: POST x/ID\n    body: json\n  alt:",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    assert!(definition.order.is_some());
    assert!(definition.update.iter().any(|(n, _)| n == "order"));
}

// ------------------------------------------------------------ list.where

fn list() -> ListDef {
    thumbnails().list.unwrap()
}

#[test]
fn where_keeps_the_items_whose_field_equals_the_value() {
    let list = list();
    assert!(list_item_matches(&list, &json!({"assetType": "Image"}), &[]).unwrap());
    assert!(!list_item_matches(&list, &json!({"assetType": "YouTubeVideo"}), &[]).unwrap());
    // Case matters.
    assert!(!list_item_matches(&list, &json!({"assetType": "image"}), &[]).unwrap());
}

#[test]
fn where_compares_a_number_as_text() {
    let mut list = list();
    list.filters = vec![("/assetTypeId".to_owned(), json!("1"))];
    assert!(list_item_matches(&list, &json!({"assetTypeId": 1}), &[]).unwrap());
    assert!(list_item_matches(&list, &json!({"assetTypeId": "1"}), &[]).unwrap());
    assert!(!list_item_matches(&list, &json!({"assetTypeId": 2}), &[]).unwrap());
    list.filters = vec![("/assetTypeId".to_owned(), json!(1))];
    assert!(list_item_matches(&list, &json!({"assetTypeId": "1"}), &[]).unwrap());
    list.filters = vec![("/approved".to_owned(), json!(true))];
    assert!(list_item_matches(&list, &json!({"approved": true}), &[]).unwrap());
    assert!(list_item_matches(&list, &json!({"approved": "true"}), &[]).unwrap());
    assert!(!list_item_matches(&list, &json!({"approved": false}), &[]).unwrap());
}

#[test]
fn where_does_not_match_a_missing_null_or_structured_field() {
    let list = list();
    assert!(!list_item_matches(&list, &json!({}), &[]).unwrap());
    assert!(!list_item_matches(&list, &json!({"assetType": null}), &[]).unwrap());
    assert!(!list_item_matches(&list, &json!({"assetType": ["Image"]}), &[]).unwrap());
    assert!(!list_item_matches(&list, &json!({"assetType": {"a": 1}}), &[]).unwrap());
    assert!(!list_item_matches(&list, &json!("Image"), &[]).unwrap());
}

#[test]
fn where_needs_every_entry_to_match_and_reads_nested_pointers() {
    let mut list = list();
    list.filters = vec![
        ("/assetType".to_owned(), json!("Image")),
        ("/meta/state".to_owned(), json!("ok")),
    ];
    assert!(
        list_item_matches(
            &list,
            &json!({"assetType": "Image", "meta": {"state": "ok"}}),
            &[]
        )
        .unwrap()
    );
    assert!(
        !list_item_matches(
            &list,
            &json!({"assetType": "Image", "meta": {"state": "no"}}),
            &[]
        )
        .unwrap()
    );
    assert!(!list_item_matches(&list, &json!({"assetType": "Image"}), &[]).unwrap());
}

#[test]
fn a_list_without_where_admits_every_item() {
    let mut list = list();
    list.filters.clear();
    assert!(list_item_matches(&list, &json!({}), &[]).unwrap());
    assert!(list_item_matches(&list, &json!({"assetType": "anything"}), &[]).unwrap());
}

// ------------------------------------------------------------ plan_order

fn call(definition: &Definition, wanted: &[&str]) -> Result<Option<WriteCall>, String> {
    plan_order(definition, &ids(wanted), &ctx())
}

#[test]
fn plan_order_sends_numbers_when_the_type_is_integer() {
    let call = call(&thumbnails(), &["30", "10", "20"]).unwrap().unwrap();
    assert_eq!(call.target, "order");
    assert!(call.properties.is_empty());
    assert!(!call.costs_robux);
    assert_eq!(call.id_pointer, None);
    assert_eq!(call.identity_pointer, None);
    assert_eq!(call.op, thumbnails().order.unwrap().op);
    assert_eq!(call.params["gameId"], json!("5"));
    assert_eq!(call.params["languageCode"], json!("en-us"));
    assert_eq!(body(&call), &json!({"mediaAssetIds": [30, 10, 20]}));
}

#[test]
fn plan_order_sends_text_without_a_type() {
    let text = with("  type: integer\n", "");
    let definition = Definition::from_yaml_str(&text).unwrap();
    let call = call(&definition, &["a1", "b2"]).unwrap().unwrap();
    assert_eq!(body(&call), &json!({"mediaAssetIds": ["a1", "b2"]}));
}

#[test]
fn plan_order_names_an_id_that_is_not_all_digits() {
    for bad in ["12x", "", "-3", "1.5", " 4"] {
        let error = call(&thumbnails(), &["10", bad]).unwrap_err();
        assert!(error.contains(&format!("`{bad}`")), "{error}");
        assert!(error.contains("not all digits"), "{error}");
    }
    let error = call(&thumbnails(), &["99999999999999999999999"]).unwrap_err();
    assert!(error.contains("too large"), "{error}");
}

#[test]
fn plan_order_adds_the_fixed_fields_and_nests_the_ids() {
    let text = with(
        "  ids: /mediaAssetIds\n",
        "  ids: /request/ids\n  fixed: { /scope: all, /universe: { value: $experience.id, type: integer } }\n",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let call = call(&definition, &["7"]).unwrap().unwrap();
    assert_eq!(
        body(&call),
        &json!({"scope": "all", "universe": 5, "request": {"ids": [7]}})
    );
}

#[test]
fn plan_order_with_no_ids_sends_an_empty_array() {
    let call = call(&thumbnails(), &[]).unwrap().unwrap();
    assert_eq!(body(&call), &json!({"mediaAssetIds": []}));
}

#[test]
fn plan_order_is_none_for_a_kind_without_order() {
    let text = THUMBNAILS.replace(
        "order:\n  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/order\n  params: { gameId: $experience.id, languageCode: en-us }\n  ids: /mediaAssetIds\n  type: integer\n",
        "",
    );
    assert!(!text.contains("order:"));
    let definition = Definition::from_yaml_str(&text).unwrap();
    assert_eq!(call(&definition, &["1"]), Ok(None));
}

#[test]
fn plan_order_says_which_parameter_cannot_be_resolved() {
    let text = with(
        "languageCode: en-us }\n  ids",
        "languageCode: $context.lang }\n  ids",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let error = call(&definition, &["1"]).unwrap_err();
    assert!(error.contains("lang"), "{error}");
    let known = [("lang".to_owned(), Ok("fr".to_owned()))];
    let context = ParamContext {
        context: &known,
        ..ctx()
    };
    let call = plan_order(&definition, &ids(&["1"]), &context)
        .unwrap()
        .unwrap();
    assert_eq!(call.params["languageCode"], json!("fr"));
}

// ------------------------------------------------------------ contract

#[test]
fn the_thumbnail_definition_passes_the_contract_against_the_embedded_spec() {
    assert_eq!(contract(THUMBNAILS), []);
}

#[test]
fn a_where_pointer_must_be_a_field_of_the_list_item() {
    let text = with(
        "where: { /assetType: Image }",
        "where: { /assetType: Image, /nothing: x }",
    );
    assert_eq!(
        contract(&text),
        [pair("unknown-pointer", "list.where./nothing")]
    );
}

#[test]
fn an_unknown_order_operation_or_parameter_is_reported_at_the_order() {
    let order_start = "order:\n  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/order\n  params: { gameId: $experience.id, languageCode: en-us }\n";
    let text = THUMBNAILS.replacen(
        order_start,
        "order:\n  op: POST nothing/here\n  params: {}\n",
        1,
    );
    assert_eq!(contract(&text), [pair("unknown-operation", "order.op")]);
    let text = THUMBNAILS.replacen(
        order_start,
        &order_start.replace("languageCode: en-us }", "languageCode: en-us, bogus: 1 }"),
        1,
    );
    assert_eq!(
        contract(&text),
        [pair("unknown-parameter", "order.params.bogus")]
    );
}

#[test]
fn an_order_ids_pointer_must_be_in_the_request_and_an_array() {
    let text = with("  ids: /mediaAssetIds\n", "  ids: /nothing\n");
    assert_eq!(
        contract(&text),
        [pair("unknown-write-pointer", "order.ids")]
    );
}

#[test]
fn an_order_type_must_agree_with_what_the_array_holds() {
    // The spec types the IDs as integers, so sending text is wrong.
    let text = with("  type: integer\n", "");
    assert_eq!(contract(&text), [pair("bad-order", "order.type")]);
}

#[test]
fn an_order_ids_pointer_that_is_not_an_array_is_a_bad_order() {
    // `languageCode` is a path parameter, not part of the request body, so use a field that is
    // there but is not an array: the alt-text request's `altText`.
    let text = with(
        "op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/order\n  params: { gameId: $experience.id, languageCode: en-us }\n  ids: /mediaAssetIds\n  type: integer\n",
        "op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/alt-text\n  params: { gameId: $experience.id, languageCode: en-us }\n  ids: /altText\n",
    );
    assert_eq!(contract(&text), [pair("bad-order", "order.ids")]);
}

#[test]
fn a_kind_with_order_needs_a_list() {
    let text = r#"
kind: thumbs
singleton: true
read:
  main:
    op: GET games/v2/games/{universeId}/media
    params: { universeId: $id }
order:
  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/order
  params: { gameId: $id, languageCode: en-us }
  ids: /mediaAssetIds
  type: integer
properties:
  count:
    type: integer
    read: main:/data/0/imageId
"#;
    assert_eq!(contract(text), [pair("bad-order", "order")]);
}

#[test]
fn an_order_fixed_field_is_checked_like_any_other() {
    let text = with(
        "  ids: /mediaAssetIds\n",
        "  ids: /mediaAssetIds\n  fixed: { /nothing: x, /mediaAssetIds: $context.nope }\n",
    );
    let found = contract(&text);
    assert!(
        found.contains(&pair("unknown-write-pointer", "order.fixed./nothing")),
        "{found:?}"
    );
    assert!(
        found.contains(&pair("unknown-context", "order.fixed./mediaAssetIds")),
        "{found:?}"
    );
}

#[test]
fn recreate_needs_a_create_and_a_property_written_to_it() {
    // Not written to create.
    let text = with(
        "    write: create:/Files\n    recreate: true\n",
        "    recreate: true\n",
    );
    assert_eq!(
        contract(&text),
        [pair("bad-write", "properties.image.recreate")]
    );
    // Written, but only to an update target.
    let text = with(
        "    type: string\n    read: item:/altText\n    write: alt:/altText\n",
        "    type: string\n    read: item:/altText\n    write: alt:/altText\n    recreate: true\n",
    );
    assert_eq!(
        contract(&text),
        [pair("bad-write", "properties.altText.recreate")]
    );
    // The kind has no create at all.
    let no_create = THUMBNAILS
        .replace(
            "create:\n  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/image\n  params: { gameId: $experience.id, languageCode: en-us }\n  body: multipart\n  id: /mediaAssetId\n",
            "",
        )
        .replace("    write: create:/Files\n", "");
    assert!(!no_create.contains(
        "
create:"
    ));
    assert_eq!(
        contract(&no_create),
        [pair("bad-write", "properties.image.recreate")]
    );
}

#[test]
fn recreate_on_a_property_written_to_create_passes() {
    assert_eq!(contract(THUMBNAILS), []);
    let definition = thumbnails();
    assert!(definition.property("image").unwrap().recreate);
}
