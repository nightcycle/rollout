//! Tests for a map that Roblox keeps as a list of objects ("A map kept as a list" in `docs/13`): a
//! localization entry's translations. Roblox lists them as `[{locale, translationText, ...}]` and takes
//! the changes as the same list, and the project writes them as a map from locale to text. What loading
//! accepts, how the list is read as a map, how the project's map is checked and compared, and how a
//! changed map is written back as a list, with a `null` for a translation to take away.
//!
//! The definitions are the built-in localization entry with one change each, so what a test says is what
//! the change does.

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;
use crate::spec_sample::response;

const ENTRIES: &str = include_str!("../../../resources/localization-entry.yml");
/// How the built-in translations say `as-list`.
const AS_LIST: &str =
    "as-list: { key: /locale, value: /translationText, delete: /delete, delete-in: deletions }";
const LIST: &str = "GET localizationtables/v1/localization-table/tables/{tableId}/entries";

fn with(from: &str, to: &str) -> String {
    assert!(ENTRIES.contains(from), "`{from}` is not in the definition");
    ENTRIES.replacen(from, to, 1)
}

fn entries() -> Definition {
    Definition::from_yaml_str(ENTRIES).unwrap()
}

fn translations(definition: &Definition) -> &PropertyDef {
    definition.property("translations").unwrap()
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn contract(text: &str) -> Vec<(String, String)> {
    validate(
        &Definition::from_yaml_str(text).unwrap(),
        &Spec::embedded().unwrap(),
    )
    .into_iter()
    .map(|p| (p.kind, p.location))
    .collect()
}

fn pair(kind: &str, location: &str) -> (String, String) {
    (kind.to_owned(), location.to_owned())
}

/// What the list reader makes of one entry: the entry as Roblox lists it, in the shape the spec gives, with
/// the translations the test names.
fn entry_with(list: Value) -> Sources {
    let mut item = response(&Spec::embedded().unwrap(), LIST, "x")["data"][0].clone();
    item["translations"] = list;
    let mut sources = Sources::new();
    sources.insert("item", item);
    sources
}

fn read(definition: &Definition, sources: &Sources) -> (Observed, Warnings) {
    let mut warnings = Warnings::new();
    let observed = observe_property(
        "translations",
        translations(definition),
        sources,
        "localizationEntries.play",
        &mut warnings,
    );
    (observed, warnings)
}

fn translation(locale: &str, text: &str) -> Value {
    json!({
        "locale": locale,
        "translationText": text,
        "translator": {"id": 1, "agentType": "User"},
        "updatedTime": "2026-12-01T00:00:00Z",
        "feedbackCount": 0
    })
}

fn observed(map: Value) -> Observed {
    Observed::Known(map)
}

// ------------------------------------------------------------------ the definition

#[test]
fn the_built_in_translations_are_a_map_kept_as_a_list_that_takes_an_entry_away_with_a_flag() {
    let definition = entries();
    let property = translations(&definition);
    assert_eq!(
        property.as_list,
        Some(AsList {
            key: "/locale".to_owned(),
            value: "/translationText".to_owned(),
            delete: Some("/delete".to_owned()),
            delete_in: Some("deletions".to_owned()),
        })
    );
    assert!(property.as_list.as_ref().unwrap().deletes());
    assert!(property.merge);
    assert_eq!(property.default, Some(json!({})));
    assert!(property.omitted_when_unset);
    // No other built-in property keeps a map as a list.
    for other in builtin().unwrap() {
        for (name, property) in &other.properties {
            if !(other.kind == "localizationEntry" && name == "translations") {
                assert!(property.as_list.is_none(), "{}.{name}", other.kind);
            }
        }
    }
}

#[test]
fn the_flag_is_optional_and_without_it_no_entry_is_taken_away() {
    let text = with(
        AS_LIST,
        "as-list: { key: /locale, value: /translationText }",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let form = translations(&definition).as_list.clone().unwrap();
    assert_eq!(form.delete, None);
    assert!(!form.deletes());
}

#[test]
fn the_keys_of_as_list_are_a_key_a_value_and_a_flag() {
    let (location, message) = parse_err(&with(AS_LIST, "as-list: { value: /translationText }"));
    assert_eq!(location, "properties.translations.as-list.key");
    assert_eq!(message, "required key is missing");
    let (location, message) = parse_err(&with(AS_LIST, "as-list: { key: /locale }"));
    assert_eq!(location, "properties.translations.as-list.value");
    assert_eq!(message, "required key is missing");
    let (location, _) = parse_err(&with(
        AS_LIST,
        "as-list: { key: /locale, value: /translationText, also: /x }",
    ));
    assert_eq!(location, "properties.translations.as-list.also");
    let (location, message) = parse_err(&with(
        AS_LIST,
        "as-list: { key: /locale, value: /translationText, delete: x }",
    ));
    assert_eq!(location, "properties.translations.as-list.delete");
    assert!(message.contains("JSON pointer"), "{message}");
    let (location, message) = parse_err(&with(AS_LIST, "as-list: x"));
    assert_eq!(location, "properties.translations.as-list");
    assert!(message.contains("expected a mapping"), "{message}");
}

#[test]
fn the_key_the_value_and_the_flag_are_three_fields_of_an_object() {
    for (written, at) in [
        ("{ key: /locale, value: /locale }", "value"),
        ("{ key: /locale, value: /text, delete: /locale }", "delete"),
        ("{ key: /locale, value: /text, delete: /text }", "delete"),
        ("{ key: /a, value: /a/b }", "value"),
        ("{ key: /a/b, value: /a }", "value"),
        ("{ key: /locale, value: /text, delete: /text/x }", "delete"),
    ] {
        let (location, message) = parse_err(&with(AS_LIST, &format!("as-list: {written}")));
        assert_eq!(
            location,
            format!("properties.translations.as-list.{at}"),
            "{written}"
        );
        assert!(
            message.contains("the key, the value and the flag are three fields"),
            "{written}: {message}"
        );
    }
    // The empty pointer is the whole object, not a field of it.
    let (location, message) = parse_err(&with(
        AS_LIST,
        "as-list: { key: '', value: /translationText }",
    ));
    assert_eq!(location, "properties.translations.as-list.key");
    assert!(
        message.contains("must name a field of one object"),
        "{message}"
    );
}

#[test]
fn as_list_is_only_for_a_json_property_that_is_merged_into_and_has_no_each() {
    let (location, message) = parse_err(&with(
        "  example:
    verified: verified
    type: string
",
        "  example:
    verified: verified
    type: string
    as-list: { key: /a, value: /b }
",
    ));
    assert_eq!(location, "properties.example.as-list");
    assert_eq!(message, "`as-list` is only allowed on a `json` property");
    let (location, message) = parse_err(&with("    merge: true\n", ""));
    assert_eq!(location, "properties.translations.as-list");
    assert!(message.contains("write `merge: true` too"), "{message}");
    let (location, message) = parse_err(&with(
        "    merge: true\n",
        "    merge: true\n    each: /translationText\n",
    ));
    assert_eq!(location, "properties.translations.as-list");
    assert!(message.contains("has no `each`"), "{message}");
}

// ------------------------------------------------------------------ reading the list as a map

#[test]
fn the_list_roblox_gives_is_read_as_a_map_from_locale_to_text() {
    let definition = entries();
    let sources = entry_with(json!([
        translation("es", "Jugar"),
        translation("fr", "Jouer")
    ]));
    let (found, warnings) = read(&definition, &sources);
    assert_eq!(found, observed(json!({"es": "Jugar", "fr": "Jouer"})));
    assert!(warnings.is_empty());
    // The map keeps the order of the list.
    let Observed::Known(Value::Object(map)) = found else {
        panic!("a known map");
    };
    assert_eq!(map.keys().collect::<Vec<_>>(), ["es", "fr"]);
}

#[test]
fn the_list_as_the_spec_describes_it_is_read() {
    // Every field of a translation the document lists is there, as the sample has them.
    let definition = entries();
    let item = response(&Spec::embedded().unwrap(), LIST, "x")["data"][0].clone();
    let mut sources = Sources::new();
    sources.insert("item", item);
    let (found, warnings) = read(&definition, &sources);
    let Observed::Known(Value::Object(map)) = found else {
        panic!("a known map: {found:?}");
    };
    assert_eq!(map.len(), 1);
    assert!(map.values().all(Value::is_string));
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn no_translations_is_an_empty_map_whether_the_field_is_empty_missing_or_null() {
    let definition = entries();
    for list in [json!([]), json!(null)] {
        let (found, warnings) = read(&definition, &entry_with(list.clone()));
        assert_eq!(found, observed(json!({})), "{list}");
        assert!(warnings.is_empty(), "{list}");
    }
    // Roblox may leave the field out: the property says it does, so this is not unknown.
    let mut item = response(&Spec::embedded().unwrap(), LIST, "x")["data"][0].clone();
    item.as_object_mut().unwrap().remove("translations");
    let mut sources = Sources::new();
    sources.insert("item", item);
    let (found, warnings) = read(&definition, &sources);
    assert_eq!(found, observed(json!({})));
    assert!(warnings.is_empty());
}

#[test]
fn a_translation_with_no_text_is_a_translation_that_is_not_there() {
    let definition = entries();
    let sources = entry_with(json!([
        {"locale": "es", "translationText": null},
        {"locale": "fr"},
        translation("de", "Spielen")
    ]));
    let (found, warnings) = read(&definition, &sources);
    assert_eq!(found, observed(json!({"de": "Spielen"})));
    assert!(warnings.is_empty());
}

#[test]
fn text_that_is_empty_is_a_translation() {
    let definition = entries();
    let (found, _) = read(&definition, &entry_with(json!([translation("es", "")])));
    assert_eq!(found, observed(json!({"es": ""})));
}

#[test]
fn a_list_that_cannot_be_read_as_a_map_is_unknown_and_says_where() {
    let definition = entries();
    for (damaged, pointer, expected) in [
        (
            json!({"es": "Jugar"}),
            "/translations",
            "a list of objects, to read the map from",
        ),
        (
            json!("Jugar"),
            "/translations",
            "a list of objects, to read the map from",
        ),
        (
            json!([5]),
            "/translations/0",
            "an object with a key and a value",
        ),
        (
            json!([{"translationText": "Jugar"}]),
            "/translations/0/locale",
            "the entry's key, as text that is not empty",
        ),
        (
            json!([{"locale": "", "translationText": "Jugar"}]),
            "/translations/0/locale",
            "the entry's key, as text that is not empty",
        ),
        (
            json!([{"locale": 5, "translationText": "Jugar"}]),
            "/translations/0/locale",
            "the entry's key, as text that is not empty",
        ),
        (
            json!([{"locale": "es", "translationText": 5}]),
            "/translations/0/translationText",
            "the entry's value, as text",
        ),
        (
            json!([{"locale": "es", "translationText": {"a": 1}}]),
            "/translations/0/translationText",
            "the entry's value, as text",
        ),
    ] {
        let (found, warnings) = read(&definition, &entry_with(damaged.clone()));
        assert_eq!(found, Observed::Unknown, "{damaged}");
        let warning = warnings
            .iter()
            .next()
            .unwrap_or_else(|| panic!("a warning for {damaged}"));
        assert_eq!(warning.pointer, pointer, "{damaged}");
        assert_eq!(warning.expected, expected, "{damaged}");
    }
}

#[test]
fn a_locale_listed_twice_is_unknown_and_nothing_is_guessed() {
    let definition = entries();
    let sources = entry_with(json!([
        translation("es", "Jugar"),
        translation("es", "Juega")
    ]));
    let (found, warnings) = read(&definition, &sources);
    assert_eq!(found, Observed::Unknown);
    let warning = warnings.iter().next().unwrap();
    assert_eq!(warning.pointer, "/translations/1/locale");
    assert_eq!(warning.expected, "one entry for each key");
    assert_eq!(warning.found, "`es` is listed twice");
}

// ------------------------------------------------------------------ what the project writes

fn normalize(definition: &Definition, value: Value) -> Result<Value, String> {
    normalize_desired("translations", translations(definition), &value)
}

#[test]
fn the_project_writes_a_map_of_text_and_null_for_a_translation_to_take_away() {
    let definition = entries();
    let value = json!({"es": "Jugar", "fr": null, "de": ""});
    assert_eq!(normalize(&definition, value.clone()), Ok(value));
    assert_eq!(normalize(&definition, json!({})), Ok(json!({})));
}

#[test]
fn a_value_that_is_not_text_is_refused_with_the_key_it_was_written_under() {
    let definition = entries();
    assert_eq!(
        normalize(&definition, json!({"es": 5})).unwrap_err(),
        "`es`: expected text, or null to take the entry away; found 5"
    );
    assert_eq!(
        normalize(&definition, json!({"es": "Jugar", "fr": true})).unwrap_err(),
        "`fr`: expected text, or null to take the entry away; found true"
    );
    assert_eq!(
        normalize(&definition, json!({"es": ["a"]})).unwrap_err(),
        "`es`: expected text, or null to take the entry away; found [\"a\"]"
    );
    assert_eq!(
        normalize(&definition, json!({"": "Jugar"})).unwrap_err(),
        "an entry's key cannot be empty"
    );
}

#[test]
fn a_value_that_is_not_a_map_is_refused() {
    let definition = entries();
    assert_eq!(
        normalize(&definition, json!(["es"])).unwrap_err(),
        "expected a map, which Roblox merges an update into; found [\"es\"]"
    );
    assert_eq!(
        normalize(&definition, json!("es")).unwrap_err(),
        "expected a map, which Roblox merges an update into; found \"es\""
    );
    assert_eq!(
        normalize(&definition, Value::Null).unwrap_err(),
        "expected a non-null JSON value; found null"
    );
}

#[test]
fn without_a_flag_a_null_is_refused_since_nothing_could_take_the_entry_away() {
    let text = with(
        AS_LIST,
        "as-list: { key: /locale, value: /translationText }",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    assert_eq!(
        normalize(&definition, json!({"es": null})).unwrap_err(),
        "`es`: expected text; found null"
    );
    assert_eq!(
        normalize(&definition, json!({"es": "Jugar"})),
        Ok(json!({"es": "Jugar"}))
    );
}

// ------------------------------------------------------------------ comparing

fn compare_with(definition: &Definition, wanted: Value, live: Value) -> Difference {
    compare(translations(definition), &wanted, &observed(live))
}

#[test]
fn a_locale_the_project_leaves_out_is_left_as_roblox_has_it() {
    let definition = entries();
    // Roblox has the automatic Spanish and French; the project names only Spanish, and it is the same.
    let live = json!({"es": "Jugar", "fr": "Jouer"});
    assert_eq!(
        compare_with(&definition, json!({"es": "Jugar"}), live.clone()),
        Difference::Same
    );
    assert_eq!(merge_extra(&json!({"es": "Jugar"}), &observed(live)), 1);
    // The project names none: nothing to compare.
    assert_eq!(
        compare_with(&definition, json!({}), json!({"es": "Jugar"})),
        Difference::Same
    );
}

#[test]
fn a_locale_that_differs_or_is_new_is_a_change_of_that_locale_alone() {
    let definition = entries();
    assert_eq!(
        compare_with(
            &definition,
            json!({"es": "Juega", "fr": "Jouer", "de": "Spielen"}),
            json!({"es": "Jugar", "fr": "Jouer"})
        ),
        Difference::Changed {
            from: Some(json!({"es": "Jugar"})),
            to: json!({"es": "Juega", "de": "Spielen"}),
        }
    );
    // An entry with no translations at all: the whole map is new.
    assert_eq!(
        compare_with(&definition, json!({"es": "Jugar"}), json!({})),
        Difference::Changed {
            from: Some(json!({})),
            to: json!({"es": "Jugar"}),
        }
    );
}

#[test]
fn a_null_takes_a_translation_away_when_roblox_has_it() {
    let definition = entries();
    assert_eq!(
        compare_with(
            &definition,
            json!({"es": "Jugar", "fr": null}),
            json!({"es": "Jugar", "fr": "Jouer"})
        ),
        Difference::Changed {
            from: Some(json!({"fr": "Jouer"})),
            to: json!({"fr": null}),
        }
    );
}

#[test]
fn a_null_for_a_translation_roblox_does_not_have_is_no_change() {
    let definition = entries();
    assert_eq!(
        compare_with(&definition, json!({"fr": null}), json!({"es": "Jugar"})),
        Difference::Same
    );
    // Nor is it one when the entry has no translations, or the live value is null or absent.
    assert_eq!(
        compare_with(&definition, json!({"fr": null}), json!({})),
        Difference::Same
    );
    assert_eq!(
        compare(
            translations(&definition),
            &json!({"fr": null}),
            &Observed::Absent
        ),
        Difference::Same
    );
    assert_eq!(
        compare(
            translations(&definition),
            &json!({"fr": null}),
            &Observed::Known(Value::Null)
        ),
        Difference::Same
    );
}

#[test]
fn a_change_lists_its_entries_in_the_order_the_project_does() {
    let definition = entries();
    let Difference::Changed { to, .. } = compare_with(
        &definition,
        json!({"fr": null, "es": "Juega", "de": "Spielen"}),
        json!({"es": "Jugar", "fr": "Jouer"}),
    ) else {
        panic!("a change");
    };
    let Value::Object(map) = to else {
        panic!("a map");
    };
    assert_eq!(map.keys().collect::<Vec<_>>(), ["fr", "es", "de"]);
}

#[test]
fn what_roblox_cannot_say_is_unknown() {
    let definition = entries();
    let property = translations(&definition);
    assert_eq!(
        compare(property, &json!({"es": "Jugar"}), &Observed::Unknown),
        Difference::Unknown
    );
    assert_eq!(
        compare(property, &json!({"fr": null}), &Observed::Unknown),
        Difference::Unknown
    );
    assert_eq!(
        compare(property, &json!({"es": "Jugar"}), &observed(json!(["es"]))),
        Difference::Unknown
    );
}

// ------------------------------------------------------------------ the contract

#[test]
fn the_contract_finds_the_pointers_in_the_elements_of_what_it_reads_and_writes() {
    assert_eq!(contract(ENTRIES), []);
    // The key, the value and the flag are fields of the elements of the list the property reads, and the
    // key and the value of the one it writes.
    assert_eq!(
        contract(&with("key: /locale,", "key: /locales,")),
        [
            pair("unknown-pointer", "properties.translations.as-list.key"),
            pair(
                "unknown-write-pointer",
                "properties.translations.as-list.key"
            ),
        ]
    );
    assert_eq!(
        contract(&with("value: /translationText,", "value: /text,")),
        [
            pair("unknown-pointer", "properties.translations.as-list.value"),
            pair(
                "unknown-write-pointer",
                "properties.translations.as-list.value"
            ),
        ]
    );
    // The flag is written and never read.
    assert_eq!(
        contract(&with("delete: /delete,", "delete: /remove,")),
        [pair(
            "unknown-write-pointer",
            "properties.translations.as-list.delete"
        )]
    );
}

#[test]
fn the_contract_says_a_map_kept_as_a_list_is_a_list_on_the_wire() {
    // What it reads and writes is a list where the spec types it.
    let found = contract(&with(
        "    read: item:/translations\n",
        "    read: item:/identifier\n",
    ));
    assert!(
        found.contains(&pair("bad-read", "properties.translations.read")),
        "{found:?}"
    );
    let found = contract(&with(
        "write: [create:/entries/0/translations, main:/entries/0/translations, deletions:/entries/0/translations]",
        "write: [create:/entries/0/metadata, main:/entries/0/metadata, deletions:/entries/0/metadata]",
    ));
    assert!(
        found.iter().any(|(kind, location)| kind == "bad-write"
            && location.starts_with("properties.translations.write")),
        "{found:?}"
    );
}

#[test]
fn the_contract_names_a_map_kept_as_a_list_and_a_plain_merged_map_in_their_own_words() {
    let spec = Spec::embedded().unwrap();
    // A map that Roblox keeps as a list, read where the spec says an object.
    let definition = Definition::from_yaml_str(&with(
        "    read: item:/translations
",
        "    read: item:/identifier
",
    ))
    .unwrap();
    let said = validate(&definition, &spec);
    let problem = said.iter().find(|p| p.kind == "bad-read").unwrap();
    assert!(
        problem.message.starts_with(
            "a property that is merged into is a map kept as a list by Roblox, and `/identifier` is "
        ),
        "{}",
        problem.message
    );
    // The same property without `as-list` is a plain merged map, which the spec shows as a list: the
    // message it always had, in the response and in the request.
    let plain = with(
        "    as-list: { key: /locale, value: /translationText, delete: /delete, delete-in: deletions }
",
        "",
    );
    let said = validate(&Definition::from_yaml_str(&plain).unwrap(), &spec);
    let read = said.iter().find(|p| p.kind == "bad-read").unwrap();
    assert!(
        read.message
            .starts_with("a property that is merged into is a map, and `/translations` is "),
        "{}",
        read.message
    );
    let write = said.iter().find(|p| p.kind == "bad-write").unwrap();
    assert!(
        write.message.starts_with(
            "a property that is merged into is a map, and `/entries/0/translations` is "
        ),
        "{}",
        write.message
    );
}

#[test]
fn a_map_merged_into_that_is_not_kept_as_a_list_is_still_a_map_on_the_wire() {
    // The scoring configuration's weights are the other `merge` property: a map, read and written as one.
    let weights = builtin_definition("scoringConfiguration").unwrap().unwrap();
    assert_eq!(validate(&weights, &Spec::embedded().unwrap()), []);
    assert!(
        weights
            .property("customSignalWeights")
            .unwrap()
            .as_list
            .is_none()
    );
}

// ---------------------------------------------- a deletion carries the text Roblox has (round 25)

fn held(map: Value, live: Value) -> Value {
    let definition = entries();
    let mut values = vec![("translations".to_owned(), map)];
    carry_held_text(
        &definition,
        &mut values,
        &[("translations".to_owned(), live)],
    );
    values.remove(0).1
}

/// The live run of 2026-12-03 (E4): a deletion needs the translation's text. A `null` for a locale that
/// Roblox has becomes a deletion that carries the text; one for a locale it has no text for stays plain.
#[test]
fn a_deletion_takes_the_text_roblox_has_and_only_that() {
    let marked = held(
        json!({"es": null, "fr": null, "de": "Hallo"}),
        json!({"es": "Buenas", "de": "Hallo"}),
    );
    assert_eq!(
        marked,
        json!({"es": {"delete": "Buenas"}, "fr": null, "de": "Hallo"})
    );
}

/// A property whose `as-list` has no deletion flag is left alone, and so is a value that is not a map.
#[test]
fn a_map_without_a_deletion_flag_is_not_changed() {
    let text = with(
        AS_LIST,
        "as-list: { key: /locale, value: /translationText }",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let mut values = vec![("translations".to_owned(), json!({"es": "Hola"}))];
    carry_held_text(
        &definition,
        &mut values,
        &[("translations".to_owned(), json!({"es": "Hola"}))],
    );
    assert_eq!(values[0].1, json!({"es": "Hola"}));
}

/// `judged-by-read` is read on create and update targets, and needs `failed`; a removal refuses it.
#[test]
fn judged_by_read_is_read_and_refused_where_it_means_nothing() {
    let definition = entries();
    assert!(definition.create.as_ref().unwrap().judged_by_read);
    assert!(definition.update[0].1.judged_by_read);
    assert!(matches!(&definition.remove, RemoveDef::Call(c) if !c.judged_by_read));
    let (location, message) = parse_err(&with(
        "  failed: /failedEntriesAndTranslations\n  judged-by-read: true\n  fixed:\n    /entries/0/identifier/entryFormat: Legacy\n",
        "  judged-by-read: true\n  fixed:\n    /entries/0/identifier/entryFormat: Legacy\n",
    ));
    assert!(location.ends_with("judged-by-read"), "{location}");
    assert!(message.contains("needs `failed`"), "{message}");
    let (location, _) = parse_err(&with("  caution:", "  judged-by-read: true\n  caution:"));
    assert!(location.ends_with("judged-by-read"), "{location}");
}

// ------------------------------------------------------------------ the entries taken away in a call of their own

#[test]
fn delete_in_names_an_update_target_the_property_is_written_to() {
    let at = "properties.translations.as-list.delete-in";
    // A target that does not exist.
    let (location, message) = parse_err(&with("delete-in: deletions", "delete-in: nowhere"));
    assert_eq!(location, at);
    assert!(message.contains("no update target `nowhere`"), "{message}");
    // `create` has nothing to take away.
    let (location, message) = parse_err(&with("delete-in: deletions", "delete-in: create"));
    assert_eq!(location, at);
    assert!(message.contains("not `create`"), "{message}");
    // A target the property is not written to.
    let (location, message) = parse_err(&with(", deletions:/entries/0/translations]", "]"));
    assert_eq!(location, at);
    assert!(message.contains("must be written to it"), "{message}");
    // Without a flag there is nothing to take away.
    let (location, message) = parse_err(&with(
        "delete: /delete, delete-in: deletions",
        "delete-in: deletions",
    ));
    assert_eq!(location, at);
    assert!(message.contains("no `delete` flag"), "{message}");
    // The entries with a text need a call of their own too.
    let (location, message) = parse_err(&with(
        "write: [create:/entries/0/translations, main:/entries/0/translations, deletions:/entries/0/translations]",
        "write: [create:/entries/0/translations, deletions:/entries/0/translations]",
    ));
    assert_eq!(location, at);
    assert!(message.contains("another update target"), "{message}");
}

#[test]
fn the_contract_accepts_the_built_in_call_that_takes_translations_away() {
    let found = contract(ENTRIES);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn without_delete_in_one_call_carries_the_entries_set_and_the_ones_taken_away() {
    // The definition as it was: both in the one call, in the order of the map.
    let one_call =
        with(", delete-in: deletions", "").replace(", deletions:/entries/0/translations]", "]");
    let definition = Definition::from_yaml_str(&one_call).unwrap();
    let (calls, left) = plan_update(
        &definition,
        &[(
            "translations".to_owned(),
            json!({"fr": null, "es": "Juega"}),
        )],
        &ParamContext {
            id: Some("3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10/Play/Menu/Play"),
            experience_id: Some("5"),
            ..ParamContext::default()
        },
    )
    .unwrap();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(calls.len(), 1);
    let WriteBody::Json(body) = &calls[0].body else {
        panic!("a JSON body");
    };
    assert_eq!(
        body["entries"][0]["translations"],
        json!([
            {"locale": "fr", "delete": true},
            {"locale": "es", "translationText": "Juega"}
        ])
    );
}
