#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rollout_http::testing::{FakeClock, FakeTransport, RoutedTransport};

use super::*;
use crate::run_with_patches;

const KEY: &str = "check-placeholder-key-not-a-credential";
const COOKIE: &str = "check-placeholder-cookie-not-a-credential";
const PRIVATE: &str = "private-response-canary-must-never-be-printed";
const ITEM_ID: u64 = 710001;
const BASE: &str =
    "environments:\n  production:\n    universe: 100\n    branches: [check-test-branch]\n";

fn definition(properties: &str) -> Definition {
    Definition::from_yaml_str(&format!(
        "kind: sample\nsingleton: true\nread:\n  main:\n    op: GET sample\nproperties:\n{properties}"
    )).unwrap()
}

fn classified(properties: &str, body: Value) -> PropertyCheck {
    let definition = definition(properties);
    let mut sources = Sources::new();
    sources.insert("main", body);
    classify(&definition, &sources, &Vec::new()).remove(0)
}

#[test]
fn classifier_ok_uses_the_typed_reader() {
    let result = classified(
        "  amount: {type: integer, read: 'main:/amount'}",
        json!({"amount": "42"}),
    );
    assert_eq!(result.class, Class::Ok);
    assert_eq!(result.pointer, "main:/amount");
    assert_eq!(result.reason, None);
}

#[test]
fn classifier_null_and_null_parent_are_unset_even_with_a_default() {
    for body in [json!({"price": {"amount": null}}), json!({"price": null})] {
        let result = classified(
            "  amount: {type: integer, read: 'main:/price/amount', default: 0}",
            body,
        );
        assert_eq!(result.class, Class::Unset);
    }
}

#[test]
fn classifier_omitted_when_unset_is_unset() {
    let result = classified(
        "  amount: {type: integer, read: 'main:/amount', omitted-when-unset: true}",
        json!({}),
    );
    assert_eq!(result.class, Class::Unset);
}

#[test]
fn classifier_missing_is_not_hidden_by_a_default() {
    let result = classified(
        "  amount: {type: integer, read: 'main:/amount', default: 0}",
        json!({}),
    );
    assert_eq!(result.class, Class::Missing);
    assert_eq!(result.pointer, "main:/amount");
}

#[test]
fn classifier_wrong_type_is_unreadable_with_a_value_free_reader_warning() {
    let result = classified(
        "  amount: {type: integer, read: 'main:/amount'}",
        json!({"amount": PRIVATE}),
    );
    assert_eq!(result.class, Class::Unreadable);
    assert_eq!(
        result.reason.as_deref(),
        Some("expected integer, found string")
    );
    assert!(!format!("{result:?}").contains(PRIVATE));
}

#[test]
fn classifier_unknown_enum_is_unreadable() {
    let result = classified(
        "  mode: {type: enum, values: [{name: public}, {name: private}], read: 'main:/mode'}",
        json!({"mode": PRIVATE}),
    );
    assert_eq!(result.class, Class::Unreadable);
    assert!(
        result
            .reason
            .as_deref()
            .unwrap()
            .contains("one of public, private")
    );
    assert!(!format!("{result:?}").contains(PRIVATE));
}

#[test]
fn classifier_scalar_parent_is_unreadable_not_missing() {
    let result = classified(
        "  amount: {type: integer, read: 'main:/price/amount'}",
        json!({"price": PRIVATE}),
    );
    assert_eq!(result.class, Class::Unreadable);
    assert_eq!(
        result.reason.as_deref(),
        Some("expected object, found string")
    );
}

#[test]
fn classifier_wrong_shape_is_unreadable_even_when_omitted_or_defaulted() {
    for (pointer, body, reason) in [
        (
            "/parent/amount",
            json!({"parent": PRIVATE}),
            "expected object, found string",
        ),
        (
            "/parent/amount",
            json!({"parent": []}),
            "expected object, found array",
        ),
        (
            "/parent/0",
            json!({"parent": {}}),
            "expected array, found object",
        ),
        (
            "/parent/[name=wanted]/amount",
            json!({"parent": {}}),
            "expected array, found object",
        ),
    ] {
        for options in [
            "",
            ", omitted-when-unset: true",
            ", default: 0",
            ", omitted-when-unset: true, default: 0",
        ] {
            let property = format!("  amount: {{type: integer, read: 'main:{pointer}'{options}}}");
            let result = classified(&property, body.clone());
            assert_eq!(result.class, Class::Unreadable, "{property}");
            assert_eq!(result.reason.as_deref(), Some(reason));
            assert!(!format!("{result:?}").contains(PRIVATE));
        }
    }
}

/// The classification of one property that reads the member named by the item's ID, which a kind
/// with items has and a singleton does not.
fn classified_for(properties: &str, id: &str, body: Value) -> PropertyCheck {
    let definition = Definition::from_yaml_str(&format!(
        "kind: sample
section: samples
label:
  from: item:/name
list:
  op: GET samples
  items: /items
  id: /id
read:
  main:
    op: GET sample
properties:
{properties}"
    ))
    .unwrap();
    let mut sources = Sources::new();
    sources.set_item_id(id);
    sources.insert("main", body);
    classify(&definition, &sources, &Vec::new()).remove(0)
}

#[test]
fn classifier_a_member_named_by_the_items_id_is_checked_where_the_id_puts_it() {
    let read = "  assigned: {type: string, read: 'main:/assignments/$id/id'}";
    let map = json!({"assignments": {"7": {"id": "cfg"}}});
    // The member is there: read, and the definition's pointer is shown as it is written.
    let found = classified_for(read, "7", map.clone());
    assert_eq!(found.class, Class::Ok);
    assert_eq!(found.pointer, "main:/assignments/$id/id");
    // Another item has no member: the response has no such field.
    let missing = classified_for(read, "8", map.clone());
    assert_eq!(missing.class, Class::Missing);
    assert_eq!(
        missing.reason.as_deref(),
        Some("the response has no such field")
    );
    // The item's member is there, and what is read below it is not what the property takes: the
    // field is there, so it is unreadable and not missing.
    let wrong = classified_for(read, "7", json!({"assignments": {"7": {"id": {"x": 1}}}}));
    assert_eq!(wrong.class, Class::Unreadable);
    // The map is not an object.
    let list = classified_for(read, "7", json!({"assignments": ["x"]}));
    assert_eq!(list.class, Class::Unreadable);
    // Marked as left out while unset, an item with no member is not set.
    let marked = classified_for(
        "  assigned: {type: string, read: 'main:/assignments/$id/id', omitted-when-unset: true}",
        "8",
        map,
    );
    assert_eq!(marked.class, Class::Unset);
}

#[test]
fn classifier_failed_source_is_unavailable_even_when_omitted_is_allowed() {
    let definition =
        definition("  amount: {type: integer, read: 'main:/amount', omitted-when-unset: true}");
    let mut sources = Sources::new();
    sources.insert_failure("main", "HTTP 404: not found");
    let result = classify(&definition, &sources, &Vec::new());
    assert_eq!(result[0].class, Class::Unavailable);
    assert_eq!(result[0].reason.as_deref(), Some("HTTP 404: not found"));
    let result = classify(&definition, &Sources::new(), &Vec::new());
    assert_eq!(result[0].class, Class::Unavailable);
    assert_eq!(
        result[0].reason.as_deref(),
        Some("source `main` was not read")
    );
}

#[test]
fn classifier_unreadable_context_is_unavailable() {
    let definition = definition(
        "  icon: {type: file, read: 'main:/data/[language=$context.language]/id', omitted-when-unset: true}",
    );
    let mut sources = Sources::new();
    sources.insert("main", json!({"data": [{"language": "en", "id": 42}]}));
    let context = vec![(
        "language".to_owned(),
        Err("the field `/languageCode` is null".to_owned()),
    )];
    let result = classify(&definition, &sources, &context);
    assert_eq!(result[0].class, Class::Unavailable);
    assert!(
        result[0]
            .reason
            .as_deref()
            .unwrap()
            .contains("context value `language` could not be read")
    );
}

#[test]
fn classifier_reports_the_definition_pointer_without_a_resolved_context_value() {
    let definition =
        definition("  icon: {type: file, read: 'main:/data/[language=$context.language]/id'}");
    let mut sources = Sources::new();
    sources.insert("main", json!({"data": [{"language": PRIVATE, "id": {}}]}));
    let context = vec![("language".to_owned(), Ok(PRIVATE.to_owned()))];
    let result = classify(&definition, &sources, &context);
    assert_eq!(result[0].class, Class::Unreadable);
    assert_eq!(
        result[0].pointer,
        "main:/data/[language=$context.language]/id"
    );
    assert!(!format!("{result:?}").contains(PRIVATE));
}

#[test]
fn classifier_alternatives_use_a_later_value_and_a_null_instead_of_missing() {
    let property = "  amount: {type: integer, read: ['main:/old', 'main:/new']}";
    for first in [None, Some(json!(PRIVATE)), Some(Value::Null)] {
        let mut body = json!({"new": 42});
        if let Some(first) = first {
            body["old"] = first;
        }
        assert_eq!(classified(property, body).class, Class::Ok);
    }
    assert_eq!(
        classified(property, json!({"new": null})).class,
        Class::Unset
    );
    assert_eq!(classified(property, json!({})).class, Class::Missing);
    // As in observe_property, an unknown beats an absent alternative.
    assert_eq!(
        classified(property, json!({"old": {}, "new": null})).class,
        Class::Unreadable
    );
}

