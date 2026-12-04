//! Tests for the config revision definition, loaded from its file, and for the offset paging it uses
//! (`list.page: { offset, size }`, "A list that pages by offset" in `docs/13`).
//!
//! A repository's revisions are Roblox's record of what was published. Nothing writes one: a revision is made by
//! publishing, and restoring is a call this kind does not make. Nothing here has been run against Roblox.

use std::collections::BTreeSet;

use rollout_lenient::Warnings;
use rollout_spec::Spec;
use serde_json::{Value, json};

use super::*;

const LIST: &str = "GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/revisions";

fn revisions() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/config-revision.yml")).unwrap()
}

/// A definition of the same shape written inline, with `page` as the list's `page` (a flow mapping) and `extra`
/// among the list's `params`.
fn inline(page: &str, params: &str) -> String {
    format!(
        "kind: note\nsection: notes\nparent: config\nlabel:\n  from: item:/revisionId\nlist:\n  op: {LIST}\n  params: {{ universeId: $experience.id, MaxPageSize: 50{params} }}\n  scope: {{ param: repository, property: repository, of-parent: true }}\n  items: /revisions\n  id: [/repository, /revisionId]\n  page: {page}\nobserved: {{ sort: /time, show: 5, pages: 3 }}\nproperties:\n  repository:\n    type: string\n    read: item:/repository\n    read-only: true\n"
    )
}

fn load(text: &str) -> Result<Definition, String> {
    Definition::from_yaml_str(text).map_err(|error| error.to_string())
}

fn refused(text: &str) -> String {
    load(text).unwrap_err()
}

fn read(body: Value) -> (Vec<(String, Observed)>, Warnings) {
    let mut sources = Sources::new();
    sources.insert("item", body);
    let mut warnings = Warnings::new();
    let out = observe(
        &revisions(),
        &sources,
        "configRevisions.rev1",
        &mut warnings,
    );
    (out, warnings)
}

fn value_of(out: &[(String, Observed)], name: &str) -> Observed {
    out.iter()
        .find(|(n, _)| n == name)
        .map(|(_, value)| value.clone())
        .unwrap()
}

/// A revision as Roblox lists it, with every field the document's `RevisionResponse` reports that the kind reads,
/// and the repository the list kept it for.
fn revision() -> Value {
    json!({
        "repository": "InExperienceConfig",
        "revisionId": "rev-1",
        "version": 12,
        "time": "2026-12-01T10:00:00Z",
        "publishedBy": "42",
        "message": "Published by rollout",
        "deploymentResult": "Success",
        "autoRestoreToVersion": -1,
        "changes": {"key": {"before": 1, "after": 2}}
    })
}

// ------------------------------------------------------------------------- the definition

#[test]
fn the_definition_matches_the_pinned_spec() {
    assert_eq!(validate(&revisions(), &Spec::embedded().unwrap()), []);
}

#[test]
fn it_is_the_built_in_kind_of_that_name_and_follows_the_config() {
    assert_eq!(
        builtin_definition("configRevision").unwrap().unwrap(),
        revisions()
    );
    let kinds: Vec<String> = builtin().unwrap().into_iter().map(|d| d.kind).collect();
    let config = kinds.iter().position(|kind| kind == "config").unwrap();
    let revision = kinds
        .iter()
        .position(|kind| kind == "configRevision")
        .unwrap();
    assert_eq!(revision, config + 1);
}

#[test]
fn the_shape_is_a_report_on_the_revisions_of_each_config() {
    let definition = revisions();
    assert_eq!(definition.kind, "configRevision");
    assert_eq!(definition.section.as_deref(), Some("configRevisions"));
    assert_eq!(definition.parent.as_deref(), Some("config"));
    assert!(!definition.singleton);
    assert!(!definition.id_is_label());
    assert!(!definition.id_is_pieces());
    assert_eq!(definition.id, None);
    assert!(definition.context.is_empty() && definition.read.is_empty());
    assert_eq!(
        definition.observed,
        Some(ObservedDef {
            sort: Some("/time".to_owned()),
            show: 5,
            pages: 3
        })
    );
}

#[test]
fn the_list_reads_the_documented_call_a_page_at_a_time_newest_first() {
    let definition = revisions();
    let list = definition.list.as_ref().unwrap();
    assert_eq!(list.op, LIST);
    assert_eq!(list.items, "/revisions");
    assert_eq!(
        list.id.parts(),
        [
            IdPart::Pointer("/repository".to_owned()),
            IdPart::Pointer("/revisionId".to_owned())
        ]
    );
    assert_eq!(
        list.params,
        [
            ("universeId".to_owned(), ParamValue::ExperienceId),
            ("MaxPageSize".to_owned(), ParamValue::Literal(json!(50))),
            (
                "SortOrder".to_owned(),
                ParamValue::Literal(json!("SORT_ORDER_DESCENDING"))
            ),
        ]
    );
    // There is no next cursor in the document: the list pages by offset.
    assert_eq!(list.page, None);
    assert_eq!(
        list.offset,
        Some(OffsetPage {
            param: "Skip".to_owned(),
            size_param: "MaxPageSize".to_owned(),
            size: 50
        })
    );
    let scope = list.scope.as_ref().unwrap();
    assert_eq!(scope.param, "repository");
    assert_eq!(scope.property, "repository");
    assert!(scope.of_parent && !scope.uuid);
    assert!(list.filters.is_empty() && list.except.is_empty());
}

