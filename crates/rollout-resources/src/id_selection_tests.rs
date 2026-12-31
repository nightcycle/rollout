//! Tests for `[name=$id]`, a selection step whose value is the item's own ID ("Selecting from an
//! array" in `docs/13`): where the definition may use it, how it is read, and the contract check,
//! over real operations of the embedded spec.

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::json;

use super::*;

const LIST: &str = "GET gameinternationalization/v1/supported-languages/games/{gameId}";
const SETTINGS: &str = "GET gameinternationalization/v1/supported-languages/games/{gameId}/automatic-translation-status";
const ROW: &str = "/data/[languageCode=$id]/isAutomaticTranslationEnabled";

/// A kind named by the project, with `{items}` as its list pointer, `{read}` as the read of its
/// one property and `{extra}` as more top-level keys.
fn named(items: &str, read: &str, extra: &str) -> String {
    format!(
        r#"
kind: demo
section: demos
parent: experience
id: label
list:
  op: {LIST}
  params: {{ gameId: $experience.id }}
  items: {items}
  id: /languageCode
read:
  translation:
    op: {SETTINGS}
    params: {{ gameId: $experience.id }}
properties:
  on:
    type: boolean
    read: {read}
{extra}"#
    )
}

fn invalid(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an invalid definition, found {other:?}"),
    }
}

fn sources(id: Option<&str>) -> Sources {
    let mut sources = Sources::new();
    if let Some(id) = id {
        sources.set_item_id(id);
    }
    sources.insert(
        "translation",
        json!({"data": [
            {"languageCode": "es", "isAutomaticTranslationEnabled": true},
            {"languageCode": "fr", "isAutomaticTranslationEnabled": false},
            {"languageCode": 5, "isAutomaticTranslationEnabled": true},
        ]}),
    );
    sources
}

fn observed(definition: &Definition, sources: &Sources) -> (Observed, Warnings) {
    let mut warnings = Warnings::new();
    let property = definition.property("on").unwrap();
    let value = observe_property("on", property, sources, "demos.x", &mut warnings);
    (value, warnings)
}

// ------------------------------------------------------------------ where it is allowed

#[test]
fn a_property_read_may_select_by_the_id() {
    let d = Definition::from_yaml_str(&named("/data", &format!("translation:{ROW}"), "")).unwrap();
    assert_eq!(
        d.property("on").unwrap().read[0].pointer,
        "/data/[languageCode=$id]/isAutomaticTranslationEnabled"
    );
}

#[test]
fn a_flags_member_read_may_select_by_the_id() {
    let text = named(
        "/data",
        &format!("translation:{ROW}"),
        &format!(
            "  modes:\n    type: flags\n    members:\n      auto: translation:{ROW}\n      other: {{ read: translation:{ROW}, write: translation:/x }}\n"
        ),
    );
    // A write needs a target, so the second member is only for the location below.
    let text = text.replace(
        "      other: { read: translation:/data/[languageCode=$id]/isAutomaticTranslationEnabled, write: translation:/x }\n",
        "",
    );
    let d = Definition::from_yaml_str(&text).unwrap();
    assert!(matches!(
        d.property("modes").unwrap().kind,
        PropertyKind::Flags { .. }
    ));
}

#[test]
fn an_import_location_may_select_by_the_id() {
    let text = named(
        "/data",
        &format!("translation:{ROW}"),
        r#"  icon:
    type: file
    read: translation:/data/0/icon
    extension: png
    import:
      - op: GET gameinternationalization/v1/supported-languages/games/{gameId}/automatic-translation-status
        params: { gameId: $experience.id }
        location: /data/[languageCode=$id]/url
"#,
    );
    let d = Definition::from_yaml_str(&text).unwrap();
    let PropertyKind::File { import, .. } = &d.property("icon").unwrap().kind else {
        panic!("a file property");
    };
    assert_eq!(
        import[0].location.as_deref(),
        Some("/data/[languageCode=$id]/url")
    );
}

// ------------------------------------------------------------------ where it is not

#[test]
fn list_items_cannot_select_by_the_id() {
    let (location, message) = invalid(&named(
        "/data/[languageCode=$id]/rows",
        &format!("translation:{ROW}"),
        "",
    ));
    assert_eq!(location, "list.items");
    assert!(
        message.contains("`$id`") && message.contains("no ID yet"),
        "{message}"
    );
}

#[test]
fn a_label_rule_cannot_select_by_the_id() {
    let base = r#"
kind: demo
section: demos
parent: experience
label:
  LABEL
list:
  op: GET gameinternationalization/v1/supported-languages/games/{gameId}
  params: { gameId: $experience.id }
  items: /data
  id: /languageCode
read:
  translation:
    op: GET gameinternationalization/v1/supported-languages/games/{gameId}/automatic-translation-status
    params: { gameId: $experience.id }
properties:
  on:
    type: boolean
    read: translation:/data/0/isAutomaticTranslationEnabled
"#;
    for (label, expected) in [
        (
            "from: translation:/data/[languageCode=$id]/languageCode",
            "label.from",
        ),
        (
            "fixed:\n    - { when: \"translation:/data/[languageCode=$id]/x\", equals: true, use: start }",
            "label.fixed[0].when",
        ),
    ] {
        let (location, message) = invalid(&base.replace("LABEL", label));
        assert_eq!(location, expected);
        assert!(message.contains("`$id`"), "{message}");
    }
}

#[test]
fn a_context_value_cannot_select_at_all() {
    let (location, message) = invalid(&named(
        "/data",
        &format!("translation:{ROW}"),
        "context:\n  language: translation:/data/[languageCode=$id]/languageCode\n",
    ));
    assert_eq!(location, "context.language");
    assert!(message.contains("selection step"), "{message}");
}

