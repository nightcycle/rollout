//! Tests for the definitions of the languages an experience supports and its translated name and
//! description: the contract check, the shape, the list's filters over a realistic response, and
//! the bodies of the calls.

use rollout_lenient::Warnings;
use rollout_spec::Spec;
use serde_json::{Value, json};

use super::*;

const SUPPORTED: &str = "GET gameinternationalization/v1/supported-languages/games/{gameId}";
const SUPPORTED_WRITE: &str =
    "PATCH gameinternationalization/v1/supported-languages/games/{gameId}";
const NAMES: &str = "GET gameinternationalization/v1/name-description/games/{gameId}";
const NAMES_WRITE: &str = "PATCH gameinternationalization/v1/name-description/games/{gameId}";

fn language() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/language.yml")).unwrap()
}

fn translation() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/translation.yml")).unwrap()
}

fn source_language(code: &str) -> ContextValues {
    vec![("language".to_owned(), Ok(code.to_owned()))]
}

fn context(language: &ContextValues) -> ParamContext<'_> {
    ParamContext {
        id: Some("es"),
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: language,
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

#[test]
fn both_match_the_pinned_spec() {
    let spec = Spec::embedded().unwrap();
    assert_eq!(validate(&language(), &spec), []);
    assert_eq!(validate(&translation(), &spec), []);
}

#[test]
fn they_are_built_in_after_the_kinds_that_were_there_language_first() {
    let all = builtin().unwrap();
    let kinds: Vec<&str> = all.iter().map(|d| d.kind.as_str()).collect();
    assert_eq!(&kinds[kinds.len() - 2..], ["language", "translation"]);
    assert_eq!(all[all.len() - 2], language());
    assert_eq!(all[all.len() - 1], translation());
}

#[test]
fn the_language_kind_has_the_shape_the_file_says() {
    let d = language();
    assert_eq!(d.section.as_deref(), Some("languages"));
    assert_eq!(d.parent.as_deref(), Some("experience"));
    assert!(d.id_is_label());
    assert!(!d.singleton);
    assert!(d.update.is_empty());
    let list = d.list.as_ref().unwrap();
    assert_eq!(list.op, SUPPORTED);
    assert_eq!(list.items, "/data");
    assert_eq!(list.id, "/languageCode");
    assert_eq!(
        list.filters,
        [("/languageCodeType".to_owned(), json!("Language"))]
    );
    assert_eq!(
        list.except,
        [("/languageCode".to_owned(), json!("$context.language"))]
    );
    assert_eq!(d.context.len(), 1);
    assert!(listing_uses_context(&d));
    // Its only property is read-only, so a language is created and removed and never updated.
    let names: Vec<&str> = d.properties.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["name"]);
    assert!(d.property("name").unwrap().read_only);
    let RemoveDef::Call(remove) = &d.remove else {
        panic!("removal is a call, found {:?}", d.remove);
    };
    assert_eq!(remove.op, SUPPORTED_WRITE);
    assert_eq!(d.create.as_ref().unwrap().op, SUPPORTED_WRITE);
}

#[test]
fn the_translation_kind_has_the_shape_the_file_says() {
    let d = translation();
    assert_eq!(d.section.as_deref(), Some("translations"));
    assert!(d.id_is_label());
    let list = d.list.as_ref().unwrap();
    assert_eq!(list.op, NAMES);
    assert!(list.filters.is_empty());
    assert_eq!(
        list.except,
        [("/languageCode".to_owned(), json!("$context.language"))]
    );
    assert_eq!(d.create.as_ref().unwrap().op, NAMES_WRITE);
    assert_eq!(
        d.create.as_ref().unwrap().failed.as_deref(),
        Some("/failedOperations")
    );
    let names: Vec<&str> = d.update.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["main"]);
    assert_eq!(d.update[0].1.failed.as_deref(), Some("/failedOperations"));
    assert_eq!(
        d.remove,
        RemoveDef::Set(vec![
            ("name".to_owned(), json!("")),
            ("description".to_owned(), json!("")),
        ])
    );
    for name in ["name", "description"] {
        let property = d.property(name).unwrap();
        assert_eq!(property.default, Some(json!("")));
        assert!(!property.read_only);
    }
}

// ----------------------------------------------------------------- the lists

fn supported() -> Value {
    json!({"data": [
        {"languageCode": "en", "languageCodeType": "Language", "name": "English"},
        {"languageCode": "es", "languageCodeType": "Language", "name": "Spanish"},
        {"languageCode": "es-MX", "languageCodeType": "Locale", "name": "Spanish (Mexico)"},
        {"languageCode": "fr", "languageCodeType": "Language", "name": "French"},
    ]})
}