#[test]
fn classifier_a_later_value_can_recover_from_a_failed_source() {
    let definition =
        definition("  amount: {type: integer, read: ['failed:/amount', 'main:/amount']}");
    let mut sources = Sources::new();
    sources.insert_failure("failed", "no cookie");
    sources.insert("main", json!({"amount": 42}));
    assert_eq!(
        classify(&definition, &sources, &Vec::new())[0].class,
        Class::Ok
    );
}

#[test]
fn classifier_flags_with_one_missing_member_are_missing_once() {
    let property = "  devices:\n    type: flags\n    members: {desktop: 'main:/desktop', mobile: 'main:/mobile'}";
    let result = classified(property, json!({"desktop": true}));
    assert_eq!(result.class, Class::Missing);
    assert_eq!(result.pointer, "main:/mobile");
    assert_eq!(
        classified(property, json!({"desktop": false, "mobile": true})).class,
        Class::Ok
    );
    assert_eq!(
        classified(property, json!({"desktop": null, "mobile": null})).class,
        Class::Unset
    );
}

#[test]
fn classifier_without_a_read_binding_is_unavailable() {
    let result = classified("  amount: {type: integer}", json!({}));
    assert_eq!(result.class, Class::Unavailable);
    assert_eq!(
        result.reason.as_deref(),
        Some("the property has no read binding")
    );
}

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/w-spec/check-scratch")
            .join(format!(
                "check-{}-{stamp}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    fn with_project() -> Self {
        let project = Self::new();
        project.write("rollout.yml", &format!("{BASE}state: local\n"));
        project
    }

    fn write(&self, name: &str, content: &str) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn run(&self, args: &[&str], transport: RoutedTransport) -> Outcome {
        self.run_env(args, transport, &both_credentials)
    }

    fn run_env(
        &self,
        args: &[&str],
        transport: RoutedTransport,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Outcome {
        let before = snapshot(&self.0);
        let mut argv = vec!["rollout", "check", "--project", self.0.to_str().unwrap()];
        argv.extend_from_slice(args);
        let mut out = Vec::new();
        let mut err = Vec::new();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let code = runtime.block_on(run_with_patches(
            argv.into_iter().map(str::to_owned),
            env,
            transport.clone(),
            FakeClock::new(),
            &mut out,
            &mut err,
            Some(&self.0.join("unrelated-patches")),
        ));
        let outcome = Outcome {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
            requests: transport.requests(),
        };
        assert_eq!(
            snapshot(&self.0),
            before,
            "check changed the project directory"
        );
        for private in [KEY, COOKIE, PRIVATE, &ITEM_ID.to_string()] {
            assert!(
                !outcome.out.contains(private),
                "private data on stdout: {}",
                outcome.out
            );
            assert!(
                !outcome.err.contains(private),
                "private data on stderr: {}",
                outcome.err
            );
        }
        assert!(
            outcome
                .requests
                .iter()
                .all(|request| request.method == Method::Get)
        );
        outcome
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn snapshot(path: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn visit(path: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files.insert(path.clone(), Vec::new());
                visit(&path, files);
            } else {
                files.insert(path.clone(), std::fs::read(path).unwrap());
            }
        }
    }
    let mut files = BTreeMap::new();
    visit(path, &mut files);
    files
}

struct Outcome {
    code: i32,
    out: String,
    err: String,
    requests: Vec<HttpRequest>,
}

impl Outcome {
    fn json(&self) -> Value {
        serde_json::from_str(&self.out).unwrap()
    }
}

fn both_credentials(name: &str) -> Option<String> {
    match name {
        "ROLLOUT_API_KEY" => Some(KEY.to_owned()),
        "ROBLOSECURITY" => Some(COOKIE.to_owned()),
        _ => None,
    }
}

fn clean_experience() -> RoutedTransport {
    clean_experience_with_quota(json!({
        "monthlyQuota": {
            "previousRefreshDate": "2026-12-01T00:00:00Z",
            "nextRefreshDate": "2027-01-01T00:00:00Z",
            "remaining": 4, "capacity": 5
        },
        "bankQuota": {"remaining": 1, "capacity": 2},
    }))
}

fn clean_experience_with_quota(quota: Value) -> RoutedTransport {
    let transport = RoutedTransport::new();
    transport.route_json(Method::Get, "/100/configuration", 200, json!({
        "genre": "All", "universeAvatarType": "PlayerChoice", "universeAnimationType": "Standard",
        "universeCollisionType": "OuterBox", "universeJointPositioningType": "Standard",
        "isFriendsOnly": false, "isForSale": false, "price": 0, "allowPrivateServers": false,
        "isStudioAccessToApisAllowed": false, "isMeshTextureApiAccessAllowed": false,
        "isRewardedOnDemandAdsAllowed": false, "promotionalText": PRIVATE, "isArchived": false,
    }));
    transport.route_json(
        Method::Get,
        "/100/teamcreate",
        200,
        json!({"isEnabled": false}),
    );
    transport.route_json(
        Method::Get,
        "/source-language/games/100",
        200,
        json!({"languageCode": PRIVATE, "name": PRIVATE, "nativeName": PRIVATE}),
    );
    transport.route_json(
        Method::Get,
        "/automatic-translation/games/100/quota",
        200,
        quota,
    );
    transport.route_json(
        Method::Get,
        "/automatic-translation/games/100/feature-status",
        200,
        json!({
            "gameId": 100, "isAutomaticTranslationAllowed": true,
            "isAutomaticTranslationSwitchesUIEnabled": false,
        }),
    );
    transport.route_json(
        Method::Get,
        "/game-icon/games/100",
        200,
        json!({"data": [{
            "languageCode": PRIVATE, "imageId": ITEM_ID, "imageUrl": PRIVATE, "state": "Approved"
        }]}),
    );
    transport.route_json(
        Method::Get,
        "/cloud/v2/universes/100",
        200,
        json!({
            "displayName": PRIVATE, "description": PRIVATE, "visibility": "PUBLIC",
            "desktopEnabled": true, "mobileEnabled": true, "tabletEnabled": true,
            "consoleEnabled": false, "vrEnabled": false, "voiceChatEnabled": false,
            "privateServerPriceRobux": null, "facebookSocialLink": null, "twitterSocialLink": null,
            "youtubeSocialLink": null, "twitchSocialLink": null, "discordSocialLink": null,
            "robloxGroupSocialLink": null, "guildedSocialLink": null,
            "ageRating": PRIVATE, "user": null, "group": null, "rootPlace": PRIVATE,
        }),
    );
    transport.route_json(
        Method::Get,
        "/v1/universes/100",
        200,
        json!({"isActive": true}),
    );
    transport
}

fn pass_body() -> Value {
    json!({
        "name": PRIVATE, "description": PRIVATE, "isForSale": false,
        "priceInformation": {"defaultPriceInRobux": null}, "isManagedPricingEnabled": false,
        "isTrialEnabled": false, "iconAssetId": ITEM_ID,
    })
}

fn passes(count: u64, missing: bool) -> RoutedTransport {
    let transport = RoutedTransport::new();
    let items: Vec<_> = (0..count)
        .map(|i| json!({"gamePassId": ITEM_ID + i}))
        .collect();
    transport.route_json(
        Method::Get,
        "/game-passes/creator",
        200,
        json!({"gamePasses": items, "nextPageToken": null}),
    );
    let mut body = pass_body();
    if missing {
        body.as_object_mut().unwrap().remove("description");
    }
    for i in 0..count {
        transport.route_json(
            Method::Get,
            &format!("/game-passes/{}/creator", ITEM_ID + i),
            200,
            body.clone(),
        );
    }
    transport
}

#[test]
fn clean_experience_exits_zero_with_exact_text_and_reads_each_source_once() {
    let project = Project::with_project();
    // A corrupt state must be irrelevant, and no state may be created or changed.
    project.write(".rollout/state/production/state.json", "invalid state");
    let result = project.run(
        &["--env", "production", "--kind", "experience"],
        clean_experience(),
    );
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert!(result.err.is_empty());
    assert_eq!(
        result.out,
        "rollout check: production (universe 100)\n\nexperience: 36 ok, 17 unset\n\nResult: 0 kinds have fields that do not match (0 missing, 0 unreadable). 0 kinds could not be checked.\n"
    );
    assert_eq!(result.requests.len(), 8);
    assert_eq!(
        result
            .requests
            .iter()
            .filter(|request| request.url.contains("source-language"))
            .count(),
        1
    );
}

#[test]
fn missing_pass_field_exits_one_and_is_aggregated_over_two_items() {
    let project = Project::new();
    let result = project.run(&["--universe", "100", "--kind", "pass"], passes(2, true));
    assert_eq!(result.code, 1);
    assert!(result.err.is_empty());
    assert!(
        result
            .out
            .contains("passes (2 read): 10 ok, 2 unset, 2 missing\n"),
        "{}",
        result.out
    );
    assert!(
        result
            .out
            .contains("  missing      description  main:/description  2 of 2 items\n")
    );
    assert_eq!(result.out.matches("main:/description").count(), 1);
    assert!(result.out.contains(MISSING_HINT));
    assert!(result.out.ends_with("Result: 1 kind has fields that do not match (2 missing, 0 unreadable). 0 kinds could not be checked.\n"));
    assert_eq!(result.requests.len(), 3);
}

#[test]
fn limit_reads_one_of_three_in_list_order() {
    let project = Project::new();
    let result = project.run(
        &["--universe", "100", "--kind", "passes", "--limit", "1"],
        passes(3, false),
    );
    assert_eq!(result.code, 0);
    assert!(result.out.contains("passes (1 of 3 read): 6 ok, 1 unset"));
    assert_eq!(result.requests.len(), 2);
    assert!(
        result.requests[1]
            .url
            .contains(&format!("/{ITEM_ID}/creator"))
    );
    let default = project.run(&["--universe", "100", "--kind", "pass"], passes(7, false));
    assert_eq!(default.requests.len(), 6);
    assert!(default.out.contains("passes (5 of 7 read)"));
}

#[test]
fn empty_list_is_no_items_and_does_not_fail() {
    let project = Project::new();
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "/secrets",
        200,
        json!({"secrets": [], "nextPageCursor": null}),
    );
    let result = project.run(&["--universe", "100", "--kind", "secret"], transport);
    assert_eq!(result.code, 0);
    assert!(result.out.contains("secrets: no items\n"));
    assert!(result.out.ends_with("1 kind could not be checked.\n"));
    assert_eq!(result.requests.len(), 1);
}

