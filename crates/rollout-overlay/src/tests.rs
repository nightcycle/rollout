#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::json;

use super::*;

const ITEM: &str = "GET badges/v1/items/{itemId}";
const PUBLIC_READS: &[(&str, &str)] = &[
    ("GET badges/v1/badges/{badgeId}", "badges.roblox.com"),
    (
        "GET badges/v1/universes/{universeId}/badges",
        "badges.roblox.com",
    ),
    ("GET games/v2/games/{universeId}/media", "games.roblox.com"),
    ("GET thumbnails/v1/games/icons", "thumbnails.roblox.com"),
    (
        "GET thumbnails/v1/games/multiget/thumbnails",
        "thumbnails.roblox.com",
    ),
    (
        "GET thumbnails/v1/developer-products/icons",
        "thumbnails.roblox.com",
    ),
];

fn fixture() -> Spec {
    Spec::from_value(json!({
        "servers": [{"url": "https://badges.roblox.com"}],
        "paths": {
            "/v1/items/{itemId}": {"get": {
                "operationId": "ReadItem",
                "summary": "existing",
                "security": [{"roblox-legacy-cookie": []}],
                "responses": {"200": {"description": "before"}}
            }},
            "/legacy-badges/v1/items/{itemId}": {"get": {
                "operationId": "LegacyReadItem",
                "servers": [{"url": "https://apis.roblox.com"}],
                "security": [{"roblox-api-key": []}]
            }}
        }
    }))
    .unwrap()
}

fn patch(name: &str, sections: &str) -> Overlay {
    Overlay::from_yaml_str(
        name,
        Origin::Project,
        &format!("rollout-patch:\n  reason: fixture\n{sections}"),
    )
    .unwrap()
}

fn public_patch() -> Overlay {
    patch(
        "public",
        &format!("operations:\n  '{ITEM}': {{security: []}}"),
    )
}

fn invalid_at(text: &str, expected_location: &str) -> String {
    let error = Overlay::from_yaml_str("broken.yml", Origin::Project, text).unwrap_err();
    let shown = error.to_string();
    match error {
        OverlayError::Invalid { name, location, .. } => {
            assert_eq!(name, "broken.yml");
            assert_eq!(location, expected_location);
        }
        _ => panic!("expected Invalid, got {shown}"),
    }
    shown
}

#[test]
fn parse_full_example_and_resource_lookup() {
    let overlay = Overlay::from_yaml_str(
        "example",
        Origin::Builtin,
        r#"
rollout-patch:
  reason: These reads are labelled cookie-only but answer with no credentials.
  verified: 2026-12-01
  issue: https://github.com/nightcycle/rollout/issues/1
operations:
  "GET badges/v1/badges/{badgeId}":
    security: []
  "POST badges/v1/universes/{universeId}/badges @ badges.roblox.com":
    x-roblox-stability: BETA
spec:
  components:
    schemas:
      Example: { type: object }
resources:
  badge:
    properties:
      enabled:
        read: main:/isEnabled
"#,
    )
    .unwrap();
    assert_eq!(overlay.name, "example");
    assert_eq!(overlay.origin, Origin::Builtin);
    assert_eq!(overlay.verified.as_deref(), Some("2026-12-01"));
    assert_eq!(
        overlay.issue.as_deref(),
        Some("https://github.com/nightcycle/rollout/issues/1")
    );
    assert!(overlay.reason.starts_with("These reads"));
    assert!(overlay.touches_spec());
    assert_eq!(
        overlay.resource_patch("badge"),
        Some(&json!({"properties": {"enabled": {"read": "main:/isEnabled"}}}))
    );
    assert_eq!(overlay.resource_patch("place"), None);
    assert!(public_patch().resource_patch("badge").is_none());
}

#[test]
fn parse_rejects_unknown_keys_with_the_key_and_location() {
    assert!(
        invalid_at(
            "rollout-patch: {reason: x, target: spec}\nspec: {}",
            "rollout-patch.target"
        )
        .contains("unknown key `target`")
    );
    assert!(
        invalid_at("rollout-patch: {reason: x}\nspce: {}", "spce").contains("unknown key `spce`")
    );
}

#[test]
fn parse_requires_header_reason_and_a_section() {
    invalid_at("spec: {}", "rollout-patch");
    for header in [
        "{}",
        "{reason: ''}",
        "{reason: '  '}",
        "{reason: 5}",
        "{reason: null}",
    ] {
        invalid_at(
            &format!("rollout-patch: {header}\nspec: {{}}"),
            "rollout-patch.reason",
        );
    }
    invalid_at("rollout-patch: {reason: x}", "$");
}

#[test]
fn parse_rejects_wrong_shapes_and_header_types_with_locations() {
    invalid_at("[]", "$");
    invalid_at("rollout-patch: []\nspec: {}", "rollout-patch");
    for key in ["verified", "issue"] {
        invalid_at(
            &format!("rollout-patch: {{reason: x, {key}: 42}}\nspec: {{}}"),
            &format!("rollout-patch.{key}"),
        );
    }
    for section in ["operations", "resources"] {
        for value in ["[]", "null", "{1: {}}", "{'': {}}"] {
            invalid_at(
                &format!("rollout-patch: {{reason: x}}\n{section}: {value}"),
                section,
            );
        }
    }
    invalid_at(
        "rollout-patch: {reason: x, 1: x}\nspec: {}",
        "rollout-patch",
    );
    invalid_at("rollout-patch: {reason: x}\n1: {}\nspec: {}", "$");
    invalid_at(
        "rollout-patch: {reason: x}\noperations:\n  'GET badges/v1/items @ ': {}",
        "operations.GET badges/v1/items @ ",
    );
}

