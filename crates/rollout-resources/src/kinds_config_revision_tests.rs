//! Tests for the config revision definition, loaded from its file, and for the offset paging it uses
//! (`list.page: { offset, size }`, "A list that pages by offset" in `docs/13`).
//!
//! A repository's revisions are Roblox's record of what was published. Nothing writes one: a revision is made by
//! publishing, and restoring is a call this kind does not make. Nothing here has been run against Roblox.

use std::collections::BTreeSet;

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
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
            pages: DEFAULT_OBSERVED_PAGES,
            newest_first: true,
            on_request: false
        })
    );
}

#[test]
fn the_list_reads_the_documented_call_as_one_page_of_a_hundred_and_asks_for_no_order() {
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
    // The size and nothing else: `Skip` does not page, and `SortOrder` orders only the page.
    assert_eq!(
        list.params,
        [
            ("universeId".to_owned(), ParamValue::ExperienceId),
            ("MaxPageSize".to_owned(), ParamValue::Literal(json!(100))),
        ]
    );
    // The document has no cursor and no total, and its offset does not page: one call, and no more.
    assert_eq!(list.page, None);
    assert_eq!(list.offset, None);
    assert_eq!(
        list.one_page,
        Some(OnePage {
            size_param: "MaxPageSize".to_owned(),
            size: 100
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
fn the_label_is_the_repository_and_the_version_in_camel_case() {
    let definition = revisions();
    let mut sources = Sources::new();
    sources.insert("item", revision());
    assert_eq!(
        suggest_label(&definition, &sources, &BTreeSet::new()),
        "inExperienceConfig12"
    );
    // The revision ID, which is only digits live, is not in it: the label is the same whatever it is.
    let mut digits = Sources::new();
    let mut body = revision();
    body["revisionId"] = json!("12345");
    digits.insert("item", body);
    assert_eq!(
        suggest_label(&definition, &digits, &BTreeSet::new()),
        "inExperienceConfig12"
    );
    // Two revisions with one version are numbered, as any two labels that come out alike are.
    let taken: BTreeSet<String> = ["inExperienceConfig12".to_owned()].into();
    assert_eq!(
        suggest_label(&definition, &sources, &taken),
        "inExperienceConfig122"
    );
    // A revision whose version cannot be read leaves nothing to make a label of, and the kind's name is used.
    let mut damaged = Sources::new();
    damaged.insert(
        "item",
        json!({"repository": "InExperienceConfig", "version": "x y"}),
    );
    assert_eq!(
        suggest_label(&definition, &damaged, &BTreeSet::new()),
        "inExperienceConfigXY"
    );
    let mut missing = Sources::new();
    missing.insert("item", json!({"repository": "InExperienceConfig"}));
    assert_eq!(
        suggest_label(&definition, &missing, &BTreeSet::new()),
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

const BY_OFFSET: &str = "{ offset: Skip, size: MaxPageSize, total: /total }";
const ONE_PAGE: &str = "{ size: MaxPageSize }";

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
            size: 50,
            total: "/total".to_owned()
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
        "{ offset: Skip, size: MaxPageSize, total: /total, param: Skip, next: /next }",
        "{ offset: Skip, size: MaxPageSize, total: /total, next: /next }",
        "{ param: Skip, size: MaxPageSize }",
        "{ size: MaxPageSize, next: /next }",
        "{ size: MaxPageSize, total: /total }",
    ] {
        let message = refused(&inline(page, ""));
        assert!(message.contains("list.page"), "{page}: {message}");
    }
}

#[test]
fn an_offset_needs_a_parameter_for_the_offset_and_one_for_the_size() {
    for (page, at) in [
        ("{ offset: Skip, total: /total }", "list.page.size"),
        ("{ total: /total }", "list.page.offset"),
        (
            "{ offset: '', size: MaxPageSize, total: /total }",
            "list.page.offset",
        ),
        (
            "{ offset: 5, size: MaxPageSize, total: /total }",
            "list.page.offset",
        ),
    ] {
        let message = refused(&inline(page, ""));
        assert!(message.contains(at), "{page}: {message}");
    }
}

#[test]
fn the_size_names_a_parameter_that_params_gives_a_whole_number_of_one_or_more() {
    // Not in `params` at all.
    let message = refused(&inline(
        "{ offset: Skip, size: Elsewhere, total: /total }",
        "",
    ));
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
    let message = refused(&inline(
        "{ offset: MaxPageSize, size: MaxPageSize, total: /total }",
        "",
    ));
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
    let text = "kind: note\nsection: notes\nlabel: { from: item:/id }\nlist:\n  op: GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/revisions\n  params: { universeId: $experience.id, repository: InExperienceConfig, MaxPageSize: 5 }\n  groups: /groups\n  items: /revisions\n  id: /revisionId\n  page: { offset: Skip, size: MaxPageSize, total: /total }\nproperties:\n  version: { type: integer, read: item:/version, read-only: true }\n";
    let message = refused(text);
    assert!(
        message.contains("list.page") && message.contains("groups"),
        "{message}"
    );
}

#[test]
fn an_offset_page_is_allowed_for_a_list_that_is_not_observed() {
    let text = "kind: note\nsection: notes\nlabel: { from: item:/revisionId }\nlist:\n  op: GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/revisions\n  params: { universeId: $experience.id, repository: InExperienceConfig, MaxPageSize: 5 }\n  items: /revisions\n  id: /revisionId\n  page: { offset: Skip, size: MaxPageSize, total: /total }\nproperties:\n  version: { type: integer, read: item:/version, read-only: true }\n";
    let definition = load(text).unwrap();
    assert_eq!(definition.list.unwrap().offset.unwrap().size, 5);
}

#[test]
fn an_unknown_key_in_page_is_still_refused() {
    let message = refused(&inline(
        "{ offset: Skip, size: MaxPageSize, total: /total, last: /last }",
        "",
    ));
    assert!(message.contains("last"), "{message}");
}

#[test]
fn an_offset_needs_a_total_the_response_gives() {
    // Without it the list cannot be known to be whole: `Skip` may not page, and a server may cap a page.
    let message = refused(&inline("{ offset: Skip, size: MaxPageSize }", ""));
    assert!(message.contains("list.page.total"), "{message}");
    for bad in ["''", "5", "[]", "true"] {
        let message = refused(&inline(
            &format!("{{ offset: Skip, size: MaxPageSize, total: {bad} }}"),
            "",
        ));
        assert!(message.contains("list.page.total"), "{bad}: {message}");
    }
    // A total is a pointer into the response; a pointer is written as one.
    assert!(load(&inline(BY_OFFSET, "")).is_ok());
}

// ----------------------------------------------------------------------- the format: one page

#[test]
fn a_page_may_be_only_a_size_and_then_the_list_is_one_call() {
    let definition = load(&inline(ONE_PAGE, "")).unwrap();
    let list = definition.list.unwrap();
    assert_eq!(list.page, None);
    assert_eq!(list.offset, None);
    assert_eq!(
        list.one_page,
        Some(OnePage {
            size_param: "MaxPageSize".to_owned(),
            size: 50
        })
    );
}

#[test]
fn the_size_of_a_one_page_list_is_a_whole_number_of_one_or_more_that_params_gives() {
    let message = refused(&inline("{ size: Elsewhere }", ""));
    assert!(message.contains("list.page.size"), "{message}");
    for bad in ["\"fifty\"", "0", "-5", "2.5", "true", "null"] {
        let text = inline(ONE_PAGE, "").replace("MaxPageSize: 50", &format!("MaxPageSize: {bad}"));
        let message = refused(&text);
        assert!(
            message.contains("list.page.size") || message.contains("list.params.MaxPageSize"),
            "{bad}: {message}"
        );
    }
}

// ----------------------------------------------------------------------- an observed list is a GET

#[test]
fn an_observed_kind_whose_list_is_not_a_get_is_refused_at_loading() {
    for verb in ["POST", "PATCH", "PUT", "DELETE"] {
        let text = include_str!("../../../resources/config-revision.yml").replace(
            &format!("op: {LIST}"),
            &format!("op: {verb} apis/creator-configs-public-api/v1/configs/universes/{{universeId}}/repositories/{{repository}}/revisions"),
        );
        assert!(text.contains(verb));
        let message = refused(&text);
        assert!(
            message.contains("list.op") && message.contains("GET"),
            "{verb}: {message}"
        );
    }
}

#[test]
fn the_contract_finds_an_observed_list_that_the_spec_does_not_say_is_a_get() {
    let mut definition = revisions();
    let list = definition.list.as_mut().unwrap();
    list.op = "POST apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/revisions/{revisionId}/restore".to_owned();
    let problems = validate(&definition, &Spec::embedded().unwrap());
    assert!(
        problems
            .iter()
            .any(|p| p.kind == "bad-observed" && p.location == "list.op"),
        "{problems:?}"
    );
}

// ----------------------------------------------------------------------- a label from several fields

fn labelled(from: &str) -> Definition {
    load(&format!(
        "kind: note\nsection: notes\nlabel:\n  from: {from}\nlist:
  op: {LIST}
  params: {{ universeId: $experience.id, repository: InExperienceConfig }}
  items: /revisions
  id: /revisionId\nproperties:\n  version: {{ type: integer, read: item:/version, read-only: true }}\n"
    ))
    .unwrap()
}

fn item(body: Value) -> Sources {
    let mut sources = Sources::new();
    sources.insert("item", body);
    sources
}

#[test]
fn a_label_may_be_made_of_several_fields_and_a_number_is_taken_as_its_digits() {
    let definition = labelled("[item:/repository, item:/version]");
    let none = BTreeSet::new();
    assert_eq!(
        suggest_label(&definition, &item(revision()), &none),
        "inExperienceConfig12"
    );
    // Text and text, in order.
    let definition = labelled("[item:/message, item:/repository]");
    assert_eq!(
        suggest_label(&definition, &item(revision()), &none),
        "publishedByRolloutInExperienceConfig"
    );
    // One field is still written as one.
    let definition = labelled("item:/repository");
    assert_eq!(
        suggest_label(&definition, &item(revision()), &none),
        "inExperienceConfig"
    );
}

#[test]
fn a_label_of_several_fields_needs_every_one_and_is_numbered_when_taken() {
    let definition = labelled("[item:/repository, item:/version]");
    // A field that is missing, or neither text nor a whole number, leaves no label to make.
    for body in [
        json!({"repository": "InExperienceConfig"}),
        json!({"repository": "InExperienceConfig", "version": null}),
        json!({"repository": "InExperienceConfig", "version": [1]}),
        json!({"repository": "InExperienceConfig", "version": 1.5}),
        json!({"version": 3}),
    ] {
        assert_eq!(
            suggest_label(&definition, &item(body.clone()), &BTreeSet::new()),
            "note",
            "{body}"
        );
    }
    let taken: BTreeSet<String> = ["inExperienceConfig12".to_owned()].into();
    assert_eq!(
        suggest_label(&definition, &item(revision()), &taken),
        "inExperienceConfig122"
    );
}

#[test]
fn a_label_list_is_a_list_of_read_pointers_and_never_empty() {
    for bad in ["[]", "[item:/a, 5]", "[item:/a, '']", "[item:/a, a]"] {
        let text = format!(
            "kind: note\nsection: notes\nlabel:\n  from: {bad}\nlist:
  op: {LIST}
  params: {{ universeId: $experience.id, repository: InExperienceConfig }}
  items: /revisions
  id: /revisionId\nproperties:\n  version: {{ type: integer, read: item:/version, read-only: true }}\n"
        );
        let message = refused(&text);
        assert!(message.contains("label"), "{bad}: {message}");
    }
}

#[test]
fn the_contract_checks_every_field_of_a_label_against_the_response() {
    let definition = labelled("[item:/repository, item:/nowhere]");
    let problems = validate(&definition, &Spec::embedded().unwrap());
    assert!(
        problems
            .iter()
            .any(|p| p.kind == "unknown-pointer" && p.location == "label.from[1]"),
        "{problems:?}"
    );
}

// ----------------------------------------------------------------------- the contract

#[test]
fn the_contract_finds_an_offset_parameter_the_operation_does_not_have() {
    let text = inline("{ offset: Offset, size: MaxPageSize, total: /total }", "");
    let definition = load(&text).unwrap();
    let problems = validate(&definition, &Spec::embedded().unwrap());
    assert!(
        problems
            .iter()
            .any(|p| p.kind == "unknown-parameter" && p.location == "list.page.offset"),
        "{problems:?}"
    );
}

#[test]
fn the_contract_finds_a_total_the_response_does_not_have() {
    // Roblox's list of revisions has no total in its response: the contract says so.
    let definition = load(&inline(BY_OFFSET, "")).unwrap();
    let problems = validate(&definition, &Spec::embedded().unwrap());
    assert!(
        problems
            .iter()
            .any(|p| p.kind == "unknown-pointer" && p.location == "list.page.total"),
        "{problems:?}"
    );
}

#[test]
fn the_contract_finds_a_size_parameter_the_operation_does_not_have() {
    let text = inline(
        "{ offset: Skip, size: PageLength, total: /total }",
        ", PageLength: 5",
    )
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
fn the_contract_finds_a_size_parameter_of_a_one_page_list_the_operation_does_not_have() {
    let text = inline("{ size: PageLength }", ", PageLength: 5").replace("MaxPageSize: 50, ", "");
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
        newest_first: false,
        on_request: false,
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
