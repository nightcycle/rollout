//! Tests for the fields rollout reports from reads it already makes: the moderation state of an
//! icon, in the icons for other languages and for the experience's own, and the name of the
//! experience's source language.
//!
//! All of them are read only: a plan and a check report them, and import leaves them out of
//! `rollout.yml`. Nothing here has been run against Roblox, so none is checked, and none says
//! Roblox leaves it out while it is unset.

use std::collections::BTreeSet;

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const ICONS: &str = "GET gameinternationalization/v1/game-icon/games/{gameId}";
const LANGUAGE: &str = "GET gameinternationalization/v1/source-language/games/{gameId}";

/// The five values of the spec's icon state, as the names and the wires the definitions give.
const STATES: [(&str, &str); 5] = [
    ("approved", "Approved"),
    ("pendingReview", "PendingReview"),
    ("unavailable", "UnAvailable"),
    ("rejected", "Rejected"),
    ("error", "Error"),
];

fn icon() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/icon.yml")).unwrap()
}

fn experience() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/experience.yml")).unwrap()
}

fn names(d: &Definition) -> Vec<&str> {
    d.properties.iter().map(|(n, _)| n.as_str()).collect()
}

/// One row of the icon list, with every field the spec gives it.
fn row(language: &str, image_id: &str, state: &str) -> Value {
    json!({
        "languageCode": language,
        "imageId": image_id,
        "imageUrl": format!("https://t0.rbxcdn.com/{language}"),
        "state": state
    })
}

fn state_values(d: &Definition, name: &str) -> Vec<(String, String)> {
    let PropertyKind::Enum { values } = &d.property(name).unwrap().kind else {
        panic!("{name} is not an enum");
    };
    values
        .iter()
        .map(|v| {
            assert!(!v.read_only, "{}", v.name);
            assert!(v.number.is_none());
            (v.name.clone(), v.wire.clone())
        })
        .collect()
}

#[test]
fn both_still_match_the_pinned_spec() {
    let spec = Spec::embedded().unwrap();
    assert_eq!(validate(&icon(), &spec), []);
    assert_eq!(validate(&experience(), &spec), []);
}

