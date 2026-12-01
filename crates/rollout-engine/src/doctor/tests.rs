use rollout_http::TransportError;
use rollout_resources::builtin;

use super::*;
use crate::testing::{COOKIE, KEY, client, definition, header};

fn embedded_spec() -> Spec {
    Spec::embedded().unwrap()
}

fn find_op<'a>(uses: &'a [OperationUse], id: &str) -> &'a OperationUse {
    uses.iter()
        .find(|u| u.operation == id)
        .unwrap_or_else(|| panic!("expected operation `{id}` in {uses:?}"))
}

fn pos_op(uses: &[OperationUse], id: &str) -> usize {
    uses.iter()
        .position(|u| u.operation == id)
        .unwrap_or_else(|| panic!("expected operation `{id}` in {uses:?}"))
}

fn sections(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap()
}

fn check_message(check: &Check) -> &str {
    match check {
        Check::Ok(msg) | Check::Failed(msg) | Check::NotRun(msg) => msg,
    }
}

#[test]
fn operations_used_on_builtin_definitions() {
    let spec = embedded_spec();
    let definitions = builtin().unwrap();
    let uses = operations_used(&definitions, &spec);

    assert!(!uses.is_empty());
    assert!(uses.iter().all(|u| u.known));

    let cloud_exp = &spec
        .operation("GET apis/cloud/v2/universes/{universeId}")
        .unwrap()
        .id;
    let place_list = &spec
        .operation("GET develop/v1/universes/{universeId}/places")
        .unwrap()
        .id;
    let pass_list = &spec
        .operation("GET apis/game-passes/v1/universes/{universeId}/game-passes/creator")
        .unwrap()
        .id;
    let badge_list = &spec
        .operation("GET badges/v1/universes/{universeId}/badges")
        .unwrap()
        .id;
    let badge_read = &spec.operation("GET badges/v1/badges/{badgeId}").unwrap().id;
    let product_thumb = &spec
        .operation("GET thumbnails/v1/developer-products/icons")
        .unwrap()
        .id;
    let asset_delivery = &spec
        .operation("GET apis/asset-delivery-api/v1/assetId/{assetId}")
        .unwrap()
        .id;

    // Cloud v2 experience read is Key and first in definition order.
    let exp_use = find_op(&uses, cloud_exp);
    assert_eq!(exp_use.auth, AuthNeed::Key);
    assert_eq!(exp_use.used_by, vec!["experience (source cloud)"]);
    assert_eq!(uses[0].operation, *cloud_exp);

    // `used_by` wording for a list, a source, and an import.
    assert_eq!(find_op(&uses, place_list).used_by, vec!["place (list)"]);
    assert_eq!(find_op(&uses, pass_list).used_by, vec!["pass (list)"]);
    assert_eq!(
        find_op(&uses, badge_read).used_by,
        vec!["badge (source main)"]
    );
    assert_eq!(
        find_op(&uses, product_thumb).used_by,
        vec!["product.icon (import)"]
    );

    // Sources, lists, and imports marked `anonymous: true` are Public whatever the spec says.
    assert_eq!(find_op(&uses, badge_list).auth, AuthNeed::Public);
    assert_eq!(find_op(&uses, badge_read).auth, AuthNeed::Public);
    assert_eq!(find_op(&uses, product_thumb).auth, AuthNeed::Public);

    // An operation shared across kinds appears once with all users sorted.
    assert_eq!(
        uses.iter()
            .filter(|u| u.operation == *asset_delivery)
            .count(),
        1
    );
    assert_eq!(
        find_op(&uses, asset_delivery).used_by,
        vec![
            "badge.icon (import)",
            "pass.icon (import)",
            "place.file (import)",
            "product.icon (import)",
        ]
    );

    // Order of first use follows definition order (experience, place, pass, product, badge).
    assert!(pos_op(&uses, cloud_exp) < pos_op(&uses, place_list));
    assert!(pos_op(&uses, place_list) < pos_op(&uses, asset_delivery));
    assert!(pos_op(&uses, asset_delivery) < pos_op(&uses, pass_list));
    assert!(pos_op(&uses, pass_list) < pos_op(&uses, badge_list));
}