#[test]
fn nothing_in_it_writes_and_every_property_is_read_only() {
    let definition = revisions();
    assert!(definition.create.is_none());
    assert!(definition.update.is_empty());
    assert!(matches!(definition.remove, RemoveDef::None));
    assert!(definition.order.is_none());
    for (name, property) in &definition.properties {
        assert!(property.read_only, "{name}");
        assert!(property.write.is_empty(), "{name}");
        assert!(property.write_when.is_empty(), "{name}");
        assert!(property.read.iter().all(|r| r.source == "item"), "{name}");
    }
    assert_eq!(
        definition
            .properties
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        [
            "repository",
            "revisionId",
            "version",
            "time",
            "publishedBy",
            "message",
            "deploymentResult",
            "autoRestoreToVersion"
        ]
    );
}

#[test]
fn nothing_is_marked_verified() {
    for (name, property) in &revisions().properties {
        assert_eq!(property.verified, Verified::Documented, "{name}");
    }
}

// --------------------------------------------------------------- the label and the ID

#[test]
fn the_label_is_the_revision_id_in_camel_case() {
    let definition = revisions();
    let mut sources = Sources::new();
    sources.insert("item", revision());
    assert_eq!(
        suggest_label(&definition, &sources, &BTreeSet::new()),
        "rev1"
    );
    let mut other = Sources::new();
    other.insert("item", json!({"revisionId": "2f0a-9C"}));
    assert_eq!(
        suggest_label(&definition, &other, &BTreeSet::new()),
        "f0a9c"
    );
    // A label already taken is numbered, as any label is: two repositories may have a revision of one ID.
    let taken: BTreeSet<String> = ["rev1".to_owned()].into();
    assert_eq!(suggest_label(&definition, &sources, &taken), "rev12");
    // A revision ID with no letter in it leaves nothing to make a label of, and the kind's name is used.
    let mut digits = Sources::new();
    digits.insert("item", json!({"revisionId": "12345"}));
    assert_eq!(
        suggest_label(&definition, &digits, &BTreeSet::new()),
        "configRevision"
    );
}

#[test]
fn the_label_is_a_valid_label() {
    let label = to_label("Rev-1_a");
    assert!(label.starts_with(|c: char| c.is_ascii_lowercase()));
    assert!(label.chars().all(|c| c.is_ascii_alphanumeric()));
}

#[test]
fn the_id_is_the_repository_and_the_revision_id_and_a_revision_with_no_id_has_none() {
    let definition = revisions();
    let list = definition.list.as_ref().unwrap();
    // Two pieces of a repository's name and a revision ID, joined by a `/`: the repository's name has none, so the
    // ID is taken apart at the first.
    assert_eq!(list.id.parts().len(), 2);
    assert!(!list.pieces);
    for repository in [
        "InExperienceConfig",
        "RecommendationServicesConfig",
        "DataStoresConfig",
        "ExtendedServicesConfig",
        "LeaderboardsConfig",
        "ExperienceUserConfig",
        "JourneysConfig",
        "AntiCheatConfig",
        "DataCaptureConfig",
    ] {
        assert!(!repository.contains('/'));
    }
}

// --------------------------------------------------------------------------- what a read gives

#[test]
fn a_revision_reads_every_field_the_kind_names() {
    let (out, warnings) = read(revision());
    assert!(warnings.is_empty(), "{warnings:?}");
    for (name, wanted) in [
        ("repository", json!("InExperienceConfig")),
        ("revisionId", json!("rev-1")),
        ("version", json!(12)),
        ("time", json!("2026-12-01T10:00:00Z")),
        ("publishedBy", json!("42")),
        ("message", json!("Published by rollout")),
        ("deploymentResult", json!("Success")),
        ("autoRestoreToVersion", json!(-1)),
    ] {
        assert_eq!(value_of(&out, name), Observed::Known(wanted), "{name}");
    }
}