#[test]
fn forbidden_list_is_unavailable_and_not_a_mismatch_in_text_or_json() {
    let project = Project::new();
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "/alerts",
        403,
        json!({"message": format!("{PRIVATE} {KEY} {COOKIE} {ITEM_ID}")}),
    );
    let result = project.run(
        &["--universe", "100", "--kind", "analyticsAlert"],
        transport.clone(),
    );
    assert_eq!(result.code, 0);
    assert!(result.out.contains("analyticsAlerts: unavailable - could not be listed: HTTP 403: access denied (check credential scopes and permissions)"));
    assert!(result.out.ends_with("1 kind could not be checked.\n"));
    let result = project.run(
        &["--universe", "100", "--kind", "analyticsAlert", "--json"],
        transport,
    );
    let json = result.json();
    assert_eq!(json["healthy"], true);
    assert_eq!(json["kinds"][0]["status"], "unavailable");
    assert_eq!(json["kinds"][0]["findings"][0]["property"], Value::Null);
    assert!(
        json["kinds"][0]["findings"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("HTTP 403")
    );
}

#[test]
fn repeated_kind_filters_do_not_duplicate_or_call_other_kinds() {
    let project = Project::new();
    let transport = passes(1, false);
    transport.route_json(
        Method::Get,
        "/secrets",
        200,
        json!({"secrets": [{"id": ITEM_ID, "domain": PRIVATE}], "nextPageCursor": null}),
    );
    let result = project.run(
        &[
            "--universe",
            "100",
            "--kind",
            "pass",
            "--kind",
            "secret",
            "--kind",
            "passes",
            "--json",
        ],
        transport,
    );
    assert_eq!(result.code, 0);
    let kinds = result.json()["kinds"].as_array().unwrap().clone();
    assert_eq!(kinds.len(), 2);
    assert_eq!(kinds[0]["kind"], "pass");
    assert_eq!(kinds[1]["kind"], "secret");
    assert_eq!(result.requests.len(), 3);
}

#[test]
fn no_filter_checks_every_builtin_kind_even_when_lists_fail() {
    let project = Project::new();
    let result = project.run(&["--universe", "100", "--json"], RoutedTransport::new());
    assert_eq!(result.code, 0);
    assert_eq!(
        result.json()["kinds"].as_array().unwrap().len(),
        rollout_resources::builtin().unwrap().len()
    );
    // A kind whose list is made for each value the project names, or for each item of its parent, reads
    // nothing without a project and its state (check says it is unavailable), so it makes no request.
    let unlisted = rollout_resources::builtin()
        .unwrap()
        .iter()
        .filter(|d| d.list.as_ref().is_some_and(|list| list.scope.is_some()))
        .count();
    assert!(
        result.requests.len() >= rollout_resources::builtin().unwrap().len() - unlisted,
        "{} requests",
        result.requests.len()
    );
}

#[test]
fn json_has_every_requested_key_and_no_values_or_credentials() {
    let project = Project::new();
    let transport = passes(2, true);
    let result = project.run(
        &["--universe", "100", "--kind", "pass", "--json"],
        transport,
    );
    assert_eq!(result.code, 1);
    assert!(result.err.is_empty());
    let report = result.json();
    assert_eq!(report.as_object().unwrap().len(), 4);
    assert_eq!(report["universe"], "100");
    assert_eq!(report["environment"], Value::Null);
    assert_eq!(report["healthy"], false);
    assert_eq!(
        report["kinds"][0],
        json!({
            "kind": "pass", "section": "passes", "listed": 2, "read": 2, "status": "mismatch",
            "source": "list",
            "counts": {"ok": 10, "unset": 2, "missing": 2, "unreadable": 0, "unavailable": 0},
            "findings": [{"property": "description", "class": "missing", "pointer": "main:/description", "items": 2, "of": 2, "reason": "the response has no such field"}],
        })
    );
}

#[test]
fn unreadable_field_reports_a_safe_warning_in_both_formats() {
    let project = Project::new();
    for json_output in [false, true] {
        let transport = RoutedTransport::new();
        transport.route_json(
            Method::Get,
            "/game-passes/creator",
            200,
            json!({"gamePasses": [{"gamePassId": ITEM_ID}], "nextPageToken": null}),
        );
        let mut body = pass_body();
        body["isForSale"] = json!(format!("{PRIVATE} {KEY} {COOKIE}"));
        transport.route_json(Method::Get, &format!("/{ITEM_ID}/creator"), 200, body);
        let mut args = vec!["--universe", "100", "--kind", "pass"];
        if json_output {
            args.push("--json");
        }
        let result = project.run(&args, transport);
        assert_eq!(result.code, 1);
        assert!(result.out.contains("unreadable"));
        assert!(result.out.contains("main:/isForSale"));
        assert!(result.out.contains("expected boolean, found string"));
    }
}

#[test]
fn branch_environment_and_universe_override_work_without_state() {
    let project = Project::with_project();
    let init = std::process::Command::new("git")
        .args(["init", "--quiet", "--initial-branch=check-test-branch"])
        .current_dir(&project.0)
        .output()
        .unwrap();
    assert!(init.status.success());
    let result = project.run(&["--kind", "experience", "--json"], clean_experience());
    assert_eq!(result.code, 0);
    assert_eq!(result.json()["environment"], "production");
    let result = project.run(
        &["--universe", "200", "--kind", "pass", "--json"],
        passes(1, false),
    );
    assert_eq!(result.code, 0);
    assert_eq!(result.json()["universe"], "200");
    assert!(
        result
            .requests
            .iter()
            .all(|request| request.url.contains("/universes/200/"))
    );
}

#[test]
fn invalid_inputs_fail_before_any_requests() {
    let project = Project::new();
    for args in [
        vec![],
        vec!["--universe", "abc"],
        vec!["--universe", "100", "--env", "production"],
        vec!["--universe", "100", "--kind", "unknown"],
        vec!["--universe", "100", "--limit", "0"],
        vec!["--universe", "100", "--limit", "-1"],
    ] {
        let result = project.run(&args, RoutedTransport::new());
        assert_ne!(result.code, 0);
        assert!(result.requests.is_empty());
        assert!(!result.err.is_empty());
    }
    project.write("rollout.yml", &format!("{BASE}state: local\n"));
    // A repository of its own, on a branch no environment deploys from. Without one, git finds
    // the repository these tests run in, and the answer depends on what that has checked out: on
    // a branch it is "no universe selected", and with a detached HEAD, as in a pull request's
    // checkout, it is another error.
    let init = std::process::Command::new("git")
        .args([
            "init",
            "--quiet",
            "--initial-branch=a-branch-nothing-deploys-from",
        ])
        .current_dir(&project.0)
        .output()
        .unwrap();
    assert!(init.status.success());
    let result = project.run(&["--kind", "pass"], RoutedTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains("no universe selected"),
        "{}",
        result.err
    );
}

#[test]
fn project_definition_patches_are_used() {
    let project = Project::new();
    project.write("patches/optional.yml", "rollout-patch: {reason: Test omitted field}\nresources:\n  pass:\n    properties:\n      description:\n        omitted-when-unset: true\n");
    let result = project.run(&["--universe", "100", "--kind", "pass"], passes(2, true));
    assert_eq!(result.code, 0);
    assert!(result.out.contains("passes (2 read): 10 ok, 4 unset"));
}

