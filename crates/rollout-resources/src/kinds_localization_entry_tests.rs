//! Tests for the `localizationEntry` definition: an entry of a localization table, with its translations.
//! Roblox has no call that reads one entry, and none that reads which tables an experience uses, so the
//! list is made for each table the project names, an entry's ID is its table and the three parts of its
//! identifier, and one operation, the table's update, makes an entry, changes it and takes it away.
//!
//! Every request the kind sends is built here from the definition alone, and its method, path, query and
//! exact body are asserted.

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Map, Value, json};

use super::*;
use crate::spec_sample::response;

const LIST: &str = "GET localizationtables/v1/localization-table/tables/{tableId}/entries";
const PATCH: &str = "PATCH localizationtables/v1/localization-table/tables/{tableId}";
const TABLE: &str = "3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10";

fn entries() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/localization-entry.yml")).unwrap()
}

fn context<'a>(id: Option<&'a str>, properties: &'a ContextValues) -> ParamContext<'a> {
    ParamContext {
        id,
        experience_id: Some("5"),
        parent_id: Some("5"),
        value: None,
        context: properties,
        fresh: &[],
    }
}

fn set(pairs: &[(&str, Value)]) -> Vec<(String, Value)> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn params(pairs: &[(&str, &str)]) -> Map<String, Value> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), json!(value)))
        .collect()
}