#[test]
fn unknown_operation_is_reported_as_not_known() {
    let spec = embedded_spec();
    let def = Definition::from_yaml_str(
        "
kind: widget
singleton: true
read:
  main:
    op: GET nonexistent/v1/things/{id}
properties:
  name:
    type: string
    read: main:/name
",
    )
    .unwrap();

    let uses = operations_used(&[def], &spec);
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].operation, "GET nonexistent/v1/things/{id}");
    assert!(!uses[0].known);
    assert!(uses[0].scopes.is_empty());
    assert_eq!(uses[0].used_by, vec!["widget (source main)"]);
}

#[test]
fn scopes_needed_sorted_deduplicated_and_empty_for_public() {
    let custom_spec = Spec::from_value(json!({
        "servers": [{"url": "https://apis.roblox.com"}],
        "paths": {
            "/v1/alpha": {
                "get": {
                    "security": [{"roblox-api-key": []}],
                    "x-roblox-scopes": [{"name": "z:read"}, {"name": "a:read"}]
                }
            },
            "/v1/beta": {
                "get": {
                    "security": [{"roblox-api-key": []}],
                    "x-roblox-scopes": [{"name": "m:read"}, {"name": "a:read"}]
                }
            },
            "/v1/open": {
                "get": {}
            },
            "/v1/secret": {
                "get": {
                    "security": [{"roblox-legacy-cookie": []}]
                }
            }
        }
    }))
    .unwrap();

    let def = Definition::from_yaml_str(
        "
kind: widget
singleton: true
read:
  a:
    op: GET apis/v1/alpha
  b:
    op: GET apis/v1/beta
  c:
    op: GET apis/v1/open
  d:
    op: GET apis/v1/secret
properties:
  x:
    type: string
    read: a:/x
",
    )
    .unwrap();

    let uses = operations_used(&[def], &custom_spec);
    assert_eq!(
        find_op(&uses, "GET apis/v1/alpha").scopes,
        vec!["a:read", "z:read"]
    );
    assert_eq!(scopes_needed(&uses), vec!["a:read", "m:read", "z:read"]);

    let spec = embedded_spec();
    let public_def = Definition::from_yaml_str(
        "
kind: openThing
singleton: true
read:
  open:
    op: GET thumbnails/v1/badges/icons
  anon:
    op: GET badges/v1/badges/{badgeId}
    anonymous: true
properties:
  x:
    type: string
    read: open:/x
",
    )
    .unwrap();
    let public_uses = operations_used(&[public_def], &spec);
    assert!(scopes_needed(&public_uses).is_empty());

    let builtin_uses = operations_used(&builtin().unwrap(), &spec);
    let builtin_scopes = scopes_needed(&builtin_uses);
    assert!(!builtin_scopes.is_empty());
    assert!(builtin_scopes.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn cookie_properties_alternatives_and_anonymous() {
    let spec = embedded_spec();
    let cookie_op = spec
        .operation("GET badges/v1/badges/{badgeId}")
        .unwrap()
        .id
        .clone();

    let def = Definition::from_yaml_str(
        "
kind: sample
singleton: true
read:
  cookie:
    op: GET badges/v1/badges/{badgeId}
  cookie2:
    op: GET users/v1/users/authenticated
  key:
    op: GET apis/cloud/v2/universes/{universeId}
  anon:
    op: GET badges/v1/badges/{badgeId}
    anonymous: true
properties:
  onlyCookie:
    type: string
    read: cookie:/a
  bothCookie:
    type: string
    read:
      - cookie:/a
      - cookie2:/b
  fallbackKey:
    type: string
    read:
      - cookie:/a
      - key:/b
  keyFirst:
    type: string
    read:
      - key:/a
      - cookie:/b
  anonCookie:
    type: string
    read: anon:/a
  noRead:
    type: string
",
    )
    .unwrap();

    let found = cookie_properties(&[def], &spec, None);
    assert_eq!(
        found,
        vec![
            CookieProperty {
                kind: "sample".to_owned(),
                property: "onlyCookie".to_owned(),
                operation: cookie_op.clone(),
            },
            CookieProperty {
                kind: "sample".to_owned(),
                property: "bothCookie".to_owned(),
                operation: cookie_op,
            },
        ]
    );
}

#[test]
fn cookie_properties_flags_item_source_and_only_filter() {
    let spec = embedded_spec();
    let cookie_op = spec
        .operation("GET badges/v1/badges/{badgeId}")
        .unwrap()
        .id
        .clone();

    let def = Definition::from_yaml_str(
        "
kind: widget
section: widgets
label:
  from: key:/name
list:
  op: GET badges/v1/badges/{badgeId}
  items: /data
  id: /id
read:
  key:
    op: GET apis/cloud/v2/universes/{universeId}
  cookie:
    op: GET badges/v1/badges/{badgeId}
properties:
  fromItem:
    type: string
    read: item:/name
  mixedFlags:
    type: flags
    members:
      a: key:/a
      b: cookie:/b
  keyFlags:
    type: flags
    members:
      a: key:/a
      b: key:/b
  plainKey:
    type: string
    read: key:/x
",
    )
    .unwrap();

    let all = cookie_properties(std::slice::from_ref(&def), &spec, None);
    assert_eq!(
        all,
        vec![
            CookieProperty {
                kind: "widget".to_owned(),
                property: "fromItem".to_owned(),
                operation: cookie_op.clone(),
            },
            CookieProperty {
                kind: "widget".to_owned(),
                property: "mixedFlags".to_owned(),
                operation: cookie_op.clone(),
            },
        ]
    );

    let only = vec![("widget".to_owned(), "mixedFlags".to_owned())];
    let filtered = cookie_properties(std::slice::from_ref(&def), &spec, Some(&only));
    assert_eq!(
        filtered,
        vec![CookieProperty {
            kind: "widget".to_owned(),
            property: "mixedFlags".to_owned(),
            operation: cookie_op,
        }]
    );

    let other_only = vec![("other".to_owned(), "fromItem".to_owned())];
    assert!(cookie_properties(&[def], &spec, Some(&other_only)).is_empty());

    // An anonymous or API-key list makes `item` non-cookie.
    let anon_list = Definition::from_yaml_str(
        "
kind: anonWidget
section: anonWidgets
label:
  from: item:/name
list:
  op: GET badges/v1/badges/{badgeId}
  anonymous: true
  items: /data
  id: /id
read:
  key:
    op: GET apis/cloud/v2/universes/{universeId}
properties:
  fromItem:
    type: string
    read: item:/name
",
    )
    .unwrap();
    let key_list = Definition::from_yaml_str(
        "
kind: keyWidget
section: keyWidgets
label:
  from: item:/name
list:
  op: GET apis/cloud/v2/universes/{universeId}
  items: /data
  id: /id
read:
  key:
    op: GET apis/cloud/v2/universes/{universeId}
properties:
  fromItem:
    type: string
    read: item:/name
",
    )
    .unwrap();
    assert!(cookie_properties(&[anon_list, key_list], &spec, None).is_empty());
}

#[test]
fn properties_set_singleton_labelled_nested_and_ignored() {
    let definitions = vec![definition("experience"), definition("pass")];
    let project_sections = sections(json!({
        "experience": {
            "visibility": "public",
            "socialLinks": {
                "discord": {
                    "title": "Join us",
                    "uri": "https://discord.gg/example"
                }
            },
            "unknownProp": 42,
            "extra": {"futureField": true}
        },
        "passes": {
            "vip": {
                "name": "VIP",
                "price": 100,
                "extra": {"nested": "ignored"},
                "bogus": "unknown"
            },
            "pro": {
                "name": "Pro",
                "trial": true,
                "extra": {}
            }
        },
        "unknownSection": {
            "item": {"name": "ignored"}
        }
    }));

    let found = properties_set(&definitions, &project_sections);
    assert_eq!(
        found,
        vec![
            ("experience".to_owned(), "visibility".to_owned()),
            (
                "experience".to_owned(),
                "socialLinks.discord.title".to_owned()
            ),
            (
                "experience".to_owned(),
                "socialLinks.discord.uri".to_owned()
            ),
            ("pass".to_owned(), "name".to_owned()),
            ("pass".to_owned(), "price".to_owned()),
            ("pass".to_owned(), "trial".to_owned()),
        ]
    );
}

#[tokio::test]
async fn check_credentials_api_key_statuses() {
    // 200 OK
    let (c, transport) = client();
    transport.push_json(200, json!({"displayName": "My Game"}));
    let report = check_credentials(&c, "100", true, false, CookiePolicy::Allow).await;
    assert!(matches!(&report.api_key, Check::Ok(msg) if msg.contains("readable")));
    assert!(matches!(report.cookie, Check::NotRun(_)));
    let reqs = transport.requests();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].url.ends_with("/cloud/v2/universes/100"));
    assert_eq!(header(&reqs[0], "x-api-key"), Some(KEY));
    assert_eq!(header(&reqs[0], "cookie"), None);

    // 401 Unauthorized
    let (c, transport) = client();
    transport.push_json(401, json!({"message": "Invalid API Key"}));
    let report = check_credentials(&c, "100", true, false, CookiePolicy::Allow).await;
    assert!(matches!(&report.api_key, Check::Failed(msg) if msg.contains("not valid")));

    // 403 Forbidden
    let (c, transport) = client();
    transport.push_json(403, json!({"message": "Forbidden"}));
    let report = check_credentials(&c, "100", true, false, CookiePolicy::Allow).await;
    assert!(
        matches!(&report.api_key, Check::Failed(msg) if msg.contains("works") && msg.contains("100"))
    );

    // 404 Not Found
    let (c, transport) = client();
    transport.push_json(404, json!({"message": "Not found"}));
    let report = check_credentials(&c, "100", true, false, CookiePolicy::Allow).await;
    assert!(
        matches!(&report.api_key, Check::Failed(msg) if msg.contains("works") && msg.contains("100"))
    );
}

