use rollout_lenient::Warnings;
use serde_json::{Value, json};

use super::*;
use crate::testing::{client, definition, header};

const CONTEXT: ReadContext<'static> = ReadContext {
    experience_id: "100",
    parent_id: Some("100"),
};

fn pass_page(ids: &[i64], next: Option<&str>) -> Value {
    let items: Vec<Value> = ids
        .iter()
        .map(|id| json!({"gamePassId": id, "name": format!("Pass {id}")}))
        .collect();
    match next {
        Some(n) => json!({"gamePasses": items, "nextPageToken": n}),
        None => json!({"gamePasses": items}),
    }
}

#[tokio::test]
async fn list_one_page() {
    let (client, transport) = client();
    transport.push_json(200, pass_page(&[1, 2], None));
    let mut warnings = Warnings::new();
    let items = list_items(
        &client,
        &definition("pass"),
        &CONTEXT,
        &ContextRead::default(),
        &mut warnings,
    )
    .await
    .unwrap();
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["1", "2"]);
    assert_eq!(items[0].item["name"], "Pass 1");
    assert_eq!(transport.requests().len(), 1);
    assert!(transport.requests()[0].url.contains("/100/"));
    assert!(warnings.is_empty());
}

#[tokio::test]
async fn list_follows_pages_and_passes_the_cursor_on() {
    let (client, transport) = client();
    transport.push_json(200, pass_page(&[1], Some("abc")));
    transport.push_json(200, pass_page(&[2], Some("def")));
    transport.push_json(200, pass_page(&[3], Some("")));
    let mut warnings = Warnings::new();
    let items = list_items(
        &client,
        &definition("pass"),
        &CONTEXT,
        &ContextRead::default(),
        &mut warnings,
    )
    .await
    .unwrap();
    assert_eq!(items.len(), 3);
    let requests = transport.requests();
    assert_eq!(requests.len(), 3);
    assert!(!requests[0].url.contains("pageToken"));
    assert!(requests[1].url.contains("pageToken=abc"));
    assert!(requests[2].url.contains("pageToken=def"));
}

#[tokio::test]
async fn list_empty_object_is_no_items_without_warning() {
    let (client, transport) = client();
    transport.push_json(200, json!({}));
    let mut warnings = Warnings::new();
    let items = list_items(
        &client,
        &definition("pass"),
        &CONTEXT,
        &ContextRead::default(),
        &mut warnings,
    )
    .await
    .unwrap();
    assert!(items.is_empty());
    assert!(warnings.is_empty());
}

#[tokio::test]
async fn list_skips_an_item_without_an_id_with_a_warning() {
    let (client, transport) = client();
    transport.push_json(
        200,
        json!({"gamePasses": [{"name": "no id"}, {"gamePassId": 7, "name": "ok"}]}),
    );
    let mut warnings = Warnings::new();
    let items = list_items(
        &client,
        &definition("pass"),
        &CONTEXT,
        &ContextRead::default(),
        &mut warnings,
    )
    .await
    .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "7");
    assert_eq!(warnings.len(), 1);
}

#[tokio::test]
async fn list_stops_on_a_repeated_cursor() {
    let (client, transport) = client();
    transport.push_json(200, pass_page(&[1], Some("same")));
    transport.push_json(200, pass_page(&[2], Some("same")));
    let mut warnings = Warnings::new();
    let err = list_items(
        &client,
        &definition("pass"),
        &CONTEXT,
        &ContextRead::default(),
        &mut warnings,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&err, EngineError::List { kind, message }
        if kind == "pass" && message.contains("twice")),
        "{err}"
    );
}

#[tokio::test]
async fn an_empty_page_at_a_cursor_already_seen_ends_the_list() {
    // The secrets list does this with no secrets: every page is empty and carries the cursor "n".
    let (client, transport) = client();
    transport.push_json(200, pass_page(&[], Some("n")));
    transport.push_json(200, pass_page(&[], Some("n")));
    let mut warnings = Warnings::new();
    let items = list_items(
        &client,
        &definition("pass"),
        &CONTEXT,
        &ContextRead::default(),
        &mut warnings,
    )
    .await
    .unwrap();
    assert!(items.is_empty());
    assert_eq!(transport.requests().len(), 2);
}