#[test]
fn missing_cookie_and_key_only_are_unavailable_without_failing_health() {
    let project = Project::with_project();
    for key_only in [false, true] {
        if key_only {
            project.write("rollout.yml", &format!("auth: key-only\n{BASE}"));
        }
        let lookup = |name: &str| {
            if key_only || name != "ROBLOSECURITY" {
                both_credentials(name)
            } else {
                None
            }
        };
        let result = project.run_env(
            &["--env", "production", "--kind", "experience", "--json"],
            clean_experience(),
            &lookup,
        );
        assert_eq!(result.code, 0, "{}", result.out);
        assert_eq!(result.json()["healthy"], true);
        assert!(
            result.json()["kinds"][0]["counts"]["unavailable"]
                .as_u64()
                .unwrap()
                > 0
        );
        assert!(
            !result
                .requests
                .iter()
                .any(|request| request.url.contains("/configuration"))
        );
        assert!(result.requests.iter().all(|request| {
            request
                .headers
                .iter()
                .all(|(name, _)| !name.eq_ignore_ascii_case("cookie"))
        }));
    }
}

#[test]
fn every_non_get_is_blocked_before_transport_even_with_a_patched_read() {
    let project = Project::new();
    project.write("patches/write.yml", "rollout-patch: {reason: Test invalid read}\nresources:\n  experience:\n    read:\n      cloud:\n        op: PATCH apis/cloud/v2/universes/{universeId}\n");
    let result = project.run(
        &["--universe", "100", "--kind", "experience"],
        clean_experience(),
    );
    assert_eq!(result.code, 0);
    assert!(result.out.contains("check only permits GET requests"));
    assert!(
        !result
            .requests
            .iter()
            .any(|request| request.url.contains("/cloud/v2/"))
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let transport = FakeTransport::new();
    for method in [Method::Post, Method::Patch, Method::Put, Method::Delete] {
        let error = runtime
            .block_on(
                CheckTransport(transport.clone())
                    .send(&HttpRequest::new(method, "https://example.invalid")),
            )
            .unwrap_err();
        assert!(error.to_string().contains("only permits GET"));
    }
    assert!(transport.requests().is_empty());
}

#[test]
fn transport_failures_and_repeated_cursor_never_print_private_details() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let transport = FakeTransport::new();
    transport.push_error(TransportError::Connect(format!(
        "{PRIVATE} {KEY} {COOKIE} {ITEM_ID}"
    )));
    let error = runtime
        .block_on(
            CheckTransport(transport)
                .send(&HttpRequest::new(Method::Get, "https://example.invalid")),
        )
        .unwrap_err();
    assert_eq!(error.to_string(), "connection failed: could not connect");
    // A loop: the page at the cursor brings a pass not listed before, and the same cursor again.
    let project = Project::new();
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "pageToken=",
        200,
        json!({"gamePasses": [{"gamePassId": ITEM_ID + 1}], "nextPageToken": PRIVATE}),
    );
    transport.route_json(
        Method::Get,
        "/game-passes/creator",
        200,
        json!({"gamePasses": [{"gamePassId": ITEM_ID}], "nextPageToken": PRIVATE}),
    );
    let result = project.run(&["--universe", "100", "--kind", "pass"], transport);
    assert_eq!(result.code, 0);
    assert!(
        result.out.contains(
            "the page cursor came back with rows not listed before; the list does not end"
        ),
        "{}",
        result.out
    );
    assert!(!result.out.contains(PRIVATE) && !result.err.contains(PRIVATE));
}

/// The first page again under the same cursor is not a list that went round: no empty page came on
/// the way, so what is on the pages the server never gives is not known. `check` says that the list
/// could not be read, and does not print the cursor (round 9, fix 4; the round 8 test of this name
/// asserted the opposite and called the list whole).
#[test]
fn a_list_that_only_repeats_itself_is_unreadable() {
    let project = Project::new();
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "/game-passes/creator",
        200,
        json!({"gamePasses": [{"gamePassId": ITEM_ID}], "nextPageToken": PRIVATE}),
    );
    transport.route_json(
        Method::Get,
        &format!("/{ITEM_ID}/creator"),
        200,
        pass_body(),
    );
    let result = project.run(&["--universe", "100", "--kind", "pass"], transport);
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert!(
        result.out.contains(
            "could not be listed: the page cursor came back with nothing new and the list never reached an empty page; it does not end"
        ),
        "{}",
        result.out
    );
    // The kind is not read from a list that is not known to be whole, and the cursor is not shown.
    assert!(!result.out.contains("passes (1 read)"), "{}", result.out);
    assert!(!result.out.contains(PRIVATE) && !result.err.contains(PRIVATE));
}

#[test]
fn pagination_counts_all_listed_items_but_reads_only_the_limit() {
    let project = Project::new();
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "pageToken=next",
        200,
        json!({"gamePasses": [{"gamePassId": ITEM_ID + 2}], "nextPageToken": null}),
    );
    transport.route_json(Method::Get, "/game-passes/creator", 200, json!({"gamePasses": [{"gamePassId": ITEM_ID}, {"gamePassId": ITEM_ID + 1}], "nextPageToken": "next"}));
    transport.route_json(
        Method::Get,
        &format!("/{ITEM_ID}/creator"),
        200,
        pass_body(),
    );
    let result = project.run(
        &["--universe", "100", "--kind", "pass", "--limit", "1"],
        transport,
    );
    assert_eq!(result.code, 0);
    assert!(result.out.contains("passes (1 of 3 read)"));
    assert_eq!(result.requests.len(), 3);
}

#[test]
fn workflow_is_scheduled_and_gated_and_passes_secrets_only_through_env() {
    let text = include_str!("../../../.github/workflows/live.yml");
    let workflow: Value = serde_yaml_ng::from_str(text).unwrap();
    assert!(workflow["on"]["schedule"].is_array());
    assert!(workflow["on"].get("workflow_dispatch").is_some());
    assert!(workflow["on"].get("pull_request").is_none());
    assert_eq!(
        workflow["permissions"],
        json!({"contents": "read", "issues": "write"})
    );
    let steps = workflow["jobs"]["check"]["steps"].as_array().unwrap();
    assert_eq!(steps[0]["id"], "secrets");
    for step in &steps[1..] {
        assert!(
            step["if"]
                .as_str()
                .unwrap()
                .contains("steps.secrets.outputs.enabled == 'true'")
        );
    }
    for step in steps {
        if let Some(script) = step["run"].as_str() {
            assert!(!script.contains("${{ secrets."));
        }
    }
    let live = steps.iter().find(|step| step["id"] == "live").unwrap();
    for name in [
        "ROLLOUT_API_KEY",
        "ROBLOSECURITY",
        "ROLLOUT_TEST_UNIVERSE_ID",
    ] {
        assert_eq!(live["env"][name], format!("${{{{ secrets.{name} }}}}"));
    }
    let issue = steps.last().unwrap();
    assert!(
        issue["if"]
            .as_str()
            .unwrap()
            .contains("steps.live.outputs.status == '1'")
    );
    assert!(issue["run"].as_str().unwrap().contains("--body-file"));
}

#[test]
fn failed_context_source_is_read_once_and_blocks_only_its_dependent_properties() {
    let project = Project::new();
    project.write("patches/context.yml", "rollout-patch: {reason: Test context dependencies}\nresources:\n  pass:\n    context:\n      language: language:/languageCode\n    read:\n      language:\n        op: GET gameinternationalization/v1/source-language/games/{gameId}\n        params: {gameId: $experience.id}\n      main:\n        params: {gamePassId: $context.language}\n");
    let transport = passes(2, false);
    transport.route_json(
        Method::Get,
        "/source-language/games/100",
        200,
        json!({"languageCode": null}),
    );
    let result = project.run(
        &["--universe", "100", "--kind", "pass", "--json"],
        transport,
    );
    assert_eq!(result.code, 0);
    assert!(result.err.is_empty());
    assert_eq!(result.json()["kinds"][0]["counts"]["unavailable"], 14);
    assert_eq!(result.json()["kinds"][0]["read"], 2);
    assert!(
        result
            .out
            .contains("context value `language` could not be read")
    );
    assert_eq!(result.requests.len(), 2);
    assert_eq!(
        result
            .requests
            .iter()
            .filter(|request| request.url.contains("source-language"))
            .count(),
        1
    );
}

#[test]
fn mixed_unavailable_and_missing_items_keep_the_full_denominator_and_fail_health() {
    let project = Project::new();
    let transport = RoutedTransport::new();
    transport.route_json(Method::Get, "/game-passes/creator", 200, json!({"gamePasses": [{"gamePassId": ITEM_ID}, {"gamePassId": ITEM_ID + 1}], "nextPageToken": null}));
    transport.route_json(
        Method::Get,
        &format!("/{ITEM_ID}/creator"),
        404,
        json!({"message": PRIVATE}),
    );
    let mut body = pass_body();
    body.as_object_mut().unwrap().remove("description");
    transport.route_json(Method::Get, &format!("/{}/creator", ITEM_ID + 1), 200, body);
    let result = project.run(&["--universe", "100", "--kind", "pass"], transport);
    assert_eq!(result.code, 1);
    assert!(
        result
            .out
            .contains("description  main:/description  1 of 2 items")
    );
    assert!(result.out.contains("7 unavailable"));
    assert!(result.out.contains("HTTP 404: not found"));
    assert!(result.out.ends_with("1 kind could not be checked.\n"));
}

