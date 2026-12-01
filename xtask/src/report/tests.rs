use rollout_spec::Spec;

use super::*;
use crate::tests::{Fixtures, args};

const OLD: &str = "47ec857d6a0805124d089d3a2f68d970ccbf70d0";
const NEW: &str = "a1b2c3d456789012345678901234567890123456";

fn spec(paths: Value) -> Spec {
    Spec::from_value(json!({"servers": [{"url": "https://apis.roblox.com"}], "paths": paths}))
        .unwrap()
}

fn single(operation: Value) -> Spec {
    spec(json!({"/test": {"get": operation}}))
}

fn present(old: &Spec, new: &Spec) -> Value {
    let fixtures = Fixtures::new();
    let old_path = fixtures.write("old.json", old.document().to_string().as_bytes());
    let new_path = fixtures.write("new.json", new.document().to_string().as_bytes());
    let output = crate::run(&args(&[
        "spec-report",
        &old_path,
        &new_path,
        "--old-commit",
        OLD,
        "--new-commit",
        NEW,
    ]))
    .unwrap();
    assert_eq!(output.lines().count(), 1);
    serde_json::from_str(&output).unwrap()
}

fn assert_class(old: &Spec, new: &Spec, class: &str) {
    assert_eq!(present(old, new)["class"], class, "{:?}", diff(old, new));
}

fn parameter(required: bool) -> Value {
    json!({"parameters": [{"name": "limit", "in": "query", "required": required}]})
}

fn content(properties: Value) -> Value {
    json!({"content": {"application/json": {"schema": {"type": "object", "properties": properties}}}})
}

#[test]
fn unchanged_and_text_only_classes() {
    let old = single(json!({"description": "old"}));
    assert_class(&old, &old, "none");
    assert_class(&old, &single(json!({"description": "new"})), "text-only");
}

#[test]
fn additive_operation_optional_parameter_and_api_key_gain() {
    assert_class(&spec(json!({})), &single(json!({})), "additive");
    assert_class(&single(json!({})), &single(parameter(false)), "additive");
    assert_class(
        &single(json!({"security": [{"roblox-legacy-cookie": []}]})),
        &single(json!({"security": [{"roblox-legacy-cookie": []}, {"roblox-api-key": []}]})),
        "additive",
    );
}

#[test]
fn breaking_operation_removed() {
    assert_class(&single(json!({})), &spec(json!({})), "breaking");
}

#[test]
fn breaking_parameter_removed() {
    assert_class(&single(parameter(false)), &single(json!({})), "breaking");
}

#[test]
fn breaking_parameter_becomes_required() {
    assert_class(
        &single(parameter(false)),
        &single(parameter(true)),
        "breaking",
    );
}

#[test]
fn breaking_required_parameter_added() {
    assert_class(&single(json!({})), &single(parameter(true)), "breaking");
}

#[test]
fn breaking_request_field_removed() {
    assert_class(
        &single(json!({"requestBody": content(json!({"name": {"type": "string"}}))})),
        &single(json!({"requestBody": content(json!({}))})),
        "breaking",
    );
}

#[test]
fn breaking_request_field_retyped() {
    assert_class(
        &single(json!({"requestBody": content(json!({"name": {"type": "string"}}))})),
        &single(json!({"requestBody": content(json!({"name": {"type": "integer"}}))})),
        "breaking",
    );
}

#[test]
fn breaking_response_field_removed() {
    assert_class(
        &single(json!({"responses": {"200": content(json!({"name": {"type": "string"}}))}})),
        &single(json!({"responses": {"200": content(json!({}))}})),
        "breaking",
    );
}

#[test]
fn breaking_response_field_retyped() {
    assert_class(
        &single(json!({"responses": {"200": content(json!({"name": {"type": "string"}}))}})),
        &single(json!({"responses": {"200": content(json!({"name": {"type": "boolean"}}))}})),
        "breaking",
    );
}