#[test]
fn the_fields_the_document_makes_nullable_are_not_set_when_null_or_left_out_and_not_unknown() {
    let (out, warnings) = read(json!({
        "repository": "InExperienceConfig",
        "revisionId": "rev-1",
        "version": 1,
        "time": "2026-12-01T10:00:00Z",
        "publishedBy": null,
        "message": null,
        "autoRestoreToVersion": -1
    }));
    assert!(warnings.is_empty(), "{warnings:?}");
    for name in ["publishedBy", "message", "deploymentResult"] {
        assert_eq!(value_of(&out, name), Observed::Absent, "{name}");
    }
}

#[test]
fn a_damaged_field_makes_only_that_property_unknown() {
    let (out, warnings) = read(json!({
        "repository": "InExperienceConfig",
        "revisionId": "rev-1",
        "version": "twelve",
        "time": 20261201,
        "publishedBy": ["42"],
        "message": "Published",
        "deploymentResult": {"state": "Success"},
        "autoRestoreToVersion": -1
    }));
    for name in ["version", "time", "publishedBy", "deploymentResult"] {
        assert_eq!(value_of(&out, name), Observed::Unknown, "{name}");
    }
    assert_eq!(
        value_of(&out, "message"),
        Observed::Known(json!("Published"))
    );
    assert_eq!(
        value_of(&out, "revisionId"),
        Observed::Known(json!("rev-1"))
    );
    assert!(warnings.len() >= 4, "{warnings:?}");
}

#[test]
fn a_field_that_is_missing_and_not_said_to_be_left_out_is_unknown() {
    let (out, warnings) = read(json!({"repository": "InExperienceConfig", "revisionId": "rev-1"}));
    // The version, the time and the auto-restore marker are not nullable in the document.
    for name in ["version", "time", "autoRestoreToVersion"] {
        assert_eq!(value_of(&out, name), Observed::Unknown, "{name}");
    }
    assert_eq!(value_of(&out, "message"), Observed::Absent);
    assert!(!warnings.is_empty());
}

// ------------------------------------------------------------- the report's place in the set

#[test]
fn the_parents_section_is_found_among_the_definitions() {
    let all = builtin().unwrap();
    let definition = all.iter().find(|d| d.kind == "configRevision").unwrap();
    assert_eq!(definition.parent_section(&all), Some("configs"));
    assert_eq!(definition.parent_section(&[]), None);
    assert!(crate::definition::parent_problems(&all).is_empty());
}

#[test]
fn the_values_of_the_list_are_the_configs_ids_as_they_are() {
    let definition = revisions();
    let list = definition.list.as_ref().unwrap();
    let values = scope_values(
        list,
        Vec::<&Value>::new(),
        [
            "InExperienceConfig",
            "AntiCheatConfig",
            "InExperienceConfig",
            "",
        ],
    );
    assert_eq!(values, ["InExperienceConfig", "AntiCheatConfig"]);
}

// ----------------------------------------------------------------------- the format: offset

const BY_OFFSET: &str = "{ offset: Skip, size: MaxPageSize }";

#[test]
fn a_page_may_be_an_offset_and_a_size() {
    let definition = load(&inline(BY_OFFSET, "")).unwrap();
    let list = definition.list.unwrap();
    assert_eq!(list.page, None);
    assert_eq!(
        list.offset,
        Some(OffsetPage {
            param: "Skip".to_owned(),
            size_param: "MaxPageSize".to_owned(),
            size: 50
        })
    );
}

#[test]
fn a_page_as_a_cursor_is_as_it_was_and_has_no_offset() {
    let definition =
        Definition::from_yaml_str(include_str!("../../../resources/asset-version.yml")).unwrap();
    let list = definition.list.unwrap();
    assert!(list.page.is_some());
    assert_eq!(list.offset, None);
}

#[test]
fn the_two_forms_of_page_are_not_mixed() {
    for page in [
        "{ offset: Skip, size: MaxPageSize, param: Skip, next: /next }",
        "{ offset: Skip, size: MaxPageSize, next: /next }",
        "{ param: Skip, size: MaxPageSize }",
    ] {
        let message = refused(&inline(page, ""));
        assert!(message.contains("list.page"), "{page}: {message}");
    }
}

#[test]
fn an_offset_needs_a_parameter_for_the_offset_and_one_for_the_size() {
    for (page, at) in [
        ("{ offset: Skip }", "list.page.size"),
        ("{ size: MaxPageSize }", "list.page.offset"),
        ("{ offset: '', size: MaxPageSize }", "list.page.offset"),
        ("{ offset: 5, size: MaxPageSize }", "list.page.offset"),
    ] {
        let message = refused(&inline(page, ""));
        assert!(message.contains(at), "{page}: {message}");
    }
}

