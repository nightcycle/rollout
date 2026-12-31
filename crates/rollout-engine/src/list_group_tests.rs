//! Tests for "A list in groups" in `docs/13`, through the reader: a response that holds its items
//! inside groups is read as one list of items, each keeping the fields of its group the definition
//! asks for. The definitions are written inline over the pinned spec's per-language thumbnail list;
//! no built-in kind is used.

use rbx_web::http::Method;
use rbx_web::lenient::Warnings;
use rollout_resources::{Definition, Observed, Sources, observe};
use serde_json::{Value, json};

use crate::reader::{ContextRead, EngineError, ListRead, ReadContext, list_items, list_read};
use crate::testing::routed_client;

const CONTEXT: ReadContext<'static> = ReadContext {
    experience_id: "100",
    parent_id: Some("100"),
};

const IMAGES: &str = "game-thumbnails/games/100/images";

/// A kind read from the thumbnail list, with `list` as the text of its `list` key below its
/// operation and parameters.
fn media(list: &str) -> Definition {
    Definition::from_yaml_str(&format!(
        "kind: media\nsection: medias\nparent: experience\nlabel:\n  from: item:/mediaAssetAltText\nlist:\n  op: GET gameinternationalization/v1/game-thumbnails/games/{{gameId}}/images\n  params: {{ gameId: $experience.id }}\n{list}properties:\n  language:\n    type: string\n    read: item:/language\n    read-only: true\n  altText:\n    type: string\n    read: item:/mediaAssetAltText\n    read-only: true\n"
    ))
    .unwrap()
}

const GROUPED: &str = "  groups: /data\n  items: /mediaAssets\n  keep: { language: /languageCode }\n  id: /mediaAssetId\n";

fn grouped() -> Definition {
    media(GROUPED)
}

fn without_the_source_language() -> Definition {
    media(&format!(
        "{GROUPED}  except: {{ /language: $context.language }}\n"
    ))
}

fn source(code: &str) -> ContextRead {
    ContextRead {
        values: vec![("language".to_owned(), Ok(code.to_owned()))],
        ..ContextRead::default()
    }
}

fn asset(id: &str, alt: &str) -> Value {
    json!({"mediaAssetId": id, "mediaAssetAltText": alt, "state": "Approved", "mediaAssetUrl": format!("https://example.invalid/{id}.png")})
}

fn group(language: &str, assets: Vec<Value>) -> Value {
    json!({"languageCode": language, "mediaAssets": assets})
}

/// English, Spanish and French, as the list answers it.
fn three_languages() -> Value {
    json!({"data": [
        group("en", vec![asset("1", "Harbor")]),
        group("es", vec![asset("2", "Puerto")]),
        group("fr", vec![asset("3", "Port"), asset("4", "Quai")]),
    ]})
}

async fn read(definition: &Definition, response: Value, ctx: &ContextRead) -> Vec<(String, Value)> {
    let (client, transport) = routed_client();
    transport.route_json(Method::Get, IMAGES, 200, response);
    let mut warnings = Warnings::new();
    list_items(&client, definition, &CONTEXT, ctx, &mut warnings)
        .await
        .unwrap()
        .into_iter()
        .map(|item| (item.id, item.item))
        .collect()
}

async fn read_whole(
    definition: &Definition,
    response: Value,
    ctx: &ContextRead,
) -> Result<ListRead, EngineError> {
    let (client, transport) = routed_client();
    transport.route_json(Method::Get, IMAGES, 200, response);
    let mut warnings = Warnings::new();
    list_read(&client, definition, &CONTEXT, ctx, &mut warnings).await
}

#[tokio::test]
async fn every_item_of_every_group_is_listed_in_order_with_what_it_keeps() {
    let items = read(&grouped(), three_languages(), &ContextRead::default()).await;
    let ids: Vec<&str> = items.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["1", "2", "3", "4"]);
    // An item is what the group held, and the members it keeps: nothing else of its group.
    assert_eq!(
        items[2].1,
        json!({
            "mediaAssetId": "3",
            "mediaAssetAltText": "Port",
            "state": "Approved",
            "mediaAssetUrl": "https://example.invalid/3.png",
            "language": "fr"
        })
    );
    assert_eq!(items[0].1["language"], "en");
    assert_eq!(items[3].1["language"], "fr");
}

