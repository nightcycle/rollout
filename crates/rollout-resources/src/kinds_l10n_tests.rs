//! Tests for the definitions of the languages an experience supports and its translated name and
//! description: the contract check, the shape, the list's filters over a realistic response, and
//! the bodies of the calls.

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const SUPPORTED: &str = "GET gameinternationalization/v1/supported-languages/games/{gameId}";
const SUPPORTED_WRITE: &str =
    "PATCH gameinternationalization/v1/supported-languages/games/{gameId}";
const AUTOMATIC_WRITE: &str = "PATCH gameinternationalization/v1/supported-languages/games/{gameId}/languages/{languageCode}/automatic-translation-status";
const IMAGE_WRITE: &str = "PATCH gameinternationalization/v1/supported-languages/games/{gameId}/languages/{languageCode}/image-translation-status";
const DISPLAY_WRITE: &str = "PATCH gameinternationalization/v1/supported-languages/games/{gameId}/languages/{languageCode}/universe-display-info-automatic-translation-settings";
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
fn they_are_built_in_language_first() {
    // The order matters: one apply adds a language before it writes a translation into it.
    let all = builtin().unwrap();
    let at = |kind: &str| all.iter().position(|d| d.kind == kind).unwrap();
    assert_eq!(at("translation"), at("language") + 1);
    assert_eq!(all[at("language")], language());
    assert_eq!(all[at("translation")], translation());
}

#[test]
fn the_language_kind_has_the_shape_the_file_says() {
    let d = language();
    assert_eq!(d.section.as_deref(), Some("languages"));
    assert_eq!(d.parent.as_deref(), Some("experience"));
    assert!(d.id_is_label());
    assert!(!d.singleton);
    // Each setting is its own call, and each takes the new value as the whole body.
    let updates: Vec<(&str, &str, BodyKind)> = d
        .update
        .iter()
        .map(|(name, target)| (name.as_str(), target.op.as_str(), target.body))
        .collect();
    assert_eq!(
        updates,
        [
            ("automaticTranslation", AUTOMATIC_WRITE, BodyKind::Json),
            ("imageTranslation", IMAGE_WRITE, BodyKind::Json),
            ("nameTranslation", DISPLAY_WRITE, BodyKind::Json),
        ]
    );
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
    // The name is read-only. The three settings are written by their own calls, never by `create`.
    let names: Vec<&str> = d.properties.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "name",
            "automaticTranslation",
            "imageTranslation",
            "nameTranslation",
            "automaticTranslationAllowed"
        ]
    );
    assert!(d.property("name").unwrap().read_only);
    for (property, target) in [
        ("automaticTranslation", "automaticTranslation"),
        ("imageTranslation", "imageTranslation"),
        ("nameTranslation", "nameTranslation"),
    ] {
        let property = d.property(property).unwrap();
        assert_eq!(property.kind, PropertyKind::Boolean);
        assert_eq!(
            property.write,
            [WriteRef {
                target: target.to_owned(),
                pointer: "/".to_owned()
            }]
        );
    }
    // Two lists, one row for each language, answer for every item, and are optional.
    for source in ["translation", "display"] {
        assert!(d.source_is_shared(source));
        assert!(d.source(source).unwrap().optional);
    }
    assert!(!d.source_is_shared("missing"));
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
    assert_eq!(names, ["name", "description"]);
    for (_, target) in &d.update {
        assert_eq!(target.failed.as_deref(), Some("/failedOperations"));
    }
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
    // The three settings have no source here, so they read as absent: nothing was asked.
    assert_eq!(
        observed[0],
        ("name".to_owned(), Observed::Known(json!("Spanish")))
    );
    assert_eq!(observed.len(), 5);
}

fn settings_sources(id: &str) -> Sources {
    let mut sources = Sources::new();
    sources.set_item_id(id);
    sources.insert(
        "translation",
        json!({"data": [
            {"languageCode": "es", "isAutomaticTranslationEnabled": true,
             "isImageTranslationEnabled": false},
            {"languageCode": "fr", "isAutomaticTranslationEnabled": false,
             "isImageTranslationEnabled": true},
        ]}),
    );
    sources.insert(
        "display",
        json!({"data": [
            {"languageCode": "es", "isUniverseDisplayInfoAutomaticTranslationEnabled": true},
            {"languageCode": "fr", "isUniverseDisplayInfoAutomaticTranslationEnabled": false},
        ]}),
    );
    sources
}

