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

// Round 7, fix 13: a list whose last page still has a cursor.

fn secret_page(ids: &[&str], next: &str) -> Value {
    let items: Vec<Value> = ids
        .iter()
        .map(|id| json!({"id": id, "domain": "example.com"}))
        .collect();
    json!({"secrets": items, "nextPageCursor": next})
}

fn secret_list_without_last_empty() -> rollout_resources::Definition {
    let mut definition = definition("secret");
    if let Some(list) = definition.list.as_mut()
        && let Some(page) = list.page.as_mut()
    {
        page.last_empty = false;
    }
    definition
}

#[tokio::test]
async fn a_list_that_says_its_last_page_has_a_cursor_ends_at_the_first_empty_page() {
    let (client, transport) = client();
    assert!(
        definition("secret")
            .list
            .as_ref()
            .and_then(|l| l.page.as_ref())
            .is_some_and(|p| p.last_empty),
        "the secrets list says so"
    );
    transport.push_json(200, secret_page(&["S1"], "c1"));
    transport.push_json(200, secret_page(&[], "c2"));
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
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["S1"]);
    assert_eq!(transport.requests().len(), 2);
    assert!(warnings.is_empty());
}

#[tokio::test]
async fn an_empty_first_page_with_a_cursor_gives_no_items_and_no_error() {
    let (client, transport) = client();
    transport.push_json(200, secret_page(&[], "c1"));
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
    assert_eq!(transport.requests().len(), 1);
}

#[tokio::test]
async fn without_last_empty_an_empty_page_with_a_new_cursor_is_followed_as_before() {
    let (client, transport) = client();
    transport.push_json(200, secret_page(&["S1"], "c1"));
    transport.push_json(200, secret_page(&[], "c2"));
    // The cursor repeats at an empty page: today's rule ends the list there.
    transport.push_json(200, secret_page(&[], "c2"));
    let mut warnings = Warnings::new();
    let items = list_items(
        &client,
        &secret_list_without_last_empty(),
        &CONTEXT,
        &ContextRead::default(),
        &mut warnings,
    )
    .await
    .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(transport.requests().len(), 3);
    // And a cursor that comes back twice with items is still an error, for every list.
    let (second, transport) = crate::testing::client();
    transport.push_json(200, secret_page(&["S1"], "same"));
    transport.push_json(200, secret_page(&["S2"], "same"));
    let err = list_items(
        &second,
        &definition("secret"),
        &CONTEXT,
        &ContextRead::default(),
        &mut Warnings::new(),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&err, EngineError::List { message, .. } if message.contains("twice")),
        "{err}"
    );
}