#[test]
fn parse_rejects_invalid_yaml_and_duplicate_keys() {
    for text in [
        "[",
        "rollout-patch: {reason: x, reason: y}\nspec: {}",
        "rollout-patch: {reason: x}\nspec: {}\nspec: {}",
    ] {
        let error = Overlay::from_yaml_str("bad.yaml", Origin::Project, text).unwrap_err();
        assert!(matches!(error, OverlayError::Yaml { .. }));
        assert!(error.to_string().contains("bad.yaml"));
    }
}

#[test]
fn operations_patch_every_transport() {
    let mut spec = fixture();
    let applied = apply_to_spec(&mut spec, &[public_patch()]).unwrap();
    let operation = spec.operation(ITEM).unwrap();
    assert_eq!(operation.transports.len(), 2);
    assert!(
        operation
            .transports
            .iter()
            .all(|transport| transport.auth.is_public())
    );
    assert!(applied[0].changed);
    assert_eq!(applied[0].changed_operations, [ITEM]);
    assert!(applied[0].added_operations.is_empty());
}

#[test]
fn operations_can_select_one_host_case_insensitively_excluding_port_and_path() {
    let mut spec = fixture();
    spec.apply_patch(&json!({"servers": [{"url": "https://badges.roblox.com:443/base"}]}))
        .unwrap();
    let overlay = patch(
        "one-host",
        &format!("operations:\n  '{ITEM} @ BADGES.ROBLOX.COM': {{security: []}}"),
    );
    apply_to_spec(&mut spec, &[overlay]).unwrap();
    let operation = spec.operation(ITEM).unwrap();
    assert_eq!(operation.transports.len(), 2);
    for transport in &operation.transports {
        if host(&transport.base_url) == Some("apis.roblox.com") {
            assert!(transport.auth.api_key);
        } else {
            assert!(transport.auth.is_public());
        }
    }
}

#[test]
fn operations_lookup_accepts_case_parameter_names_and_both_roblox_aliases() {
    for selector in ["get BADGES/v1/ITEMS/{id}", "ReadItem", "LegacyReadItem"] {
        let mut spec = fixture();
        let overlay = patch(
            "alias",
            &format!("operations:\n  '{selector}': {{security: []}}"),
        );
        let applied = apply_to_spec(&mut spec, &[overlay]).unwrap();
        assert_eq!(applied[0].changed_operations, [ITEM]);
        assert!(
            spec.operation(ITEM)
                .unwrap()
                .transports
                .iter()
                .all(|transport| transport.auth.is_public())
        );
    }
}

#[test]
fn unknown_operation_or_host_is_named_and_atomic() {
    for selector in [
        "GET badges/v1/missing",
        "GET badges/v1/items/{itemId} @ evilbadges.roblox.com",
    ] {
        let mut spec = fixture();
        let original = spec.clone();
        let overlay = patch(
            "unknown.yml",
            &format!(
                "operations:\n  'ReadItem': {{summary: must roll back}}\n  '{selector}': {{security: []}}"
            ),
        );
        let error = apply_to_spec(&mut spec, &[overlay]).unwrap_err();
        assert!(matches!(error, OverlayError::Apply { .. }));
        assert!(error.to_string().contains("unknown.yml"));
        assert!(error.to_string().contains(selector));
        assert_eq!(spec, original);
    }
}

#[test]
fn raw_patch_merges_objects_replaces_arrays_and_removes_keys() {
    let mut spec = fixture();
    let overlay = patch(
        "raw",
        r#"
spec:
  components:
    schemas:
      Example: {type: object}
  paths:
    /v1/items/{itemId}:
      get:
        summary: null
        security: []
        tags: [patched]
"#,
    );
    let reports = apply_to_spec(&mut spec, &[overlay]).unwrap();
    let object = &spec.document()["paths"]["/v1/items/{itemId}"]["get"];
    assert!(object.get("summary").is_none());
    assert_eq!(object["tags"], json!(["patched"]));
    assert_eq!(object["security"], json!([]));
    assert_eq!(
        spec.document()["components"]["schemas"]["Example"]["type"],
        "object"
    );
    assert_eq!(reports[0].changed_operations, [ITEM]);
}

#[test]
fn raw_patch_adds_only_marked_undocumented_operations() {
    for marker in [
        "",
        "x-rollout-source: documented",
        "x-rollout-source: undocumented",
    ] {
        let mut spec = fixture();
        let original = spec.clone();
        let overlay = patch(
            "add.yml",
            &format!(
                "spec:\n  paths:\n    /v1/new:\n      post:\n        summary: added\n        {marker}"
            ),
        );
        let result = apply_to_spec(&mut spec, &[overlay]);
        if marker.ends_with(": undocumented") {
            let reports = result.unwrap();
            assert!(reports[0].changed);
            assert_eq!(reports[0].added_operations, ["POST badges/v1/new"]);
            assert!(reports[0].changed_operations.is_empty());
        } else {
            let message = result.unwrap_err().to_string();
            assert!(message.contains("add.yml"));
            assert!(message.contains("POST badges/v1/new"));
            assert!(message.contains("x-rollout-source: undocumented"));
            assert_eq!(spec, original);
        }
    }
}