#[tokio::test]
async fn check_credentials_cookie_statuses() {
    // 200 OK
    let (c, transport) = client();
    transport.push_json(
        200,
        json!({"id": 12345678, "name": "SecretUser", "displayName": "Secret Display"}),
    );
    let report = check_credentials(&c, "100", false, true, CookiePolicy::Allow).await;
    assert!(matches!(report.api_key, Check::NotRun(_)));
    assert!(matches!(&report.cookie, Check::Ok(msg) if msg.contains("valid")));
    let reqs = transport.requests();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].url.ends_with("/v1/users/authenticated"));
    assert_eq!(header(&reqs[0], "x-api-key"), None);
    assert!(header(&reqs[0], "cookie").is_some());

    // 401 Unauthorized
    let (c, transport) = client();
    transport.push_json(401, json!({"errors": [{"message": "Unauthorized"}]}));
    let report = check_credentials(&c, "100", false, true, CookiePolicy::Allow).await;
    assert!(matches!(&report.cookie, Check::Failed(msg) if msg.contains("not valid")));
}

#[tokio::test]
async fn check_credentials_not_run_when_unset_or_key_only() {
    // Neither credential set: no requests made.
    let (c, transport) = client();
    let report = check_credentials(&c, "100", false, false, CookiePolicy::Allow).await;
    assert!(matches!(report.api_key, Check::NotRun(_)));
    assert!(matches!(report.cookie, Check::NotRun(_)));
    assert!(transport.requests().is_empty());

    // Key-only policy: cookie is NotRun and no cookie request is made even when has_cookie is true.
    let (c, transport) = client();
    let c = c.with_cookie_policy(CookiePolicy::KeyOnly);
    transport.push_json(200, json!({"displayName": "My Game"}));
    let report = check_credentials(&c, "100", true, true, CookiePolicy::KeyOnly).await;
    assert!(matches!(report.api_key, Check::Ok(_)));
    assert!(matches!(report.cookie, Check::NotRun(_)));
    let reqs = transport.requests();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].url.ends_with("/cloud/v2/universes/100"));
}

