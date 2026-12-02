//! Tests for "A create the list would not show" in `docs/13`: a value the project sets for a new
//! item that `list.where` or `list.except` would leave out of the kind's list. The definitions are
//! written inline; no built-in kind is used.

use serde_json::{Value, json};

use super::*;

/// A kind listed with the filters in `list_extra`, and `properties`.
fn kind(list_extra: &str, properties: &str) -> Definition {
    Definition::from_yaml_str(&format!(
        "kind: media\nsection: medias\nparent: experience\nlabel:\n  from: item:/mediaAssetAltText\nlist:\n  op: GET gameinternationalization/v1/game-thumbnails/games/{{gameId}}/images\n  params: {{ gameId: $experience.id }}\n  groups: /data\n  items: /mediaAssets\n  keep: {{ language: /languageCode }}\n  id: /mediaAssetId\n{list_extra}read:\n  language:\n    op: GET gameinternationalization/v1/source-language/games/{{gameId}}\n    params: {{ gameId: $experience.id }}\ncontext:\n  language: language:/languageCode\nproperties:\n{properties}"
    ))
    .unwrap()
}

const LANGUAGE: &str = "  language:\n    type: string\n    read: item:/language\n  altText:\n    type: string\n    read: item:/mediaAssetAltText\n";

fn source(code: &str) -> ContextValues {
    vec![("language".to_owned(), Ok(code.to_owned()))]
}

fn desired(language: &str) -> Vec<(String, Value)> {
    vec![
        ("language".to_owned(), json!(language)),
        ("altText".to_owned(), json!("Harbor")),
    ]
}

fn excluding_the_source_language() -> Definition {
    kind("  except: { /language: $context.language }\n", LANGUAGE)
}

#[test]
fn a_value_the_list_leaves_out_is_found_with_the_filter_that_leaves_it_out() {
    let definition = excluding_the_source_language();
    let found = unlisted_values(&definition, &desired("en"), &source("en")).unwrap();
    assert_eq!(
        found,
        [Unlisted {
            property: "language".to_owned(),
            value: "en".to_owned(),
            pointer: "/language".to_owned(),
            only: false,
            wanted: "en".to_owned(),
            context: Some("language".to_owned()),
        }]
    );
}

#[test]
fn a_value_the_list_keeps_is_not_found() {
    let definition = excluding_the_source_language();
    assert_eq!(
        unlisted_values(&definition, &desired("es"), &source("en")).unwrap(),
        []
    );
    // The context value decides: with Spanish as the source language, Spanish is the one left out.
    assert_eq!(
        unlisted_values(&definition, &desired("es"), &source("es"))
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn where_keeps_only_the_items_whose_field_equals_the_value() {
    let definition = kind("  where: { /language: es }\n", LANGUAGE);
    let found = unlisted_values(&definition, &desired("fr"), &[]).unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].only);
    assert_eq!(found[0].wanted, "es");
    assert_eq!(found[0].context, None);
    assert_eq!(
        unlisted_values(&definition, &desired("es"), &[]).unwrap(),
        []
    );
}

#[test]
fn only_a_property_the_project_sets_and_the_list_reads_is_judged() {
    let definition = excluding_the_source_language();
    // The project does not set it: there is nothing to judge.
    let without = [("altText".to_owned(), json!("Harbor"))];
    assert_eq!(
        unlisted_values(&definition, &without, &source("en")).unwrap(),
        []
    );
    // A filter on a field no property reads cannot be compared with anything the project says.
    let definition = kind("  except: { /state: Rejected }\n", LANGUAGE);
    assert_eq!(
        unlisted_values(&definition, &desired("en"), &source("en")).unwrap(),
        []
    );
    assert!(!filters_the_project_sets(&definition, &desired("en")));
}

#[test]
fn a_context_value_that_cannot_be_read_says_so_and_nothing_is_guessed() {
    let definition = excluding_the_source_language();
    let unreadable = vec![("language".to_owned(), Err("HTTP 403".to_owned()))];
    let error = unlisted_values(&definition, &desired("es"), &unreadable).unwrap_err();
    assert!(error.contains("`language`"), "{error}");
    assert!(error.contains("HTTP 403"), "{error}");
    // Whatever the project says: the answer does not depend on the value.
    assert!(unlisted_values(&definition, &desired("en"), &unreadable).is_err());
    // A filter that needs no context value needs none read.
    let definition = kind("  except: { /language: en }\n", LANGUAGE);
    assert_eq!(
        unlisted_values(&definition, &desired("en"), &unreadable)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn what_the_project_writes_is_compared_as_the_list_spells_it() {
    // An enum is compared by the way the API spells it, not by the name the project gives it.
    let enumerated = "  language:\n    type: enum\n    read: item:/language\n    values:\n      - { name: english, wire: en }\n      - { name: spanish, wire: es }\n";
    let definition = kind("  except: { /language: en }\n", enumerated);
    assert_eq!(
        unlisted_values(
            &definition,
            &[("language".to_owned(), json!("english"))],
            &[]
        )
        .unwrap()
        .len(),
        1
    );
    assert_eq!(
        unlisted_values(
            &definition,
            &[("language".to_owned(), json!("spanish"))],
            &[]
        )
        .unwrap(),
        []
    );
    // A number is compared as its text, as the list's own filter compares it.
    let numbered = "  rank:\n    type: integer\n    read: item:/language\n";
    let definition = kind("  except: { /language: 5 }\n", numbered);
    assert_eq!(
        unlisted_values(&definition, &[("rank".to_owned(), json!(5))], &[])
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        unlisted_values(&definition, &[("rank".to_owned(), json!(6))], &[]).unwrap(),
        []
    );
}

#[test]
fn a_kind_with_no_filter_has_nothing_to_judge() {
    let definition = kind("", LANGUAGE);
    assert_eq!(
        unlisted_values(&definition, &desired("en"), &[]).unwrap(),
        []
    );
    assert!(!filters_the_project_sets(&definition, &desired("en")));
    let definition = excluding_the_source_language();
    assert!(filters_the_project_sets(&definition, &desired("en")));
    assert!(!filters_the_project_sets(&definition, &[]));
}

#[test]
fn the_reason_names_the_value_the_filter_and_what_to_do() {
    let definition = excluding_the_source_language();
    let found = unlisted_values(&definition, &desired("en"), &source("en")).unwrap();
    let reason = found[0].reason("media", "medias.hero");
    assert!(reason.contains("language"), "{reason}");
    assert!(reason.contains("en"), "{reason}");
    assert!(reason.contains("except /language"), "{reason}");
    assert!(reason.contains("`language`"), "{reason}");
    assert!(reason.contains("medias.hero.language"), "{reason}");
    assert!(reason.contains("every run"), "{reason}");
    let definition = kind("  where: { /language: es }\n", LANGUAGE);
    let found = unlisted_values(&definition, &desired("fr"), &[]).unwrap();
    let reason = found[0].reason("media", "medias.hero");
    assert!(reason.contains("where /language"), "{reason}");
    assert!(reason.contains("es"), "{reason}");
}