#[test]
fn every_transport_of_an_added_operation_needs_the_marker() {
    let mut spec = fixture();
    let original = spec.clone();
    let overlay = patch(
        "twins",
        r#"
spec:
  paths:
    /v1/new:
      get: {x-rollout-source: undocumented}
    /legacy-badges/v1/new:
      get:
        servers: [{url: https://apis.roblox.com}]
        security: [{roblox-api-key: []}]
"#,
    );
    assert!(apply_to_spec(&mut spec, &[overlay]).is_err());
    assert_eq!(spec, original);
}

#[test]
fn raw_patch_removes_operations_with_null() {
    let mut spec = fixture();
    let overlay = patch(
        "remove",
        "spec:\n  paths:\n    /v1/items/{itemId}:\n      get: null\n    /legacy-badges/v1/items/{itemId}: null",
    );
    let reports = apply_to_spec(&mut spec, &[overlay]).unwrap();
    assert!(spec.is_empty());
    assert!(
        !spec.document()["paths"]["/v1/items/{itemId}"]
            .as_object()
            .unwrap()
            .contains_key("get")
    );
    assert_eq!(reports[0].changed_operations, [ITEM]);
    assert!(reports[0].added_operations.is_empty());
}

#[test]
fn invalid_raw_spec_rolls_back_operation_changes_too() {
    for raw in ["null", "[]", "{paths: null}"] {
        let mut spec = fixture();
        let original = spec.clone();
        let overlay = patch(
            "invalid-root",
            &format!("operations:\n  '{ITEM}': {{summary: rollback}}\nspec: {raw}"),
        );
        let error = apply_to_spec(&mut spec, &[overlay]).unwrap_err();
        assert!(error.to_string().contains("invalid-root"));
        assert_eq!(spec, original);
    }
}

#[test]
fn overlay_order_allows_patching_an_operation_added_by_the_previous_overlay() {
    let mut spec = fixture();
    let overlays = [
        patch(
            "add",
            "spec:\n  paths:\n    /v1/new:\n      get: {x-rollout-source: undocumented, summary: first}",
        ),
        patch(
            "edit",
            "operations:\n  'GET badges/v1/new': {summary: second}",
        ),
    ];
    let reports = apply_to_spec(&mut spec, &overlays).unwrap();
    assert_eq!(
        spec.operation("GET badges/v1/new")
            .unwrap()
            .summary
            .as_deref(),
        Some("second")
    );
    assert_eq!(reports[0].added_operations, ["GET badges/v1/new"]);
    assert_eq!(reports[1].changed_operations, ["GET badges/v1/new"]);
    assert_eq!(
        reports
            .iter()
            .map(|report| report.name.as_str())
            .collect::<Vec<_>>(),
        ["add", "edit"]
    );
}

#[test]
fn failing_second_overlay_preserves_first_only() {
    let mut spec = fixture();
    let mut expected = fixture();
    apply_to_spec(&mut expected, &[public_patch()]).unwrap();
    let broken = patch(
        "second",
        &format!(
            "operations:\n  '{ITEM}': {{summary: rollback}}\nspec:\n  paths:\n    /v1/new:\n      post: {{summary: unmarked}}"
        ),
    );
    let error = apply_to_spec(&mut spec, &[public_patch(), broken]).unwrap_err();
    assert!(error.to_string().contains("second"));
    assert_eq!(spec, expected);
}

#[test]
fn operations_then_spec_is_the_documented_within_file_order() {
    let mut spec = fixture();
    let overlay = patch(
        "combined",
        &format!(
            "operations:\n  '{ITEM}': {{summary: first}}\nspec:\n  paths:\n    /v1/items/{{itemId}}:\n      get: {{summary: second}}"
        ),
    );
    apply_to_spec(&mut spec, &[overlay]).unwrap();
    assert_eq!(
        spec.document()["paths"]["/v1/items/{itemId}"]["get"]["summary"],
        "second"
    );
}

#[test]
fn stale_reports_compare_the_whole_document_and_operation_objects() {
    let mut spec = fixture();
    let overlay = patch(
        "response-only",
        "spec:\n  paths:\n    /v1/items/{itemId}:\n      get:\n        responses:\n          '200': {description: after}",
    );
    let reports = apply_to_spec(&mut spec, &[overlay.clone(), overlay]).unwrap();
    assert!(reports[0].changed);
    assert_eq!(reports[0].changed_operations, [ITEM]);
    assert!(!reports[0].is_stale());
    assert!(!reports[1].changed);
    assert!(reports[1].is_stale());
    assert!(reports[1].changed_operations.is_empty());
}

#[test]
fn already_matching_and_empty_spec_patches_are_stale() {
    let mut spec = fixture();
    let overlays = [
        patch(
            "same",
            "operations:\n  'ReadItem @ badges.roblox.com': {summary: existing}",
        ),
        patch("empty", "spec: {}"),
    ];
    for report in apply_to_spec(&mut spec, &overlays).unwrap() {
        assert!(!report.changed);
        assert!(report.is_stale());
    }
}

#[test]
fn resource_only_overlay_is_reported_without_being_called_stale() {
    let mut spec = fixture();
    let original = spec.clone();
    let overlay = patch(
        "resources",
        "resources:\n  badge: {properties: {enabled: null}}\n  place: null",
    );
    assert!(!overlay.touches_spec());
    assert_eq!(overlay.resource_patch("place"), Some(&Value::Null));
    let reports = apply_to_spec(&mut spec, &[overlay]).unwrap();
    assert_eq!(reports.len(), 1);
    assert!(!reports[0].changed);
    assert!(!reports[0].touches_spec);
    assert!(!reports[0].is_stale());
    assert!(reports[0].changed_operations.is_empty());
    assert!(reports[0].added_operations.is_empty());
    assert_eq!(spec, original);
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/w-spec/overlay-tests");
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = base.join(format!(
            "{}-{stamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, sections: &str) {
        std::fs::write(
            self.0.join(name),
            format!("rollout-patch: {{reason: {name}}}\n{sections}"),
        )
        .unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/w-spec/overlay-tests");
        if self.0.starts_with(base) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[test]
fn directory_loading_sorts_both_extensions_and_ignores_other_files_and_subdirectories() {
    let scratch = Scratch::new();
    scratch.write("z-last.yml", "resources: {}");
    scratch.write("a-first.yaml", "spec: {}");
    std::fs::write(scratch.0.join("ignore.txt"), "[").unwrap();
    std::fs::create_dir(scratch.0.join("nested.yml")).unwrap();
    std::fs::write(scratch.0.join("nested.yml/bad.yml"), "[").unwrap();
    let overlays = load_dir(&scratch.0, Origin::Project).unwrap();
    assert_eq!(
        overlays
            .iter()
            .map(|overlay| overlay.name.as_str())
            .collect::<Vec<_>>(),
        ["a-first", "z-last"]
    );
    assert!(
        overlays
            .iter()
            .all(|overlay| overlay.origin == Origin::Project)
    );
    assert!(
        load_dir(&scratch.0.join("missing"), Origin::Project)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn directory_errors_name_the_file_in_parsing_and_application() {
    let scratch = Scratch::new();
    std::fs::write(scratch.0.join("broken.yaml"), "[").unwrap();
    assert!(
        load_dir(&scratch.0, Origin::Project)
            .unwrap_err()
            .to_string()
            .contains("broken.yaml")
    );
    scratch.write("broken.yaml", "operations:\n  'GET badges/v1/unknown': {}");
    let overlays = load_dir(&scratch.0, Origin::Project).unwrap();
    assert!(
        apply_to_spec(&mut fixture(), &overlays)
            .unwrap_err()
            .to_string()
            .contains("broken.yaml")
    );
    std::fs::write(scratch.0.join("broken.yaml"), [0xff]).unwrap();
    let error = load_dir(&scratch.0, Origin::Project).unwrap_err();
    assert!(matches!(error, OverlayError::Io { .. }));
    assert!(error.to_string().contains("broken.yaml"));
}

#[test]
fn directory_loading_reports_a_file_in_place_of_a_directory() {
    let scratch = Scratch::new();
    scratch.write("file.yml", "spec: {}");
    assert!(matches!(
        load_dir(&scratch.0.join("file.yml"), Origin::Project),
        Err(OverlayError::Io { .. })
    ));
}

#[test]
fn builtins_load_and_every_one_changes_the_embedded_spec() {
    let overlays = builtin().unwrap();
    let names: Vec<&str> = overlays.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "analytics-alert-create-required",
            "asset-create-required",
            "asset-scopes-are-alternatives",
            "conditional-rule-empty-is-dropped",
            "config-revision-skip-does-not-page",
            "event-create-required",
            "experiment-state-filter-not-deleted",
            "legacy-settings-text",
            "localization-reads-cookie",
            "localization-scope-not-offered",
            "log-rule-list-status",
            "place-list-items",
            "public-reads",
            "repository-names-roblox-allows",
            "target-languages-read-cookie",
            "translation-quota-refresh-text",
        ]
    );
    for overlay in &overlays {
        assert_eq!(overlay.origin, Origin::Builtin);
        let verified = if overlay.name.ends_with("-create-required") {
            None
        } else if overlay.name == "config-revision-skip-does-not-page"
            || overlay.name == "conditional-rule-empty-is-dropped"
            || overlay.name == "experiment-state-filter-not-deleted"
            || overlay.name == "repository-names-roblox-allows"
        {
            Some("2026-12-04")
        } else if overlay.name == "translation-quota-refresh-text"
            || overlay.name == "target-languages-read-cookie"
            || overlay.name == "asset-scopes-are-alternatives"
        {
            Some("2026-12-05")
        } else {
            Some("2026-12-01")
        };
        assert_eq!(overlay.verified.as_deref(), verified, "{}", overlay.name);
    }
    let reports = apply_to_spec(&mut Spec::embedded().unwrap(), &overlays).unwrap();
    assert!(
        reports
            .iter()
            .all(|report| report.changed && !report.is_stale())
    );
    let changed = |name: &str| {
        reports
            .iter()
            .find(|report| report.name == name)
            .map(|report| report.changed_operations.len())
    };
    // It changes a model two responses share, and no operation's own entry.
    assert_eq!(changed("analytics-alert-create-required"), Some(1));
    assert_eq!(changed("asset-create-required"), Some(1));
    assert_eq!(changed("asset-scopes-are-alternatives"), Some(2));
    assert_eq!(changed("conditional-rule-empty-is-dropped"), Some(0));
    assert_eq!(changed("config-revision-skip-does-not-page"), Some(1));
    assert_eq!(changed("event-create-required"), Some(1));
    assert_eq!(changed("experiment-state-filter-not-deleted"), Some(1));
    assert_eq!(changed("legacy-settings-text"), Some(0));
    assert_eq!(changed("localization-reads-cookie"), Some(3));
    assert_eq!(changed("localization-scope-not-offered"), Some(26));
    assert_eq!(changed("log-rule-list-status"), Some(1));
    assert_eq!(changed("place-list-items"), Some(1));
    assert_eq!(changed("public-reads"), Some(6));
    assert_eq!(changed("repository-names-roblox-allows"), Some(0));
    assert_eq!(changed("target-languages-read-cookie"), Some(1));
    assert_eq!(changed("translation-quota-refresh-text"), Some(0));
}

/// The document's `Repository` enum lists nine names; Roblox allows six with an API key (seen live on 2026-12-04), and the
/// built-in patch narrows the enum to them, with the reason it was given.
#[test]
fn the_repository_enum_is_narrowed_to_the_six_names_roblox_allows() {
    const ALLOWED: [&str; 6] = [
        "InExperienceConfig",
        "RecommendationServicesConfig",
        "DataStoresConfig",
        "ExtendedServicesConfig",
        "LeaderboardsConfig",
        "JourneysConfig",
    ];
    let mut spec = Spec::embedded().unwrap();
    let before = spec
        .pointer("/components/schemas/Repository/enum")
        .unwrap()
        .as_array()
        .unwrap()
        .len();
    assert_eq!(before, 9);
    let overlays: Vec<_> = builtin()
        .unwrap()
        .into_iter()
        .filter(|overlay| overlay.name == "repository-names-roblox-allows")
        .collect();
    assert_eq!(overlays.len(), 1);
    assert!(
        overlays[0]
            .reason
            .contains("Repository 'AntiCheatConfig' is not allowed")
    );
    apply_to_spec(&mut spec, &overlays).unwrap();
    let schema = spec.pointer("/components/schemas/Repository").unwrap();
    assert_eq!(schema["enum"], serde_json::json!(ALLOWED));
    assert_eq!(schema["x-enum-varnames"], serde_json::json!(ALLOWED));
    assert_eq!(schema["type"], "string");
}

/// A prose correction changes only this operation's request, keeps the original fields,
/// covers every offered media type, and becomes stale on a second application.
fn assert_create_requirement_patch(
    name: &str,
    operation: &str,
    required_at: &str,
    fields: &[&str],
    quotes_at: &[&str],
) {
    let before = Spec::embedded().unwrap();
    let overlay = builtin()
        .unwrap()
        .into_iter()
        .find(|overlay| overlay.name == name)
        .unwrap();
    assert_eq!(overlay.origin, Origin::Builtin);
    assert_eq!(overlay.verified, None);
    assert!(overlay.reason.contains("document's words"));
    assert!(
        overlay
            .reason
            .contains("schema does not mark them required")
    );
    for pointer in quotes_at {
        let description = before.pointer(pointer).unwrap().as_str().unwrap();
        let words = description.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(overlay.reason.contains(&words), "{name}: {words}");
    }
    let mut after = before.clone();
    let reports = apply_to_spec(&mut after, std::slice::from_ref(&overlay)).unwrap();
    assert!(reports[0].changed);
    assert!(!reports[0].is_stale());
    assert!(reports[0].added_operations.is_empty());
    assert_eq!(reports[0].changed_operations, [operation]);

    let mut restored = after.document().clone();
    for transport in &before.operation(operation).unwrap().transports {
        let request = format!("{}/requestBody", transport.pointer);
        let content = after.pointer(&request).unwrap()["content"]
            .as_object()
            .unwrap();
        for (media, body) in content {
            assert_eq!(
                body["schema"].pointer(required_at),
                Some(&json!(fields)),
                "{name}: {media}"
            );
        }
        assert_eq!(
            rollout_spec::request_fields(&after, transport),
            rollout_spec::request_fields(&before, transport),
            "{name}: original field schemas must remain available"
        );
        *restored.pointer_mut(&request).unwrap() = before.pointer(&request).unwrap().clone();
    }
    assert_eq!(&restored, before.document(), "{name}: request-only change");
    let reports = apply_to_spec(&mut after, &[overlay]).unwrap();
    assert!(!reports[0].changed);
    assert!(reports[0].is_stale());
    assert!(reports[0].changed_operations.is_empty());
}

#[test]
fn asset_create_requirements_change_only_its_request_and_become_stale() {
    assert_create_requirement_patch(
        "asset-create-required",
        "POST apis/assets/v1/assets",
        "/properties/request/required",
        &["displayName", "description", "assetType"],
        &[
            "/components/schemas/AssetsUploadApi.Asset/properties/displayName/description",
            "/components/schemas/AssetsUploadApi.Asset/properties/description/description",
            "/components/schemas/AssetsUploadApi.Asset/properties/assetType/description",
        ],
    );
}

#[test]
fn alert_create_requirements_change_only_its_request_and_become_stale() {
    assert_create_requirement_patch(
        "analytics-alert-create-required",
        "POST apis/analytics-alert-control-plane/v1/resource/{resourceType}/id/{resourceId}/alerts",
        "/allOf/1/properties/condition/required",
        &["operator", "threshold", "evaluationMode"],
        &[],
    );
    let before = Spec::embedded().unwrap();
    let description = before.document()["components"]["schemas"]
        ["AnalyticsAlertControlPlane.Models.AlertConditionInput"]["description"]
        .as_str()
        .unwrap()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let overlay = builtin()
        .unwrap()
        .into_iter()
        .find(|overlay| overlay.name == "analytics-alert-create-required")
        .unwrap();
    for quote in [
        "On create, `operator`, `threshold`, and `evaluationMode` are all required.",
        "On update (PATCH), the entire `condition` object is optional; when included, any sub-field can be omitted to keep its current value.",
    ] {
        assert!(description.contains(quote));
        assert!(overlay.reason.contains(quote));
    }
}

#[test]
fn event_create_requirements_change_only_its_request_and_become_stale() {
    assert_create_requirement_patch(
        "event-create-required",
        "POST apis/virtual-events/v3/universes/{universeId}/game-events",
        "/required",
        &["title", "subtitle", "startTime", "endTime"],
        &[
            "/components/schemas/CreateGameEventRequest/properties/title/description",
            "/components/schemas/CreateGameEventRequest/properties/subtitle/description",
            "/components/schemas/CreateGameEventRequest/properties/startTime/description",
            "/components/schemas/CreateGameEventRequest/properties/endTime/description",
        ],
    );
}

#[test]
fn localization_reads_add_cookie_and_preserve_key_and_scopes_without_adding_oauth() {
    let before = Spec::embedded().unwrap();
    let overlay = builtin()
        .unwrap()
        .into_iter()
        .find(|overlay| overlay.name == "localization-reads-cookie")
        .unwrap();
    let mut after = before.clone();
    apply_to_spec(&mut after, &[overlay]).unwrap();
    for id in [
        "GET gameinternationalization/v1/name-description/games/{gameId}",
        "GET gameinternationalization/v1/source-language/games/{gameId}",
    ] {
        let operation = after.operation(id).unwrap();
        assert_eq!(operation.transports.len(), 1, "{id}");
        for transport in &operation.transports {
            assert!(transport.auth.api_key, "{id}");
            assert!(transport.auth.cookie, "{id}");
            // The pin of creator-docs 1527460 marks the scope first-party OAuth only and lists
            // no OAuth 2 for these reads; the overlay does not put it back.
            assert!(!transport.auth.oauth2, "{id}");
            assert_eq!(transport.scopes, ["universe.localization:read"]);
            let mut expected = before.pointer(&transport.pointer).unwrap().clone();
            assert_eq!(expected["security"], json!([{"roblox-api-key": []}]));
            expected["security"]
                .as_array_mut()
                .unwrap()
                .push(json!({"roblox-legacy-cookie": []}));
            assert_eq!(after.pointer(&transport.pointer), Some(&expected));
        }
    }
}

#[test]
fn unavailable_localization_scope_removes_keys_preserves_other_auth_and_becomes_stale() {
    let mut before = Spec::embedded().unwrap();
    let overlays = builtin().unwrap();
    let patch = overlays
        .iter()
        .find(|overlay| overlay.name == "localization-scope-not-offered")
        .unwrap();
    assert_eq!(patch.verified.as_deref(), Some("2026-12-01"));
    assert!(patch.reason.contains("99 entries"));
    assert!(patch.reason.contains("403 Scope not authorized"));
    // The earlier live-read patch establishes cookie access for three of these reads.
    let cookie = overlays
        .iter()
        .find(|overlay| overlay.name == "localization-reads-cookie")
        .unwrap();
    apply_to_spec(&mut before, std::slice::from_ref(cookie)).unwrap();
    let candidates: Vec<_> = before
        .operations()
        .filter(|operation| {
            operation.transports.iter().any(|transport| {
                transport.auth.api_key
                    && transport.scopes.iter().any(|scope| {
                        matches!(
                            scope.as_str(),
                            "universe.localization:read" | "universe.localization:write"
                        )
                    })
            })
        })
        .collect();
    assert_eq!(candidates.len(), 28);
    let expected: Vec<_> = candidates
        .iter()
        .filter(|operation| {
            operation
                .transports
                .iter()
                .all(|transport| transport.auth.cookie)
        })
        .map(|operation| operation.id.clone())
        .collect();
    assert_eq!(expected.len(), 26);
    let excluded: Vec<_> = candidates
        .iter()
        .filter(|operation| !expected.contains(&operation.id))
        .map(|operation| operation.id.as_str())
        .collect();
    assert_eq!(
        excluded,
        [
            "GET gameinternationalization/v1/automatic-translation/languages/{languageCode}/target-languages",
            "GET gameinternationalization/v1/source-language/games/{gameId}/language-with-locales",
        ]
    );
    let mut after = before.clone();
    let reports = apply_to_spec(&mut after, std::slice::from_ref(patch)).unwrap();
    assert!(reports[0].changed && !reports[0].is_stale());
    assert_eq!(reports[0].changed_operations, expected);
    assert!(reports[0].added_operations.is_empty());
    for id in [
        "GET gameinternationalization/v1/source-language/games/{gameId}",
        "GET gameinternationalization/v1/name-description/games/{gameId}",
        "PATCH translationroles/v1/game-localization-roles/games/{gameId}",
    ] {
        assert!(expected.iter().any(|changed| changed == id), "{id}");
    }
    let mut restored = after.document().clone();
    for id in &expected {
        let operation = after.operation(id).unwrap();
        for transport in &operation.transports {
            assert!(transport.auth.cookie && !transport.auth.api_key, "{id}");
            let original = before.pointer(&transport.pointer).unwrap();
            let mut expected_object = original.clone();
            expected_object["security"]
                .as_array_mut()
                .unwrap()
                .retain(|requirement| requirement.get("roblox-api-key").is_none());
            assert_eq!(
                after.pointer(&transport.pointer),
                Some(&expected_object),
                "{id}"
            );
            *restored.pointer_mut(&transport.pointer).unwrap() = original.clone();
        }
    }
    assert_eq!(
        &restored,
        before.document(),
        "only the selected security arrays change"
    );
    for id in excluded {
        assert_eq!(after.operation(id), before.operation(id), "{id}");
    }
    let reports = apply_to_spec(&mut after, std::slice::from_ref(patch)).unwrap();
    assert!(reports[0].is_stale() && !reports[0].changed);
    assert!(reports[0].changed_operations.is_empty());
}

#[test]
fn the_target_language_read_takes_the_cookie_instead_of_the_key_and_becomes_stale() {
    const ID: &str = "GET gameinternationalization/v1/automatic-translation/languages/{languageCode}/target-languages";
    let before = Spec::embedded().unwrap();
    let patch = builtin()
        .unwrap()
        .into_iter()
        .find(|overlay| overlay.name == "target-languages-read-cookie")
        .unwrap();
    assert_eq!(patch.verified.as_deref(), Some("2026-12-05"));
    assert!(patch.reason.contains("403"));
    assert!(patch.reason.contains("200"));
    let was = before.operation(ID).unwrap();
    assert_eq!(was.transports.len(), 1);
    assert!(was.transports[0].auth.api_key && !was.transports[0].auth.cookie);
    assert_eq!(was.transports[0].scopes, ["universe.localization:read"]);

    let mut after = before.clone();
    let reports = apply_to_spec(&mut after, std::slice::from_ref(&patch)).unwrap();
    assert!(reports[0].changed && !reports[0].is_stale());
    assert_eq!(reports[0].changed_operations, [ID]);
    let now = after.operation(ID).unwrap();
    let auth = &now.transports[0].auth;
    assert!(auth.cookie && !auth.api_key && !auth.oauth2);
    let mut expected = before.pointer(&was.transports[0].pointer).unwrap().clone();
    expected["security"] = json!([{"roblox-legacy-cookie": []}]);
    assert_eq!(after.pointer(&now.transports[0].pointer), Some(&expected));

    // Once the document lists the cookie and no key, the patch changes nothing: stale.
    let reports = apply_to_spec(&mut after, std::slice::from_ref(&patch)).unwrap();
    assert!(reports[0].is_stale() && !reports[0].changed);
}

#[test]
fn the_asset_update_keeps_its_base_scope_and_becomes_stale() {
    const IDS: [(&str, &str); 2] = [
        ("PATCH apis/assets/v1/assets/{assetId}", "asset:write"),
        ("GET apis/assets/v1/operations/{operationId}", "asset:write"),
    ];
    let before = Spec::embedded().unwrap();
    let patch = builtin()
        .unwrap()
        .into_iter()
        .find(|overlay| overlay.name == "asset-scopes-are-alternatives")
        .unwrap();
    assert_eq!(patch.verified.as_deref(), Some("2026-12-05"));
    assert!(patch.reason.contains("alternatives"));
    for (id, _) in IDS {
        let scopes = &before.operation(id).unwrap().transports[0].scopes;
        assert_eq!(
            scopes,
            &["asset:write", "universe-places:write", "universe:publish"],
            "{id}"
        );
    }
    let mut after = before.clone();
    let reports = apply_to_spec(&mut after, std::slice::from_ref(&patch)).unwrap();
    assert!(reports[0].changed && !reports[0].is_stale());
    let mut changed = reports[0].changed_operations.clone();
    changed.sort();
    let mut wanted: Vec<String> = IDS.iter().map(|(id, _)| id.to_string()).collect();
    wanted.sort();
    assert_eq!(changed, wanted);
    for (id, scope) in IDS {
        let operation = after.operation(id).unwrap();
        assert_eq!(operation.transports[0].scopes, [scope], "{id}");
        // Only the scope list changes: the key and OAuth 2 stay.
        let auth = &operation.transports[0].auth;
        assert!(auth.api_key && auth.oauth2, "{id}");
    }
    // The sibling reads and writes keep what the document gives.
    for id in [
        "POST apis/assets/v1/assets",
        "GET apis/assets/v1/assets/{assetId}",
    ] {
        assert_eq!(after.operation(id), before.operation(id), "{id}");
    }
    let reports = apply_to_spec(&mut after, std::slice::from_ref(&patch)).unwrap();
    assert!(reports[0].is_stale() && !reports[0].changed);
}

#[test]
fn legacy_settings_text_changes_only_the_shared_response_model_and_no_write() {
    const READ: &str = "GET develop/v1/universes/{universeId}/configuration";
    const WRITE: &str = "PATCH develop/v2/universes/{universeId}/configuration";
    const MODEL: &str = "/components/schemas/Roblox.Api.Develop.Models.UniverseSettingsResponse";
    const FIELDS: [&str; 7] = [
        "genre",
        "universeAvatarType",
        "universeAnimationType",
        "universeCollisionType",
        "universeJointPositioningType",
        "universeScaleType",
        "universeBodyType",
    ];
    let before = Spec::embedded().unwrap();
    let overlay = builtin()
        .unwrap()
        .into_iter()
        .find(|overlay| overlay.name == "legacy-settings-text")
        .unwrap();
    let mut after = before.clone();
    let reports = apply_to_spec(&mut after, std::slice::from_ref(&overlay)).unwrap();
    assert!(reports[0].changed);
    assert!(reports[0].added_operations.is_empty());
    assert!(!reports[0].is_stale());

    // The model's seven fields are text, with nothing left of the integer typing, and each keeps
    // its description.
    let original = before.document().pointer(MODEL).unwrap();
    let patched = after.document().pointer(MODEL).unwrap();
    for field in FIELDS {
        let was = &original["properties"][field];
        let is = &patched["properties"][field];
        assert_eq!(was["type"], "integer", "{field}");
        assert_eq!(is["type"], "string", "{field}");
        assert!(is.get("enum").is_none(), "{field}");
        assert!(is.get("format").is_none(), "{field}");
        assert_eq!(is.get("description"), was.get("description"), "{field}");
    }

    // The read sees them as text, and nothing else about it changed.
    for transport in &before.operation(READ).unwrap().transports {
        let mut expected = rollout_spec::response_fields(&before, transport);
        for field in FIELDS {
            assert!(
                expected
                    .insert(format!("/{field}"), "string".to_owned())
                    .is_some()
            );
        }
        assert_eq!(rollout_spec::response_fields(&after, transport), expected);
    }

    // Putting those seven fields back restores the whole document: no operation, and no other
    // model, was touched.
    let mut restored = after.document().clone();
    for field in FIELDS {
        restored.pointer_mut(MODEL).unwrap()["properties"][field] =
            original["properties"][field].clone();
    }
    assert_eq!(&restored, before.document());

    // Where the settings are written, the document stands as it was.
    for transport in &before.operation(WRITE).unwrap().transports {
        let original = before.pointer(&transport.pointer).unwrap();
        let patched = after.pointer(&transport.pointer).unwrap();
        assert_eq!(patched["requestBody"], original["requestBody"]);
        assert_eq!(
            rollout_spec::request_fields(&after, transport),
            rollout_spec::request_fields(&before, transport)
        );
    }
    assert!(apply_to_spec(&mut after, &[overlay]).unwrap()[0].is_stale());
}

#[test]
fn six_single_cookie_transports_become_public_after_loading() {
    let before = Spec::embedded().unwrap();
    let loaded = load_spec(None).unwrap();
    for (id, expected_host) in PUBLIC_READS {
        let operation = before.operation(id).unwrap();
        assert_eq!(operation.id, *id);
        assert_eq!(operation.transports.len(), 1, "{id}");
        let transport = &operation.transports[0];
        assert_eq!(host(&transport.base_url), Some(*expected_host));
        assert!(
            transport.auth.cookie && !transport.auth.api_key && !transport.auth.oauth2,
            "{id}"
        );
        assert!(!transport.auth.is_public(), "{id}");
        assert_eq!(
            before.pointer(&transport.pointer).unwrap()["security"],
            json!([{}, {"roblox-legacy-cookie": []}])
        );
        assert!(
            loaded
                .spec
                .operation(id)
                .unwrap()
                .transports
                .iter()
                .all(|transport| transport.auth.is_public()),
            "{id}"
        );
    }
    assert_eq!(loaded.spec.len(), before.len());
}

#[test]
fn load_spec_applies_project_after_builtin_and_keeps_resource_patches() {
    let scratch = Scratch::new();
    scratch.write(
        "a-stale.yml",
        "operations:\n  'GET badges/v1/badges/{badgeId}': {security: []}",
    );
    scratch.write("b-override.yaml", "operations:\n  'GET badges/v1/badges/{badgeId}': {security: [{roblox-legacy-cookie: []}]}\nresources:\n  badge: {properties: {enabled: {read: 'main:/isEnabled'}}}");
    let loaded = load_spec(Some(&scratch.0)).unwrap();
    let n = builtin().unwrap().len();
    assert_eq!(loaded.overlays.len(), n + 2);
    assert!(
        loaded.applied[..n]
            .iter()
            .all(|applied| applied.origin == Origin::Builtin)
    );
    assert_eq!(loaded.applied[n].origin, Origin::Project);
    assert!(loaded.applied[n].is_stale());
    assert!(loaded.applied[n + 1].changed);
    assert!(loaded.overlays[n + 1].resource_patch("badge").is_some());
    assert!(
        loaded.spec.operation(PUBLIC_READS[0].0).unwrap().transports[0]
            .auth
            .cookie
    );
    let missing = load_spec(Some(&scratch.0.join("missing"))).unwrap();
    assert_eq!(missing.applied.len(), n);
}

/// The list of experiments does not take `EXPERIMENT_STATE_DELETED` as a filter (Roblox refused it with 400 on
/// 2026-12-04), and the state schema the reads use still has the value.
#[test]
fn the_experiment_state_filter_loses_deleted_and_the_state_schema_keeps_it() {
    const LIST: &str =
        "GET apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/experiments";
    let filter_values = |spec: &Spec| -> Value {
        let operation = spec.operation(LIST).unwrap();
        let parameters = spec
            .pointer(&format!("{}/parameters", operation.transports[0].pointer))
            .unwrap()
            .as_array()
            .unwrap()
            .clone();
        let filter = parameters
            .iter()
            .find(|p| p["name"] == "stateFilters")
            .unwrap();
        // Before the overlay the items are a reference to the state schema; after it they are the values.
        match filter["schema"]["items"].get("enum") {
            Some(values) => values.clone(),
            None => spec
                .pointer("/components/schemas/ExperimentState/enum")
                .unwrap()
                .clone(),
        }
    };
    let deleted = json!("EXPERIMENT_STATE_DELETED");
    let before = Spec::embedded().unwrap();
    assert!(
        filter_values(&before)
            .as_array()
            .unwrap()
            .contains(&deleted)
    );
    let mut after = before.clone();
    let overlays = builtin().unwrap();
    apply_to_spec(&mut after, &overlays).unwrap();
    let values = filter_values(&after);
    assert_eq!(values.as_array().unwrap().len(), 5);
    assert!(!values.as_array().unwrap().contains(&deleted));
    let state = after
        .pointer("/components/schemas/ExperimentState/enum")
        .unwrap();
    assert!(state.as_array().unwrap().contains(&deleted));
}

/// Roblox answered the quota's `previousRefreshDate` as "0001-01-01T00:00:00" on 2026-12-05, which the document types
/// `date-time`. The patch makes it a plain string and leaves the next refresh date as the document has it.
#[test]
fn the_quota_refresh_patch_makes_the_previous_refresh_date_a_plain_string() {
    let mut spec = Spec::embedded().unwrap();
    let overlays = builtin().unwrap();
    let patch = overlays
        .iter()
        .find(|overlay| overlay.name == "translation-quota-refresh-text")
        .unwrap();
    assert_eq!(patch.verified.as_deref(), Some("2026-12-05"));
    assert!(patch.reason.contains("0001-01-01T00:00:00"));
    assert!(patch.reason.contains("no zone"));
    assert!(patch.reason.contains("date-time"));
    let model = "Roblox.GameInternationalization.Api.MonthlyQuotaModel";
    let pointer = format!("/components/schemas/{model}/properties");
    let before = spec.document().pointer(&pointer).cloned().unwrap();
    assert_eq!(before["previousRefreshDate"]["format"], json!("date-time"));
    let reports = apply_to_spec(&mut spec, std::slice::from_ref(patch)).unwrap();
    assert!(reports[0].changed && !reports[0].is_stale());
    let after = spec.document().pointer(&pointer).cloned().unwrap();
    assert_eq!(after["previousRefreshDate"], json!({"type": "string"}));
    assert_eq!(after["nextRefreshDate"], before["nextRefreshDate"]);
    assert_eq!(after["remaining"], before["remaining"]);
}