fn json_of(call: &WriteCall) -> &Value {
    match &call.body {
        WriteBody::Json(value) => value,
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

/// The create of an entry of the project's values: the call, and what it could not carry.
fn create(pairs: &[(&str, Value)]) -> (WriteCall, Vec<String>) {
    let definition = entries();
    let desired = set(pairs);
    let properties = create_property_values(&definition, &desired);
    plan_create(&definition, &desired, &context(None, &properties)).unwrap()
}

/// The calls that change an entry that exists, with the ID it has.
fn update(id: &str, pairs: &[(&str, Value)]) -> Vec<WriteCall> {
    let definition = entries();
    let none = Vec::new();
    plan_update(&definition, &set(pairs), &context(Some(id), &none))
        .unwrap()
        .0
}

fn remove(id: &str) -> WriteCall {
    let definition = entries();
    let none = Vec::new();
    plan_remove(&definition, &context(Some(id), &none))
        .unwrap()
        .unwrap()
}

// ------------------------------------------------------------------ the definition

#[test]
fn the_definition_matches_the_pinned_spec_including_required_fields() {
    assert_eq!(validate(&entries(), &Spec::embedded().unwrap()), []);
}

#[test]
fn it_is_the_built_in_kind_of_that_name() {
    assert_eq!(
        builtin_definition("localizationEntry").unwrap().unwrap(),
        entries()
    );
}

#[test]
fn the_shape_is_a_kind_with_labels_of_its_own_whose_id_is_made_of_pieces() {
    let definition = entries();
    assert_eq!(definition.kind, "localizationEntry");
    assert_eq!(definition.section.as_deref(), Some("localizationEntries"));
    assert_eq!(definition.parent.as_deref(), Some("experience"));
    assert!(!definition.singleton);
    // The label is the project's: the key names an entry, and an entry with none is named like the kind.
    assert!(!definition.id_is_label());
    assert!(definition.id_is_pieces());
    assert_eq!(definition.example_label, None);
    // Roblox has no order of entries to set, and nothing reads a context value.
    assert!(definition.order.is_none());
    assert!(definition.context.is_empty());
    assert!(definition.read.is_empty());
    let label = definition.label.as_ref().unwrap();
    assert!(label.fixed.is_empty());
    assert_eq!(
        label.from,
        Some(ReadRef {
            source: "item".to_owned(),
            pointer: "/identifier/key".to_owned(),
        })
    );
}

#[test]
fn it_is_listed_a_table_at_a_time_with_the_tables_cursor() {
    let definition = entries();
    let list = definition.list.as_ref().unwrap();
    assert_eq!(list.op, LIST);
    assert!(!list.anonymous);
    assert_eq!(list.items, "/data");
    assert_eq!(list.groups, None);
    assert!(list.keep.is_empty());
    assert_eq!(
        list.params,
        [
            ("gameId".to_owned(), ParamValue::ExperienceId),
            (
                "entryFormat".to_owned(),
                ParamValue::Literal(json!("Legacy"))
            )
        ]
    );
    let scope = list.scope.as_ref().unwrap();
    assert_eq!(
        (scope.param.as_str(), scope.property.as_str()),
        ("tableId", "table")
    );
    let page = list.page.as_ref().unwrap();
    assert_eq!(
        (page.param.as_str(), page.next.as_str()),
        ("cursor", "/nextPageCursor")
    );
    assert_eq!(
        list.id.parts(),
        [
            IdPart::Pointer("/table".to_owned()),
            IdPart::Pointer("/identifier/key".to_owned()),
            IdPart::Pointer("/identifier/context".to_owned()),
            IdPart::Pointer("/identifier/source".to_owned()),
        ]
    );
    assert!(list.filters.is_empty() && list.except.is_empty());
}

#[test]
fn the_properties_are_the_table_the_identifier_the_example_and_the_translations() {
    let definition = entries();
    let names: Vec<&str> = definition
        .properties
        .iter()
        .map(|(n, _)| n.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "table",
            "key",
            "context",
            "source",
            "example",
            "translations"
        ]
    );
    // Roblox has no call that changes where an entry is or what identifies it: a change replaces it.
    for name in ["table", "key", "context", "source"] {
        assert!(definition.property(name).unwrap().recreate, "{name}");
    }
    assert!(!definition.property("example").unwrap().recreate);
    assert!(!definition.property("translations").unwrap().recreate);
    // Any of the three parts may be empty, and the project may leave one out.
    for name in ["key", "context", "source"] {
        let property = definition.property(name).unwrap();
        assert_eq!(property.default, Some(json!("")), "{name}");
        assert!(property.omitted_when_unset, "{name}");
    }
    // The table has no default: the project names it.
    assert_eq!(definition.property("table").unwrap().default, None);
    assert!(definition.property("table").unwrap().in_create_params);
    // The entry was made, read back, changed and removed live on 2026-12-03, and its translations were made,
    // changed and taken away through rollout: every property is verified.
    for (name, property) in &definition.properties {
        assert_eq!(property.verified, Verified::Verified, "{name}");
    }
}

#[test]
fn nothing_needs_the_cookie_and_every_call_is_the_one_update() {
    let definition = entries();
    assert_eq!(definition.create.as_ref().unwrap().op, PATCH);
    // The update has two targets, both the table's update: the one that carries the changes, and after it the
    // one that takes translations away.
    assert_eq!(definition.update.len(), 2);
    assert_eq!(definition.update[0].0, "main");
    assert_eq!(definition.update[0].1.op, PATCH);
    assert_eq!(definition.update[1].0, "deletions");
    assert_eq!(definition.update[1].1.op, PATCH);
    assert_eq!(definition.update[1].1.failed, definition.update[0].1.failed);
    let RemoveDef::Call(target) = &definition.remove else {
        panic!("a removal is a call");
    };
    assert_eq!(target.op, PATCH);
    for failed in [
        definition.create.as_ref().unwrap().failed.as_deref(),
        definition.update[0].1.failed.as_deref(),
        target.failed.as_deref(),
    ] {
        assert_eq!(failed, Some("/failedEntriesAndTranslations"));
    }
    // The three can be made with an API key: they are under the scope for the legacy settings.
    let spec = Spec::embedded().unwrap();
    for op in [LIST, PATCH] {
        let operation = spec.operation(op).unwrap();
        assert!(operation.transports.iter().any(|t| t.auth.api_key), "{op}");
    }
}

// ------------------------------------------------------------------ the requests

#[test]
fn a_create_sends_the_table_the_identifier_the_example_and_the_translations() {
    let (call, left) = create(&[
        ("table", json!(TABLE)),
        ("key", json!("Play")),
        ("context", json!("Menu")),
        ("source", json!("Play")),
        ("example", json!("The button that starts a round")),
        ("translations", json!({"es": "Jugar", "fr": "Jouer"})),
    ]);
    assert_eq!(call.target, "create");
    assert_eq!(call.op, PATCH);
    // The table is in the path, and the experience in the query.
    assert_eq!(call.params, params(&[("tableId", TABLE), ("gameId", "5")]));
    assert_eq!(
        json_of(&call),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "Menu", "source": "Play", "entryFormat": "Legacy"},
            "metadata": {"example": "The button that starts a round"},
            "translations": [
                {"locale": "es", "translationText": "Jugar"},
                {"locale": "fr", "translationText": "Jouer"}
            ]
        }]})
    );
    // The ID the new entry has is made of the project's values, escaped, before anything is sent.
    assert_eq!(
        call.new_id.as_deref(),
        Some(format!("{TABLE}/Play/Menu/Play").as_str())
    );
    assert_eq!(
        call.failed.as_deref(),
        Some("/failedEntriesAndTranslations")
    );
    assert_eq!(call.id_pointer, None);
    assert!(!call.costs_robux && !call.spends_money);
    assert!(left.is_empty());
    assert_eq!(
        call.properties,
        [
            "table",
            "key",
            "context",
            "source",
            "example",
            "translations"
        ]
    );
}