#[tokio::test]
async fn items_then_an_empty_page_at_the_same_cursor_keeps_the_items() {
    let (client, transport) = client();
    transport.push_json(200, pass_page(&[1, 2], Some("n")));
    transport.push_json(200, pass_page(&[], Some("n")));
    let mut warnings = Warnings::new();
    let items = list_items(
        &client,
        &definition("pass"),
        &CONTEXT,
        &ContextRead::default(),
        &mut warnings,
    )
    .await
    .unwrap();
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["1", "2"]);
    assert_eq!(transport.requests().len(), 2);
}

#[tokio::test]
async fn list_failure_is_an_error() {
    let (client, transport) = client();
    transport.push_json(500, json!({"code": "INTERNAL", "message": "boom"}));
    let mut warnings = Warnings::new();
    let err = list_items(
        &client,
        &definition("pass"),
        &CONTEXT,
        &ContextRead::default(),
        &mut warnings,
    )
    .await
    .unwrap_err();
    assert!(matches!(&err, EngineError::List { message, .. } if message.contains("HTTP 500")));
}

#[tokio::test]
async fn read_two_sources_succeeding() {
    let (client, transport) = client();
    transport.push_json(200, json!({"visibility": "PUBLIC"}));
    transport.push_json(200, json!({"isActive": true}));
    let mut warnings = Warnings::new();
    let names = vec!["cloud".to_owned(), "public".to_owned()];
    let sources = read_sources(
        &client,
        &definition("experience"),
        "100",
        &CONTEXT,
        &ContextRead::default(),
        None,
        &names,
        &mut warnings,
    )
    .await;
    assert_eq!(sources.get("cloud"), Some(&json!({"visibility": "PUBLIC"})));
    assert_eq!(sources.get("public"), Some(&json!({"isActive": true})));
    assert_eq!(transport.requests().len(), 2);
}

#[tokio::test]
async fn read_records_a_403_and_keeps_going() {
    let (client, transport) = client();
    transport.push_json(
        403,
        json!({"code": "PERMISSION_DENIED", "message": "no scope"}),
    );
    transport.push_json(200, json!({"isActive": false}));
    let mut warnings = Warnings::new();
    let names = vec!["cloud".to_owned(), "public".to_owned()];
    let sources = read_sources(
        &client,
        &definition("experience"),
        "100",
        &CONTEXT,
        &ContextRead::default(),
        None,
        &names,
        &mut warnings,
    )
    .await;
    let reason = sources.failure("cloud").unwrap();
    assert!(reason.starts_with("HTTP 403: "), "{reason}");
    assert!(reason.contains("no scope"), "{reason}");
    assert_eq!(sources.get("public"), Some(&json!({"isActive": false})));
}

#[tokio::test]
async fn read_anonymous_source_sends_no_credential() {
    let (client, transport) = client();
    transport.push_json(200, json!({"name": "Badge"}));
    let mut warnings = Warnings::new();
    let names = vec!["main".to_owned()];
    let sources = read_sources(
        &client,
        &definition("badge"),
        "55",
        &CONTEXT,
        &ContextRead::default(),
        None,
        &names,
        &mut warnings,
    )
    .await;
    assert!(sources.get("main").is_some());
    let requests = transport.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(header(&requests[0], "x-api-key"), None);
    assert_eq!(header(&requests[0], "cookie"), None);
}

#[tokio::test]
async fn read_non_json_body_is_a_failure() {
    let (client, transport) = client();
    transport.push_response(
        200,
        vec![("content-type".to_owned(), "text/plain".to_owned())],
        "hello",
    );
    let mut warnings = Warnings::new();
    let names = vec!["main".to_owned()];
    let sources = read_sources(
        &client,
        &definition("badge"),
        "55",
        &CONTEXT,
        &ContextRead::default(),
        None,
        &names,
        &mut warnings,
    )
    .await;
    assert_eq!(sources.failure("main"), Some("the response was not JSON"));
}