#[tokio::test]
async fn check_credentials_network_failure() {
    let (c, transport) = client();
    transport.push_error(TransportError::Connect("connection refused".to_owned()));
    transport.push_error(TransportError::Timeout);

    let report = check_credentials(&c, "100", true, true, CookiePolicy::Allow).await;
    assert!(
        matches!(&report.api_key, Check::Failed(msg) if msg.contains("connection refused")),
        "{:?}",
        report.api_key
    );
    assert!(
        matches!(&report.cookie, Check::Failed(msg) if msg.contains("timed out")),
        "{:?}",
        report.cookie
    );
}

#[tokio::test]
async fn check_credentials_never_leaks_secrets_or_user_identity() {
    let user_id = "987654321";
    let user_name = "PrivateAccountName";
    let display_name = "PrivateDisplayName";

    // Success case: must not include key, cookie, user name, display name, or user ID.
    let (c, transport) = client();
    transport.push_json(200, json!({"displayName": "Game"}));
    transport.push_json(
        200,
        json!({"id": 987654321, "name": user_name, "displayName": display_name}),
    );
    let ok_report = check_credentials(&c, "100", true, true, CookiePolicy::Allow).await;

    // Server error echoing credentials back: must still be redacted.
    let (c, transport) = client();
    transport.push_json(500, json!({"message": format!("echo {KEY} {COOKIE}")}));
    transport.push_json(500, json!({"message": format!("echo {KEY} {COOKIE}")}));
    let err_report = check_credentials(&c, "100", true, true, CookiePolicy::Allow).await;

    for msg in [
        check_message(&ok_report.api_key),
        check_message(&ok_report.cookie),
        check_message(&err_report.api_key),
        check_message(&err_report.cookie),
    ] {
        for forbidden in [KEY, COOKIE, user_id, user_name, display_name] {
            assert!(
                !msg.contains(forbidden),
                "message `{msg}` leaked `{forbidden}`"
            );
        }
    }
}