#[test]
fn a_create_leaves_out_what_the_project_does_not_set_and_the_id_has_an_empty_piece() {
    // No context, no example and no translations: the body names the entry and nothing else.
    let (call, _) = create(&[
        ("table", json!(TABLE)),
        ("key", json!("Play")),
        ("source", json!("Play")),
    ]);
    assert_eq!(
        json_of(&call),
        &json!({"entries": [{"identifier": {"key": "Play", "context": "", "source": "Play", "entryFormat": "Legacy"}}]})
    );
    assert_eq!(
        call.new_id.as_deref(),
        Some(format!("{TABLE}/Play//Play").as_str())
    );
    // An entry with only its source, as the game scrapes them: the key and the context are empty.
    let (call, _) = create(&[("table", json!(TABLE)), ("source", json!("Play"))]);
    assert_eq!(
        json_of(&call),
        &json!({"entries": [{"identifier": {"key": "", "context": "", "source": "Play", "entryFormat": "Legacy"}}]})
    );
    assert_eq!(
        call.new_id.as_deref(),
        Some(format!("{TABLE}///Play").as_str())
    );
}

#[test]
fn a_key_with_a_slash_or_a_percent_is_one_piece_of_the_id() {
    let (call, _) = create(&[
        ("table", json!(TABLE)),
        ("key", json!("menu/play")),
        ("context", json!("100%")),
        ("source", json!("a/b")),
    ]);
    // The body has the texts as they are; only the ID escapes them.
    assert_eq!(
        json_of(&call)["entries"][0]["identifier"],
        json!({"key": "menu/play", "context": "100%", "source": "a/b", "entryFormat": "Legacy"})
    );
    assert_eq!(
        call.new_id.as_deref(),
        Some(format!("{TABLE}/menu%2Fplay/100%25/a%2Fb").as_str())
    );
}

#[test]
fn a_translation_set_to_null_is_left_out_of_a_create_which_has_nothing_to_take_away() {
    let (call, _) = create(&[
        ("table", json!(TABLE)),
        ("key", json!("Play")),
        ("translations", json!({"es": "Jugar", "fr": null})),
    ]);
    assert_eq!(
        json_of(&call)["entries"][0]["translations"],
        json!([{"locale": "es", "translationText": "Jugar"}])
    );
    // All of them null: an empty list, not a missing one, and no deletion.
    let (call, _) = create(&[
        ("table", json!(TABLE)),
        ("key", json!("Play")),
        ("translations", json!({"fr": null})),
    ]);
    assert_eq!(json_of(&call)["entries"][0]["translations"], json!([]));
}