#[tokio::test]
async fn read_item_source_is_given_without_a_call() {
    let (client, transport) = client();
    let item = json!({"name": "From the list"});
    let mut warnings = Warnings::new();
    let sources = read_sources(
        &client,
        &definition("pass"),
        "9",
        &CONTEXT,
        &ContextRead::default(),
        Some(&item),
        &[],
        &mut warnings,
    )
    .await;
    assert_eq!(sources.get("item"), Some(&item));
    assert!(transport.requests().is_empty());
}

#[tokio::test]
async fn read_calls_only_the_named_sources() {
    let (client, transport) = client();
    transport.push_json(200, json!({"isActive": true}));
    let mut warnings = Warnings::new();
    let names = vec!["public".to_owned()];
    let sources = read_sources(
        &client,
        &definition("experience"),
        "100",
        &CONTEXT,
        &ContextRead::default(),
        None,
        &names,
        &mut warnings,
    )
    .await;
    assert!(sources.get("public").is_some());
    assert!(sources.get("cloud").is_none());
    assert_eq!(sources.failure("cloud"), None);
    assert_eq!(transport.requests().len(), 1);
}

#[test]
fn a_fresh_value_whose_selection_matches_nothing_says_what_was_looked_for() {
    let mut sources = Sources::new();
    sources.insert("main", json!({"data": [{"id": 1, "name": "a"}]}));
    let read = |pointer: &str| ReadRef {
        source: "main".to_owned(),
        pointer: pointer.to_owned(),
    };
    assert_eq!(
        fresh_from(&sources, &read("/data/[id=1]/name")),
        Ok(json!("a"))
    );
    assert_eq!(
        fresh_from(&sources, &read("/data/[id=4242]/name")),
        Err(
            "the field `/data/[id=4242]/name` is not in the response: no element of /data has id 4242"
                .to_owned()
        )
    );
    // A plain missing field is said as before.
    assert_eq!(
        fresh_from(&sources, &read("/other")),
        Err("the field `/other` is not in the response".to_owned())
    );
}

#[test]
fn an_unread_property_says_what_a_selection_looked_for() {
    let definition = definition("pass");
    let property = definition.property("name").unwrap();
    let mut sources = Sources::new();
    sources.insert("main", json!({}));
    // `name` is read by a plain pointer: nothing to say about a selection.
    assert_eq!(
        unread_reason(property, &sources),
        "the live value could not be read"
    );
}

// Round 8, fix 3: a list ends at a missing or null cursor, or at an empty page whose cursor was
// already used or returned in this read. A cursor that cannot be read fails the list.

fn secret_page(ids: &[&str], next: Value) -> Value {
    let items: Vec<Value> = ids
        .iter()
        .map(|id| json!({"id": id, "domain": "example.com"}))
        .collect();
    json!({"secrets": items, "nextPageCursor": next})
}

async fn list_secrets(client: &crate::testing::TestClient) -> Result<Vec<LiveItem>, EngineError> {
    list_items(
        client,
        &definition("secret"),
        &CONTEXT,
        &ContextRead::default(),
        &mut Warnings::new(),
    )
    .await
}

#[test]
fn the_page_key_last_is_gone() {
    // `last: empty` was a round 7 key: an unknown key under `page` is an error like any other.
    assert!(
        include_str!("../../../../resources/secret.yml")
            .lines()
            .all(|line| !line.trim_start().starts_with("page:") || !line.contains("last:")),
        "secret.yml must not carry `last`"
    );
}