#[test]
fn breaking_transport_removed_even_when_auth_is_unchanged() {
    let old = spec(json!({
        "/test": {"get": {}},
        "/test#alternate": {"get": {"servers": [{"url": "https://apis.example.com"}]}}
    }));
    let new = single(json!({}));
    assert!(matches!(
        diff(&old, &new).changed[0].changes.as_slice(),
        [Change::TransportRemoved { .. }]
    ));
    assert_class(&old, &new, "breaking");
    assert_class(&new, &old, "additive");
}

#[test]
fn breaking_each_accepted_auth_scheme_lost_including_when_another_is_gained() {
    for scheme in ["roblox-api-key", "roblox-legacy-cookie", "roblox-oauth2"] {
        let old = single(json!({"security": [{scheme: []}]}));
        assert_class(&old, &single(json!({"security": []})), "breaking");
        let replacement = if scheme == "roblox-api-key" {
            "roblox-oauth2"
        } else {
            "roblox-api-key"
        };
        assert_class(
            &old,
            &single(json!({"security": [{replacement: []}]})),
            "breaking",
        );
    }
}

#[test]
fn breaking_deprecated_with_or_without_metadata() {
    for after in [
        json!({"deprecated": true}),
        json!({"x-roblox-deprecated": {"deprecatedDate": "2026-12-01", "description": "Use v2"}}),
    ] {
        assert_class(&single(json!({})), &single(after), "breaking");
    }
}

#[test]
fn remaining_structural_changes_are_additive() {
    let pairs = [
        (parameter(true), parameter(false)),
        (json!({"deprecated": true}), json!({})),
        (json!({}), json!({"x-roblox-stability": "BETA"})),
        (
            json!({}),
            json!({"requestBody": content(json!({"name": {"type": "string"}}))}),
        ),
        (
            json!({}),
            json!({"responses": {"200": content(json!({"name": {"type": "string"}}))}}),
        ),
        (json!({}), json!({"security": [{"roblox-api-key": []}]})),
        (
            json!({"security": [{"roblox-api-key": []}]}),
            json!({"security": [{"roblox-api-key": []}], "x-roblox-scopes": [{"name": "universe:read"}]}),
        ),
        (
            json!({"security": [{"roblox-api-key": []}]}),
            json!({"security": [{"roblox-api-key": []}], "x-roblox-rate-limits": {"perApiKeyOwner": {"maxInPeriod": 10, "period": "Minute"}}}),
        ),
    ];
    for (before, after) in pairs {
        assert_class(&single(before), &single(after), "additive");
    }
}

#[test]
fn titles_count_operations_in_removed_changed_added_order() {
    for (removed, changed, added, counts) in [
        (1, 2, 3, "1 removed, 2 changed, 3 added"),
        (1, 0, 0, "1 removed"),
        (0, 2, 0, "2 changed"),
        (0, 0, 3, "3 added"),
        (1, 0, 3, "1 removed, 3 added"),
        (0, 2, 3, "2 changed, 3 added"),
        (1, 2, 0, "1 removed, 2 changed"),
    ] {
        let mut before = json!({});
        let mut after = json!({});
        for index in 0..removed {
            before[format!("/removed-{index}")] = json!({"get": {}});
        }
        for index in 0..changed {
            before[format!("/changed-{index}")] = json!({"get": {}});
            after[format!("/changed-{index}")] = json!({"get": {"deprecated": true}});
        }
        for index in 0..added {
            after[format!("/added-{index}")] = json!({"get": {}});
        }
        assert_eq!(
            present(&spec(before), &spec(after))["title"],
            format!("Spec desync: {counts} (creator-docs 47ec857 → a1b2c3d)")
        );
    }
    assert_eq!(
        present(&single(json!({})), &single(json!({"summary": "edited"})))["title"],
        "Spec update: text-only edits (creator-docs 47ec857 → a1b2c3d)"
    );
    assert_eq!(
        present(&single(json!({})), &single(json!({})))["title"],
        "Spec desync: no changes (creator-docs 47ec857 → a1b2c3d)"
    );
}