#[tokio::test]
async fn a_group_is_left_out_by_except_on_a_kept_member() {
    for (code, expected) in [("en", ["2", "3", "4"].as_slice()), ("fr", &["1", "2"])] {
        let items = read(
            &without_the_source_language(),
            three_languages(),
            &source(code),
        )
        .await;
        let ids: Vec<&str> = items.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, expected, "source language {code}");
    }
}

#[tokio::test]
async fn a_left_out_group_still_counts_among_the_rows_roblox_returned() {
    let read = read_whole(
        &without_the_source_language(),
        three_languages(),
        &source("en"),
    )
    .await
    .unwrap();
    assert_eq!(read.row_ids, ["1", "2", "3", "4"]);
    assert_eq!(read.items.len(), 3);
    assert!(read.complete);
    assert!(read.items_whole);
    // So the list shows an item gone only when no group has it, left out or not.
    assert!(read.shows_absent("5"));
    assert!(!read.shows_absent("1"));
}

#[tokio::test]
async fn a_source_language_that_cannot_be_read_fails_the_list_and_guesses_nothing() {
    let (client, transport) = routed_client();
    transport.route_json(Method::Get, IMAGES, 200, three_languages());
    let unreadable = ContextRead {
        values: vec![("language".to_owned(), Err("HTTP 403".to_owned()))],
        ..ContextRead::default()
    };
    let error = list_items(
        &client,
        &without_the_source_language(),
        &CONTEXT,
        &unreadable,
        &mut Warnings::new(),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&error, EngineError::List { message, .. } if message.contains("HTTP 403")),
        "{error}"
    );
}

#[tokio::test]
async fn a_group_with_no_items_adds_none_and_a_group_with_no_list_proves_nothing() {
    let response = json!({"data": [
        group("en", vec![]),
        group("es", vec![asset("2", "Puerto")]),
    ]});
    let read = read_whole(&grouped(), response, &ContextRead::default())
        .await
        .unwrap();
    assert_eq!(read.row_ids, ["2"]);
    assert!(read.complete, "an empty list says there is nothing");
    // Roblox leaves an empty list out. The group has no items, and nothing is said of any item.
    let response = json!({"data": [
        {"languageCode": "en"},
        group("es", vec![asset("2", "Puerto")]),
    ]});
    let read = read_whole(&grouped(), response, &ContextRead::default())
        .await
        .unwrap();
    assert_eq!(read.row_ids, ["2"]);
    assert!(!read.complete, "a missing list proves no item absent");
    assert!(!read.shows_absent("3"));
    assert!(read.items_whole);
}

#[tokio::test]
async fn a_response_with_no_groups_is_no_items() {
    for response in [json!({}), json!({"data": []})] {
        let items = read(&grouped(), response, &ContextRead::default()).await;
        assert!(items.is_empty());
    }
}

#[tokio::test]
async fn a_group_whose_items_are_not_a_list_fails_the_list_and_names_the_group() {
    let response = json!({"data": [
        group("es", vec![asset("2", "Puerto")]),
        {"languageCode": "fr", "mediaAssets": "none"},
    ]});
    let error = read_whole(&grouped(), response, &ContextRead::default())
        .await
        .unwrap_err();
    assert!(
        matches!(&error, EngineError::List { kind, message }
            if kind == "media" && message.contains("/mediaAssets") && message.contains("group 2")),
        "{error}"
    );
    // A group that is not an object holds no items to be read either.
    let error = read_whole(&grouped(), json!({"data": [7]}), &ContextRead::default())
        .await
        .unwrap_err();
    assert!(matches!(&error, EngineError::List { .. }), "{error}");
}

#[tokio::test]
async fn a_group_that_lacks_a_field_it_is_asked_to_keep_gives_its_items_no_such_member() {
    let response = json!({"data": [{"mediaAssets": [asset("2", "Puerto")]}]});
    let items = read(&grouped(), response, &ContextRead::default()).await;
    assert_eq!(items.len(), 1);
    assert!(items[0].1.get("language").is_none(), "{}", items[0].1);
    // A property that reads the member is unknown, with a warning, like any field that is not there.
    let definition = grouped();
    let mut sources = Sources::new();
    sources.insert("item", items[0].1.clone());
    let mut warnings = Warnings::new();
    let observed = observe(&definition, &sources, "medias.hero", &mut warnings);
    assert_eq!(observed[0], ("language".to_owned(), Observed::Unknown));
    assert_eq!(warnings.len(), 1);
    // A kept field that is null is kept as null: the field is there, and not set.
    let response = json!({"data": [{"languageCode": null, "mediaAssets": [asset("2", "Puerto")]}]});
    let items = read(&grouped(), response, &ContextRead::default()).await;
    assert_eq!(items[0].1["language"], Value::Null);
}