const ENTRY_TABLE: &str = "3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10";

fn table_with(entries: Value) -> RoutedTransport {
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        &format!("tables/{ENTRY_TABLE}/entries"),
        200,
        json!({"previousPageCursor": null, "nextPageCursor": null, "data": entries}),
    );
    transport
}

fn listed_entry(key: &str, source: &str) -> Value {
    json!({
        "identifier": {"key": key, "context": "", "source": source, "entryFormat": "Legacy"},
        "metadata": {"example": "", "gameLocations": [], "entryFormat": "Legacy"},
        "translations": [{"locale": "es", "translationText": "Jugar", "translator": {"id": 1, "agentType": "User"}, "updatedTime": "2026-12-01T00:00:00Z", "feedbackCount": 0}],
        "createdTime": "2026-12-01T00:00:00Z"
    })
}

#[test]
fn a_kind_listed_for_each_value_reads_the_tables_the_project_names() {
    let project = Project::with_project();
    project.write(
        "rollout.yml",
        &format!(
            "{BASE}state: local\nlocalizationEntries:\n  play:\n    table: \"{ENTRY_TABLE}\"\n    key: Play\n    source: Play\n"
        ),
    );
    let result = project.run(
        &[
            "--env",
            "production",
            "--kind",
            "localizationEntries",
            "--json",
        ],
        table_with(json!([
            listed_entry("Play", "Play"),
            listed_entry("Quit", "Quit")
        ])),
    );
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    let report = result.json();
    let kind = &report["kinds"][0];
    assert_eq!(kind["section"], "localizationEntries");
    assert_eq!(kind["listed"], 2, "{kind}");
    assert_eq!(kind["read"], 2, "{kind}");
    // One request: the table the project names, with the experience in the query.
    assert_eq!(result.requests.len(), 1, "{:?}", result.requests);
    assert!(result.requests[0].url.contains(ENTRY_TABLE));
    assert!(result.requests[0].url.contains("gameId=100"));
}

#[test]
fn a_kind_listed_for_each_value_with_no_value_named_reads_nothing() {
    let project = Project::with_project();
    let result = project.run(
        &[
            "--env",
            "production",
            "--kind",
            "localizationEntries",
            "--json",
        ],
        RoutedTransport::new(),
    );
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    let kind = &result.json()["kinds"][0];
    assert_eq!(kind["status"], "none named in the project", "{kind}");
    assert!(result.requests.is_empty(), "{:?}", result.requests);
}

#[test]
fn project_without_a_git_branch_needs_an_environment_unless_universe_is_explicit() {
    let project = Project::with_project();
    let init = std::process::Command::new("git")
        .args(["init", "--quiet"])
        .current_dir(&project.0)
        .output()
        .unwrap();
    assert!(init.status.success());
    // A detached HEAD requires no commit for this read-only environment-selection test.
    project.write(".git/HEAD", "0000000000000000000000000000000000000000\n");
    let result = project.run(&["--kind", "pass"], RoutedTransport::new());
    assert_eq!(result.code, 1);
    assert!(result.err.contains("--env"));
    assert!(result.requests.is_empty());
    let result = project.run(
        &["--universe", "100", "--kind", "pass", "--json"],
        passes(1, false),
    );
    assert_eq!(result.code, 0);
    assert_eq!(result.json()["environment"], Value::Null);
}

#[test]
fn a_kind_roblox_cannot_list_is_reported_as_such_and_makes_no_request() {
    // The built-in asset kind has no list: nothing can be read for it without state.
    let project = Project::new();
    let transport = RoutedTransport::new();
    let result = project.run(&["--universe", "100", "--kind", "asset"], transport.clone());
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.contains(
            "assets: unavailable - Roblox cannot list these, so there is nothing to read without rollout's state"
        ),
        "{}",
        result.out
    );
    assert!(!result.out.contains("no list call"), "{}", result.out);
    assert!(transport.requests().is_empty());
}

fn bound_state(bindings: &[(&str, &str)]) -> State {
    let mut state = State::new();
    for (address, id) in bindings {
        state
            .resources
            .insert((*address).to_owned(), rollout_state::ResourceState::new(id));
    }
    state
}

fn local_state(project: &Project, environment: &str, bindings: &[(&str, &str)]) {
    project.write(
        &format!(".rollout/state/{environment}/state.json"),
        &bound_state(bindings).to_value().to_string(),
    );
}

fn asset_body() -> Value {
    json!({
        "assetType": "Model", "displayName": PRIVATE, "description": null,
        "creationContext": {"creator": {"userId": PRIVATE, "groupId": null, "experienceId": null}},
        "revisionId": ITEM_ID, "state": "Active",
        "moderationResult": {"moderationState": "Approved"},
        "isPublished": true, "revisionCreateTime": "2026-01-01T00:00:00Z",
    })
}

fn assets(ids: &[u64]) -> RoutedTransport {
    let transport = RoutedTransport::new();
    for id in ids {
        transport.route_json(
            Method::Get,
            &format!("/assets/v1/assets/{id}"),
            200,
            asset_body(),
        );
    }
    transport
}

fn config_body() -> Value {
    json!({
        "entries": {"private": PRIVATE},
        "conditionalRules": {"rules": {}, "rulesOrder": []},
        "metadata": {"configVersion": ITEM_ID},
    })
}

fn config_project() -> Project {
    let project = Project::with_project();
    project.write(
        "rollout.yml",
        &format!("{BASE}configs:\n  InExperienceConfig: {{}}\n"),
    );
    project
}

#[test]
fn state_bound_asset_is_read_by_id_with_exact_text() {
    let project = Project::with_project();
    // The item need not occur in rollout.yml; a similarly prefixed section must be ignored.
    local_state(
        &project,
        "production",
        &[
            ("assets.logo", &ITEM_ID.to_string()),
            ("assetsOther.logo", "900002"),
        ],
    );
    let result = project.run(
        &["--env", "production", "--kind", "asset"],
        assets(&[ITEM_ID]),
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "rollout check: production (universe 100)\n\nassets (1 read): 8 ok, 3 unset\n\nResult: 0 kinds have fields that do not match (0 missing, 0 unreadable). 0 kinds could not be checked.\n"
    );
    assert_eq!(result.requests.len(), 1);
    assert!(
        result.requests[0]
            .url
            .ends_with(&format!("/assets/v1/assets/{ITEM_ID}"))
    );
}

#[test]
fn state_bound_assets_respect_limit_and_environment() {
    let project = Project::with_project();
    local_state(
        &project,
        "production",
        &[
            ("assets.a", &ITEM_ID.to_string()),
            ("assets.b", &(ITEM_ID + 1).to_string()),
        ],
    );
    local_state(&project, "staging", &[("assets.other", "900002")]);
    let result = project.run(
        &["--env", "production", "--kind", "asset", "--limit", "1"],
        assets(&[ITEM_ID, ITEM_ID + 1]),
    );
    assert_eq!(result.code, 0);
    assert!(result.out.contains("assets (1 of 2 read): 8 ok, 3 unset\n"));
    assert_eq!(result.requests.len(), 1);
    assert!(
        result.requests[0]
            .url
            .ends_with(&format!("/assets/v1/assets/{ITEM_ID}"))
    );
}

#[test]
fn empty_or_absent_local_state_has_no_items_and_is_unchecked() {
    for exists in [false, true] {
        let project = Project::with_project();
        if exists {
            local_state(&project, "production", &[("passes.other", "900002")]);
        }
        let result = project.run(
            &["--env", "production", "--kind", "asset"],
            RoutedTransport::new(),
        );
        assert_eq!(result.code, 0);
        assert!(result.out.contains("assets: no items in state\n"));
        assert!(result.out.ends_with("1 kind could not be checked.\n"));
        assert!(result.requests.is_empty());
    }
}

#[test]
fn missing_state_bound_property_is_a_mismatch() {
    let project = Project::with_project();
    local_state(
        &project,
        "production",
        &[("assets.logo", &ITEM_ID.to_string())],
    );
    let transport = RoutedTransport::new();
    let mut body = asset_body();
    body.as_object_mut().unwrap().remove("displayName");
    transport.route_json(
        Method::Get,
        &format!("/assets/v1/assets/{ITEM_ID}"),
        200,
        body,
    );
    let result = project.run(&["--env", "production", "--kind", "asset"], transport);
    assert_eq!(result.code, 1);
    assert!(
        result
            .out
            .contains("assets (1 read): 7 ok, 3 unset, 1 missing\n")
    );
    assert!(
        result
            .out
            .contains("  missing      name  main:/displayName  1 of 1 items\n")
    );
    assert!(result.out.ends_with("Result: 1 kind has fields that do not match (1 missing, 0 unreadable). 0 kinds could not be checked.\n"));
}

#[test]
fn project_named_config_uses_its_label_verbatim_without_state() {
    let project = config_project();
    // State must not be read for a kind whose items come from the project.
    project.write(".rollout/state/production/state.json", "invalid state");
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "/repositories/InExperienceConfig",
        200,
        config_body(),
    );
    let result = project.run(&["--env", "production", "--kind", "config"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out.contains("configs (1 read): 4 ok\n"));
    // Round 43: the config's `draft` source is read too: `check` calls every source of a kind (the partial update's).
    assert_eq!(result.requests.len(), 2);
    assert!(
        result.requests[0]
            .url
            .ends_with("/universes/100/repositories/InExperienceConfig")
    );
}