#[test]
fn each_language_reads_its_own_row_of_the_two_lists() {
    let mut warnings = Warnings::new();
    let read = |id: &str, warnings: &mut Warnings| -> Vec<(String, Observed)> {
        observe(&language(), &settings_sources(id), id, warnings)
            .into_iter()
            .skip(1)
            .take(3)
            .collect()
    };
    assert_eq!(
        read("es", &mut warnings),
        [
            (
                "automaticTranslation".to_owned(),
                Observed::Known(json!(true))
            ),
            ("imageTranslation".to_owned(), Observed::Known(json!(false))),
            ("nameTranslation".to_owned(), Observed::Known(json!(true))),
        ]
    );
    assert_eq!(
        read("fr", &mut warnings),
        [
            (
                "automaticTranslation".to_owned(),
                Observed::Known(json!(false))
            ),
            ("imageTranslation".to_owned(), Observed::Known(json!(true))),
            ("nameTranslation".to_owned(), Observed::Known(json!(false))),
        ]
    );
    assert!(warnings.is_empty());
}

#[test]
fn a_language_with_no_row_reads_each_setting_as_missing_with_a_warning() {
    let mut warnings = Warnings::new();
    let observed = observe(
        &language(),
        &settings_sources("de"),
        "languages.de",
        &mut warnings,
    );
    for (name, value) in &observed[1..4] {
        assert_eq!(value, &Observed::Unknown, "{name}");
    }
    // One warning for each setting, naming the field that is not there.
    assert_eq!(warnings.len(), 3);
    assert!(
        warnings
            .iter()
            .all(|w| w.found == "no such field" && w.pointer.contains("[languageCode=$id]"))
    );
}

#[test]
fn a_failed_list_leaves_its_settings_unknown_and_the_others_alone() {
    let mut sources = settings_sources("es");
    sources.insert_failure("translation", "HTTP 403: forbidden");
    let mut warnings = Warnings::new();
    let observed = observe(&language(), &sources, "languages.es", &mut warnings);
    assert_eq!(observed[1].1, Observed::Unknown);
    assert_eq!(observed[2].1, Observed::Unknown);
    assert_eq!(observed[3].1, Observed::Known(json!(true)));
    let property = language().property("automaticTranslation").unwrap().clone();
    assert_eq!(
        read_failure(&property, &sources).as_deref(),
        Some("HTTP 403: forbidden")
    );
}

