use rollout_spec::response_fields;

use super::*;
use crate::tests::{Fixtures, args};

pub(crate) const EXPERIENCE: &str = "GET apis/cloud/v2/universes/{universeId}";
pub(crate) const PLACE_LIST: &str = "GET develop/v1/universes/{universeId}/places";

pub(crate) fn pinned() -> Spec {
    static SPEC: std::sync::OnceLock<Spec> = std::sync::OnceLock::new();
    SPEC.get_or_init(|| Spec::embedded().unwrap()).clone()
}

pub(crate) fn without_experience_name() -> Spec {
    let mut spec = pinned();
    spec.apply_patch(
        &json!({"components": {"schemas": {"Universe": {"properties": {"displayName": null}}}}}),
    )
    .unwrap();
    spec
}

pub(crate) fn remove_operation(spec: &Spec, id: &str) -> Spec {
    let mut document = spec.document().clone();
    for transport in &spec.operation(id).unwrap().transports {
        let (parent, method) = transport.pointer.rsplit_once('/').unwrap();
        document
            .pointer_mut(parent)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(method);
    }
    Spec::from_value(document).unwrap()
}

fn builtin_count() -> usize {
    rollout_resources::builtin().unwrap().len()
}

fn overlay(name: &str, section: &str) -> Overlay {
    Overlay::from_yaml_str(
        name,
        Origin::Project,
        &format!("rollout-patch: {{reason: test}}\n{section}"),
    )
    .unwrap()
}

#[test]
fn every_builtin_passes_the_contract_with_builtin_overlays() {
    let contract = check(pinned(), &rollout_overlay::builtin().unwrap()).unwrap();
    assert_eq!(contract.definitions.len(), builtin_count());
    assert!(contract.problems.is_empty(), "{:?}", contract.problems);
    assert!(contract.stale_overlays.is_empty());
    for format in [None, Some("text"), Some("json")] {
        let mut arguments = args(&["contract"]);
        if let Some(format) = format {
            arguments.extend(args(&["--format", format]));
        }
        let output = crate::run(&arguments).unwrap();
        assert_eq!(output.exit_code, 0);
        if format == Some("json") {
            assert_eq!(
                serde_json::from_str::<Value>(&output.text).unwrap(),
                json!({"definitions": builtin_count(), "problems": []})
            );
        } else {
            assert_eq!(
                output.text,
                format!("{} definitions, 0 problems", builtin_count())
            );
        }
    }
}

fn prose_context() -> rollout_resources::ParamContext<'static> {
    rollout_resources::ParamContext {
        id: Some("123"),
        experience_id: Some("100"),
        ..Default::default()
    }
}

/// Check the actual definition and both write planners against each isolated overlay.
fn assert_prose_create_requirements(
    patch: &str,
    kind: &str,
    values: &[(&str, Value)],
    required: &[(&str, &str)],
) {
    use rollout_resources::{missing_required, plan_create, plan_update};

    let before = pinned();
    let mut spec = before.clone();
    let patch = rollout_overlay::builtin()
        .unwrap()
        .into_iter()
        .find(|overlay| overlay.name == patch)
        .unwrap();
    apply_to_spec(&mut spec, &[patch]).unwrap();
    let definition = rollout_resources::builtin_definition(kind)
        .unwrap()
        .unwrap();
    assert_eq!(validate(&definition, &spec), [], "{kind}: contract");
    let values: Vec<(String, Value)> = values
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect();
    let (complete, left) = plan_create(&definition, &values, &prose_context()).unwrap();
    assert!(left.is_empty(), "{kind}: {left:?}");
    assert_eq!(missing_required(&complete, &spec), [], "{kind}: complete");

    for (property, pointer) in required {
        let partial: Vec<_> = values
            .iter()
            .filter(|(name, _)| name != property)
            .cloned()
            .collect();
        let (create, left) = plan_create(&definition, &partial, &prose_context()).unwrap();
        assert!(left.is_empty());
        assert_eq!(missing_required(&create, &before), [], "{kind}: {property}");
        let missing: Vec<_> = missing_required(&create, &spec)
            .into_iter()
            .map(|field| field.pointer)
            .collect();
        assert_eq!(missing, [*pointer], "{kind}: {property}");

        let (updates, _) = plan_update(&definition, &partial, &prose_context()).unwrap();
        assert!(!updates.is_empty(), "{kind}: {property}");
        for mut update in updates {
            assert_eq!(missing_required(&update, &spec), [], "{kind}: {property}");
            // Also check without the mask exemption so it cannot hide a create
            // requirement accidentally applied to the update's shared model.
            update.masked = false;
            assert_eq!(missing_required(&update, &spec), [], "{kind}: {property}");
        }
    }
}