#[test]
fn project_named_config_uses_environment_overrides_and_limit() {
    let project = Project::with_project();
    project.write("rollout.yml", "environments:\n  production:\n    universe: 100\n    overrides:\n      configs:\n        InExperienceConfig: {}\n        DataStoresConfig: {}\nconfigs:\n  SharedConfig: {}\n");
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "/repositories/SharedConfig",
        200,
        config_body(),
    );
    let result = project.run(
        &["--env", "production", "--kind", "config", "--limit", "1"],
        transport,
    );
    assert_eq!(result.code, 0);
    assert!(result.out.contains("configs (1 of 3 read): 4 ok\n"));
    // Round 43: the config's `draft` source is read too (the partial update's).
    assert_eq!(result.requests.len(), 2);
    assert!(
        result.requests[0]
            .url
            .ends_with("/repositories/SharedConfig")
    );
    let transport = RoutedTransport::new();
    for name in ["SharedConfig", "InExperienceConfig", "DataStoresConfig"] {
        transport.route_json(
            Method::Get,
            &format!("/repositories/{name}"),
            200,
            config_body(),
        );
    }
    let result = project.run(&["--env", "production", "--kind", "config"], transport);
    assert_eq!(result.code, 0);
    // Round 43: each repository's `draft` source is read too.
    assert_eq!(result.requests.len(), 6);
}

#[test]
fn config_identifying_404_is_not_on_roblox_yet_and_not_a_mismatch() {
    let project = config_project();
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "/repositories/InExperienceConfig",
        404,
        json!({"message": format!("{PRIVATE} {KEY} {COOKIE}")}),
    );
    for json in [false, true] {
        let mut args = vec!["--env", "production", "--kind", "config"];
        if json {
            args.push("--json");
        }
        let result = project.run(&args, transport.clone());
        assert_eq!(result.code, 0);
        if json {
            let kind = &result.json()["kinds"][0];
            assert_eq!(kind["status"], "not on Roblox yet");
            assert_eq!(kind["not_on_roblox"], json!(["InExperienceConfig"]));
            assert_eq!(kind["counts"]["unavailable"], 0);
        } else {
            assert_eq!(
                result.out,
                "rollout check: production (universe 100)\n\nconfigs (0 of 1 read): not on Roblox yet\n  InExperienceConfig: not on Roblox yet\n\nResult: 0 kinds have fields that do not match (0 missing, 0 unreadable). 1 kind could not be checked.\n"
            );
        }
    }
}

#[test]
fn config_identifying_500_is_unavailable_and_not_a_mismatch() {
    let project = config_project();
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "/repositories/InExperienceConfig",
        500,
        json!({"message": format!("{PRIVATE} {KEY} {COOKIE}")}),
    );
    let result = project.run(&["--env", "production", "--kind", "config"], transport);
    assert_eq!(result.code, 0);
    assert!(result.out.contains("configs (1 read): 4 unavailable\n"));
    assert!(result.out.contains("HTTP 500: service error"));
    assert!(!result.out.contains("not on Roblox yet"));
    assert!(result.out.ends_with("1 kind could not be checked.\n"));
}

#[test]
fn no_named_configs_is_unchecked_even_if_state_names_one() {
    let project = Project::with_project();
    local_state(
        &project,
        "production",
        &[("configs.StateOnly", "StateOnly")],
    );
    let result = project.run(
        &["--env", "production", "--kind", "config"],
        RoutedTransport::new(),
    );
    assert_eq!(result.code, 0);
    assert!(result.out.contains("configs: none named in the project\n"));
    assert!(result.out.ends_with("1 kind could not be checked.\n"));
    assert!(result.requests.is_empty());
}

const STATE_ENTRY: &str = "/universes/100/data-stores/rollout/entries/state";

#[test]
fn datastore_state_is_read_once_with_get_and_all_kind_sources_are_in_json() {
    let project = config_project();
    project.write(
        "rollout.yml",
        &format!("{BASE}state: datastore\nconfigs:\n  InExperienceConfig: {{}}\n"),
    );
    let transport = passes(1, false);
    transport.route_json(Method::Get, STATE_ENTRY, 200, json!({"etag": PRIVATE, "value": bound_state(&[("assets.logo", &ITEM_ID.to_string())]).to_value()}));
    transport.route_json(
        Method::Get,
        &format!("/assets/v1/assets/{ITEM_ID}"),
        200,
        asset_body(),
    );
    transport.route_json(
        Method::Get,
        "/repositories/InExperienceConfig",
        200,
        config_body(),
    );
    let result = project.run(
        &[
            "--env",
            "production",
            "--kind",
            "asset",
            "--kind",
            "config",
            "--kind",
            "pass",
            "--json",
        ],
        transport,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let report = result.json();
    let kinds = report["kinds"].as_array().unwrap();
    assert_eq!(kinds.len(), 3);
    for (kind, source, count) in [
        ("asset", "state", 8),
        ("config", "project", 4),
        ("pass", "list", 6),
    ] {
        let item = kinds.iter().find(|item| item["kind"] == kind).unwrap();
        assert_eq!(item["source"], source);
        assert_eq!(item["read"], 1);
        assert_eq!(item["counts"]["ok"], count);
    }
    assert_eq!(
        result
            .requests
            .iter()
            .filter(|request| request.url.contains(STATE_ENTRY))
            .count(),
        1
    );
    // Round 43: the config's `draft` source is read too: `check` calls every source of a kind (the partial update's).
    assert_eq!(result.requests.len(), 6);
}

#[test]
fn missing_datastore_key_or_failed_read_only_blocks_state_kinds() {
    for status in [404, 403, 500] {
        let project = Project::with_project();
        project.write("rollout.yml", &format!("{BASE}state: datastore\n"));
        let transport = passes(1, false);
        transport.route_json(
            Method::Get,
            STATE_ENTRY,
            status,
            json!({"message": format!("{PRIVATE} {KEY} {COOKIE}")}),
        );
        let result = project.run(
            &["--env", "production", "--kind", "asset", "--kind", "pass"],
            transport,
        );
        assert_eq!(result.code, 0);
        assert!(
            result
                .out
                .contains("assets: unavailable - cannot read state:")
        );
        if status == 404 {
            assert!(
                result
                    .out
                    .contains("the data store state entry does not exist")
            );
            assert_eq!(
                result
                    .requests
                    .iter()
                    .filter(|request| request.url.contains(STATE_ENTRY))
                    .count(),
                1
            );
        }
        assert!(result.out.contains("passes (1 read): 6 ok, 1 unset"));
        assert!(result.out.ends_with("1 kind could not be checked.\n"));
    }
}

#[test]
fn datastore_without_api_key_leaves_other_kinds_checkable() {
    let project = Project::with_project();
    project.write("rollout.yml", &format!("{BASE}state: datastore\n"));
    let result = project.run_env(
        &["--env", "production", "--kind", "asset", "--kind", "pass"],
        passes(1, false),
        &|name| (name == "ROBLOSECURITY").then(|| COOKIE.to_owned()),
    );
    assert_eq!(result.code, 0);
    assert!(result.out.contains(crate::context::DATA_STORE_KEY_ERROR));
    assert!(result.out.contains("passes (1 read): 6 ok, 1 unset"));
    assert!(
        result
            .requests
            .iter()
            .all(|request| !request.url.contains("data-stores"))
    );
    assert_eq!(result.requests.len(), 2);
}

#[test]
fn corrupt_state_and_unusable_remote_state_do_not_leak_values_or_fail_check() {
    let project = Project::with_project();
    project.write(".rollout/state/production/state.json", PRIVATE);
    let result = project.run(
        &["--env", "production", "--kind", "asset"],
        RoutedTransport::new(),
    );
    assert_eq!(result.code, 0);
    assert!(
        result
            .out
            .contains("assets: unavailable - cannot read state: corrupt state storage")
    );
    project.write("rollout.yml", &format!("{BASE}state: datastore\n"));
    for body in [
        json!({"etag": PRIVATE, "value": {"format": ITEM_ID}}),
        json!({"etag": PRIVATE, "value": PRIVATE}),
        json!({"etag": PRIVATE}),
    ] {
        let transport = RoutedTransport::new();
        transport.route_json(Method::Get, STATE_ENTRY, 200, body);
        let result = project.run(&["--env", "production", "--kind", "asset"], transport);
        assert_eq!(result.code, 0);
        assert!(
            result
                .out
                .contains("assets: unavailable - cannot read state:")
        );
    }
}

// Inline definitions exercise existence semantics independently of the built-in config's
// current source count. This uses the same guarded transport and text/JSON reporting.
fn inline_check(
    definition: &Definition,
    project: Option<&ProjectReads>,
    transport: RoutedTransport,
) -> KindReport {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let loaded = rollout_overlay::load_spec(None).unwrap();
    let client = Client::new(
        Arc::new(loaded.spec),
        Sender::new(
            CheckTransport(transport.clone()),
            FakeClock::new(),
            RetryPolicy::default(),
        ),
        Credentials::from_lookup(both_credentials),
    );
    let kind = runtime.block_on(check_kind(
        &client,
        std::slice::from_ref(definition),
        definition,
        "100",
        5,
        project,
    ));
    let report = Report {
        universe: "100".to_owned(),
        environment: None,
        kinds: vec![kind],
    };
    let mut text = Vec::new();
    print_text(&report, &mut text).unwrap();
    let output = format!("{}{}", String::from_utf8(text).unwrap(), report.to_json());
    for secret in [KEY, COOKIE, PRIVATE, &ITEM_ID.to_string()] {
        assert!(!output.contains(secret), "{output}");
    }
    assert!(
        transport
            .requests()
            .iter()
            .all(|request| request.method == Method::Get)
    );
    report.kinds.into_iter().next().unwrap()
}

fn named_inputs() -> ProjectReads {
    ProjectReads {
        sections: Ok(json!({"configs": {"InExperienceConfig": {}}})
            .as_object()
            .unwrap()
            .clone()),
        state: Err("must not read state".to_owned()),
    }
}

#[test]
fn first_non_optional_source_alone_decides_named_item_existence() {
    let definition = Definition::from_yaml_str("kind: config\nsection: configs\nid: label\nread:\n  optional:\n    op: GET apis/assets/v1/assets/{assetId}\n    params: {assetId: $id}\n    optional: true\n  identity:\n    op: GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}\n    params: {universeId: $experience.id, repository: $id}\n  later:\n    op: GET gameinternationalization/v1/source-language/games/{gameId}\n    params: {gameId: $experience.id}\nproperties:\n  name: {type: string, read: 'optional:/displayName'}\n  language: {type: string, read: 'later:/languageCode'}\n").unwrap();
    for status in [200, 404, 500] {
        let transport = RoutedTransport::new();
        transport.route_json(
            Method::Get,
            "/assets/v1/assets/InExperienceConfig",
            404,
            json!({"message": PRIVATE}),
        );
        transport.route_json(
            Method::Get,
            "/repositories/InExperienceConfig",
            status,
            json!({"private": PRIVATE}),
        );
        transport.route_json(
            Method::Get,
            "/source-language/games/100",
            404,
            json!({"message": PRIVATE}),
        );
        let report = inline_check(&definition, Some(&named_inputs()), transport.clone());
        assert_eq!(report.not_on_roblox.len(), usize::from(status == 404));
        assert_eq!(
            report.counts[Class::Unavailable.index()],
            if status == 404 { 0 } else { 2 }
        );
        assert!(!report.mismatched());
        assert_eq!(
            transport
                .requests()
                .iter()
                .filter(|request| request.url.contains("assets/v1"))
                .count(),
            1
        );
    }
}

#[test]
fn all_optional_404_reads_cannot_establish_absence() {
    let definition = Definition::from_yaml_str("kind: config\nsection: configs\nid: label\nread:\n  main:\n    op: GET apis/assets/v1/assets/{assetId}\n    params: {assetId: $id}\n    optional: true\nproperties:\n  name: {type: string, read: 'main:/displayName'}\n").unwrap();
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "/assets/v1/assets/InExperienceConfig",
        404,
        json!({"message": PRIVATE}),
    );
    let report = inline_check(&definition, Some(&named_inputs()), transport);
    assert!(report.not_on_roblox.is_empty());
    assert_eq!(report.counts[Class::Unavailable.index()], 1);
}