#[test]
fn the_spec_lists_exactly_the_five_states_and_the_source_language_labels() {
    let spec = Spec::embedded().unwrap();
    let operation = |id: &str| spec.pointer(&spec.operation(id).unwrap().transports[0].pointer);
    let list = operation(ICONS).unwrap();
    let response = spec.resolve(&list["responses"]["200"]["content"]["application/json"]["schema"]);
    let item = spec.resolve(&response["properties"]["data"]["items"]);
    let spec_states: Vec<&str> = item["properties"]["state"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let defined: Vec<&str> = STATES.iter().map(|(_, wire)| *wire).collect();
    assert_eq!(spec_states, defined);
    assert_eq!(
        item["properties"]["state"]["description"],
        "Enum for image status."
    );
    // The rows have these four fields, and this fixture has all of them.
    let fields: BTreeSet<&str> = item["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let fixture = row("es", "1", "Approved");
    let fixture: BTreeSet<&str> = fixture
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(fields, fixture);

    // The source language read answers with a language: its code, its name and its name in that
    // language.
    let language = operation(LANGUAGE).unwrap();
    let response =
        spec.resolve(&language["responses"]["200"]["content"]["application/json"]["schema"]);
    let fields: BTreeSet<&str> = response["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        BTreeSet::from(["languageCode", "name", "nativeName"])
    );
    for field in ["languageCode", "name", "nativeName"] {
        assert_eq!(response["properties"][field]["type"], "string");
    }
}

#[test]
fn an_icons_moderation_is_a_read_only_enum_read_from_the_list_item() {
    let d = icon();
    assert_eq!(names(&d), ["image", "moderation"]);
    let property = d.property("moderation").unwrap();
    assert!(property.read_only);
    assert!(property.write.is_empty());
    assert!(property.write_when.is_empty());
    assert_eq!(
        property.read,
        [ReadRef {
            source: "item".to_owned(),
            pointer: "/state".to_owned()
        }]
    );
    assert_eq!(property.verified, Verified::Documented);
    assert!(!property.omitted_when_unset);
    assert!(property.omitted_at.is_none());
    assert!(property.default.is_none());
    assert!(property.doubt.is_none());
    let want: Vec<(String, String)> = STATES
        .iter()
        .map(|(n, w)| ((*n).to_owned(), (*w).to_owned()))
        .collect();
    assert_eq!(state_values(&d, "moderation"), want);
}

#[test]
fn the_experiences_icon_moderation_has_the_same_values_and_reads_the_source_languages_row() {
    let d = experience();
    let property = d.property("iconModeration").unwrap();
    assert!(property.read_only);
    assert!(property.write.is_empty());
    assert_eq!(
        property.read,
        [ReadRef {
            source: "icons".to_owned(),
            pointer: "/data/[languageCode=$context.language]/state".to_owned()
        }]
    );
    assert_eq!(property.verified, Verified::Documented);
    assert!(!property.omitted_when_unset);
    assert!(property.omitted_at.is_none());
    let want: Vec<(String, String)> = STATES
        .iter()
        .map(|(n, w)| ((*n).to_owned(), (*w).to_owned()))
        .collect();
    assert_eq!(state_values(&d, "iconModeration"), want);
    // The same values as the other languages' icons.
    assert_eq!(
        state_values(&d, "iconModeration"),
        state_values(&icon(), "moderation")
    );
}

#[test]
fn the_source_languages_name_and_native_name_are_read_only_text() {
    let d = experience();
    for (name, pointer) in [
        ("sourceLanguageName", "/name"),
        ("sourceLanguageNativeName", "/nativeName"),
    ] {
        let property = d.property(name).unwrap();
        assert_eq!(property.kind, PropertyKind::String, "{name}");
        assert!(property.read_only, "{name}");
        assert!(property.write.is_empty(), "{name}");
        assert_eq!(
            property.read,
            [ReadRef {
                source: "language".to_owned(),
                pointer: pointer.to_owned()
            }],
            "{name}"
        );
        assert_eq!(property.verified, Verified::Documented, "{name}");
        assert!(!property.omitted_when_unset, "{name}");
        assert!(property.default.is_none(), "{name}");
    }
    // They sit beside the language code they describe, and the moderation beside the icon.
    let all = names(&d);
    let at = |name: &str| all.iter().position(|n| *n == name).unwrap();
    assert_eq!(at("sourceLanguageName"), at("sourceLanguage") + 1);
    assert_eq!(at("sourceLanguageNativeName"), at("sourceLanguage") + 2);
    assert_eq!(at("iconModeration"), at("icon") + 1);
}

fn icon_observed(row: Value) -> (Vec<(String, Observed)>, Warnings) {
    let mut sources = Sources::new();
    sources.insert("item", row);
    let mut warnings = Warnings::new();
    let out = observe(&icon(), &sources, "icons.es", &mut warnings);
    (out, warnings)
}

#[test]
fn every_state_of_an_icon_is_observed_by_its_name() {
    for (name, wire) in STATES {
        let (out, warnings) = icon_observed(row("es", "200", wire));
        assert!(warnings.is_empty(), "{wire}");
        assert_eq!(
            out,
            [
                ("image".to_owned(), Observed::Known(json!("200"))),
                ("moderation".to_owned(), Observed::Known(json!(name))),
            ],
            "{wire}"
        );
    }
}

#[test]
fn a_state_nobody_knows_or_a_missing_one_is_unknown_with_a_warning_and_null_is_not_set() {
    for bad in [json!("Quarantined"), json!(1), json!(true)] {
        let mut value = row("es", "200", "Approved");
        value["state"] = bad.clone();
        let (out, warnings) = icon_observed(value);
        assert_eq!(
            out[1],
            ("moderation".to_owned(), Observed::Unknown),
            "{bad}"
        );
        assert_eq!(warnings.len(), 1, "{bad}");
        assert_eq!(warnings.iter().next().unwrap().pointer, "/state");
        // The image is read all the same.
        assert_eq!(out[0], ("image".to_owned(), Observed::Known(json!("200"))));
    }
    // A wire value is matched ignoring case, as an enum's names are checked for duplicates.
    let mut value = row("es", "200", "Approved");
    value["state"] = json!("pendingreview");
    let (out, warnings) = icon_observed(value);
    assert_eq!(
        out[1],
        (
            "moderation".to_owned(),
            Observed::Known(json!("pendingReview"))
        )
    );
    assert!(warnings.is_empty());
    let mut value = row("es", "200", "Approved");
    value.as_object_mut().unwrap().remove("state");
    let (out, warnings) = icon_observed(value);
    assert_eq!(out[1], ("moderation".to_owned(), Observed::Unknown));
    assert_eq!(warnings.len(), 1);
    let mut value = row("es", "200", "Approved");
    value["state"] = Value::Null;
    let (out, warnings) = icon_observed(value);
    assert_eq!(out[1], ("moderation".to_owned(), Observed::Absent));
    assert!(warnings.is_empty());
}

fn experience_sources(language: Value, icons: Value) -> Sources {
    let mut sources = Sources::new();
    sources.insert("language", language);
    sources.insert("icons", icons);
    // The experience's context value is the code the language read gives.
    let mut warnings = Warnings::new();
    let context = resolve_context(&experience(), &sources, &mut warnings);
    sources.set_context(context);
    sources
}

fn read_report(language: Value, icons: Value) -> (Vec<(String, Observed)>, Warnings) {
    let sources = experience_sources(language, icons);
    let mut warnings = Warnings::new();
    let out = observe(&experience(), &sources, "experience", &mut warnings);
    (out, warnings)
}

fn only(out: &[(String, Observed)], names: &[&str]) -> Vec<(String, Observed)> {
    out.iter()
        .filter(|(n, _)| names.contains(&n.as_str()))
        .cloned()
        .collect()
}

#[test]
fn the_experience_reports_its_source_language_and_the_state_of_its_icon() {
    let language = json!({"languageCode": "es", "name": "Spanish", "nativeName": "Espa\u{f1}ol"});
    let icons = json!({"data": [
        row("en", "100", "Approved"),
        row("es", "200", "PendingReview"),
    ]});
    let (out, warnings) = read_report(language, icons);
    assert!(
        warnings
            .iter()
            .all(|w| !w.pointer.contains("sourceLanguage") && !w.pointer.contains("state")),
        "{:?}",
        warnings.iter().collect::<Vec<_>>()
    );
    let known = |n: &str, v: Value| (n.to_owned(), Observed::Known(v));
    assert_eq!(
        only(
            &out,
            &[
                "sourceLanguage",
                "sourceLanguageName",
                "sourceLanguageNativeName",
                "icon",
                "iconModeration"
            ]
        ),
        [
            known("sourceLanguage", json!("es")),
            known("sourceLanguageName", json!("Spanish")),
            known("sourceLanguageNativeName", json!("Espa\u{f1}ol")),
            known("icon", json!("200")),
            known("iconModeration", json!("pendingReview")),
        ]
    );
}

#[test]
fn a_source_language_with_no_icon_leaves_the_moderation_unknown_with_a_warning() {
    // The row for the source language is not there. The `icon` property says Roblox leaves it out
    // while unset; the moderation does not say so, since that is known only from a live answer.
    let language = json!({"languageCode": "es", "name": "Spanish", "nativeName": "Espa\u{f1}ol"});
    let icons = json!({"data": [row("en", "100", "Approved")]});
    let (out, warnings) = read_report(language, icons);
    assert_eq!(
        only(&out, &["icon", "iconModeration"]),
        [
            ("icon".to_owned(), Observed::Absent),
            ("iconModeration".to_owned(), Observed::Unknown),
        ]
    );
    let moderation: Vec<_> = warnings
        .iter()
        .filter(|w| w.pointer.contains("/state"))
        .collect();
    assert_eq!(moderation.len(), 1);
    assert_eq!(moderation[0].found, "no such field");
    assert!(
        moderation[0].pointer.contains("[languageCode="),
        "{moderation:?}"
    );
}

#[test]
fn the_moderation_of_the_row_for_the_source_language_is_the_one_read() {
    // Two rows with the same state field: the one for the source language is read, whatever the
    // order.
    for (rows, expected) in [
        (
            vec![row("es", "200", "Rejected"), row("en", "100", "Approved")],
            "rejected",
        ),
        (
            vec![row("en", "100", "Approved"), row("es", "200", "Error")],
            "error",
        ),
    ] {
        let language =
            json!({"languageCode": "es", "name": "Spanish", "nativeName": "Espa\u{f1}ol"});
        let (out, _) = read_report(language, json!({"data": rows}));
        assert_eq!(
            only(&out, &["iconModeration"]),
            [(
                "iconModeration".to_owned(),
                Observed::Known(json!(expected))
            )]
        );
    }
}

#[test]
fn a_language_read_without_the_labels_leaves_them_unknown_and_the_code_alone() {
    let language = json!({"languageCode": "es"});
    let icons = json!({"data": [row("es", "200", "Approved")]});
    let (out, warnings) = read_report(language, icons);
    assert_eq!(
        only(
            &out,
            &[
                "sourceLanguage",
                "sourceLanguageName",
                "sourceLanguageNativeName"
            ]
        ),
        [
            ("sourceLanguage".to_owned(), Observed::Known(json!("es"))),
            ("sourceLanguageName".to_owned(), Observed::Unknown),
            ("sourceLanguageNativeName".to_owned(), Observed::Unknown),
        ]
    );
    let pointers: Vec<&str> = warnings.iter().map(|w| w.pointer.as_str()).collect();
    assert!(pointers.contains(&"/name"), "{pointers:?}");
    assert!(pointers.contains(&"/nativeName"), "{pointers:?}");
}

#[test]
fn a_failed_language_read_leaves_the_labels_unknown_with_the_code() {
    let mut sources = Sources::new();
    sources.insert_failure("language", "HTTP 403: no scope");
    sources.insert("icons", json!({"data": []}));
    let d = experience();
    for name in [
        "sourceLanguage",
        "sourceLanguageName",
        "sourceLanguageNativeName",
    ] {
        let property = d.property(name).unwrap();
        let reason = read_failure(property, &sources).unwrap();
        assert!(reason.contains("403"), "{name}: {reason}");
    }
}

#[test]
fn nothing_else_about_the_two_kinds_changed() {
    // The experience: the sources, the context and the update targets are what they were, and so
    // are the two properties the new ones sit beside.
    let d = experience();
    let sources: Vec<&str> = d.read.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        sources,
        [
            "cloud",
            "public",
            "legacy",
            "teamCreate",
            "language",
            "icons",
            "translationQuota",
            "translationFeature"
        ]
    );
    assert_eq!(d.source("language").unwrap().op, LANGUAGE);
    assert!(d.source("language").unwrap().optional);
    assert_eq!(d.source("icons").unwrap().op, ICONS);
    assert!(d.source("icons").unwrap().optional);
    assert_eq!(
        d.context,
        [(
            "language".to_owned(),
            ReadRef {
                source: "language".to_owned(),
                pointer: "/languageCode".to_owned()
            }
        )]
    );
    let targets: Vec<&str> = d.update.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        targets,
        [
            "cloud",
            "legacy",
            "teamCreate",
            "activate",
            "deactivate",
            "sourceLanguage"
        ]
    );
    let source = d.property("sourceLanguage").unwrap();
    assert_eq!(source.kind, PropertyKind::String);
    assert!(!source.read_only);
    assert_eq!(
        source.write,
        [WriteRef {
            target: "sourceLanguage".to_owned(),
            pointer: "/".to_owned()
        }]
    );
    assert!(source.caution.is_some());
    let image = d.property("icon").unwrap();
    assert!(image.read_only);
    assert!(image.omitted_when_unset);
    assert_eq!(
        image.read,
        [ReadRef {
            source: "icons".to_owned(),
            pointer: "/data/[languageCode=$context.language]/imageId".to_owned()
        }]
    );
    assert!(d.create.is_none());
    assert!(d.list.is_none());
    assert!(d.singleton);

    // The icons: the list, the calls and the image are what they were.
    let i = icon();
    assert_eq!(i.list.as_ref().unwrap().op, ICONS);
    assert_eq!(
        i.list.as_ref().unwrap().except,
        [("/languageCode".to_owned(), json!("$context.language"))]
    );
    assert!(i.list.as_ref().unwrap().filters.is_empty());
    assert_eq!(i.update.len(), 1);
    assert!(i.create.is_some());
    assert!(matches!(i.remove, RemoveDef::Call(_)));
    let image = i.property("image").unwrap();
    assert!(!image.read_only);
    assert_eq!(image.write.len(), 2);

    // Every property that is not read-only still has a write.
    for definition in [&d, &i] {
        for (name, property) in &definition.properties {
            assert!(
                property.read_only
                    || !property.write.is_empty()
                    || !property.write_when.is_empty()
                    || !property.flag_writes.is_empty(),
                "{} `{name}`",
                definition.kind
            );
        }
    }
}

#[test]
fn the_contract_flags_a_wrong_pointer_in_any_of_the_four() {
    let spec = Spec::embedded().unwrap();
    for (kind, name, wrong) in [
        ("icon", "moderation", "/status"),
        (
            "experience",
            "iconModeration",
            "/data/[languageCode=$context.language]/status",
        ),
        ("experience", "sourceLanguageName", "/englishName"),
        ("experience", "sourceLanguageNativeName", "/native"),
    ] {
        let mut definition = if kind == "icon" { icon() } else { experience() };
        let property = definition
            .properties
            .iter_mut()
            .find(|(n, _)| n == name)
            .unwrap();
        property.1.read[0].pointer = wrong.to_owned();
        let problems = validate(&definition, &spec);
        assert_eq!(problems.len(), 1, "{kind}.{name}: {problems:?}");
        assert!(problems[0].location.contains(name), "{problems:?}");
    }
}