#[test]
fn doctor_report_healthy_clean_and_each_failure_reason() {
    let clean = DoctorReport {
        operations: vec![OperationUse {
            operation: "GET apis/cloud/v2/universes/{universeId}".to_owned(),
            used_by: vec!["experience (source cloud)".to_owned()],
            auth: AuthNeed::Key,
            scopes: vec!["universe:read".to_owned()],
            known: true,
        }],
        scopes: vec!["universe:read".to_owned()],
        cookie_properties: Vec::new(),
        unknown_operations: Vec::new(),
        credentials: Some(CredentialReport {
            api_key: Check::Ok("experience 100 is readable".to_owned()),
            cookie: Check::NotRun("ROBLOSECURITY is not set".to_owned()),
        }),
    };
    assert!(clean.healthy(false));
    assert!(clean.healthy(true));

    let mut without_creds = clean.clone();
    without_creds.credentials = None;
    assert!(without_creds.healthy(false));

    // Reason 1: unknown operation.
    let mut with_unknown = clean.clone();
    with_unknown
        .unknown_operations
        .push("GET nonexistent/v1/x".to_owned());
    assert!(!with_unknown.healthy(true));
    assert!(!with_unknown.healthy(false));

    // Reason 2: failed credential check (API key or cookie).
    let mut failed_key = clean.clone();
    failed_key.credentials = Some(CredentialReport {
        api_key: Check::Failed("API key is not valid (HTTP 401)".to_owned()),
        cookie: Check::NotRun("ROBLOSECURITY is not set".to_owned()),
    });
    assert!(!failed_key.healthy(true));

    let mut failed_cookie = clean.clone();
    failed_cookie.credentials = Some(CredentialReport {
        api_key: Check::Ok("experience 100 is readable".to_owned()),
        cookie: Check::Failed("cookie is not valid or has expired (HTTP 401)".to_owned()),
    });
    assert!(!failed_cookie.healthy(true));

    // Reason 3: cookie property while cookie_available is false.
    let mut with_cookie_prop = clean;
    with_cookie_prop.cookie_properties.push(CookieProperty {
        kind: "sample".to_owned(),
        property: "secret".to_owned(),
        operation: "GET badges/v1/badges/{badgeId}".to_owned(),
    });
    assert!(!with_cookie_prop.healthy(false));
    assert!(with_cookie_prop.healthy(true));
}

