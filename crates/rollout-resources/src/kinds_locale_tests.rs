//! Tests for the definition of the locales an experience supports: the contract check, the shape,
//! the list's filter over a realistic response, and the bodies of the calls.
//!
//! Roblox lists languages and locales together and tells them apart by type. `language.yml` holds
//! the entries of type Language and `locale.yml` the entries of type Locale, over the same list and
//! the same call, so these tests also check that the two kinds never claim one entry.

use std::collections::BTreeSet;

use rollout_lenient::Warnings;
use rollout_spec::Spec;
use serde_json::{Value, json};

use super::*;

const SUPPORTED: &str = "GET gameinternationalization/v1/supported-languages/games/{gameId}";
const SUPPORTED_WRITE: &str =
    "PATCH gameinternationalization/v1/supported-languages/games/{gameId}";

fn locale() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/locale.yml")).unwrap()
}

fn language() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/language.yml")).unwrap()
}

fn source_language(code: &str) -> ContextValues {
    vec![("language".to_owned(), Ok(code.to_owned()))]
}

fn context(id: &str) -> ParamContext<'_> {
    ParamContext {
        id: Some(id),
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

fn body(call: &WriteCall) -> &Value {
    match &call.body {
        WriteBody::Json(value) => value,
        other => panic!("expected a json body, got {other:?}"),
    }
}

/// One row of the list, with the three fields the spec gives it.
fn row(code: &str, kind: &str, name: &str) -> Value {
    json!({"languageCode": code, "languageCodeType": kind, "name": name})
}

/// What Roblox answers for an experience in English that is offered in Spanish, with two locales,
/// and one locale whose code is the source language's.
fn supported() -> Value {
    json!({"data": [
        row("en", "Language", "English"),
        row("es", "Language", "Spanish"),
        row("es_mx", "Locale", "Spanish (Mexico)"),
        row("fr_ca", "Locale", "French (Canada)"),
        row("en", "Locale", "English"),
    ]})
}

#[test]
fn it_matches_the_pinned_spec() {
    assert_eq!(validate(&locale(), &Spec::embedded().unwrap()), []);
}

#[test]
fn it_is_built_in_after_every_older_kind() {
    let all = builtin().unwrap();
    let at = |kind: &str| all.iter().position(|d| d.kind == kind).unwrap();
    assert_eq!(at("locale"), at("icon") + 1);
    assert_eq!(all[at("locale")], locale());
    assert_eq!(builtin_definition("locale").unwrap().unwrap(), locale());
}

#[test]
fn it_has_the_shape_the_file_says() {
    let d = locale();
    assert_eq!(d.kind, "locale");
    assert_eq!(d.section.as_deref(), Some("locales"));
    assert_eq!(d.parent.as_deref(), Some("experience"));
    assert!(d.id_is_label());
    assert!(!d.singleton);
    assert_eq!(d.example_label.as_deref(), Some("es_mx"));
    // An item named by the project needs no label rule, and this one reads only the list.
    assert!(d.label.is_none());
    assert!(d.read.is_empty());
    assert!(reads_item(&d, None));
    assert!(sources_needed(&d, None).is_empty());
    assert!(d.order.is_none());
    // Nothing about the source language is read: no entry is left out as the source language.
    assert!(d.context.is_empty());
    assert!(context_sources(&d).is_empty());
    assert!(!listing_uses_context(&d));
    assert!(!writing_uses_context(&d, &[], true, true));

    let list = d.list.as_ref().unwrap();
    assert_eq!(list.op, SUPPORTED);
    assert_eq!(list.items, "/data");
    assert_eq!(list.id, "/languageCode");
    assert!(list.page.is_none());
    assert!(!list.anonymous);
    assert_eq!(
        list.filters,
        [("/languageCodeType".to_owned(), json!("Locale"))]
    );
    assert!(list.except.is_empty());
    let params = resolve_params(&list.params, &context("es_mx")).unwrap();
    assert_eq!(params, json!({"gameId": "5"}).as_object().unwrap().clone());

    // It is added and taken away by the call that changes the list, and has no update of its own.
    let create = d.create.as_ref().unwrap();
    assert_eq!(create.op, SUPPORTED_WRITE);
    assert_eq!(create.body, BodyKind::Json);
    assert!(create.id.is_none());
    assert!(!create.costs_robux);
    assert!(create.wait.is_none());
    assert!(d.update.is_empty());
    let RemoveDef::Call(remove) = &d.remove else {
        panic!("removal is a call, found {:?}", d.remove);
    };
    assert_eq!(remove.op, SUPPORTED_WRITE);
    assert_eq!(remove.body, BodyKind::Json);
    assert!(!remove.costs_robux);
}

#[test]
fn it_has_one_read_only_property_and_every_other_property_would_have_a_write() {
    let d = locale();
    let names: Vec<&str> = d.properties.iter().map(|(n, _)| n.as_str()).collect();
    // The three automatic-translation switches of `language` are not defined for a locale: their
    // calls name a language by code alone, and a selection by code cannot tell a row of their list
    // that is a language's from one that is a locale's.
    assert_eq!(names, ["name"]);
    for (name, property) in &d.properties {
        assert!(
            property.read_only || !property.write.is_empty(),
            "{name} is neither read-only nor written"
        );
        assert_eq!(property.verified, Verified::Documented, "{name}");
        assert!(property.doubt.is_none(), "{name}");
        assert!(!property.omitted_when_unset, "{name}");
    }
    let name = d.property("name").unwrap();
    assert_eq!(name.kind, PropertyKind::String);
    assert!(name.read_only);
    assert!(name.write.is_empty());
    assert_eq!(
        name.read,
        [ReadRef {
            source: "item".to_owned(),
            pointer: "/name".to_owned()
        }]
    );
}

#[test]
fn the_fields_it_names_are_the_ones_the_spec_gives_a_row_and_its_changes() {
    let spec = Spec::embedded().unwrap();
    let list = spec.operation(SUPPORTED).unwrap();
    let mut rows = BTreeSet::new();
    for transport in &list.transports {
        for (pointer, kind) in rollout_spec::response_fields(&spec, transport) {
            if let Some(field) = pointer.strip_prefix("/data/[]/") {
                // The type of a row is an enum of two values, and the rest are text.
                let expected = if field == "languageCodeType" {
                    "enum(Language|Locale)"
                } else {
                    "string"
                };
                assert_eq!(kind, expected, "{pointer}");
                rows.insert(field.to_owned());
            }
        }
    }
    assert_eq!(
        rows.iter().map(String::as_str).collect::<Vec<_>>(),
        ["languageCode", "languageCodeType", "name"]
    );
    // The fixture of these tests has exactly those fields.
    for item in supported()["data"].as_array().unwrap() {
        let fields: BTreeSet<String> = item.as_object().unwrap().keys().cloned().collect();
        assert_eq!(fields, rows);
    }

    // The type is an enum with two values, and the change takes the same two and a delete flag.
    let operation = |id: &str| spec.pointer(&spec.operation(id).unwrap().transports[0].pointer);
    let response = spec.resolve(
        &operation(SUPPORTED).unwrap()["responses"]["200"]["content"]["application/json"]["schema"],
    );
    let item = spec.resolve(&response["properties"]["data"]["items"]);
    assert_eq!(
        item["properties"]["languageCodeType"]["enum"],
        json!(["Language", "Locale"])
    );
    let request = spec
        .resolve(&operation(SUPPORTED_WRITE).unwrap()["requestBody"]["content"]["application/json"]["schema"]);
    assert_eq!(request["type"], "array");
    let change = spec.resolve(&request["items"]);
    assert_eq!(
        change["properties"]["languageCodeType"]["enum"],
        json!(["Language", "Locale"])
    );
    assert_eq!(change["properties"]["languageCode"]["type"], "string");
    assert_eq!(change["properties"]["delete"]["type"], "boolean");
    // The pinned schema requires none of the three.
    assert!(change.get("required").is_none());
}

fn kept(
    d: &Definition,
    response: &Value,
    context: &[(String, Result<String, String>)],
) -> Vec<(String, String)> {
    let list = d.list.as_ref().unwrap();
    response["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| list_item_matches(list, item, context).unwrap())
        .map(|item| {
            (
                item["languageCode"].as_str().unwrap().to_owned(),
                item["languageCodeType"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[test]
fn the_list_keeps_the_locales_and_leaves_the_languages() {
    let found = kept(&locale(), &supported(), &[]);
    assert_eq!(
        found,
        [
            ("es_mx".to_owned(), "Locale".to_owned()),
            ("fr_ca".to_owned(), "Locale".to_owned()),
            ("en".to_owned(), "Locale".to_owned()),
        ]
    );
}

#[test]
fn no_entry_is_left_out_as_the_source_language() {
    // The list of languages leaves out its source language; this list needs no source language,
    // so a locale that has the same code is an ordinary locale.
    for source in ["en", "fr"] {
        let found = kept(&locale(), &supported(), &source_language(source));
        assert_eq!(found.len(), 3, "{source}");
    }
    assert!(
        kept(&locale(), &supported(), &source_language("en"))
            .iter()
            .any(|(code, _)| code == "en")
    );
}

#[test]
fn a_row_of_another_type_or_with_no_usable_type_is_not_a_locale() {
    let d = locale();
    let list = d.list.as_ref().unwrap();
    for kind in [
        json!("Language"),
        json!("locale"),
        json!("LOCALE"),
        json!("Locales"),
        json!(1),
        json!(true),
        Value::Null,
    ] {
        let item = json!({"languageCode": "es_mx", "languageCodeType": kind, "name": "x"});
        assert!(!list_item_matches(list, &item, &[]).unwrap(), "{kind}");
    }
    let no_type = json!({"languageCode": "es_mx", "name": "x"});
    assert!(!list_item_matches(list, &no_type, &[]).unwrap());
}

#[test]
fn language_and_locale_never_claim_the_same_entry() {
    let languages = language();
    let locales = locale();
    let context = source_language("en");
    let mut response = supported();
    // The same code in both types, and a type no kind knows.
    let extra = [
        row("es", "Locale", "Spanish"),
        row("es_mx", "Language", "Spanish (Mexico)"),
        row("xx", "Dialect", "Other"),
    ];
    response["data"].as_array_mut().unwrap().extend(extra);
    let rows = response["data"].as_array().unwrap();
    let language_list = languages.list.as_ref().unwrap();
    let locale_list = locales.list.as_ref().unwrap();
    for item in rows {
        let language_claims = list_item_matches(language_list, item, &context).unwrap();
        let locale_claims = list_item_matches(locale_list, item, &[]).unwrap();
        assert!(!(language_claims && locale_claims), "{item}");
        if item["languageCodeType"] == "Dialect" {
            assert!(!language_claims && !locale_claims);
        }
    }
    // The same code is two items, one of each kind, and both kinds can be listed whole.
    let es_language = json!(row("es", "Language", "Spanish"));
    let es_locale = json!(row("es", "Locale", "Spanish"));
    assert!(list_item_matches(language_list, &es_language, &context).unwrap());
    assert!(!list_item_matches(locale_list, &es_language, &[]).unwrap());
    assert!(list_item_matches(locale_list, &es_locale, &[]).unwrap());
    assert!(!list_item_matches(language_list, &es_locale, &context).unwrap());
}

#[test]
fn the_name_is_observed_from_the_list_item() {
    let item = row("es_mx", "Locale", "Spanish (Mexico)");
    let mut sources = Sources::new();
    sources.insert("item", item);
    let mut warnings = Warnings::new();
    let observed = observe(&locale(), &sources, "locales.es_mx", &mut warnings);
    assert_eq!(
        observed,
        [(
            "name".to_owned(),
            Observed::Known(json!("Spanish (Mexico)"))
        )]
    );
    assert!(warnings.is_empty());
}

#[test]
fn a_row_with_no_name_reads_as_unknown_with_a_warning() {
    let mut sources = Sources::new();
    sources.insert(
        "item",
        json!({"languageCode": "es_mx", "languageCodeType": "Locale"}),
    );
    let mut warnings = Warnings::new();
    let observed = observe(&locale(), &sources, "locales.es_mx", &mut warnings);
    assert_eq!(observed, [("name".to_owned(), Observed::Unknown)]);
    assert_eq!(warnings.len(), 1);
}

#[test]
fn creating_a_locale_sends_a_one_element_list_with_its_type_fixed() {
    let d = locale();
    let (call, left) = plan_create(&d, &[], &context("es_mx")).unwrap();
    assert!(left.is_empty());
    assert_eq!(call.target, "create");
    assert_eq!(call.op, SUPPORTED_WRITE);
    assert_eq!(
        call.params,
        json!({"gameId": "5"}).as_object().unwrap().clone()
    );
    assert_eq!(
        body(&call),
        &json!([{"languageCode": "es_mx", "languageCodeType": "Locale"}])
    );
    assert!(call.properties.is_empty());
    assert!(call.id_pointer.is_none());
    assert!(!call.costs_robux);
    // Nothing is a property of a create here, so nothing is left over, and the call is made.
    assert!(!create_carries_nothing(&d, &[]));
    let spec = Spec::embedded().unwrap();
    assert!(missing_required(&call, &spec).is_empty());
}

#[test]
fn creating_a_locale_carries_no_property_because_the_one_it_has_is_read_only() {
    let (call, left) = plan_create(
        &locale(),
        &desired(&[("name", json!("Spanish (Mexico)"))]),
        &context("es_mx"),
    )
    .unwrap();
    assert_eq!(left, ["name"]);
    assert_eq!(
        body(&call),
        &json!([{"languageCode": "es_mx", "languageCodeType": "Locale"}])
    );
}

#[test]
fn the_code_is_sent_as_text_exactly_as_it_is_the_label() {
    for code in ["es_mx", "es-MX", "fil_ph", "zh_cjv", "es"] {
        let (call, _) = plan_create(&locale(), &[], &context(code)).unwrap();
        assert_eq!(
            body(&call),
            &json!([{"languageCode": code, "languageCodeType": "Locale"}]),
            "{code}"
        );
        assert!(body(&call)[0]["languageCode"].is_string());
    }
}

#[test]
fn removing_a_locale_marks_the_element_deleted() {
    let call = plan_remove(&locale(), &context("es_mx")).unwrap().unwrap();
    assert_eq!(call.target, "remove");
    assert_eq!(call.op, SUPPORTED_WRITE);
    assert_eq!(
        call.params,
        json!({"gameId": "5"}).as_object().unwrap().clone()
    );
    assert_eq!(
        body(&call),
        &json!([{"languageCode": "es_mx", "languageCodeType": "Locale", "delete": true}])
    );
    assert!(!call.costs_robux);
    let spec = Spec::embedded().unwrap();
    assert!(missing_required(&call, &spec).is_empty());
}

#[test]
fn there_is_no_update_so_a_changed_name_is_left_with_a_reason() {
    let (calls, left) = plan_update(
        &locale(),
        &desired(&[("name", json!("Renamed"))]),
        &context("es_mx"),
    )
    .unwrap();
    assert!(calls.is_empty());
    assert_eq!(left, ["name"]);
}

#[test]
fn the_contract_flags_a_wrong_pointer_in_the_filter() {
    // A control: the filter's pointer is checked against the list's response schema.
    let spec = Spec::embedded().unwrap();
    let mut wrong = locale();
    wrong.list.as_mut().unwrap().filters = vec![("/languageType".to_owned(), json!("Locale"))];
    let problems = validate(&wrong, &spec);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].location.starts_with("list"), "{problems:?}");
}