#[tokio::test]
async fn a_cursor_that_is_not_text_fails_the_list_instead_of_ending_it() {
    for bad in [
        json!({"token": "page2"}),
        json!(7),
        json!(["a"]),
        json!(true),
    ] {
        let (client, transport) = client();
        transport.push_json(200, secret_page(&["OTHER"], bad.clone()));
        let err = list_secrets(&client).await.unwrap_err();
        assert!(
            matches!(&err, EngineError::List { message, .. }
                if message.contains("the next-page cursor could not be read")),
            "{bad}: {err}"
        );
        assert!(
            err.to_string().starts_with("could not list secret: "),
            "{err}"
        );
        assert_eq!(transport.requests().len(), 1);
        // And `list_read`, which removals use, fails the same way: it proves no absence.
        let (client, transport) = crate::testing::client();
        transport.push_json(200, secret_page(&["OTHER"], bad.clone()));
        let read = list_read(
            &client,
            &definition("secret"),
            &CONTEXT,
            &ContextRead::default(),
            &mut Warnings::new(),
        )
        .await;
        assert!(read.is_err(), "{bad}: {read:?}");
    }
}

#[tokio::test]
async fn a_missing_or_null_cursor_is_the_end() {
    for page in [
        json!({"secrets": [{"id": "S1"}]}),
        json!({"secrets": [{"id": "S1"}], "nextPageCursor": null}),
        json!({"secrets": [{"id": "S1"}], "nextPageCursor": ""}),
    ] {
        let (client, transport) = client();
        transport.push_json(200, page);
        let items = list_secrets(&client).await.unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(transport.requests().len(), 1);
    }
}

#[tokio::test]
async fn an_empty_page_with_a_new_cursor_is_followed_and_the_item_after_it_is_found() {
    let (client, transport) = client();
    transport.push_json(200, secret_page(&[], json!("c1")));
    transport.push_json(200, secret_page(&[], json!("c2")));
    transport.push_json(200, secret_page(&["S1"], Value::Null));
    let items = list_secrets(&client).await.unwrap();
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["S1"]);
    assert_eq!(transport.requests().len(), 3);
}

#[tokio::test]
async fn an_empty_page_whose_cursor_was_already_used_ends_the_list_without_error() {
    // Seen live for a project with no secrets: every page is empty and carries the same cursor.
    let (client, transport) = client();
    transport.push_json(200, secret_page(&[], json!("C")));
    transport.push_json(200, secret_page(&[], json!("C")));
    let mut warnings = Warnings::new();
    let items = list_items(
        &client,
        &definition("secret"),
        &CONTEXT,
        &ContextRead::default(),
        &mut warnings,
    )
    .await
    .unwrap();
    assert!(items.is_empty());
    assert_eq!(transport.requests().len(), 2);
    assert!(warnings.is_empty());
}

#[tokio::test]
async fn the_live_sequence_with_one_secret_ends_without_error_after_three_requests() {
    // Followed by hand on 2026-12-01 at 18:35, for seven pages: the first page has the secret and
    // a cursor; the page at that cursor is empty and has another; the page at that one is the
    // first page again, with the secret and the first cursor. The list goes round.
    let (client, transport) = client();
    transport.push_json(200, secret_page(&["S1"], json!("c1")));
    transport.push_json(200, secret_page(&[], json!("c3")));
    transport.push_json(200, secret_page(&["S1"], json!("c1")));
    let items = list_secrets(&client).await.unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["S1"],
        "the secret is listed once, though Roblox returned it twice"
    );
    assert_eq!(transport.requests().len(), 3);
}

/// A list that goes round, with its items on more than one page: it ends when a cursor comes
/// back with nothing that was not already listed.
#[tokio::test]
async fn a_list_that_goes_round_is_read_once_and_ends_where_it_began() {
    let (client, transport) = client();
    transport.push_json(200, secret_page(&["S1"], json!("c1")));
    transport.push_json(200, secret_page(&["S2"], json!("c2")));
    transport.push_json(200, secret_page(&[], json!("c3")));
    transport.push_json(200, secret_page(&["S1"], json!("c1")));
    let items = list_secrets(&client).await.unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["S1", "S2"]
    );
    assert_eq!(transport.requests().len(), 4);
}