#[test]
fn asset_prose_requirements_pass_contract_and_apply_only_to_create() {
    assert_prose_create_requirements(
        "asset-create-required",
        "asset",
        &[
            ("name", json!("Logo")),
            ("description", json!("")),
            ("type", json!("decal")),
            ("file", json!("logo.png")),
        ],
        &[
            ("name", "/request/displayName"),
            ("description", "/request/description"),
            ("type", "/request/assetType"),
        ],
    );
    // A file-only update sends no mask parameter and needs none of the create metadata.
    let definition = rollout_resources::builtin_definition("asset")
        .unwrap()
        .unwrap();
    let (mut updates, left) = rollout_resources::plan_update(
        &definition,
        &[("file".to_owned(), json!("logo.png"))],
        &prose_context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(updates.len(), 1);
    assert!(!updates[0].params.contains_key("updateMask"));
    updates[0].masked = false;
    let spec = rollout_overlay::load_spec(None).unwrap().spec;
    assert_eq!(rollout_resources::missing_required(&updates[0], &spec), []);
}

#[test]
fn alert_prose_requirements_pass_contract_and_apply_only_to_create() {
    assert_prose_create_requirements(
        "analytics-alert-create-required",
        "analyticsAlert",
        &[
            ("name", json!("Traffic")),
            ("metric", json!("dau")),
            ("severity", json!("SEV_0")),
            ("interval", json!("OneHour")),
            ("consecutiveOccurrences", json!(1)),
            ("condition.operator", json!("Gt")),
            ("condition.threshold", json!(1.5)),
            ("condition.evaluationMode", json!("Absolute")),
        ],
        &[
            ("condition.operator", "/condition/operator"),
            ("condition.threshold", "/condition/threshold"),
            ("condition.evaluationMode", "/condition/evaluationMode"),
        ],
    );
}

#[test]
fn event_prose_requirements_pass_contract_and_apply_only_to_create() {
    assert_prose_create_requirements(
        "event-create-required",
        "event",
        &[
            ("title", json!("Launch")),
            ("subtitle", json!("Join us")),
            ("startTime", json!("2026-12-02T10:00:00.000Z")),
            ("endTime", json!("2026-12-02T11:00:00.000Z")),
        ],
        &[
            ("title", "/title"),
            ("subtitle", "/subtitle"),
            ("startTime", "/startTime"),
            ("endTime", "/endTime"),
        ],
    );
}

const REVISIONS_LIST: &str = "GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/revisions";

fn parameter_names(spec: &Spec, id: &str) -> Vec<String> {
    spec.operation(id)
        .unwrap()
        .transports
        .iter()
        .flat_map(|transport| transport.parameters.iter())
        .map(|parameter| parameter.name.clone())
        .collect()
}

#[test]
fn the_revisions_overlay_takes_skip_out_and_the_contract_refuses_a_definition_that_sends_it() {
    // The document lists `Skip`; a live probe showed it does not page, and the overlay leaves it out.
    assert!(parameter_names(&pinned(), REVISIONS_LIST).contains(&"Skip".to_owned()));
    let overlays = rollout_overlay::builtin().unwrap();
    let mut patched = pinned();
    rollout_overlay::apply_to_spec(&mut patched, &overlays).unwrap();
    let names = parameter_names(&patched, REVISIONS_LIST);
    assert!(!names.contains(&"Skip".to_owned()), "{names:?}");
    for kept in [
        "universeId",
        "repository",
        "MaxPageSize",
        "SortOrder",
        "SortKey",
    ] {
        assert!(names.contains(&kept.to_owned()), "{kept}: {names:?}");
    }

    let text = include_str!("../../../resources/config-revision.yml");
    // The shipped definition sends no `Skip` and passes.
    let shipped = rollout_resources::Definition::from_yaml_str(text).unwrap();
    assert_eq!(rollout_resources::validate(&shipped, &patched), []);
    // One that pages by offset names it as the offset parameter, and one that sets it in `params` sends it: both
    // are refused with the overlays applied, and the second is not refused by the document alone.
    let by_offset = text.replace(
        "page: { size: MaxPageSize }",
        "page: { offset: Skip, size: MaxPageSize, total: /total }",
    );
    let by_offset = rollout_resources::Definition::from_yaml_str(&by_offset).unwrap();
    let problems = rollout_resources::validate(&by_offset, &patched);
    assert!(
        problems
            .iter()
            .any(|p| p.kind == "unknown-parameter" && p.location == "list.page.offset"),
        "{problems:?}"
    );
    let in_params = text.replace(
        "MaxPageSize: 100
",
        "MaxPageSize: 100
    Skip: 0
",
    );
    assert_ne!(in_params, text);
    let in_params = rollout_resources::Definition::from_yaml_str(&in_params).unwrap();
    let problems = rollout_resources::validate(&in_params, &patched);
    assert!(
        problems
            .iter()
            .any(|p| p.kind == "unknown-parameter" && p.location == "list.params.Skip"),
        "{problems:?}"
    );
    let unpatched = rollout_resources::validate(&in_params, &pinned());
    assert!(
        !unpatched.iter().any(|p| p.location == "list.params.Skip"),
        "{unpatched:?}"
    );
}

#[test]
fn place_list_overlay_is_active_and_preserves_the_referenced_response_fields() {
    let mut spec = pinned();
    let operation = spec.operation(PLACE_LIST).unwrap();
    let pointer = operation.transports[0].pointer.clone();
    let before = response_fields(&spec, &operation.transports[0]);
    assert!(!before.contains_key("/data/[]/id"));
    let overlays = rollout_overlay::builtin().unwrap();
    let overlay = overlays
        .iter()
        .find(|overlay| overlay.name == "place-list-items")
        .unwrap();
    assert_eq!(overlay.origin, Origin::Builtin);
    assert_eq!(overlay.verified.as_deref(), Some("2026-12-01"));
    assert_eq!(
        overlay.reason,
        "A live call on 2026-12-01 returned items with the fields id, universeId, name and description."
    );
    let applied = apply_to_spec(&mut spec, std::slice::from_ref(overlay)).unwrap();
    assert!(applied[0].changed);
    assert!(!applied[0].is_stale());
    assert_eq!(applied[0].changed_operations, [PLACE_LIST]);
    let fields = response_fields(&spec, &spec.operation(PLACE_LIST).unwrap().transports[0]);
    for (path, kind) in before {
        assert_eq!(fields.get(&path), Some(&kind), "{path}");
    }
    for (field, kind) in [
        ("id", "integer"),
        ("universeId", "integer"),
        ("name", "string"),
        ("description", "string"),
    ] {
        assert_eq!(fields[&format!("/data/[]/{field}")], kind);
    }
    let response = &spec.pointer(&pointer).unwrap()["responses"]["200"]["content"];
    assert_eq!(response["application/json"], response["text/json"]);
    assert!(response["application/json"]["schema"].get("$ref").is_none());
    assert!(apply_to_spec(&mut spec, std::slice::from_ref(overlay)).unwrap()[0].is_stale());
}

#[test]
fn removed_experience_name_reports_exactly_that_property_in_both_formats() {
    let fixtures = Fixtures::new();
    let path = fixtures.write(
        "missing-name.json",
        without_experience_name().document().to_string().as_bytes(),
    );
    for format in ["text", "json"] {
        let output = crate::run(&args(&["contract", "--spec", &path, "--format", format])).unwrap();
        assert_eq!(output.exit_code, 1);
        if format == "text" {
            assert!(
                output
                    .text
                    .starts_with("experience: properties.name.read: `/displayName`")
            );
            assert_eq!(
                output.text.lines().last(),
                Some(format!("{} definitions, 1 problems", builtin_count()).as_str())
            );
            assert_eq!(output.text.lines().count(), 2);
        } else {
            let output: Value = serde_json::from_str(&output.text).unwrap();
            assert_eq!(output["definitions"], builtin_count());
            assert_eq!(output["problems"].as_array().unwrap().len(), 1);
            assert_eq!(output["problems"][0]["definition"], "experience");
            assert_eq!(output["problems"][0]["kind"], "unknown-pointer");
            assert_eq!(output["problems"][0]["location"], "properties.name.read");
            assert!(
                output["problems"][0]["message"]
                    .as_str()
                    .unwrap()
                    .contains("/displayName")
            );
        }
    }
}

#[test]
fn project_resource_patches_repair_the_binding_in_file_order() {
    let fixtures = Fixtures::new();
    let path = fixtures.write(
        "missing-name.json",
        without_experience_name().document().to_string().as_bytes(),
    );
    fixtures.write("a-first.yml", b"rollout-patch: {reason: first}\nresources:\n  experience:\n    properties:\n      name: {read: 'cloud:/missing'}\n");
    fixtures.write("z-last.yaml", b"rollout-patch: {reason: fix}\nresources:\n  experience:\n    properties:\n      name: {read: 'cloud:/description'}\n");
    let output = crate::run(&args(&[
        "contract",
        "--spec",
        &path,
        "--patches",
        fixtures.directory.to_str().unwrap(),
        "--format",
        "json",
    ]))
    .unwrap();
    assert_eq!(output.exit_code, 0);
    assert_eq!(
        serde_json::from_str::<Value>(&output.text).unwrap(),
        json!({"definitions": builtin_count(), "problems": []})
    );
}

#[test]
fn failed_overlays_are_all_reported_and_later_overlays_and_definitions_still_run() {
    let spec = remove_operation(&pinned(), PLACE_LIST);
    let mut overlays = rollout_overlay::builtin().unwrap();
    overlays.push(overlay(
        "another-missing",
        "operations:\n  'GET absent/test': {}",
    ));
    overlays.push(overlay(
        "later",
        "resources:\n  experience:\n    properties:\n      name: {read: 'cloud:/missing'}",
    ));
    let contract = check(spec, &overlays).unwrap();
    assert_eq!(contract.problems.len(), 4, "{:?}", contract.problems);
    assert_eq!(contract.problems[0].definition, "place-list-items");
    assert_eq!(contract.problems[1].definition, "another-missing");
    assert!(
        contract.problems[..2]
            .iter()
            .all(|problem| problem.kind == "overlay-apply")
    );
    assert_eq!(contract.problems[2].definition, "experience");
    assert_eq!(contract.problems[2].location, "properties.name.read");
    assert_eq!(contract.problems[3].definition, "place");
    assert_eq!(contract.problems[3].location, "list.op");
    // public-reads, after the failed place overlay, still applies successfully.
    let public = overlays
        .iter()
        .find(|overlay| overlay.name == "public-reads")
        .unwrap();
    let mut twice = overlays.clone();
    twice.push(public.clone());
    assert!(
        check(remove_operation(&pinned(), PLACE_LIST), &twice)
            .unwrap()
            .stale_overlays
            .contains(&"public-reads".to_owned())
    );
}

#[test]
fn used_operations_include_list_every_read_and_file_import_with_canonical_ids() {
    let spec = pinned();
    let patch = json!({"read": {"cloud": {"op": "Cloud_GetUniverse"}}});
    let definitions = builtin_with_patches(&[("experience", &patch)]).unwrap();
    let used = used_operations(&definitions, &[&spec]);
    for definition in definitions {
        if let Some(list) = definition.list {
            assert!(used.contains(&spec.operation(&list.op.to_lowercase()).unwrap().id));
        }
        for (_, source) in definition.read {
            assert!(used.contains(&spec.operation(&source.op).unwrap().id));
        }
        for (_, property) in definition.properties {
            if let PropertyKind::File { import, .. } = property.kind {
                for source in import.iter().filter(|source| source.url.is_none()) {
                    assert!(used.contains(&spec.operation(&source.op).unwrap().id));
                }
            }
        }
    }
    assert!(used.contains(EXPERIENCE));
    assert!(!used.contains("Cloud_GetUniverse"));
    let removed = remove_operation(&spec, PLACE_LIST);
    assert!(used_operations(&builtin().unwrap(), &[&spec, &removed]).contains(PLACE_LIST));
}

#[test]
fn contract_rejects_bad_options_before_io_and_reports_invalid_input() {
    for arguments in [
        vec!["--format", "yaml"],
        vec!["--unknown", "value"],
        vec!["--spec"],
        vec!["--spec", "first", "--spec", "second"],
        vec!["--patches", "-bad"],
        vec!["positional"],
    ] {
        assert!(run(&args(&arguments)).unwrap_err().contains("Usage:"));
    }
    let fixtures = Fixtures::new();
    let absent = fixtures.directory.join("missing");
    for flag in ["--spec", "--patches"] {
        assert!(
            run(&args(&[flag, absent.to_str().unwrap()]))
                .unwrap_err()
                .contains("Could not read")
        );
    }
    let bad = fixtures.write("bad.json", b"{");
    assert!(
        run(&args(&["--spec", &bad]))
            .unwrap_err()
            .contains("Could not parse")
    );
    let bad_overlay = fixtures.write("bad.yml", b"rollout-patch: {reason: invalid}\nresources:\n  experience:\n    properties:\n      name: {type: bad}");
    assert!(
        run(&args(&["--patches", fixtures.directory.to_str().unwrap()]))
            .unwrap_err()
            .contains("properties.name.type")
    );
    std::fs::write(bad_overlay, "[").unwrap();
    assert!(
        run(&args(&["--patches", fixtures.directory.to_str().unwrap()]))
            .unwrap_err()
            .contains("bad.yml")
    );
}

/// Round 46: what the config's `blocked-by` says of the experiment is checked against the spec by the contract, so a
/// spec that drops the flag a baseline variant carries (or a state the experiment's list gives) is reported.
#[test]
fn the_contract_checks_what_blocked_by_says_of_the_other_kind() {
    let mut spec = pinned();
    spec.apply_patch(
        &json!({"components": {"schemas": {"VariantMeta": {"properties": {"isBaseline": null}}}}}),
    )
    .unwrap();
    let contract = check(spec, &[]).unwrap();
    assert!(
        contract.problems.iter().any(|problem| {
            problem.definition == "config" && problem.location == "blocked-by.kept.baseline"
        }),
        "{:?}",
        contract.problems
    );
    let mut spec = pinned();
    spec.apply_patch(
        &json!({"components": {"schemas": {"ExperimentState": {"enum": ["EXPERIMENT_STATE_DRAFT"]}}}}),
    )
    .unwrap();
    let contract = check(spec, &[]).unwrap();
    assert!(
        contract.problems.iter().any(|problem| {
            problem.definition == "config" && problem.location == "blocked-by.kept.completed.is"
        }),
        "{:?}",
        contract.problems
    );
}