fn codes(list: &ListDef, response: &Value, context: &ContextValues) -> Vec<String> {
    response["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| list_item_matches(list, item, context).unwrap())
        .map(|item| item["languageCode"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn the_language_list_drops_the_source_language_and_the_locales() {
    let d = language();
    let list = d.list.as_ref().unwrap();
    assert_eq!(
        codes(list, &supported(), &source_language("en")),
        ["es", "fr"]
    );
    // With another source language, English is an ordinary supported one.
    assert_eq!(
        codes(list, &supported(), &source_language("fr")),
        ["en", "es"]
    );
}

#[test]
fn the_translation_list_drops_only_the_source_language() {
    let d = translation();
    let list = d.list.as_ref().unwrap();
    let rows = json!({"data": [
        {"languageCode": "en", "name": "Game", "description": "A game"},
        {"languageCode": "es", "name": "Juego", "description": "Un juego"},
    ]});
    assert_eq!(codes(list, &rows, &source_language("en")), ["es"]);
}

#[test]
fn the_names_are_read_from_the_item() {
    let item = json!({"languageCode": "es", "name": "Juego", "description": "Un juego"});
    let mut sources = Sources::new();
    sources.insert("item", item);
    let mut warnings = Warnings::new();
    let observed = observe(&translation(), &sources, "translations.es", &mut warnings);
    assert_eq!(
        observed,
        [
            ("name".to_owned(), Observed::Known(json!("Juego"))),
            ("description".to_owned(), Observed::Known(json!("Un juego"))),
        ]
    );
    assert!(warnings.is_empty());
}

#[test]
fn the_language_name_is_read_from_the_item() {
    let item = json!({"languageCode": "es", "languageCodeType": "Language", "name": "Spanish"});
    let mut sources = Sources::new();
    sources.insert("item", item);
    let mut warnings = Warnings::new();
    let observed = observe(&language(), &sources, "languages.es", &mut warnings);
    assert_eq!(
        observed,
        [("name".to_owned(), Observed::Known(json!("Spanish")))]
    );
}

#[test]
fn the_source_language_is_a_context_value() {
    let d = language();
    assert_eq!(context_sources(&d), ["language"]);
    let mut sources = Sources::new();
    sources.insert("language", json!({"languageCode": "en"}));
    let mut warnings = Warnings::new();
    assert_eq!(
        resolve_context(&d, &sources, &mut warnings),
        source_language("en")
    );
}

// ----------------------------------------------------------------- the calls

#[test]
fn creating_a_language_sends_a_one_element_list() {
    let d = language();
    let language = source_language("en");
    let (call, left) = plan_create(&d, &[], &context(&language)).unwrap();
    assert!(left.is_empty());
    assert_eq!(call.op, SUPPORTED_WRITE);
    assert_eq!(call.params.get("gameId"), Some(&json!("5")));
    assert_eq!(
        body(&call),
        &json!([{"languageCode": "es", "languageCodeType": "Language"}])
    );
}

#[test]
fn removing_a_language_marks_the_element_deleted() {
    let d = language();
    let language = source_language("en");
    let call = plan_remove(&d, &context(&language)).unwrap().unwrap();
    assert_eq!(call.op, SUPPORTED_WRITE);
    assert_eq!(
        body(&call),
        &json!([{"languageCode": "es", "languageCodeType": "Language", "delete": true}])
    );
}

fn update(changed: &[(&str, Value)]) -> Value {
    let d = translation();
    let language = source_language("en");
    let (calls, left) = plan_update(&d, &desired(changed), &context(&language)).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].op, NAMES_WRITE);
    assert_eq!(calls[0].failed.as_deref(), Some("/failedOperations"));
    body(&calls[0]).clone()
}

fn name(text: &str) -> Value {
    json!({"languageCode": "es", "updateType": "Name", "name": text})
}

fn description(text: &str) -> Value {
    json!({"languageCode": "es", "updateType": "Description", "description": text})
}

#[test]
fn a_changed_description_alone_sends_the_description_element_alone() {
    assert_eq!(
        update(&[("description", json!("Un juego"))]),
        json!({"data": [description("Un juego")]})
    );
}

#[test]
fn a_changed_name_alone_sends_the_name_element_alone() {
    assert_eq!(
        update(&[("name", json!("Juego"))]),
        json!({"data": [name("Juego")]})
    );
}

#[test]
fn both_changed_send_two_elements_name_first() {
    assert_eq!(
        update(&[("description", json!("Un juego")), ("name", json!("Juego"))]),
        json!({"data": [name("Juego"), description("Un juego")]})
    );
}

#[test]
fn creating_a_translation_is_the_same_call() {
    let d = translation();
    let language = source_language("en");
    let (call, left) = plan_create(
        &d,
        &desired(&[("description", json!("Un juego"))]),
        &context(&language),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(call.op, NAMES_WRITE);
    assert_eq!(call.failed.as_deref(), Some("/failedOperations"));
    assert_eq!(body(&call), &json!({"data": [description("Un juego")]}));
    let (both, _) = plan_create(
        &d,
        &desired(&[("name", json!("Juego")), ("description", json!("Un juego"))]),
        &context(&language),
    )
    .unwrap();
    assert_eq!(
        body(&both),
        &json!({"data": [name("Juego"), description("Un juego")]})
    );
}

#[test]
fn removing_a_translation_blanks_both_values() {
    let d = translation();
    let RemoveDef::Set(values) = &d.remove else {
        panic!("removal sets values");
    };
    let language = source_language("en");
    let (calls, left) = plan_update(&d, values, &context(&language)).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(
        body(&calls[0]),
        &json!({"data": [name(""), description("")]})
    );
}

#[test]
fn a_failure_reported_in_the_response_is_found_at_failed_operations() {
    let failed = json!({"failedOperations": [{"languageCode": "es", "updateType": "Name"}]});
    assert!(reported_failure(&failed, "/failedOperations").is_some());
    assert_eq!(
        reported_failure(&json!({"failedOperations": []}), "/failedOperations"),
        None
    );
    assert_eq!(reported_failure(&json!({}), "/failedOperations"), None);
}