#[tokio::test]
async fn a_property_reads_what_an_item_kept_as_a_field_of_the_item() {
    let definition = grouped();
    let items = read(&definition, three_languages(), &ContextRead::default()).await;
    let mut sources = Sources::new();
    sources.insert("item", items[1].1.clone());
    let mut warnings = Warnings::new();
    assert_eq!(
        observe(&definition, &sources, "medias.hero", &mut warnings),
        [
            ("language".to_owned(), Observed::Known(json!("es"))),
            ("altText".to_owned(), Observed::Known(json!("Puerto"))),
        ]
    );
    assert!(warnings.is_empty());
}

#[tokio::test]
async fn one_id_in_two_groups_fails_the_list_because_the_item_could_be_in_either() {
    let response = json!({"data": [
        group("es", vec![asset("2", "Puerto")]),
        group("fr", vec![asset("2", "Port")]),
    ]});
    let error = read_whole(&grouped(), response, &ContextRead::default())
        .await
        .unwrap_err();
    assert!(
        matches!(&error, EngineError::List { message, .. }
            if message.contains("`2`") && message.contains("two groups")),
        "{error}"
    );
}

#[tokio::test]
async fn an_id_that_a_left_out_group_shares_with_a_listed_one_is_no_clash() {
    // The source language's row is not an item of the kind, so it does not claim the ID.
    let response = json!({"data": [
        group("en", vec![asset("2", "Harbor")]),
        group("es", vec![asset("2", "Puerto")]),
    ]});
    let read = read_whole(&without_the_source_language(), response, &source("en"))
        .await
        .unwrap();
    assert_eq!(read.items.len(), 1);
    assert_eq!(read.items[0].item["language"], "es");
}

#[tokio::test]
async fn pages_of_groups_are_followed_and_a_group_split_across_pages_is_two_groups() {
    // A grouped list pages like any other: the cursor is read from the response, not from a group.
    let definition = Definition::from_yaml_str(
        "kind: media\nsection: medias\nparent: experience\nlabel:\n  from: item:/name\nlist:\n  op: GET badges/v1/universes/{universeId}/badges\n  params: { universeId: $experience.id }\n  groups: /data\n  items: /rows\n  keep: { owner: /owner }\n  id: /id\n  page: { param: cursor, next: /nextPageCursor }\nproperties:\n  owner:\n    type: string\n    read: item:/owner\n    read-only: true\n",
    )
    .unwrap();
    let (client, transport) = routed_client();
    transport.route_json_times(
        Method::Get,
        "universes/100/badges",
        200,
        json!({"data": [{"owner": "a", "rows": [{"id": 1}]}], "nextPageCursor": "next"}),
        1,
    );
    transport.route_json(
        Method::Get,
        "cursor=next",
        200,
        json!({"data": [{"owner": "a", "rows": [{"id": 2}]}, {"owner": "b", "rows": [{"id": 3}]}]}),
    );
    let mut warnings = Warnings::new();
    let items = list_items(
        &client,
        &definition,
        &CONTEXT,
        &ContextRead::default(),
        &mut warnings,
    )
    .await
    .unwrap();
    let found: Vec<(&str, &str)> = items
        .iter()
        .map(|i| (i.id.as_str(), i.item["owner"].as_str().unwrap_or("")))
        .collect();
    assert_eq!(found, [("1", "a"), ("2", "a"), ("3", "b")]);
}

#[tokio::test]
async fn a_flat_list_is_read_as_it_always_was() {
    let definition = media("  items: /data/[languageCode=es]/mediaAssets\n  id: /mediaAssetId\n");
    let items = read(&definition, three_languages(), &ContextRead::default()).await;
    let ids: Vec<&str> = items.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["2"]);
    // Nothing is kept: the item is the row Roblox gave.
    assert!(items[0].1.get("language").is_none());
}