#[test]
fn an_update_names_the_entry_by_the_pieces_of_its_id_and_sends_what_changed() {
    let id = format!("{TABLE}/Play/Menu/Play");
    let calls = update(
        &id,
        &[
            ("example", json!("A new example")),
            ("translations", json!({"es": "Juega", "de": "Spielen"})),
        ],
    );
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "main");
    assert_eq!(call.op, PATCH);
    assert_eq!(call.params, params(&[("tableId", TABLE), ("gameId", "5")]));
    assert_eq!(
        json_of(call),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "Menu", "source": "Play", "entryFormat": "Legacy"},
            "metadata": {"example": "A new example"},
            "translations": [
                {"locale": "es", "translationText": "Juega"},
                {"locale": "de", "translationText": "Spielen"}
            ]
        }]})
    );
    assert_eq!(
        call.failed.as_deref(),
        Some("/failedEntriesAndTranslations")
    );
}

#[test]
fn an_update_of_one_translation_sends_that_translation_alone() {
    let calls = update(
        &format!("{TABLE}/Play/Menu/Play"),
        &[("translations", json!({"es": "Juega"}))],
    );
    assert_eq!(
        json_of(&calls[0]),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "Menu", "source": "Play", "entryFormat": "Legacy"},
            "translations": [{"locale": "es", "translationText": "Juega"}]
        }]})
    );
    // And of the example alone sends no translations, which Roblox then keeps.
    let calls = update(
        &format!("{TABLE}/Play/Menu/Play"),
        &[("example", json!("Only this"))],
    );
    assert_eq!(
        json_of(&calls[0]),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "Menu", "source": "Play", "entryFormat": "Legacy"},
            "metadata": {"example": "Only this"}
        }]})
    );
}

#[test]
fn an_update_takes_a_translation_away_with_the_deletion_flag_in_a_call_of_its_own() {
    let calls = update(
        &format!("{TABLE}/Play/Menu/Play"),
        &[("translations", json!({"fr": null, "es": "Juega"}))],
    );
    // The translation that is set goes in the call that carries the changes, and the one taken away in a call
    // after it.
    assert_eq!(calls.len(), 2);
    assert_eq!(
        json_of(&calls[0]),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "Menu", "source": "Play", "entryFormat": "Legacy"},
            "translations": [{"locale": "es", "translationText": "Juega"}]
        }]})
    );
    assert_eq!(
        json_of(&calls[1]),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "Menu", "source": "Play", "entryFormat": "Legacy"},
            "translations": [{"locale": "fr", "delete": true}]
        }]})
    );
    // Only a deletion: the call that carries the changes is not made for it.
    let calls = update(
        &format!("{TABLE}/Play/Menu/Play"),
        &[("translations", json!({"fr": null}))],
    );
    assert_eq!(calls.len(), 1);
    assert_eq!(
        json_of(&calls[0])["entries"][0]["translations"],
        json!([{"locale": "fr", "delete": true}])
    );
    // A create has nothing to take away, as before.
    let (call, _) = create(&[
        ("table", json!(TABLE)),
        ("key", json!("Play")),
        ("translations", json!({"fr": null, "es": "Juega"})),
    ]);
    assert_eq!(
        json_of(&call)["entries"][0]["translations"],
        json!([{"locale": "es", "translationText": "Juega"}])
    );
}

#[test]
fn an_update_takes_the_pieces_of_an_id_that_holds_slashes_apart_again() {
    let calls = update(
        &format!("{TABLE}/menu%2Fplay//100%25"),
        &[("example", json!("x"))],
    );
    assert_eq!(
        json_of(&calls[0])["entries"][0]["identifier"],
        json!({"key": "menu/play", "context": "", "source": "100%", "entryFormat": "Legacy"})
    );
    assert_eq!(
        calls[0].params,
        params(&[("tableId", TABLE), ("gameId", "5")])
    );
}

#[test]
fn a_removal_names_the_entry_and_flags_it_for_deletion() {
    let call = remove(&format!("{TABLE}/Play/Menu/Play"));
    assert_eq!(call.target, "remove");
    assert_eq!(call.op, PATCH);
    assert_eq!(call.params, params(&[("tableId", TABLE), ("gameId", "5")]));
    assert_eq!(
        json_of(&call),
        &json!({"entries": [{
            "identifier": {"key": "Play", "context": "Menu", "source": "Play", "entryFormat": "Legacy"},
            "delete": true
        }]})
    );
    assert_eq!(
        call.failed.as_deref(),
        Some("/failedEntriesAndTranslations")
    );
    assert!(call.properties.is_empty());
}

