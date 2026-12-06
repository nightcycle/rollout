use rollout_spec::{Change, Spec};

use crate::contract::tests::{
    EXPERIENCE, PLACE_LIST, pinned, remove_operation, without_experience_name,
};

use super::*;
use crate::tests::{Fixtures, args};

const OLD: &str = "47ec857d6a0805124d089d3a2f68d970ccbf70d0";
const NEW: &str = "a1b2c3d456789012345678901234567890123456";

fn spec(paths: Value) -> Spec {
    let mut spec = pinned();
    spec.apply_patch(&json!({"paths": paths})).unwrap();
    spec
}

fn single(operation: Value) -> Spec {
    spec(json!({"/test": {"get": operation}}))
}

fn present(old: &Spec, new: &Spec) -> Value {
    let fixtures = Fixtures::new();
    let old_path = fixtures.write("old.json", old.document().to_string().as_bytes());
    let new_path = fixtures.write("new.json", new.document().to_string().as_bytes());
    let output = crate::tests::run(&args(&[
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
fn unused_operation_removed() {
    assert_class(&single(json!({})), &spec(json!({})), "additive");
}

#[test]
fn unused_parameter_removed() {
    assert_class(&single(parameter(false)), &single(json!({})), "additive");
}

#[test]
fn unused_parameter_becomes_required() {
    assert_class(
        &single(parameter(false)),
        &single(parameter(true)),
        "additive",
    );
}

#[test]
fn unused_required_parameter_added() {
    assert_class(&single(json!({})), &single(parameter(true)), "additive");
}

#[test]
fn unused_request_field_removed() {
    assert_class(
        &single(json!({"requestBody": content(json!({"name": {"type": "string"}}))})),
        &single(json!({"requestBody": content(json!({}))})),
        "additive",
    );
}

#[test]
fn unused_request_field_retyped() {
    assert_class(
        &single(json!({"requestBody": content(json!({"name": {"type": "string"}}))})),
        &single(json!({"requestBody": content(json!({"name": {"type": "integer"}}))})),
        "additive",
    );
}

#[test]
fn unused_response_field_removed() {
    assert_class(
        &single(json!({"responses": {"200": content(json!({"name": {"type": "string"}}))}})),
        &single(json!({"responses": {"200": content(json!({}))}})),
        "additive",
    );
}

#[test]
fn unused_response_field_retyped() {
    assert_class(
        &single(json!({"responses": {"200": content(json!({"name": {"type": "string"}}))}})),
        &single(json!({"responses": {"200": content(json!({"name": {"type": "boolean"}}))}})),
        "additive",
    );
}

#[test]
fn unused_transport_removed_even_when_auth_is_unchanged() {
    let old = spec(json!({
        "/test": {"get": {}},
        "/test#alternate": {"get": {"servers": [{"url": "https://apis.example.com"}]}}
    }));
    let new = single(json!({}));
    assert!(matches!(
        diff(&old, &new).changed[0].changes.as_slice(),
        [Change::TransportRemoved { .. }]
    ));
    assert_class(&old, &new, "additive");
    assert_class(&new, &old, "additive");
}

#[test]
fn unused_each_accepted_auth_scheme_lost_including_when_another_is_gained() {
    for scheme in ["roblox-api-key", "roblox-legacy-cookie", "roblox-oauth2"] {
        let old = single(json!({"security": [{scheme: []}]}));
        assert_class(&old, &single(json!({"security": []})), "additive");
        let replacement = if scheme == "roblox-api-key" {
            "roblox-oauth2"
        } else {
            "roblox-api-key"
        };
        assert_class(
            &old,
            &single(json!({"security": [{replacement: []}]})),
            "additive",
        );
    }
}

#[test]
fn unused_deprecated_with_or_without_metadata() {
    for after in [
        json!({"deprecated": true}),
        json!({"x-roblox-deprecated": {"deprecatedDate": "2026-12-01", "description": "Use v2"}}),
    ] {
        assert_class(&single(json!({})), &single(after), "additive");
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
            without_experience_name(),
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
        let impact_offset = body.find("## What this means for rollout").unwrap();
        let diff_offset = body.find(&diff(&old, &new).to_markdown()).unwrap();
        assert!(class_offset < impact_offset);
        assert!(impact_offset < diff_offset);
        assert_eq!(body.lines().last().unwrap(), marker);
    }
}

#[test]
fn pull_request_policy_and_text_are_generated_by_xtask() {
    let old = single(json!({}));
    for (new, has_pr, has_issue) in [
        (old.clone(), false, false),
        (without_experience_name(), false, true),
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
    let body = bounded_body(prefix, &report, marker).unwrap();
    assert_eq!(body.chars().count(), BODY_LIMIT);
    assert!(!body.contains("truncated"));
    let body = bounded_body(prefix, &(report + "界"), marker).unwrap();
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
            let error = crate::tests::run(&args(&[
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
    let output = crate::tests::run(&args(&[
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
            crate::tests::run(&args(&arguments))
                .unwrap_err()
                .contains("Usage:")
        );
    }
    for invalid in ["{", "[]", "{}"] {
        let bad = fixtures.write("bad.json", invalid.as_bytes());
        for (old, new) in [(&path, &bad), (&bad, &path)] {
            assert!(
                crate::tests::run(&args(&[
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
        crate::tests::run(&args(&[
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

#[test]
fn unused_removal_has_no_contract_impact_and_says_so_in_the_body() {
    let report = present(&single(json!({})), &pinned());
    assert_eq!(report["class"], "additive");
    assert_eq!(report["contract"], json!([]));
    assert_eq!(report["used_operations_changed"], json!([]));
    assert_eq!(report["stale_overlays"], json!([]));
    assert!(
        report["body"]
            .as_str()
            .unwrap()
            .contains("No operation or field rollout uses is affected.")
    );
}

#[test]
fn removing_a_used_field_is_breaking_and_reports_the_same_contract_problem() {
    let new = without_experience_name();
    let report = present(&pinned(), &new);
    let contract = contract::check(new, &rollout_overlay::builtin().unwrap()).unwrap();
    assert_eq!(report["class"], "breaking");
    assert_eq!(report["contract"], contract.problems_json());
    assert_eq!(report["contract"].as_array().unwrap().len(), 1);
    assert_eq!(report["contract"][0]["definition"], "experience");
    assert_eq!(report["contract"][0]["location"], "properties.name.read");
    assert_eq!(report["used_operations_changed"], json!([EXPERIENCE]));
    let body = report["body"].as_str().unwrap();
    assert!(body.contains("- experience: properties.name.read: `/displayName`"));
    assert!(body.contains(&format!("- {EXPERIENCE}: changed and used by rollout")));
    assert!(!body.contains("No operation or field rollout uses is affected."));
}

#[test]
fn nonbreaking_used_operation_change_is_additive_and_uses_canonical_id() {
    let old = pinned();
    let mut document = old.document().clone();
    let op = old.operation("Cloud_GetUniverse").unwrap();
    document.pointer_mut(&op.transports[0].pointer).unwrap()["parameters"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "newOptional", "in": "query"}));
    let report = present(&old, &Spec::from_value(document).unwrap());
    assert_eq!(report["class"], "additive");
    assert_eq!(report["contract"], json!([]));
    assert_eq!(report["used_operations_changed"], json!([op.id]));
    assert!(
        report["body"]
            .as_str()
            .unwrap()
            .contains(&format!("- {}: changed and used by rollout", op.id))
    );
}

#[test]
fn removed_used_operation_and_overlay_target_are_both_reported() {
    let old = pinned();
    let report = present(&old, &remove_operation(&old, PLACE_LIST));
    assert_eq!(report["class"], "breaking");
    assert_eq!(report["used_operations_changed"], json!([PLACE_LIST]));
    let problems = report["contract"].as_array().unwrap();
    assert_eq!(problems.len(), 2);
    assert_eq!(problems[0]["definition"], "place-list-items");
    assert_eq!(problems[0]["kind"], "overlay-apply");
    assert_eq!(problems[1]["definition"], "place");
    assert_eq!(problems[1]["location"], "list.op");
    let body = report["body"].as_str().unwrap();
    assert!(body.contains("- place-list-items: spec: cannot apply overlay"));
    assert!(body.contains("- place: list.op: the spec has no operation"));
}

#[test]
fn failing_overlay_alone_is_breaking_even_when_no_definition_uses_its_target() {
    let old = pinned();
    let report = present(
        &old,
        &remove_operation(&old, "GET thumbnails/v1/games/icons"),
    );
    assert_eq!(report["class"], "breaking");
    assert_eq!(report["used_operations_changed"], json!([]));
    assert_eq!(report["contract"].as_array().unwrap().len(), 1);
    assert_eq!(report["contract"][0]["definition"], "public-reads");
}

#[test]
fn stale_builtin_overlays_are_listed_in_json_and_body() {
    let old = pinned();
    let mut new = old.clone();
    rollout_overlay::apply_to_spec(&mut new, &rollout_overlay::builtin().unwrap()).unwrap();
    let report = present(&old, &new);
    assert_eq!(report["class"], "additive");
    assert_eq!(report["contract"], json!([]));
    assert_eq!(
        report["stale_overlays"],
        json!([
            "analytics-alert-create-required",
            "asset-create-required",
            "asset-scopes-are-alternatives",
            "conditional-rule-empty-is-dropped",
            "config-revision-skip-does-not-page",
            "event-create-required",
            "experiment-state-filter-not-deleted",
            "legacy-settings-text",
            "log-rule-list-status",
            "place-list-items",
            "public-reads",
            "repository-names-roblox-allows",
            "target-languages-read-cookie",
            "translation-quota-refresh-text",
        ])
    );
    let body = report["body"].as_str().unwrap();
    assert!(body.contains("- analytics-alert-create-required: can be deleted"));
    assert!(body.contains("- asset-create-required: can be deleted"));
    assert!(body.contains("- asset-scopes-are-alternatives: can be deleted"));
    assert!(body.contains("- target-languages-read-cookie: can be deleted"));
    assert!(body.contains("- conditional-rule-empty-is-dropped: can be deleted"));
    assert!(body.contains("- config-revision-skip-does-not-page: can be deleted"));
    assert!(body.contains("- event-create-required: can be deleted"));
    assert!(body.contains("- experiment-state-filter-not-deleted: can be deleted"));
    assert!(body.contains("- legacy-settings-text: can be deleted"));
    // The earlier cookie patch restores the old key option on three reads, then the new
    // scope patch removes it again. Both remain active when the whole chain is reapplied.
    assert!(!body.contains("- localization-reads-cookie: can be deleted"));
    assert!(!body.contains("- localization-scope-not-offered: can be deleted"));
    assert!(body.contains("- place-list-items: can be deleted"));
    assert!(body.contains("- public-reads: can be deleted"));
    assert!(body.contains("- repository-names-roblox-allows: can be deleted"));
    assert!(body.contains("- translation-quota-refresh-text: can be deleted"));
    let overlays: Vec<_> = rollout_overlay::builtin()
        .unwrap()
        .into_iter()
        .filter(|overlay| overlay.name != "localization-reads-cookie")
        .collect();
    let checked = contract::check(new, &overlays).unwrap();
    assert!(
        checked
            .stale_overlays
            .iter()
            .any(|name| name == "localization-scope-not-offered")
    );
}

#[test]
fn truncation_retains_every_contract_used_operation_and_stale_overlay_entry() {
    let old = pinned();
    let mut new = without_experience_name();
    rollout_overlay::apply_to_spec(&mut new, &rollout_overlay::builtin().unwrap()).unwrap();
    let mut paths = json!({});
    for index in 0..2_000 {
        paths[format!("/new-{index:04}")] =
            json!({"get": {"summary": "A long unrelated addition"}});
    }
    new.apply_patch(&json!({"paths": paths})).unwrap();
    let report = present(&old, &new);
    assert_eq!(report["class"], "breaking");
    let body = report["body"].as_str().unwrap();
    assert!(body.chars().count() <= BODY_LIMIT);
    assert!(body.contains("Report truncated:"));
    for problem in report["contract"].as_array().unwrap() {
        assert!(body.contains(&format!(
            "- {}: {}: {}",
            problem["definition"].as_str().unwrap(),
            problem["location"].as_str().unwrap(),
            problem["message"].as_str().unwrap()
        )));
    }
    for operation in report["used_operations_changed"].as_array().unwrap() {
        assert!(body.contains(&format!(
            "- {}: changed and used by rollout",
            operation.as_str().unwrap()
        )));
    }
    for overlay in report["stale_overlays"].as_array().unwrap() {
        assert!(body.contains(&format!("- {}: can be deleted", overlay.as_str().unwrap())));
    }
    assert_eq!(body.lines().last(), report["marker"].as_str());
}

#[test]
fn an_oversized_fixed_impact_is_rejected_instead_of_truncated_or_exceeding_the_limit() {
    assert!(
        bounded_body(&"x".repeat(BODY_LIMIT), "diff", "marker")
            .unwrap_err()
            .contains("impact section")
    );
}