#[test]
fn list_takes_precedence_over_project_labels_and_state() {
    let definition = Definition::from_yaml_str("kind: sample\nsection: configs\nid: label\nlist:\n  op: GET apis/game-passes/v1/universes/{universeId}/game-passes/creator\n  params: {universeId: $experience.id}\n  items: /gamePasses\n  id: /gamePassId\nproperties:\n  name: {type: string, read: 'item:/name'}\n").unwrap();
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "/game-passes/creator",
        200,
        json!({"gamePasses": [{"gamePassId": ITEM_ID, "name": PRIVATE}]}),
    );
    let report = inline_check(&definition, Some(&named_inputs()), transport.clone());
    assert_eq!(report.source, "list");
    assert_eq!(report.read, 1);
    assert_eq!(report.counts[Class::Ok.index()], 1);
    assert_eq!(transport.requests().len(), 1);
}

#[test]
fn without_project_unlistable_reason_suggests_project_and_sends_no_requests() {
    let definition = rollout_resources::builtin()
        .unwrap()
        .into_iter()
        .find(|definition| definition.kind == "asset")
        .unwrap();
    let transport = RoutedTransport::new();
    let report = inline_check(&definition, None, transport.clone());
    assert!(
        report
            .reason
            .unwrap()
            .contains("pass --project to read the ones in rollout's state")
    );
    assert!(transport.requests().is_empty());
}

#[test]
fn branch_selection_reads_that_environments_bindings_and_named_overrides() {
    let project = Project::with_project();
    project.write("rollout.yml", "environments:\n  production:\n    universe: 200\n    branches: [main]\n  staging:\n    universe: 100\n    branches: [check-test-branch]\n    overrides:\n      configs:\n        InExperienceConfig: {}\nstate: local\n");
    let init = std::process::Command::new("git")
        .args(["init", "--quiet", "--initial-branch=check-test-branch"])
        .current_dir(&project.0)
        .output()
        .unwrap();
    assert!(init.status.success());
    local_state(&project, "production", &[("assets.production", "900002")]);
    local_state(
        &project,
        "staging",
        &[("assets.staging", &ITEM_ID.to_string())],
    );
    let transport = assets(&[ITEM_ID]);
    transport.route_json(
        Method::Get,
        "/universes/100/repositories/InExperienceConfig",
        200,
        config_body(),
    );
    let result = project.run(
        &["--kind", "asset", "--kind", "config", "--json"],
        transport,
    );
    assert_eq!(result.code, 0);
    assert_eq!(result.json()["environment"], "staging");
    // Round 43: the config's `draft` source is read too: `check` calls every source of a kind (the partial update's).
    assert_eq!(result.requests.len(), 3);
    for kind in result.json()["kinds"].as_array().unwrap() {
        assert_eq!(kind["status"], "ok");
        assert_eq!(kind["read"], 1);
    }
}

#[test]
fn absent_named_item_does_not_dilute_existing_property_findings() {
    let project = config_project();
    project.write(
        "rollout.yml",
        &format!("{BASE}configs:\n  FirstAbsent: {{}}\n  Present: {{}}\n  LastAbsent: {{}}\n"),
    );
    let transport = RoutedTransport::new();
    let mut body = config_body();
    body.as_object_mut().unwrap().remove("entries");
    transport.route_json(Method::Get, "/repositories/Present", 200, body);
    transport.route_json(
        Method::Get,
        "/repositories/FirstAbsent",
        404,
        json!({"message": PRIVATE}),
    );
    transport.route_json(
        Method::Get,
        "/repositories/LastAbsent",
        404,
        json!({"message": PRIVATE}),
    );
    let result = project.run(&["--env", "production", "--kind", "config"], transport);
    assert_eq!(result.code, 1);
    assert!(
        result
            .out
            .contains("configs (1 of 3 read): 3 ok, 1 missing\n")
    );
    assert!(result.out.contains("  FirstAbsent: not on Roblox yet\n"));
    assert!(result.out.contains("  LastAbsent: not on Roblox yet\n"));
    assert!(
        result
            .out
            .contains("  missing      entries  published:/entries  1 of 1 items\n")
    );
    assert!(result.out.ends_with("0 kinds could not be checked.\n"));
}

#[test]
fn unselected_state_kinds_do_not_read_datastore() {
    let project = config_project();
    project.write(
        "rollout.yml",
        &format!("{BASE}state: datastore\nconfigs:\n  InExperienceConfig: {{}}\n"),
    );
    let transport = passes(1, false);
    transport.route_json(
        Method::Get,
        "/repositories/InExperienceConfig",
        200,
        config_body(),
    );
    let result = project.run(
        &["--env", "production", "--kind", "config", "--kind", "pass"],
        transport,
    );
    assert_eq!(result.code, 0);
    assert!(result.out.contains("configs (1 read): 4 ok"));
    assert!(
        result
            .requests
            .iter()
            .all(|request| !request.url.contains("data-stores"))
    );
    // Round 43: the config's `draft` source is read too: `check` calls every source of a kind (the partial update's).
    assert_eq!(result.requests.len(), 4);
}