#[test]
fn a_pointer_that_selects_by_id_cannot_be_read_before_the_item_has_one() {
    let mut sources = Sources::new();
    sources.insert("translation", json!({"data": []}));
    let property = language().property("automaticTranslation").unwrap().clone();
    let reason = read_failure(&property, &sources).unwrap();
    assert!(reason.contains("no ID yet"), "{reason}");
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

fn setting_call(property: &str, value: Value) -> WriteCall {
    let d = language();
    let language = source_language("en");
    let (calls, left) =
        plan_update(&d, &desired(&[(property, value)]), &context(&language)).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    calls.into_iter().next().unwrap()
}

#[test]
fn each_setting_is_one_call_whose_body_is_the_value_by_itself() {
    for (property, op) in [
        ("automaticTranslation", AUTOMATIC_WRITE),
        ("imageTranslation", IMAGE_WRITE),
        ("nameTranslation", DISPLAY_WRITE),
    ] {
        for value in [true, false] {
            let call = setting_call(property, json!(value));
            assert_eq!(call.op, op);
            assert_eq!(call.params.get("gameId"), Some(&json!("5")));
            assert_eq!(call.params.get("languageCode"), Some(&json!("es")));
            assert_eq!(call.params.len(), 2);
            assert_eq!(body(&call), &json!(value));
            assert_eq!(call.properties, [property]);
        }
    }
}

#[test]
fn several_settings_changed_together_are_three_calls_in_the_order_written() {
    let d = language();
    let language = source_language("en");
    let (calls, left) = plan_update(
        &d,
        &desired(&[
            ("nameTranslation", json!(true)),
            ("automaticTranslation", json!(false)),
            ("imageTranslation", json!(true)),
        ]),
        &context(&language),
    )
    .unwrap();
    assert!(left.is_empty());
    let targets: Vec<&str> = calls.iter().map(|c| c.target.as_str()).collect();
    assert_eq!(
        targets,
        [
            "automaticTranslation",
            "imageTranslation",
            "nameTranslation"
        ]
    );
}

#[test]
fn creating_a_language_leaves_the_settings_to_their_own_calls() {
    let d = language();
    let language = source_language("en");
    let (call, left) = plan_create(
        &d,
        &desired(&[("automaticTranslation", json!(true))]),
        &context(&language),
    )
    .unwrap();
    assert_eq!(left, ["automaticTranslation"]);
    assert_eq!(
        body(&call),
        &json!([{"languageCode": "es", "languageCodeType": "Language"}])
    );
}

/// The bodies of the calls an update makes, in order. Each carries exactly one element, since
/// Roblox refuses two for one language in a call.
fn updates(changed: &[(&str, Value)]) -> Vec<Value> {
    let d = translation();
    let language = source_language("en");
    let (calls, left) = plan_update(&d, &desired(changed), &context(&language)).unwrap();
    assert!(left.is_empty());
    for call in &calls {
        assert_eq!(call.op, NAMES_WRITE);
        assert_eq!(call.failed.as_deref(), Some("/failedOperations"));
        assert_eq!(body(call)["data"].as_array().map(Vec::len), Some(1));
    }
    calls.iter().map(|c| body(c).clone()).collect()
}

fn update(changed: &[(&str, Value)]) -> Value {
    let mut found = updates(changed);
    assert_eq!(found.len(), 1);
    found.remove(0)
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
fn both_changed_are_two_calls_name_first() {
    assert_eq!(
        updates(&[("description", json!("Un juego")), ("name", json!("Juego"))]),
        [
            json!({"data": [name("Juego")]}),
            json!({"data": [description("Un juego")]})
        ]
    );
}

#[test]
fn creating_a_translation_carries_the_name_and_leaves_the_description_to_an_update() {
    let d = translation();
    let language = source_language("en");
    let (call, left) = plan_create(
        &d,
        &desired(&[("description", json!("Un juego"))]),
        &context(&language),
    )
    .unwrap();
    // A description alone leaves the create with nothing to carry.
    assert_eq!(left, ["description"]);
    assert_eq!(call.op, NAMES_WRITE);
    assert_eq!(call.failed.as_deref(), Some("/failedOperations"));
    assert!(create_carries_nothing(
        &d,
        &desired(&[("description", json!("Un juego"))])
    ));
    assert!(create_carries_nothing(&d, &desired(&[])));
    let (both, left) = plan_create(
        &d,
        &desired(&[("name", json!("Juego")), ("description", json!("Un juego"))]),
        &context(&language),
    )
    .unwrap();
    assert_eq!(left, ["description"]);
    assert_eq!(body(&both), &json!({"data": [name("Juego")]}));
    assert!(!create_carries_nothing(
        &d,
        &desired(&[("name", json!("Juego")), ("description", json!("Un juego"))])
    ));
}

#[test]
fn a_create_carried_by_fixed_entries_alone_is_always_made() {
    // A language has no property written into its create: its element is `fixed` alone.
    assert!(!create_carries_nothing(&language(), &desired(&[])));
    assert!(!create_carries_nothing(
        &language(),
        &desired(&[("automaticTranslation", json!(true))])
    ));
}

#[test]
fn removing_a_translation_blanks_both_values_in_two_calls() {
    let d = translation();
    let RemoveDef::Set(values) = &d.remove else {
        panic!("removal sets values");
    };
    let language = source_language("en");
    let (calls, left) = plan_update(&d, values, &context(&language)).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 2);
    assert_eq!(body(&calls[0]), &json!({"data": [name("")]}));
    assert_eq!(body(&calls[1]), &json!({"data": [description("")]}));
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