#[test]
fn labels_body_order_and_marker_for_every_class() {
    let old = single(json!({}));
    for (new, class, labels, explanation) in [
        (
            old.clone(),
            "none",
            json!([]),
            "no issue or pin update is needed",
        ),
        (
            single(json!({"summary": "edited"})),
            "text-only",
            json!([]),
            "without an issue",
        ),
        (
            single(parameter(false)),
            "additive",
            json!(["spec-desync", "opportunity"]),
            "a pull request moving the pin was opened",
        ),
        (
            single(parameter(true)),
            "breaking",
            json!(["spec-desync", "breaking"]),
            "The pin was not moved; a maintainer must review",
        ),
    ] {
        let report = present(&old, &new);
        assert_eq!(report["class"], class);
        assert_eq!(report["labels"], labels);
        let marker = format!("<!-- rollout-spec-desync:{NEW} -->");
        assert_eq!(report["marker"], marker);
        let body = report["body"].as_str().unwrap();
        assert_eq!(
            body.lines().next().unwrap(),
            format!("Upstream: https://github.com/Roblox/creator-docs/compare/{OLD}...{NEW}")
        );
        let class_offset = body.find(explanation).unwrap();
        let diff_offset = body.find(&diff(&old, &new).to_markdown()).unwrap();
        assert!(class_offset < diff_offset);
        assert_eq!(body.lines().last().unwrap(), marker);
    }
}

#[test]
fn pull_request_policy_and_text_are_generated_by_xtask() {
    let old = single(json!({}));
    for (new, has_pr, has_issue) in [
        (old.clone(), false, false),
        (single(parameter(true)), false, true),
        (single(parameter(false)), true, true),
        (single(json!({"summary": "edited"})), true, false),
    ] {
        let report = present(&old, &new);
        let pr = &report["pull_request"];
        assert_eq!(!pr.is_null(), has_pr);
        if has_pr {
            assert_eq!(pr["branch"], "spec/a1b2c3d");
            assert_eq!(pr["title"], "Spec update: pin creator-docs a1b2c3d");
            let body = pr["body"].as_str().unwrap();
            assert!(body.contains(&format!("compare/{OLD}...{NEW}")));
            assert!(body.contains(&format!("snapshot to `{NEW}`")));
            assert_eq!(body.contains("Related issue: {{issue_url}}."), has_issue);
            let rendered = body.replace(
                "{{issue_url}}",
                "https://github.com/example/rollout/issues/42",
            );
            assert_eq!(rendered.contains("/issues/42"), has_issue);
            assert_eq!(
                body.lines().last().unwrap(),
                report["marker"].as_str().unwrap()
            );
        }
    }
}

#[test]
fn large_diff_is_cut_at_a_line_boundary_with_exact_count_and_marker_last() {
    let old = spec(json!({}));
    let mut paths = json!({});
    for index in 0..2_000 {
        paths[format!("/new-{index:04}")] =
            json!({"get": {"summary": "界🙂 added operation with a long description"}});
    }
    let new = spec(paths);
    let markdown = diff(&old, &new).to_markdown();
    assert!(markdown.chars().count() > BODY_LIMIT);
    let report = present(&old, &new);
    let body = report["body"].as_str().unwrap();
    assert!(body.chars().count() <= BODY_LIMIT);
    assert!(body.chars().count() > BODY_LIMIT - 200);
    assert_eq!(
        body.lines().last().unwrap(),
        report["marker"].as_str().unwrap()
    );
    let notice = body
        .lines()
        .find(|line| line.starts_with("Report truncated:"))
        .unwrap();
    let cut: usize = notice.split_whitespace().nth(2).unwrap().parse().unwrap();
    assert!(cut > 0);
    assert!(notice.contains("lines cut; `cargo xtask spec-diff` gives the full report."));
    let lines: Vec<_> = markdown.lines().collect();
    let kept = lines.len() - cut;
    let fragment = lines[..kept].join("\n");
    assert!(body.contains(&format!("{fragment}\n\n{notice}")));
    assert!(!body.contains(lines[kept]));
}