/// Two rows of one list can share an ID and still be two rows: among the translators a user and
/// a group can. Only a row that is the same in every field is the row already listed.
#[tokio::test]
async fn two_rows_with_one_id_that_differ_elsewhere_are_both_listed() {
    let (client, transport) = client();
    transport.push_json(
        200,
        json!({"secrets": [{"id": "7", "domain": "a.example"}, {"id": "7", "domain": "b.example"}], "nextPageCursor": null}),
    );
    let items = list_secrets(&client).await.unwrap();
    assert_eq!(items.len(), 2);
}

/// A row Roblox returns twice under cursors not seen before is one item, and the list goes on.
#[tokio::test]
async fn an_item_returned_twice_is_listed_once() {
    let (client, transport) = client();
    transport.push_json(200, secret_page(&["S1", "S2"], json!("c1")));
    transport.push_json(200, secret_page(&["S2", "S3"], json!("c2")));
    transport.push_json(200, secret_page(&["S3"], Value::Null));
    let items = list_secrets(&client).await.unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["S1", "S2", "S3"]
    );
    assert_eq!(transport.requests().len(), 3);
}

#[tokio::test]
async fn a_cursor_that_comes_back_with_items_is_still_a_loop() {
    let (client, transport) = client();
    transport.push_json(200, secret_page(&["S1"], json!("same")));
    transport.push_json(200, secret_page(&["S2"], json!("same")));
    let err = list_secrets(&client).await.unwrap_err();
    assert!(
        matches!(&err, EngineError::List { message, .. } if message.contains("twice")),
        "{err}"
    );
}

#[tokio::test]
async fn a_list_that_never_ends_is_stopped_at_the_page_cap() {
    let (client, transport) = client();
    for n in 0..(MAX_PAGES + 1) {
        transport.push_json(200, secret_page(&[], json!(format!("c{n}"))));
    }
    let err = list_secrets(&client).await.unwrap_err();
    assert!(
        matches!(&err, EngineError::List { message, .. } if message.contains("pages")),
        "{err}"
    );
    assert_eq!(transport.requests().len(), MAX_PAGES);
}

#[tokio::test]
async fn list_items_whole_fails_when_a_row_of_the_kind_has_no_usable_id() {
    let (client, transport) = client();
    transport.push_json(200, json!({"secrets": [{"id": {"x": 1}}]}));
    let err = list_items_whole(
        &client,
        &definition("secret"),
        &CONTEXT,
        &ContextRead::default(),
        &mut Warnings::new(),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&err, EngineError::List { message, .. } if message.contains("no usable ID")),
        "{err}"
    );
    // `list_items` keeps skipping such a row, for the callers that only want what can be used.
    let (client, transport) = crate::testing::client();
    transport.push_json(200, json!({"secrets": [{"id": {"x": 1}}, {"id": "S1"}]}));
    assert_eq!(list_secrets(&client).await.unwrap().len(), 1);
    // A page with no list at all is no items, as Roblox leaves out an empty list.
    let (client, transport) = crate::testing::client();
    transport.push_json(200, json!({}));
    let items = list_items_whole(
        &client,
        &definition("secret"),
        &CONTEXT,
        &ContextRead::default(),
        &mut Warnings::new(),
    )
    .await
    .unwrap();
    assert!(items.is_empty());
    // A row that is not one of the kind's and has no usable ID does not matter.
    let (client, transport) = crate::testing::client();
    transport.push_json(
        200,
        json!({"secrets": [{"id": "S1"}, {"id": {"x": 1}, "domain": "other"}]}),
    );
    let mut definition = definition("secret");
    if let Some(list) = definition.list.as_mut() {
        list.except = vec![("/domain".to_owned(), json!("other"))];
    }
    let items = list_items_whole(
        &client,
        &definition,
        &CONTEXT,
        &ContextRead::default(),
        &mut Warnings::new(),
    )
    .await
    .unwrap();
    assert_eq!(items.len(), 1);
}
