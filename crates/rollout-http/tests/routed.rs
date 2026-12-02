use rollout_http::testing::RoutedTransport;
use rollout_http::{HttpRequest, Method, Transport};
use serde_json::json;

fn get(url: &str) -> HttpRequest {
    HttpRequest::new(Method::Get, url)
}

#[tokio::test]
async fn first_matching_route_wins() {
    let transport = RoutedTransport::new();
    transport
        .route_json(Method::Get, "/a", 200, json!({"which": 1}))
        .route_json(Method::Get, "/a", 200, json!({"which": 2}));
    let response = transport.send(&get("https://x.test/a/b")).await.unwrap();
    assert_eq!(response.json().unwrap(), json!({"which": 1}));
    assert_eq!(
        response.headers,
        vec![("content-type".to_owned(), "application/json".to_owned())]
    );
    assert!(transport.unmatched().is_empty());
}

#[tokio::test]
async fn method_is_checked() {
    let transport = RoutedTransport::new();
    transport.route_json(Method::Post, "/a", 200, json!({}));
    let response = transport.send(&get("https://x.test/a")).await.unwrap();
    assert_eq!(response.status, 404);
    let ok = transport
        .send(&HttpRequest::new(Method::Post, "https://x.test/a"))
        .await
        .unwrap();
    assert_eq!(ok.status, 200);
}

#[tokio::test]
async fn unmatched_gives_404_and_is_recorded() {
    let transport = RoutedTransport::new();
    transport.route_bytes(
        Method::Get,
        "/file",
        200,
        vec![("x-a".to_owned(), "b".to_owned())],
        b"BYTES".to_vec(),
    );
    let hit = transport.send(&get("https://x.test/file")).await.unwrap();
    assert_eq!(hit.body, b"BYTES");
    assert_eq!(hit.headers, vec![("x-a".to_owned(), "b".to_owned())]);
    let miss = transport.send(&get("https://x.test/other")).await.unwrap();
    assert_eq!(miss.status, 404);
    assert_eq!(
        miss.json().unwrap(),
        json!({"errors": [{"code": 0, "message": "no route"}]})
    );
    assert_eq!(transport.requests().len(), 2);
    let unmatched = transport.unmatched();
    assert_eq!(unmatched.len(), 1);
    assert_eq!(unmatched[0].url, "https://x.test/other");
}

#[tokio::test]
async fn route_json_times_expires_and_falls_through() {
    let transport = RoutedTransport::new();
    transport
        .route_json_times(Method::Get, "/p", 200, json!({"v": "old"}), 2)
        .route_json(Method::Get, "/p", 200, json!({"v": "new"}));
    let mut seen = Vec::new();
    for _ in 0..4 {
        let response = transport.send(&get("https://x.test/p")).await.unwrap();
        seen.push(response.json().unwrap()["v"].clone());
    }
    assert_eq!(
        seen,
        [json!("old"), json!("old"), json!("new"), json!("new")]
    );

    let only = RoutedTransport::new();
    only.route_json_times(Method::Get, "/p", 200, json!({}), 1);
    assert_eq!(
        only.send(&get("https://x.test/p")).await.unwrap().status,
        200
    );
    assert_eq!(
        only.send(&get("https://x.test/p")).await.unwrap().status,
        404
    );
}

#[tokio::test]
async fn clones_share_routes_and_record() {
    let transport = RoutedTransport::new();
    let clone = transport.clone();
    clone.route_json(Method::Get, "/a", 200, json!({}));
    assert_eq!(
        transport
            .send(&get("https://x.test/a"))
            .await
            .unwrap()
            .status,
        200
    );
    transport.send(&get("https://x.test/z")).await.unwrap();
    assert_eq!(clone.requests().len(), 2);
    assert_eq!(clone.unmatched().len(), 1);
}