#[test]
fn a_singleton_cannot_select_by_the_id() {
    let base = r#"
kind: demo
singleton: true
read:
  translation:
    op: GET gameinternationalization/v1/supported-languages/games/{gameId}/automatic-translation-status
    params: { gameId: $id }
properties:
  PROPERTY
"#;
    for (property, expected) in [
        (
            format!("on:\n    type: boolean\n    read: translation:{ROW}"),
            "properties.on.read",
        ),
        (
            format!("on:\n    type: boolean\n    read:\n      - translation:/data/0/x\n      - translation:{ROW}"),
            "properties.on.read[1]",
        ),
        (
            format!("on:\n    type: flags\n    members:\n      auto: translation:{ROW}"),
            "properties.on.members.auto",
        ),
        (
            "icon:\n    type: file\n    read: translation:/data/0/icon\n    import:\n      - op: GET gameinternationalization/v1/supported-languages/games/{gameId}/automatic-translation-status\n        params: { gameId: $id }\n        location: /data/[languageCode=$id]/url".to_owned(),
            "properties.icon.import[0].location",
        ),
    ] {
        let (location, message) = invalid(&base.replace("PROPERTY", &property));
        assert_eq!(location, expected, "{message}");
        assert!(message.contains("singleton"), "{message}");
    }
}

// ------------------------------------------------------------------ reading

#[test]
fn a_read_picks_the_row_of_the_item() {
    let d = Definition::from_yaml_str(&named("/data", &format!("translation:{ROW}"), "")).unwrap();
    let (value, warnings) = observed(&d, &sources(Some("es")));
    assert_eq!(value, Observed::Known(json!(true)));
    assert!(warnings.is_empty());
    let (value, _) = observed(&d, &sources(Some("fr")));
    assert_eq!(value, Observed::Known(json!(false)));
}

#[test]
fn when_no_row_matches_the_field_is_missing() {
    let d = Definition::from_yaml_str(&named("/data", &format!("translation:{ROW}"), "")).unwrap();
    let (value, warnings) = observed(&d, &sources(Some("de")));
    assert_eq!(value, Observed::Unknown);
    assert_eq!(warnings.len(), 1);
    let warning = warnings.iter().next().unwrap();
    assert_eq!(warning.found, "no such field");
    // With `omitted-when-unset`, a language with no row has the setting unset.
    let text = named("/data", &format!("translation:{ROW}"), "").replace(
        "    type: boolean\n",
        "    type: boolean\n    omitted-when-unset: true\n    default: false\n",
    );
    let d = Definition::from_yaml_str(&text).unwrap();
    let (value, warnings) = observed(&d, &sources(Some("de")));
    assert_eq!(value, Observed::Known(json!(false)));
    assert!(warnings.is_empty());
}

#[test]
fn a_member_that_is_a_number_matches_an_id_that_is_text() {
    let d = Definition::from_yaml_str(&named("/data", &format!("translation:{ROW}"), "")).unwrap();
    // The row's `languageCode` is the number 5, and the item's ID is the text "5".
    let (value, warnings) = observed(&d, &sources(Some("5")));
    assert_eq!(value, Observed::Known(json!(true)));
    assert!(warnings.is_empty());
}

#[test]
fn an_id_with_a_slash_or_a_tilde_is_matched_exactly() {
    let d = Definition::from_yaml_str(&named("/data", &format!("translation:{ROW}"), "")).unwrap();
    let mut sources = Sources::new();
    sources.set_item_id("a/b~c");
    sources.insert(
        "translation",
        json!({"data": [{"languageCode": "a/b~c", "isAutomaticTranslationEnabled": true}]}),
    );
    assert_eq!(observed(&d, &sources).0, Observed::Known(json!(true)));
}

#[test]
fn with_no_id_the_read_is_not_attempted_and_says_why() {
    let d = Definition::from_yaml_str(&named("/data", &format!("translation:{ROW}"), "")).unwrap();
    let sources = sources(None);
    let property = d.property("on").unwrap();
    let reason = read_failure(property, &sources).unwrap();
    assert!(reason.contains("no ID yet"), "{reason}");
    let (value, warnings) = observed(&d, &sources);
    assert_eq!(value, Observed::Unknown);
    assert_eq!(warnings.len(), 1);
}

#[test]
fn resolving_a_pointer_fills_in_the_id_and_the_context() {
    let context = vec![("language".to_owned(), Ok("en".to_owned()))];
    assert_eq!(
        resolve_pointer_for("/a/[x=$id]/b/[y=$context.language]", &context, Some("es")).unwrap(),
        "/a/[x=es]/b/[y=en]"
    );
    assert!(resolve_pointer_for("/a/[x=$id]", &context, None).is_err());
    // Without an ID, `resolve_pointer` cannot fill one in either.
    assert!(resolve_pointer("/a/[x=$id]", &context).is_err());
    assert_eq!(resolve_pointer("/a/b", &context).unwrap(), "/a/b");
}

// ------------------------------------------------------------------ the contract

#[test]
fn the_selection_is_checked_against_the_response_schema() {
    let spec = Spec::embedded().unwrap();
    let good =
        Definition::from_yaml_str(&named("/data", &format!("translation:{ROW}"), "")).unwrap();
    assert_eq!(validate(&good, &spec), []);
    // The elements of `data` have no `nope` member.
    let bad = Definition::from_yaml_str(&named(
        "/data",
        "translation:/data/[nope=$id]/isAutomaticTranslationEnabled",
        "",
    ))
    .unwrap();
    let problems = validate(&bad, &spec);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].kind, "unknown-pointer");
    assert_eq!(problems[0].location, "properties.on.read");
    assert!(problems[0].message.contains("selects by `nope`"));
}