#[test]
fn the_size_names_a_parameter_that_params_gives_a_whole_number_of_one_or_more() {
    // Not in `params` at all.
    let message = refused(&inline("{ offset: Skip, size: Elsewhere }", ""));
    assert!(message.contains("list.page.size"), "{message}");
    // In `params`, and not a number, or not a whole one of one or more.
    for bad in ["\"fifty\"", "0", "-5", "2.5", "true", "null"] {
        let text = inline(BY_OFFSET, "").replace("MaxPageSize: 50", &format!("MaxPageSize: {bad}"));
        let message = refused(&text);
        assert!(
            message.contains("list.page.size") || message.contains("list.params.MaxPageSize"),
            "{bad}: {message}"
        );
    }
    // A value that is a parameter expression is not a size rollout knows.
    let text = inline(BY_OFFSET, "").replace("MaxPageSize: 50", "MaxPageSize: $id");
    assert!(load(&text).is_err());
}

#[test]
fn the_offset_is_not_a_parameter_the_list_gives_and_not_the_size() {
    let message = refused(&inline(BY_OFFSET, ", Skip: 0"));
    assert!(message.contains("list.params.Skip"), "{message}");
    let message = refused(&inline("{ offset: MaxPageSize, size: MaxPageSize }", ""));
    assert!(message.contains("list.page.size"), "{message}");
}

#[test]
fn the_scope_parameter_is_neither_the_offset_nor_the_size() {
    let text = inline(BY_OFFSET, "").replace("param: repository,", "param: Skip,");
    let message = refused(&text);
    assert!(message.contains("list.page.size"), "{message}");
}

#[test]
fn an_offset_is_not_used_with_groups() {
    let text = "kind: note\nsection: notes\nlabel: { from: item:/id }\nlist:\n  op: GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/revisions\n  params: { universeId: $experience.id, repository: InExperienceConfig, MaxPageSize: 5 }\n  groups: /groups\n  items: /revisions\n  id: /revisionId\n  page: { offset: Skip, size: MaxPageSize }\nproperties:\n  version: { type: integer, read: item:/version, read-only: true }\n";
    let message = refused(text);
    assert!(
        message.contains("list.page") && message.contains("groups"),
        "{message}"
    );
}

#[test]
fn an_offset_page_is_allowed_for_a_list_that_is_not_observed() {
    let text = "kind: note\nsection: notes\nlabel: { from: item:/revisionId }\nlist:\n  op: GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/revisions\n  params: { universeId: $experience.id, repository: InExperienceConfig, MaxPageSize: 5 }\n  items: /revisions\n  id: /revisionId\n  page: { offset: Skip, size: MaxPageSize }\nproperties:\n  version: { type: integer, read: item:/version, read-only: true }\n";
    let definition = load(text).unwrap();
    assert_eq!(definition.list.unwrap().offset.unwrap().size, 5);
}

#[test]
fn an_unknown_key_in_page_is_still_refused() {
    let message = refused(&inline(
        "{ offset: Skip, size: MaxPageSize, last: /last }",
        "",
    ));
    assert!(message.contains("last"), "{message}");
}

// ----------------------------------------------------------------------- the contract

#[test]
fn the_contract_finds_an_offset_parameter_the_operation_does_not_have() {
    let text = inline("{ offset: Offset, size: MaxPageSize }", "");
    let definition = load(&text).unwrap();
    let problems = validate(&definition, &Spec::embedded().unwrap());
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].kind, "unknown-parameter");
    assert_eq!(problems[0].location, "list.page.offset");
}

#[test]
fn the_contract_finds_a_size_parameter_the_operation_does_not_have() {
    let text = inline("{ offset: Skip, size: PageLength }", ", PageLength: 5")
        .replace("MaxPageSize: 50, ", "");
    let definition = load(&text).unwrap();
    let problems = validate(&definition, &Spec::embedded().unwrap());
    assert!(
        problems
            .iter()
            .any(|p| p.kind == "unknown-parameter" && p.location == "list.page.size"),
        "{problems:?}"
    );
}

#[test]
fn the_contract_finds_a_sort_pointer_the_response_does_not_have() {
    let mut definition = revisions();
    definition.observed = Some(ObservedDef {
        sort: Some("/madeAt".to_owned()),
        show: 5,
        pages: 3,
    });
    let problems = validate(&definition, &Spec::embedded().unwrap());
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].kind, "unknown-pointer");
    assert_eq!(problems[0].location, "observed.sort");
}

#[test]
fn the_contract_finds_a_property_pointer_the_response_does_not_have() {
    let mut definition = revisions();
    let property = definition
        .properties
        .iter_mut()
        .find(|(name, _)| name == "message")
        .map(|(_, property)| property)
        .unwrap();
    property.read[0].pointer = "/note".to_owned();
    let problems = validate(&definition, &Spec::embedded().unwrap());
    assert!(
        problems
            .iter()
            .any(|p| p.kind == "unknown-pointer" && p.location.contains("message")),
        "{problems:?}"
    );
}