#[test]
fn a_source_every_item_shares_is_read_once_and_each_item_reads_its_own_row() {
    let project = Project::new();
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "/source-language/games/100",
        200,
        json!({"languageCode": "en"}),
    );
    // The two lists for the whole experience, before the list of languages, whose URL they contain.
    transport.route_json(
        Method::Get,
        "/supported-languages/games/100/automatic-translation-status",
        200,
        json!({"data": [
            {"languageCode": "es", "isAutomaticTranslationEnabled": true,
             "isImageTranslationEnabled": false},
            {"languageCode": "fr", "isAutomaticTranslationEnabled": false,
             "isImageTranslationEnabled": true},
        ]}),
    );
    transport.route_json(
        Method::Get,
        "/supported-languages/games/100/universe-display-info-automatic-translation-settings",
        200,
        json!({"data": [
            {"languageCode": "es", "isUniverseDisplayInfoAutomaticTranslationEnabled": true},
            {"languageCode": "fr", "isUniverseDisplayInfoAutomaticTranslationEnabled": false},
        ]}),
    );
    transport.route_json(
        Method::Get,
        "/supported-languages/games/100",
        200,
        json!({"data": [
            {"languageCode": "en", "languageCodeType": "Language", "name": "English"},
            {"languageCode": "es", "languageCodeType": "Language", "name": "Spanish"},
            {"languageCode": "fr", "languageCodeType": "Language", "name": "French"},
            {"languageCode": "de", "languageCodeType": "Language", "name": "German"},
        ]}),
    );
    // The allowed list for the source language, which has a row for every language.
    transport.route_json(
        Method::Get,
        "/automatic-translation/languages/en/target-languages",
        200,
        json!({"sourceLanguage": "en", "targetLanguages": [
            {"languageCode": "es", "isAutomaticTranslationAllowed": true},
            {"languageCode": "fr", "isAutomaticTranslationAllowed": true},
            {"languageCode": "de", "isAutomaticTranslationAllowed": false},
        ]}),
    );
    let result = project.run(
        &["--universe", "100", "--kind", "language", "--json"],
        transport,
    );
    assert_eq!(result.code, 1, "{}{}", result.out, result.err);
    let count = |suffix: &str| {
        result
            .requests
            .iter()
            .filter(|r| r.url.split('?').next().unwrap_or("").ends_with(suffix))
            .count()
    };
    // Three languages, and one request each for the context, the list, the two shared lists and the allowed list.
    assert_eq!(count("/source-language/games/100"), 1);
    assert_eq!(count("/supported-languages/games/100"), 1);
    assert_eq!(count("/automatic-translation-status"), 1);
    assert_eq!(
        count("/universe-display-info-automatic-translation-settings"),
        1
    );
    assert_eq!(count("/target-languages"), 1);
    assert_eq!(result.requests.len(), 5);
    let kind = &result.json()["kinds"][0];
    assert_eq!(kind["listed"], 3);
    assert_eq!(kind["read"], 3);
    // `de` has no row in either list: those three settings are missing for it, and only for it.
    let findings = kind["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 3, "{findings:?}");
    for finding in findings {
        assert_eq!(finding["class"], "missing");
        assert_eq!(finding["items"], 1);
        assert_eq!(finding["of"], 3);
    }
}

#[test]
fn a_plugin_in_state_is_read_by_id_with_get_requests_only() {
    let project = Project::with_project();
    local_state(&project, "production", &[("plugins.editor", "4242")]);
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "/v1/plugins",
        200,
        json!({"data": [
            {"id": 1, "name": PRIVATE, "description": "x", "commentsEnabled": false,
             "versionId": 1, "created": "2026-01-01T00:00:00Z", "updated": "2026-01-01T00:00:00Z"},
            {"id": 4242, "name": PRIVATE, "description": null, "commentsEnabled": true,
             "versionId": 9, "created": "2026-01-01T00:00:00Z", "updated": "2026-02-01T00:00:00Z"}
        ]}),
    );
    // `run` fails the test if any request is not a GET, or if private data is printed.
    let result = project.run(&["--env", "production", "--kind", "plugin"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "rollout check: production (universe 100)\n\nplugins (1 read): 5 ok, 1 unset\n\nResult: 0 kinds have fields that do not match (0 missing, 0 unreadable). 0 kinds could not be checked.\n"
    );
    assert_eq!(result.requests.len(), 1);
    assert!(
        result.requests[0]
            .url
            .ends_with("/v1/plugins?pluginIds=4242"),
        "{}",
        result.requests[0].url
    );
}

#[test]
fn a_list_whose_last_page_has_a_cursor_ends_at_a_repeated_cursor_in_check_too() {
    // `check` lists through the engine's pager: a list ends at an empty page whose cursor was
    // already returned, as it does for a plan.
    let project = Project::new();
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "cursor=c2",
        200,
        json!({"secrets": [], "nextPageCursor": "c2"}),
    );
    transport.route_json(
        Method::Get,
        "cursor=c1",
        200,
        json!({"secrets": [], "nextPageCursor": "c2"}),
    );
    transport.route_json(
        Method::Get,
        "/secrets",
        200,
        json!({"secrets": [{"id": "ONE", "domain": "example.com"}], "nextPageCursor": "c1"}),
    );
    let result = project.run(&["--universe", "100", "--kind", "secret"], transport);
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert!(result.out.contains("secrets"), "{}", result.out);
    assert!(!result.out.contains("came back twice"), "{}", result.out);
    assert_eq!(result.requests.len(), 3, "{:?}", result.requests);
}

#[test]
fn a_history_has_nothing_to_read_without_a_project_and_asks_nothing() {
    let project = Project::new();
    let result = project.run(
        &["--universe", "100", "--kind", "assetVersion"],
        RoutedTransport::new(),
    );
    assert!(result.out.contains("assetVersions"), "{}", result.out);
    assert!(result.out.contains("pass --project"), "{}", result.out);
    assert!(result.requests.is_empty());
}

#[test]
fn a_history_with_no_asset_bound_in_state_is_none_bound_and_asks_nothing() {
    let project = Project::with_project();
    let result = project.run(
        &["--env", "production", "--kind", "assetVersion"],
        RoutedTransport::new(),
    );
    assert!(result.out.contains("none bound in state"), "{}", result.out);
    assert!(result.requests.is_empty());
}

#[test]
fn a_history_is_read_for_the_assets_the_plan_and_import_read_it_for() {
    // `check` takes the assets from the one function the plan and import use: a record of a half-done replacement
    // under the section is not an asset, and a similarly prefixed section is not the section.
    let project = Project::with_project();
    local_state(
        &project,
        "production",
        &[
            ("assets.logo", "123"),
            ("assets.logo~old=999", "999"),
            ("assetsOther.logo", "900002"),
        ],
    );
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "/assets/v1/assets/123/versions",
        200,
        json!({"assetVersions": [{
            "path": "assets/123/versions/1", "createTime": "2026-12-01T10:01:00Z",
            "published": true, "moderationResult": {"moderationState": "Approved"},
            "creationContext": {"creator": {"userId": "42"}}
        }]}),
    );
    let result = project.run(
        &["--env", "production", "--kind", "assetVersion"],
        transport.clone(),
    );
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    let urls: Vec<String> = result.requests.iter().map(|r| r.url.clone()).collect();
    assert_eq!(urls.len(), 1, "{urls:?}");
    assert!(urls[0].contains("/assets/123/versions"), "{urls:?}");
}

#[test]
fn a_config_history_has_nothing_to_read_without_a_project_and_asks_nothing() {
    let project = Project::new();
    let result = project.run(
        &["--universe", "100", "--kind", "configRevision"],
        RoutedTransport::new(),
    );
    assert!(result.out.contains("configRevisions"), "{}", result.out);
    assert!(result.out.contains("pass --project"), "{}", result.out);
    assert!(result.requests.is_empty());
}

#[test]
fn a_config_history_is_read_for_the_configs_state_binds_as_one_page() {
    let project = Project::with_project();
    local_state(
        &project,
        "production",
        &[
            ("configs.InExperienceConfig", "InExperienceConfig"),
            ("configs.InExperienceConfig~old=x", "x"),
            ("configsOther.Main", "900002"),
        ],
    );
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "/repositories/InExperienceConfig/revisions",
        200,
        json!({"revisions": [{
            "revisionId": "rev-1", "version": 1, "time": "2026-12-01T10:01:00Z", "autoRestoreToVersion": -1
        }]}),
    );
    let result = project.run(
        &["--env", "production", "--kind", "configRevision"],
        transport.clone(),
    );
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    let urls: Vec<String> = result.requests.iter().map(|r| r.url.clone()).collect();
    assert_eq!(urls.len(), 1, "{urls:?}");
    assert!(
        urls[0].contains("/repositories/InExperienceConfig/revisions?MaxPageSize=100"),
        "{urls:?}"
    );
}

/// The quota as the sandbox answered on 2026-12-05: the previous refresh is .NET's minimum date with no zone, where no
/// refresh has happened, which is not RFC 3339. It is read as text, so `check` finds nothing unreadable.
#[test]
fn the_quota_as_roblox_answered_with_no_zone_on_the_refresh_date_checks_clean() {
    let project = Project::with_project();
    let result = project.run(
        &["--env", "production", "--kind", "experience"],
        clean_experience_with_quota(json!({
            "monthlyQuota": {
                "previousRefreshDate": "0001-01-01T00:00:00",
                "nextRefreshDate": "2027-01-05T17:41:03.452Z",
                "remaining": 4, "capacity": 5
            },
            "bankQuota": {"remaining": 1, "capacity": 2},
        })),
    );
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert!(result.err.is_empty());
    assert!(
        result.out.contains("experience: 36 ok, 17 unset"),
        "{}",
        result.out
    );
    assert!(
        result.out.contains("0 missing, 0 unreadable"),
        "{}",
        result.out
    );
}
