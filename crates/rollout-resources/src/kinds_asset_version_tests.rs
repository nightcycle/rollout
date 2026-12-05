//! Tests for the asset version definition, loaded from its file, and for the format it uses: a list
//! made once for each item of the parent (`list.scope.of-parent`) and a kind that is only observed
//! (`observed`), both in `docs/13`.
//!
//! An asset's versions are Roblox's record of its history. Nothing writes one: a new version is an
//! upload to the asset, and a rollback is a call this kind does not make. Nothing here has been run
//! against Roblox.

use std::collections::BTreeSet;

use rollout_lenient::Warnings;
use rollout_spec::Spec;
use serde_json::{Value, json};

use super::*;

const LIST: &str = "GET apis/assets/v1/assets/{assetId}/versions";

fn versions() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/asset-version.yml")).unwrap()
}

/// A definition of the same shape written inline, with `extra` among the top-level keys and
/// `property` as the one property.
fn inline(extra: &str, property: &str) -> String {
    format!(
        "kind: version\nsection: versions\nparent: asset\nlabel:\n  from: item:/path\nlist:\n  op: {LIST}\n  params: {{ maxPageSize: 50 }}\n  scope: {{ param: assetId, property: asset, of-parent: true }}\n  items: /assetVersions\n  id: /path\n  page: {{ param: pageToken, next: /nextPageToken }}\n{extra}properties:\n  asset:\n    type: string\n    read: item:/asset\n    read-only: true\n{property}"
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
        &versions(),
        &sources,
        "assetVersions.assets123Versions5",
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

/// A version as Roblox lists it, with every field of the spec's `AssetVersion`, and the asset the list
/// kept it for.
fn version() -> Value {
    json!({
        "asset": "123",
        "path": "assets/123/versions/5",
        "createTime": "2026-12-01T10:00:00Z",
        "published": true,
        "moderationResult": {"moderationState": "Approved"},
        "creationContext": {"creator": {"userId": "42"}}
    })
}

// ------------------------------------------------------------------------- the definition

#[test]
fn the_definition_matches_the_pinned_spec() {
    assert_eq!(validate(&versions(), &Spec::embedded().unwrap()), []);
}

#[test]
fn it_is_the_built_in_kind_of_that_name_and_follows_the_asset() {
    assert_eq!(
        builtin_definition("assetVersion").unwrap().unwrap(),
        versions()
    );
    let kinds: Vec<String> = builtin().unwrap().into_iter().map(|d| d.kind).collect();
    let asset = kinds.iter().position(|kind| kind == "asset").unwrap();
    let version = kinds
        .iter()
        .position(|kind| kind == "assetVersion")
        .unwrap();
    assert_eq!(version, asset + 1);
}

#[test]
fn the_shape_is_a_report_on_the_versions_of_each_asset() {
    let definition = versions();
    assert_eq!(definition.kind, "assetVersion");
    assert_eq!(definition.section.as_deref(), Some("assetVersions"));
    assert_eq!(definition.parent.as_deref(), Some("asset"));
    assert!(!definition.singleton);
    // The ID is the version's path, as the rollback call takes it: not an ID of pieces.
    assert!(!definition.id_is_label());
    assert!(!definition.id_is_pieces());
    assert_eq!(definition.id, None);
    assert!(definition.context.is_empty() && definition.read.is_empty());
    assert_eq!(
        definition.observed,
        Some(ObservedDef {
            sort: Some("/createTime".to_owned()),
            show: 5,
            pages: 3,
            newest_first: false,
            on_request: false
        })
    );
}

#[test]
fn the_list_reads_the_documented_call_a_page_at_a_time_of_the_most_it_allows() {
    let definition = versions();
    let list = definition.list.as_ref().unwrap();
    assert_eq!(list.op, LIST);
    assert_eq!(list.items, "/assetVersions");
    assert_eq!(list.id.parts(), [IdPart::Pointer("/path".to_owned())]);
    assert_eq!(
        list.params,
        [("maxPageSize".to_owned(), ParamValue::Literal(json!(50)))]
    );
    let page = list.page.as_ref().unwrap();
    assert_eq!(page.param, "pageToken");
    assert_eq!(page.next, "/nextPageToken");
    let scope = list.scope.as_ref().unwrap();
    assert_eq!(scope.param, "assetId");
    assert_eq!(scope.property, "asset");
    assert!(scope.of_parent && !scope.uuid);
    assert!(list.filters.is_empty() && list.except.is_empty());
}

#[test]
fn nothing_in_it_writes_and_every_property_is_read_only() {
    let definition = versions();
    assert!(definition.create.is_none());
    assert!(definition.update.is_empty());
    assert!(matches!(definition.remove, RemoveDef::None));
    assert!(definition.order.is_none());
    for (name, property) in &definition.properties {
        assert!(property.read_only, "{name}");
        assert!(property.write.is_empty(), "{name}");
        assert!(property.write_when.is_empty(), "{name}");
        assert_eq!(property.unset, None, "{name}");
        assert!(property.read.iter().all(|r| r.source == "item"), "{name}");
    }
    assert_eq!(
        definition
            .properties
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        [
            "asset",
            "path",
            "published",
            "createTime",
            "moderation",
            "creator.user",
            "creator.group",
            "creator.experience"
        ]
    );
}

#[test]
fn nothing_is_marked_verified() {
    for (name, property) in &versions().properties {
        assert_eq!(property.verified, Verified::Documented, "{name}");
    }
}

// --------------------------------------------------------------- the label and the ID

#[test]
fn the_label_is_the_path_in_camel_case_and_the_id_is_the_path() {
    let definition = versions();
    let mut sources = Sources::new();
    sources.insert("item", version());
    assert_eq!(
        suggest_label(&definition, &sources, &BTreeSet::new()),
        "assets123Versions5"
    );
    // A second asset's fifth version is another label, so a number alone is never the label.
    let mut other = Sources::new();
    other.insert("item", json!({"path": "assets/124/versions/5"}));
    assert_eq!(
        suggest_label(&definition, &other, &BTreeSet::new()),
        "assets124Versions5"
    );
    // A label already taken is numbered, as any label is.
    let taken: BTreeSet<String> = ["assets123Versions5".to_owned()].into();
    assert_eq!(
        suggest_label(&definition, &sources, &taken),
        "assets123Versions52"
    );
}

#[test]
fn the_label_is_a_valid_label() {
    let label = to_label("assets/123/versions/5");
    assert!(label.starts_with(|c: char| c.is_ascii_lowercase()));
    assert!(label.chars().all(|c| c.is_ascii_alphanumeric()));
}

// --------------------------------------------------------------------------- what a read gives

#[test]
fn a_version_reads_every_field_the_spec_gives() {
    let (out, warnings) = read(version());
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(value_of(&out, "asset"), Observed::Known(json!("123")));
    assert_eq!(
        value_of(&out, "path"),
        Observed::Known(json!("assets/123/versions/5"))
    );
    assert_eq!(value_of(&out, "published"), Observed::Known(json!(true)));
    assert_eq!(
        value_of(&out, "createTime"),
        Observed::Known(json!("2026-12-01T10:00:00Z"))
    );
    assert_eq!(
        value_of(&out, "moderation"),
        Observed::Known(json!("approved"))
    );
    assert_eq!(value_of(&out, "creator.user"), Observed::Known(json!("42")));
    // Only the creator that owns the version is set: the others are left out, and that is not unknown.
    assert_eq!(value_of(&out, "creator.group"), Observed::Absent);
    assert_eq!(value_of(&out, "creator.experience"), Observed::Absent);
}

#[test]
fn a_version_that_leaves_published_out_is_not_published() {
    let mut body = version();
    body.as_object_mut().unwrap().remove("published");
    let (out, warnings) = read(body);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(value_of(&out, "published"), Observed::Known(json!(false)));
}

#[test]
fn a_damaged_field_makes_only_that_property_unknown() {
    let (out, warnings) = read(json!({
        "asset": "123",
        "path": "assets/123/versions/5",
        "createTime": 20261201,
        "published": "yes",
        "moderationResult": {"moderationState": "Sideways"},
        "creationContext": {"creator": {"userId": "42"}}
    }));
    assert_eq!(value_of(&out, "createTime"), Observed::Unknown);
    assert_eq!(value_of(&out, "published"), Observed::Unknown);
    assert_eq!(value_of(&out, "moderation"), Observed::Unknown);
    assert_eq!(
        value_of(&out, "path").clone(),
        Observed::Known(json!("assets/123/versions/5"))
    );
    assert_eq!(value_of(&out, "creator.user"), Observed::Known(json!("42")));
    assert!(warnings.len() >= 3, "{warnings:?}");
}

#[test]
fn a_missing_field_is_unknown_unless_the_document_says_it_may_be_left_out() {
    let (out, warnings) = read(json!({"asset": "123", "path": "assets/123/versions/5"}));
    // `createTime` and `moderationResult` are nullable in the document, but not said to be left out.
    assert_eq!(value_of(&out, "createTime"), Observed::Unknown);
    assert_eq!(value_of(&out, "moderation"), Observed::Unknown);
    // `published` and the creator are left out while unset.
    assert_eq!(value_of(&out, "published"), Observed::Known(json!(false)));
    assert_eq!(value_of(&out, "creator.user"), Observed::Absent);
    assert!(!warnings.is_empty());
}

#[test]
fn nulls_are_not_set_and_not_unknown() {
    let (out, warnings) = read(json!({
        "asset": "123",
        "path": "assets/123/versions/5",
        "createTime": null,
        "published": null,
        "moderationResult": null,
        "creationContext": {"creator": {"userId": null, "groupId": "9"}}
    }));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(value_of(&out, "createTime"), Observed::Absent);
    assert_eq!(value_of(&out, "published"), Observed::Known(json!(false)));
    assert_eq!(value_of(&out, "moderation"), Observed::Absent);
    assert_eq!(value_of(&out, "creator.user"), Observed::Absent);
    assert_eq!(value_of(&out, "creator.group"), Observed::Known(json!("9")));
}

// ------------------------------------------------------- the parent's items as the list's values

#[test]
fn the_values_of_a_list_for_the_parent_are_the_parents_ids_as_they_are() {
    let definition = versions();
    let list = definition.list.as_ref().unwrap();
    let values = scope_values(list, Vec::<&Value>::new(), ["123", "456", "123", "", "7/8"]);
    // Each once, in order; an empty one is left out; an ID is never taken apart.
    assert_eq!(values, ["123", "456", "7/8"]);
    // What the project writes under the kind is no value: the kind is never named by the project.
    let named = json!("999");
    assert_eq!(scope_values(list, [&named], ["123"]), ["999", "123"]);
}

#[test]
fn the_parents_section_is_found_among_the_definitions() {
    let all = builtin().unwrap();
    let definition = all.iter().find(|d| d.kind == "assetVersion").unwrap();
    assert_eq!(definition.parent_section(&all), Some("assets"));
    // A config's revisions are the other report on a parent's items.
    let revisions = all.iter().find(|d| d.kind == "configRevision").unwrap();
    assert_eq!(revisions.parent_section(&all), Some("configs"));
    // No other built-in kind lists for its parent's items.
    for other in all
        .iter()
        .filter(|d| d.kind != "assetVersion" && d.kind != "configRevision")
    {
        assert_eq!(other.parent_section(&all), None, "{}", other.kind);
    }
    // Without the parent among the definitions there is nothing to ask.
    assert_eq!(definition.parent_section(&[]), None);
}

// ----------------------------------------------------------------- the format: of-parent

#[test]
fn a_list_for_the_parents_items_needs_no_id_of_pieces_and_a_parent() {
    assert!(load(&inline("observed: { show: 3 }\n", "")).is_ok());
    let text = inline("", "").replace("parent: asset\n", "");
    assert!(
        refused(&text).contains("needs a `parent`"),
        "{}",
        refused(&text)
    );
}

#[test]
fn the_property_the_list_keeps_must_read_the_kept_member() {
    let text = inline(
        "observed: { show: 3 }
",
        "",
    )
    .replace("read: item:/asset", "read: item:/path");
    assert!(
        refused(&text).contains("list.scope.property"),
        "{}",
        refused(&text)
    );
    let text = inline(
        "observed: { show: 3 }
",
        "",
    )
    .replace("property: asset", "property: elsewhere");
    assert!(
        refused(&text).contains("there is no property `elsewhere`"),
        "{}",
        refused(&text)
    );
}

#[test]
fn of_parent_is_a_flag_and_other_keys_are_still_refused() {
    let text = inline("", "").replace("of-parent: true", "of-parent: yes please");
    assert!(refused(&text).contains("of-parent"), "{}", refused(&text));
    let text = inline("", "").replace("of-parent: true", "of-parent: true, from: asset");
    assert!(load(&text).is_err());
}

#[test]
fn a_scope_without_of_parent_still_needs_an_id_of_pieces() {
    let text = inline("", "").replace(", of-parent: true", "");
    assert!(
        refused(&text).contains("`id: pieces`"),
        "{}",
        refused(&text)
    );
}

// ----------------------------------------------------------------------- the format: observed

#[test]
fn observed_says_how_many_to_show_and_what_orders_them() {
    let definition = load(&inline("observed: { show: 3 }\n", "")).unwrap();
    assert_eq!(
        definition.observed,
        Some(ObservedDef {
            sort: None,
            show: 3,
            pages: DEFAULT_OBSERVED_PAGES,
            newest_first: false,
            on_request: false
        })
    );
    // The order of a list is said only where it was seen: nothing says it by default.
    assert!(!definition.observed.unwrap().newest_first);
    let definition = load(&inline("observed: { show: 3, newest-first: true }\n", "")).unwrap();
    assert!(definition.observed.unwrap().newest_first);
    assert!(
        load(&inline(
            "observed: { show: 3, newest-first: yes please }\n",
            ""
        ))
        .is_err()
    );
    let definition = load(&inline("observed: { sort: /createTime, show: 1 }\n", "")).unwrap();
    assert_eq!(
        definition.observed.unwrap().sort.as_deref(),
        Some("/createTime")
    );
}

#[test]
fn observed_needs_a_count_of_one_or_more_and_knows_no_other_key() {
    for bad in [
        "observed: { sort: /createTime }\n",
        "observed: { show: 0 }\n",
        "observed: { show: -1 }\n",
        "observed: { show: many }\n",
        "observed: { show: 2, newest: /createTime }\n",
        "observed: 5\n",
    ] {
        let message = refused(&inline(bad, ""));
        assert!(message.starts_with("observed"), "{bad}: {message}");
    }
    let message = refused(&inline("observed: { sort: createTime, show: 2 }\n", ""));
    assert!(message.contains("observed.sort"), "{message}");
}

#[test]
fn an_observed_kind_cannot_write_anything() {
    let observed = "observed: { show: 2 }\n";
    let create = "create:\n  op: POST apis/assets/v1/assets\n  body: multipart\n";
    let update = "update:\n  main:\n    op: PATCH apis/assets/v1/assets/{assetId}\n    params: { assetId: $id }\n    body: json\n";
    let remove = "remove: { set: { published: false } }\n";
    for (extra, at) in [
        (format!("{observed}{create}"), "create"),
        (format!("{observed}{update}"), "update"),
    ] {
        let message = refused(&inline(&extra, ""));
        assert!(message.contains(at), "{at}: {message}");
    }
    // A removal that makes a change is a write too (the property it sets has to exist).
    let text = inline(
        &format!("{observed}{remove}"),
        "  published:\n    type: boolean\n    read: item:/published\n    read-only: true\n",
    );
    let message = refused(&text);
    assert!(message.contains("remove"), "{message}");
}

#[test]
fn a_property_of_an_observed_kind_is_read_only_and_has_no_write() {
    let observed = "observed: { show: 2 }\n";
    let property = "  published:\n    type: boolean\n    read: item:/published\n";
    let message = refused(&inline(observed, property));
    assert!(
        message.contains("properties.published.read-only"),
        "{message}"
    );
    let writes = format!("{property}    read-only: true\n    write: main:/published\n");
    let text = inline(
        &format!(
            "{observed}update:\n  main:\n    op: PATCH apis/assets/v1/assets/{{assetId}}\n    params: {{ assetId: $id }}\n    body: json\n"
        ),
        &writes,
    );
    // Either the update or the write is refused first; nothing loads.
    assert!(load(&text).is_err());
}

#[test]
fn an_observed_kind_has_a_list_and_no_context_label_id_or_order() {
    let text = "kind: version\nsection: versions\nparent: asset\nobserved: { show: 2 }\nread:\n  one:\n    op: GET apis/assets/v1/assets/{assetId}\n    params: { assetId: $id }\nproperties:\n  name:\n    type: string\n    read: one:/displayName\n    read-only: true\n";
    let message = refused(text);
    assert!(message.contains("list"), "{message}");
    let message = refused(&inline(
        "observed: { show: 2 }\ncontext:\n  language: one:/x\n",
        "",
    ));
    assert!(!message.is_empty());
    let message = refused(&inline("observed: { show: 2 }\nid: label\n", ""));
    assert!(
        message.contains("id: label") || message.contains("id"),
        "{message}"
    );
}

#[test]
fn a_kind_that_is_not_observed_has_no_observed_key() {
    assert!(
        builtin()
            .unwrap()
            .iter()
            .filter(|d| {
                ![
                    "assetVersion",
                    "configRevision",
                    "autoGeneratedLogRule",
                    "ignoredLogRule",
                    "videoThumbnail",
                ]
                .contains(&d.kind.as_str())
            })
            .all(|d| d.observed.is_none())
    );
}

// ----------------------------------------------------------------------- the contract

#[test]
fn the_contract_finds_a_sort_pointer_the_response_does_not_have() {
    let mut definition = versions();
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
fn the_contract_says_what_loading_says_of_an_observed_kind_built_another_way() {
    let mut definition = versions();
    definition.properties[2].1.read_only = false;
    let problems = validate(&definition, &Spec::embedded().unwrap());
    assert!(
        problems
            .iter()
            .any(|p| p.kind == "bad-observed" && p.location == "properties.published.read-only"),
        "{problems:?}"
    );
}

#[test]
fn the_contract_finds_a_scope_parameter_the_operation_does_not_have() {
    let text = inline("observed: { show: 2 }\n", "").replace("param: assetId,", "param: version,");
    let definition = load(&text).unwrap();
    let problems = validate(&definition, &Spec::embedded().unwrap());
    assert!(
        problems
            .iter()
            .any(|p| p.kind == "unknown-parameter" && p.location == "list.scope.param"),
        "{problems:?}"
    );
}

// ------------------------------------------------- round 34: the two extensions only work together

const NOTE_PROPERTY: &str =
    "  published:\n    type: boolean\n    read: item:/published\n    write: create:/published\n";
const NOTE_CREATE: &str = "create:\n  op: POST apis/assets/v1/assets/{assetId}/versions:rollback\n  params: { assetId: $property.asset }\n  body: json\n  id: /path\n";

#[test]
fn of_parent_without_observed_is_refused_at_loading() {
    // A writable kind with `of-parent` listed for its own IDs and not the parent's.
    let text = inline(&format!("{NOTE_CREATE}remove: none\n"), NOTE_PROPERTY)
        .replace("    read-only: true\n", "    write: create:/assetVersion\n");
    let message = refused(&text);
    assert!(
        message.contains("list.scope.of-parent") && message.contains("observed"),
        "{message}"
    );
    // Without anything else wrong, `of-parent` alone is refused.
    let message = refused(&inline("", ""));
    assert!(message.contains("list.scope.of-parent"), "{message}");
}

#[test]
fn observed_with_a_scope_that_is_not_of_parent_is_refused_at_loading() {
    let text = "kind: entryReport\nsection: entryReports\nparent: experience\nid: pieces\nlabel: { from: item:/identifier/key }\nlist:\n  op: GET localizationtables/v1/localization-table/tables/{tableId}/entries\n  params: { gameId: $experience.id, entryFormat: Legacy }\n  scope: { param: tableId, property: table }\n  items: /data\n  id: [/table, /identifier/key]\nobserved: { show: 5 }\nproperties:\n  table: { type: uuid, read: item:/table, read-only: true }\n";
    let message = refused(text);
    assert!(
        message.contains("list.scope") && message.contains("of-parent"),
        "{message}"
    );
}

#[test]
fn an_observed_kind_with_the_scope_of_its_parent_loads() {
    assert!(load(&inline("observed: { show: 2 }\n", "")).is_ok());
    assert!(versions().observed.is_some());
}

#[test]
fn a_set_of_definitions_refuses_of_parent_with_a_singleton_parent() {
    let singleton = Definition::from_yaml_str(
        "kind: universeThing\nsingleton: true\nread:\n  main:\n    op: GET apis/cloud/v2/universes/{universeId}\n    params: { universeId: $experience.id }\nproperties:\n  displayName:\n    type: string\n    read: main:/displayName\n",
    )
    .unwrap();
    let child = load(
        &inline("observed: { show: 2 }\n", "").replace("parent: asset", "parent: universeThing"),
    )
    .unwrap();
    let problems = crate::definition::parent_problems(&[singleton, child]);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].location, "list.scope.of-parent");
    assert!(
        problems[0].message.contains("singleton"),
        "{}",
        problems[0].message
    );
    // The built-in set is whole.
    assert!(crate::definition::parent_problems(&builtin().unwrap()).is_empty());
}

#[test]
fn observed_pages_bounds_the_pages_read_and_has_a_default() {
    // The default is the one the constant says; the asset version sets its own, three.
    let definition = load(&inline("observed: { show: 3 }\n", "")).unwrap();
    assert_eq!(definition.observed.unwrap().pages, DEFAULT_OBSERVED_PAGES);
    let definition = load(&inline("observed: { show: 3, pages: 2 }\n", "")).unwrap();
    assert_eq!(definition.observed.unwrap().pages, 2);
    assert_eq!(versions().observed.unwrap().pages, 3);
    for bad in [
        "observed: { show: 3, pages: 0 }\n",
        "observed: { show: 3, pages: -1 }\n",
        "observed: { show: 3, pages: many }\n",
    ] {
        let message = refused(&inline(bad, ""));
        assert!(message.starts_with("observed.pages"), "{bad}: {message}");
    }
}