#[test]
fn a_removal_of_an_entry_with_empty_pieces_sends_them_empty() {
    let call = remove(&format!("{TABLE}///Play"));
    assert_eq!(
        json_of(&call)["entries"][0]["identifier"],
        json!({"key": "", "context": "", "source": "Play", "entryFormat": "Legacy"})
    );
}

#[test]
fn a_removal_of_an_id_that_is_not_made_of_pieces_is_not_sent() {
    // An ID bound by hand with too few pieces: no key, no context, no source to name.
    let definition = entries();
    let none = Vec::new();
    let error = plan_remove(&definition, &context(Some("lonely"), &none)).unwrap_err();
    assert!(error.contains("the ID `lonely` has 1 piece"), "{error}");
}

// ------------------------------------------------------------------ reading an entry

fn sampled() -> Value {
    let spec = Spec::embedded().unwrap();
    let mut item = response(&spec, LIST, "x")["data"][0].clone();
    item["table"] = json!(TABLE);
    item
}

fn read_all(item: Value) -> (Vec<(String, Observed)>, Warnings) {
    let mut sources = Sources::new();
    sources.insert("item", item);
    let mut warnings = Warnings::new();
    let observed = observe(
        &entries(),
        &sources,
        "localizationEntries.play",
        &mut warnings,
    );
    (observed, warnings)
}

fn value_of(observed: &[(String, Observed)], name: &str) -> Observed {
    observed
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, o)| o.clone())
        .unwrap_or_else(|| panic!("no property {name}"))
}

#[test]
fn an_entry_as_the_spec_describes_it_is_read_property_by_property() {
    let mut item = sampled();
    item["identifier"] =
        json!({"key": "Play", "context": "Menu", "source": "Play", "entryFormat": "Legacy"});
    item["metadata"] =
        json!({"example": "A button", "gameLocations": [{"path": "A.B"}], "entryFormat": "Legacy"});
    item["translations"] = json!([
        {"locale": "es", "translationText": "Jugar", "translator": {"id": 1, "agentType": "User"}, "updatedTime": "2026-12-01T00:00:00Z", "feedbackCount": 0}
    ]);
    let (observed, warnings) = read_all(item);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(value_of(&observed, "table"), Observed::Known(json!(TABLE)));
    assert_eq!(value_of(&observed, "key"), Observed::Known(json!("Play")));
    assert_eq!(
        value_of(&observed, "context"),
        Observed::Known(json!("Menu"))
    );
    assert_eq!(
        value_of(&observed, "source"),
        Observed::Known(json!("Play"))
    );
    assert_eq!(
        value_of(&observed, "example"),
        Observed::Known(json!("A button"))
    );
    assert_eq!(
        value_of(&observed, "translations"),
        Observed::Known(json!({"es": "Jugar"}))
    );
}

#[test]
fn an_entry_with_no_context_no_example_and_no_translations_reads_as_empty() {
    // Roblox leaves out what an entry has none of: each reads as its default, and is not unknown.
    let mut item = sampled();
    item["identifier"] = json!({"key": "Play", "source": "Play"});
    item["metadata"] = json!({});
    item.as_object_mut().unwrap().remove("translations");
    let (observed, warnings) = read_all(item);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(value_of(&observed, "context"), Observed::Known(json!("")));
    assert_eq!(value_of(&observed, "example"), Observed::Known(json!("")));
    assert_eq!(
        value_of(&observed, "translations"),
        Observed::Known(json!({}))
    );
    assert_eq!(value_of(&observed, "key"), Observed::Known(json!("Play")));
}

#[test]
fn the_entries_of_the_spec_sample_all_read_without_a_warning() {
    let (observed, warnings) = read_all(sampled());
    assert!(warnings.is_empty(), "{warnings:?}");
    for (name, value) in &observed {
        assert!(matches!(value, Observed::Known(_)), "{name}: {value:?}");
    }
}