#[test]
fn doctor_report_to_json_shape() {
    let report = DoctorReport {
        operations: vec![
            OperationUse {
                operation: "GET apis/cloud/v2/universes/{universeId}".to_owned(),
                used_by: vec!["experience (source cloud)".to_owned()],
                auth: AuthNeed::Key,
                scopes: vec!["universe:read".to_owned()],
                known: true,
            },
            OperationUse {
                operation: "GET thumbnails/v1/badges/icons".to_owned(),
                used_by: vec!["badge.icon (import)".to_owned()],
                auth: AuthNeed::Public,
                scopes: Vec::new(),
                known: true,
            },
            OperationUse {
                operation: "GET missing/v1/x".to_owned(),
                used_by: vec!["widget (source main)".to_owned()],
                auth: AuthNeed::Cookie,
                scopes: Vec::new(),
                known: false,
            },
        ],
        scopes: vec!["universe:read".to_owned()],
        cookie_properties: vec![CookieProperty {
            kind: "sample".to_owned(),
            property: "flag".to_owned(),
            operation: "GET badges/v1/badges/{badgeId}".to_owned(),
        }],
        unknown_operations: vec!["GET missing/v1/x".to_owned()],
        credentials: Some(CredentialReport {
            api_key: Check::Ok("experience 100 is readable".to_owned()),
            cookie: Check::NotRun("cookie auth is disabled (key-only)".to_owned()),
        }),
    };

    assert_eq!(
        report.to_json(),
        json!({
            "operations": [
                {
                    "operation": "GET apis/cloud/v2/universes/{universeId}",
                    "usedBy": ["experience (source cloud)"],
                    "auth": "key",
                    "scopes": ["universe:read"],
                    "known": true,
                },
                {
                    "operation": "GET thumbnails/v1/badges/icons",
                    "usedBy": ["badge.icon (import)"],
                    "auth": "public",
                    "scopes": [],
                    "known": true,
                },
                {
                    "operation": "GET missing/v1/x",
                    "usedBy": ["widget (source main)"],
                    "auth": "cookie",
                    "scopes": [],
                    "known": false,
                },
            ],
            "scopes": ["universe:read"],
            "cookieProperties": [
                {
                    "kind": "sample",
                    "property": "flag",
                    "operation": "GET badges/v1/badges/{badgeId}",
                }
            ],
            "unknownOperations": ["GET missing/v1/x"],
            "credentials": {
                "apiKey": {
                    "status": "ok",
                    "message": "experience 100 is readable",
                },
                "cookie": {
                    "status": "notRun",
                    "message": "cookie auth is disabled (key-only)",
                },
            },
        })
    );

    let failed = DoctorReport {
        operations: Vec::new(),
        scopes: Vec::new(),
        cookie_properties: Vec::new(),
        unknown_operations: Vec::new(),
        credentials: Some(CredentialReport {
            api_key: Check::Failed("API key is not valid (HTTP 401)".to_owned()),
            cookie: Check::Failed("cookie is not valid or has expired (HTTP 401)".to_owned()),
        }),
    };
    let failed_json = failed.to_json();
    assert_eq!(failed_json["credentials"]["apiKey"]["status"], "failed");
    assert_eq!(failed_json["credentials"]["cookie"]["status"], "failed");

    let no_creds = DoctorReport {
        credentials: None,
        ..failed
    };
    assert_eq!(no_creds.to_json()["credentials"], Value::Null);
}