#[test]
fn body_limit_is_in_characters_and_retains_a_report_exactly_at_the_limit() {
    let prefix = "prefix\n\n";
    let marker = "<!-- marker -->";
    let available = BODY_LIMIT - prefix.chars().count() - marker.chars().count() - 2;
    let report = "界".repeat(available);
    let body = bounded_body(prefix, &report, marker);
    assert_eq!(body.chars().count(), BODY_LIMIT);
    assert!(!body.contains("truncated"));
    let body = bounded_body(prefix, &(report + "界"), marker);
    assert!(body.chars().count() <= BODY_LIMIT);
    assert!(body.contains("1 lines cut"));
    assert_eq!(body.lines().last(), Some(marker));
}

#[test]
fn report_validates_all_commit_inputs_before_reading_files() {
    for invalid in [
        "123456",
        "12345678901234567890123456789012345678901",
        "12345xz",
        "1234567-->",
        "1234567\n",
        "abcdefé",
    ] {
        for (old, new) in [(invalid, NEW), (OLD, invalid)] {
            let error = crate::run(&args(&[
                "spec-report",
                "absent-old",
                "absent-new",
                "--old-commit",
                old,
                "--new-commit",
                new,
            ]))
            .unwrap_err();
            assert!(error.contains("7 to 40 hexadecimal"), "{error}");
            assert!(error.contains("Usage:"));
            assert!(!error.contains("Could not read"));
        }
    }
    for valid in ["ABCDEF1", OLD, NEW] {
        assert!(validation::commit(valid).is_ok());
    }
}

#[test]
fn report_format_argument_order_and_errors() {
    let fixtures = Fixtures::new();
    let path = fixtures.write(
        "spec.json",
        single(json!({})).document().to_string().as_bytes(),
    );
    let output = crate::run(&args(&[
        "spec-report",
        &path,
        &path,
        "--format",
        "json",
        "--new-commit",
        NEW,
        "--old-commit",
        OLD,
    ]))
    .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&output).unwrap()["class"],
        "none"
    );
    for tail in [
        vec![],
        vec!["--old-commit", OLD],
        vec!["--old-commit", OLD, "--new-commit"],
        vec![
            "--old-commit",
            OLD,
            "--new-commit",
            NEW,
            "--format",
            "markdown",
        ],
        vec![
            "--old-commit",
            OLD,
            "--new-commit",
            NEW,
            "--old-commit",
            OLD,
        ],
        vec!["--old-commit", OLD, "--new-commit", NEW, "--bad", "json"],
    ] {
        let mut arguments = vec!["spec-report", "old", "new"];
        arguments.extend(tail);
        assert!(
            crate::run(&args(&arguments))
                .unwrap_err()
                .contains("Usage:")
        );
    }
    for invalid in ["{", "[]", "{}"] {
        let bad = fixtures.write("bad.json", invalid.as_bytes());
        for (old, new) in [(&path, &bad), (&bad, &path)] {
            assert!(
                crate::run(&args(&[
                    "spec-report",
                    old,
                    new,
                    "--old-commit",
                    OLD,
                    "--new-commit",
                    NEW
                ]))
                .unwrap_err()
                .contains("Could not parse")
            );
        }
    }
    let absent = fixtures.directory.join("absent.json");
    assert!(
        crate::run(&args(&[
            "spec-report",
            &path,
            absent.to_str().unwrap(),
            "--old-commit",
            OLD,
            "--new-commit",
            NEW
        ]))
        .unwrap_err()
        .contains("Could not read")
    );
}
