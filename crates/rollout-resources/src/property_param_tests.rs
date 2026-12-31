//! Tests for "A property's value in a parameter" in `docs/13`: `$property.<name>` in the `params` of
//! `create`, an update target and `remove`, which takes the value of one of the kind's properties.
//! The definitions here are written inline over the pinned spec's per-language thumbnail calls;
//! no built-in kind is used.

use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const UPLOAD: &str = "POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/image";
const ALT: &str = "POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/alt-text";
const DELETE: &str = "DELETE gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/{imageId}";

/// A kind of thumbnails of other languages: the language is in the path of every call.
fn text(properties: &str) -> String {
    format!(
        "kind: media\nsection: medias\nparent: experience\nlabel:\n  from: item:/mediaAssetAltText\nlist:\n  op: GET gameinternationalization/v1/game-thumbnails/games/{{gameId}}/images\n  params: {{ gameId: $experience.id }}\n  groups: /data\n  items: /mediaAssets\n  keep: {{ language: /languageCode }}\n  id: /mediaAssetId\ncreate:\n  op: {UPLOAD}\n  params: {{ gameId: $experience.id, languageCode: $property.language }}\n  body: multipart\n  id: /mediaAssetId\nupdate:\n  alt:\n    op: {ALT}\n    params: {{ gameId: $experience.id, languageCode: $property.language }}\n    body: json\n    fixed: {{ /thumbnailId: {{ value: $id, type: integer }} }}\nremove:\n  op: {DELETE}\n  params: {{ gameId: $experience.id, languageCode: $property.language, imageId: $id }}\n  body: none\nproperties:\n{properties}"
    )
}

const PROPERTIES: &str = "  language:\n    type: string\n    read: item:/language\n    recreate: true\n  image:\n    type: file\n    read: item:/mediaAssetId\n    extension: png\n    write: create:/Files\n    recreate: true\n  altText:\n    type: string\n    read: item:/mediaAssetAltText\n    write: alt:/altText\n    default: \"\"\n";

fn media() -> Definition {
    Definition::from_yaml_str(&text(PROPERTIES)).unwrap()
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn problems(definition: &Definition) -> Vec<(String, String)> {
    validate(definition, &Spec::embedded().unwrap())
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect()
}

fn pair(kind: &str, location: &str) -> (String, String) {
    (kind.to_owned(), location.to_owned())
}

/// The values a call is built with: the experience's ID, the item's ID and the properties' values.
fn context<'a>(
    definition: &Definition,
    id: Option<&'a str>,
    values: &[(&str, Value)],
    holder: &'a mut ContextValues,
) -> ParamContext<'a> {
    *holder = values
        .iter()
        .map(|(name, value)| property_value(definition, name, value))
        .collect();
    ParamContext {
        id,
        experience_id: Some("5"),
        parent_id: Some("5"),
        value: None,
        context: holder,
        fresh: &[],
    }
}

fn desired(image: &str) -> Vec<(String, Value)> {
    vec![
        ("language".to_owned(), json!("es")),
        ("image".to_owned(), json!(image)),
    ]
}

// ------------------------------------------------------------------ parsing

#[test]
fn a_property_in_a_parameter_is_parsed_in_create_an_update_target_and_remove() {
    let definition = media();
    let property = ParamValue::Property("language".to_owned());
    let create = definition.create.as_ref().unwrap();
    assert!(
        create
            .params
            .contains(&("languageCode".to_owned(), property.clone()))
    );
    let alt = &definition.update[0].1;
    assert!(
        alt.params
            .contains(&("languageCode".to_owned(), property.clone()))
    );
    let RemoveDef::Call(remove) = &definition.remove else {
        panic!("expected a removal call");
    };
    assert!(
        remove
            .params
            .contains(&("languageCode".to_owned(), property))
    );
    assert!(
        remove
            .params
            .contains(&("imageId".to_owned(), ParamValue::Id))
    );
}

#[test]
fn a_property_name_may_hold_dots_as_it_does_in_the_project() {
    let yaml = text(PROPERTIES).replace("$property.language", "$property.address.language");
    let definition = Definition::from_yaml_str(&yaml).unwrap();
    assert_eq!(
        definition.create.as_ref().unwrap().params[1].1,
        ParamValue::Property("address.language".to_owned())
    );
}

#[test]
fn it_is_refused_in_a_creates_fixed_field_and_in_a_list() {
    // Until 2026-12-02 an update target's `fixed` refused it too, and this was the update's case: it
    // is allowed there now ("In the `fixed` of an update target" below), so the create's takes its
    // place. A create is given the value the project sets, and `write` carries that already.
    for (needle, replacement, location) in [
        (
            "  body: multipart\n  id: /mediaAssetId\nupdate:",
            "  body: multipart\n  id: /mediaAssetId\n  fixed: { /note: { value: $property.language, type: integer } }\nupdate:",
            "create.fixed./note.value",
        ),
        (
            "params: { gameId: $experience.id }\n  groups",
            "params: { gameId: $property.language }\n  groups",
            "list.params.gameId",
        ),
    ] {
        let yaml = text(PROPERTIES).replace(needle, replacement);
        let (found, message) = parse_err(&yaml);
        assert_eq!(found, location);
        assert!(
            message.contains("`$property.<name>` is only allowed in the `params` of"),
            "{message}"
        );
        assert!(
            message.contains("and in the `fixed` of an update target"),
            "{message}"
        );
    }
}

#[test]
fn it_is_refused_in_a_follow_up_and_in_an_order() {
    let follow_up = text(PROPERTIES).replace(
        "    body: json\n    fixed: { /thumbnailId: { value: $id, type: integer } }\n",
        "    body: json\n    fixed: { /thumbnailId: { value: $id, type: integer } }\n    then:\n      op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/alt-text\n      params: { gameId: $experience.id, languageCode: $property.language }\n      body: json\n",
    );
    let (location, message) = parse_err(&follow_up);
    assert_eq!(location, "update.alt.then.params.languageCode");
    assert!(
        message.contains("is only allowed in the `params` of"),
        "{message}"
    );
    let order = format!(
        "{}order:\n  op: POST gameinternationalization/v1/game-thumbnails/games/{{gameId}}/language-codes/{{languageCode}}/images/order\n  params: {{ gameId: $experience.id, languageCode: $property.language }}\n  ids: /mediaAssetIds\n  type: integer\n",
        text(PROPERTIES)
    );
    let (location, message) = parse_err(&order);
    assert_eq!(location, "order.params.languageCode");
    assert!(
        message.contains("is only allowed in the `params` of"),
        "{message}"
    );
}

#[test]
fn the_property_a_create_names_is_written_by_it_and_the_others_are_not() {
    let definition = media();
    let language = definition.property("language").unwrap();
    assert!(language.in_create_params);
    assert!(language.is_written());
    assert_eq!(language.write_targets(), ["create"]);
    // An item is addressed by what it is, in the calls that follow, and that writes nothing.
    let alt = definition.property("altText").unwrap();
    assert!(!alt.in_create_params);
    assert_eq!(alt.write_targets(), ["alt"]);
    // A property that is only read is not written by being named in the path of the removal.
    let yaml = text(PROPERTIES).replace(
        "languageCode: $property.language }\n  body: multipart",
        "languageCode: es }\n  body: multipart",
    );
    let definition = Definition::from_yaml_str(&yaml).unwrap();
    let language = definition.property("language").unwrap();
    assert!(!language.in_create_params);
    assert!(!language.is_written());
    assert!(language.write_targets().is_empty());
}

#[test]
fn a_doubt_and_a_caution_are_about_the_write_a_parameter_makes() {
    let with = |key: &str| {
        text(PROPERTIES).replace(
            "    read: item:/language\n",
            &format!("    read: item:/language\n    {key}: \"Roblox's document says so.\"\n"),
        )
    };
    for key in ["doubt", "caution"] {
        let definition = Definition::from_yaml_str(&with(key)).unwrap();
        let language = definition.property("language").unwrap();
        assert!(
            language.doubt.is_some() || language.caution.is_some(),
            "{key}"
        );
    }
    // Where nothing writes the property, the same sentence is still refused.
    let yaml = with("doubt").replace(
        "languageCode: $property.language }\n  body: multipart",
        "languageCode: es }\n  body: multipart",
    );
    let (location, message) = parse_err(&yaml);
    assert_eq!(location, "properties.language.doubt");
    assert!(message.contains("about a write"), "{message}");
}

// ----------------------------------------------------------------- resolving

#[test]
fn a_property_resolves_to_its_value_as_a_parameter_takes_it() {
    let definition = media();
    let params = definition.create.as_ref().unwrap().params.clone();
    let mut holder = Vec::new();
    let context = context(&definition, None, &[("language", json!("es"))], &mut holder);
    let resolved = resolve_params(&params, &context).unwrap();
    assert_eq!(resolved.get("gameId"), Some(&json!("5")));
    assert_eq!(resolved.get("languageCode"), Some(&json!("es")));
}

#[test]
fn every_kind_of_value_a_path_can_take_is_its_text() {
    let yaml = |kind: &str, extra: &str| {
        text(PROPERTIES).replace(
            "  language:\n    type: string\n",
            &format!("  language:\n    type: {kind}\n{extra}"),
        )
    };
    let enum_values =
        "    values:\n      - { name: spanish, wire: es }\n      - { name: french, wire: fr }\n";
    for (kind, extra, value, expected) in [
        ("string", "", json!("es"), "es"),
        ("integer", "", json!(42), "42"),
        ("number", "", json!(1.5), "1.5"),
        ("boolean", "", json!(true), "true"),
        (
            "time",
            "",
            json!("2026-12-20T18:00:00Z"),
            "2026-12-20T18:00:00Z",
        ),
        // An enum is what the API spells it.
        ("enum", enum_values, json!("spanish"), "es"),
    ] {
        let definition = Definition::from_yaml_str(&yaml(kind, extra)).unwrap();
        let params = definition.create.as_ref().unwrap().params.clone();
        let mut holder = Vec::new();
        let context = context(&definition, None, &[("language", value)], &mut holder);
        let resolved = resolve_params(&params, &context).unwrap();
        assert_eq!(
            resolved.get("languageCode"),
            Some(&json!(expected)),
            "{kind}"
        );
    }
}

#[test]
fn a_property_with_no_value_is_an_error_that_names_it_and_the_parameter() {
    let definition = media();
    let params = definition.create.as_ref().unwrap().params.clone();
    let error = resolve_params(&params, &ParamContext::default()).unwrap_err();
    // `$experience.id` is the first it cannot resolve, so give that one a value.
    assert!(error.contains("$experience.id"), "{error}");
    let context = ParamContext {
        experience_id: Some("5"),
        ..ParamContext::default()
    };
    let error = resolve_params(&params, &context).unwrap_err();
    assert!(error.contains("`$property.language`"), "{error}");
    assert!(error.contains("`languageCode`"), "{error}");
    // A value that could not be had says why.
    let mut holder = vec![property_unavailable(
        "language",
        "Roblox's list no longer has it",
    )];
    let context = ParamContext {
        experience_id: Some("5"),
        context: &mut holder,
        ..ParamContext::default()
    };
    let error = resolve_params(&params, &context).unwrap_err();
    assert!(error.contains("Roblox's list no longer has it"), "{error}");
    assert!(error.contains("`$property.language`"), "{error}");
}

#[test]
fn a_value_with_no_text_has_none_to_give() {
    let definition = media();
    let (name, value) = property_value(&definition, "language", &Value::Null);
    assert_eq!(name, "property.language");
    assert!(value.is_err());
    let (_, value) = property_value(&definition, "language", &json!({"a": 1}));
    assert!(value.is_err());
}

#[test]
fn what_the_calls_of_a_kind_name_is_found_in_their_parameters() {
    let definition = media();
    assert_eq!(create_property_params(&definition), ["language"]);
    assert_eq!(item_property_params(&definition, "alt"), ["language"]);
    assert_eq!(item_property_params(&definition, "remove"), ["language"]);
    assert!(item_property_params(&definition, "nothing").is_empty());
    assert!(
        create_property_params(
            &Definition::from_yaml_str(&text(PROPERTIES).replace(
                "languageCode: $property.language }\n  body: multipart",
                "languageCode: es }\n  body: multipart"
            ))
            .unwrap()
        )
        .is_empty()
    );
}

// ------------------------------------------------------------------ calls

#[test]
fn the_create_puts_the_language_in_its_path_and_the_file_in_its_form() {
    let definition = media();
    let mut holder = Vec::new();
    let context = context(&definition, None, &[("language", json!("es"))], &mut holder);
    let (call, left) = plan_create(&definition, &desired("art/hero.png"), &context).unwrap();
    assert_eq!(call.op, UPLOAD);
    assert_eq!(call.params.get("gameId"), Some(&json!("5")));
    assert_eq!(call.params.get("languageCode"), Some(&json!("es")));
    assert_eq!(
        call.body,
        WriteBody::Multipart {
            fields: vec![],
            files: vec![FilePart {
                field: "Files".to_owned(),
                property: "image".to_owned(),
                path: "art/hero.png".to_owned(),
            }],
        }
    );
    // The language is carried by the call, in its path: nothing is left to write after it.
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(call.properties, ["language", "image"]);
    assert_eq!(call.id_pointer.as_deref(), Some("/mediaAssetId"));
}

/// The fifteenth reading's finding 2: the create carries `language` in its path, and a property
/// marked `money` is carried by the call that names it in a parameter as much as by one that puts it in
/// its body, so the call commits money, and apply holds it without `--allow-spending`.
#[test]
fn a_create_that_carries_a_money_property_only_in_a_parameter_commits_money() {
    let priced = PROPERTIES.replace(
        "  language:\n    type: string\n",
        "  language:\n    type: string\n    money: true\n",
    );
    let priced = Definition::from_yaml_str(&text(&priced)).unwrap();
    let mut holder = Vec::new();
    let given = context(&priced, None, &[("language", json!("es"))], &mut holder);
    let (call, _) = plan_create(&priced, &desired("art/hero.png"), &given).unwrap();
    assert!(call.spends_money);
    // Marked for some values only, it holds the create when the value is one of them and not otherwise.
    let some = PROPERTIES.replace(
        "  language:\n    type: string\n",
        "  language:\n    type: enum\n    money: [spanish]\n    values:\n      - { name: spanish, wire: es }\n      - { name: french, wire: fr }\n",
    );
    let some = Definition::from_yaml_str(&text(&some)).unwrap();
    for (language, spends) in [("spanish", true), ("french", false)] {
        let values = vec![
            ("language".to_owned(), json!(language)),
            ("image".to_owned(), json!("art/hero.png")),
        ];
        let mut holder = Vec::new();
        let given = context(&some, None, &[("language", json!(language))], &mut holder);
        let (call, _) = plan_create(&some, &values, &given).unwrap();
        assert_eq!(call.spends_money, spends, "{language}");
    }
    // Not marked, the create commits nothing.
    let definition = media();
    let mut holder = Vec::new();
    let given = context(&definition, None, &[("language", json!("es"))], &mut holder);
    let (call, _) = plan_create(&definition, &desired("art/hero.png"), &given).unwrap();
    assert!(!call.spends_money);
}

#[test]
fn what_the_create_cannot_carry_is_left_for_the_calls_after_it() {
    let definition = media();
    let mut values = desired("art/hero.png");
    values.push(("altText".to_owned(), json!("Harbor")));
    let mut holder = Vec::new();
    let context = context(&definition, None, &[("language", json!("es"))], &mut holder);
    let (_, left) = plan_create(&definition, &values, &context).unwrap();
    assert_eq!(left, ["altText"]);
}

#[test]
fn a_create_without_the_language_cannot_be_built() {
    let definition = media();
    let context = ParamContext {
        experience_id: Some("5"),
        ..ParamContext::default()
    };
    let error = plan_create(
        &definition,
        &[("image".to_owned(), json!("art/hero.png"))],
        &context,
    )
    .unwrap_err();
    assert!(error.contains("`$property.language`"), "{error}");
}

#[test]
fn the_alt_text_call_names_the_language_in_its_path_and_the_thumbnail_as_a_number() {
    let definition = media();
    let mut holder = Vec::new();
    let context = context(
        &definition,
        Some("555"),
        &[("language", json!("es"))],
        &mut holder,
    );
    let changed = vec![("altText".to_owned(), json!("Puerto"))];
    let (calls, left) = plan_update(&definition, &changed, &context).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.op, ALT);
    assert_eq!(call.params.get("gameId"), Some(&json!("5")));
    assert_eq!(call.params.get("languageCode"), Some(&json!("es")));
    // The list gives the ID as text and the body takes a number: the definition bridges them.
    assert_eq!(
        call.body,
        WriteBody::Json(json!({"thumbnailId": 555, "altText": "Puerto"}))
    );
    assert_eq!(call.properties, ["altText"]);
}

#[test]
fn the_removal_names_the_language_and_the_thumbnail_in_its_path() {
    let definition = media();
    let mut holder = Vec::new();
    let context = context(
        &definition,
        Some("555"),
        &[("language", json!("es"))],
        &mut holder,
    );
    let call = plan_remove(&definition, &context).unwrap().unwrap();
    assert_eq!(call.op, DELETE);
    assert_eq!(call.params.get("languageCode"), Some(&json!("es")));
    assert_eq!(call.params.get("imageId"), Some(&json!("555")));
    assert_eq!(call.body, WriteBody::None);
}

// ----------------------------------------------------------------- contract

#[test]
fn the_definition_matches_the_pinned_spec_including_its_parameters() {
    assert_eq!(problems(&media()), []);
}

#[test]
fn a_property_the_kind_does_not_have_is_a_problem_wherever_it_is_named() {
    let yaml = text(PROPERTIES).replace("$property.language", "$property.lang");
    let definition = Definition::from_yaml_str(&yaml).unwrap();
    let found = problems(&definition);
    for location in [
        "create.params.languageCode",
        "update.alt.params.languageCode",
        "remove.params.languageCode",
    ] {
        assert!(
            found.contains(&pair("unknown-property", location)),
            "{location}: {found:?}"
        );
    }
}

#[test]
fn what_the_project_sets_for_a_create_is_not_read_only_and_is_a_plain_value() {
    let read_only = text(PROPERTIES).replace(
        "    read: item:/language\n    recreate: true\n",
        "    read: item:/language\n    read-only: true\n",
    );
    let definition = Definition::from_yaml_str(&read_only).unwrap();
    let found = problems(&definition);
    assert!(
        found.contains(&pair("bad-expression", "create.params.languageCode")),
        "{found:?}"
    );
    // The call after the create names the item as it is, and a read-only property is that.
    assert!(
        !found.iter().any(|(_, at)| at.starts_with("update.")),
        "{found:?}"
    );
    // A file, or a list, is not text.
    let file = text(PROPERTIES).replace(
        "  language:\n    type: string\n    read: item:/language\n    recreate: true\n",
        "  language:\n    type: json\n    read: item:/language\n",
    );
    let definition = Definition::from_yaml_str(&file).unwrap();
    let found = problems(&definition);
    assert!(
        found.contains(&pair("bad-expression", "create.params.languageCode")),
        "{found:?}"
    );
    assert!(
        found.contains(&pair("bad-expression", "remove.params.languageCode")),
        "{found:?}"
    );
}

#[test]
fn a_create_cannot_name_a_property_that_has_a_default() {
    let yaml = text(PROPERTIES).replace(
        "    read: item:/language\n    recreate: true\n",
        "    read: item:/language\n    recreate: true\n    default: en\n",
    );
    let definition = Definition::from_yaml_str(&yaml).unwrap();
    let found = problems(&definition);
    assert_eq!(
        found,
        [pair("bad-expression", "create.params.languageCode")]
    );
}

#[test]
fn a_call_on_an_existing_item_names_a_property_that_is_read_and_not_changed_by_a_call() {
    // No read: the item's own value is not known.
    let no_read = text(PROPERTIES).replace(
        "    read: item:/language\n    recreate: true\n",
        "    recreate: true\n",
    );
    let definition = Definition::from_yaml_str(&no_read).unwrap();
    let found = problems(&definition);
    assert!(
        found.contains(&pair("bad-expression", "update.alt.params.languageCode")),
        "{found:?}"
    );
    assert!(
        found.contains(&pair("bad-expression", "remove.params.languageCode")),
        "{found:?}"
    );
    // Written by an update target: the call that names the item could not tell old from new.
    let written = text(PROPERTIES).replace(
        "    read: item:/language\n    recreate: true\n",
        "    read: item:/language\n    write: alt:/altText\n",
    );
    let definition = Definition::from_yaml_str(&written).unwrap();
    let found = problems(&definition);
    assert!(
        found.contains(&pair("bad-expression", "update.alt.params.languageCode")),
        "{found:?}"
    );
}

#[test]
fn recreate_accepts_a_property_the_create_carries_in_a_parameter() {
    // `language` is not written into the body, and the create carries it all the same.
    assert_eq!(problems(&media()), []);
    // Without the create naming it, nothing carries it, and replacing the item would not set it.
    let yaml = text(PROPERTIES).replace(
        "languageCode: $property.language }\n  body: multipart",
        "languageCode: es }\n  body: multipart",
    );
    let definition = Definition::from_yaml_str(&yaml).unwrap();
    assert!(
        problems(&definition).contains(&pair("bad-write", "properties.language.recreate")),
        "{:?}",
        problems(&definition)
    );
}

#[test]
fn it_is_refused_in_a_source_a_wait_and_an_import() {
    let source = format!(
        "{}read:\n  language:\n    op: GET gameinternationalization/v1/source-language/games/{{gameId}}\n    params: {{ gameId: $property.language }}\n",
        text(PROPERTIES)
    );
    let wait = text(PROPERTIES).replace(
        "  body: multipart\n  id: /mediaAssetId\n",
        "  body: multipart\n  id: /mediaAssetId\n  wait:\n    op: GET gameinternationalization/v1/source-language/games/{gameId}\n    params: { gameId: $property.language }\n    operation: /mediaAssetId\n    param: gameId\n    done: /languageCode\n",
    );
    let import = text(PROPERTIES).replace(
        "    extension: png\n    write: create:/Files\n",
        "    extension: png\n    write: create:/Files\n    import:\n      - op: GET apis/asset-delivery-api/v1/assetId/{assetId}\n        params: { assetId: $property.language }\n        location: /location\n",
    );
    for (yaml, location) in [
        (source, "read.language.params.gameId"),
        (wait, "create.wait.params.gameId"),
        (import, "properties.image.import[0].params.assetId"),
    ] {
        let (found, message) = parse_err(&yaml);
        assert_eq!(found, location);
        assert!(
            message.contains("`$property.<name>` is only allowed in the `params` of"),
            "{message}"
        );
    }
}

// ------------------------------------------------- in the fixed of an update target

const SIGNAL_CREATE: &str = "POST apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}/signals";
const SIGNAL_UPDATE: &str = "PATCH apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}/signals/{signalName}";
const SIGNAL_REMOVE: &str = "DELETE apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}/signals/{signalName}";

/// A kind of custom signals, over the pinned spec's calls: the configuration a signal is in is in the
/// path of every call, in the body of the create (where `write` puts the project's value), and, as
/// the item's own value, in the body of the update (seen live on 2026-12-02: Roblox refuses an update
/// without it).
fn signal_text(update_params: &str, update_fixed: &str) -> String {
    format!(
        "kind: signal
section: signals
parent: experience
id: label
list:
  op: GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{{universeId}}
  params: {{ universeId: $experience.id }}
  groups: /scoringConfigurations
  items: /customSignals
  keep: {{ scoringConfiguration: /id }}
  id: $key
create:
  op: {SIGNAL_CREATE}
  params: {{ scoringConfigurationId: $property.scoringConfiguration }}
  body: json
  fixed: {{ /signalConfiguration/name: $id }}
update:
  main:
    op: {SIGNAL_UPDATE}
    params: {update_params}
    body: json
    whole: true
    fixed: {update_fixed}
remove:
  op: {SIGNAL_REMOVE}
  params: {{ scoringConfigurationId: $property.scoringConfiguration, signalName: $id }}
  body: none
properties:
  scoringConfiguration:
    type: string
    read: item:/scoringConfiguration
    write: create:/scoringConfigurationId
  description:
    type: string
    read: item:/description
    write: [create:/signalConfiguration/description, main:/signalConfiguration/description]
"
    )
}

const SIGNAL_PARAMS: &str =
    "{ scoringConfigurationId: $property.scoringConfiguration, signalName: $id }";
const SIGNAL_FIXED: &str =
    "{ /scoringConfigurationId: $property.scoringConfiguration, /signalConfiguration/name: $id }";

fn signal() -> Definition {
    Definition::from_yaml_str(&signal_text(SIGNAL_PARAMS, SIGNAL_FIXED)).unwrap()
}

/// The same, with the update's path naming the configuration as a constant, so that the body is the
/// only place the update names the property.
fn signal_named_only_in_the_body() -> Definition {
    let params = "{ scoringConfigurationId: cfg-1, signalName: $id }";
    Definition::from_yaml_str(&signal_text(params, SIGNAL_FIXED)).unwrap()
}

fn fixed_property(name: &str) -> FixedValue {
    FixedValue {
        value: ParamValue::Property(name.to_owned()),
        integer: false,
    }
}

#[test]
fn a_property_in_the_fixed_of_an_update_target_is_parsed_beside_the_other_fixed_fields() {
    let definition = signal();
    let (name, update) = &definition.update[0];
    assert_eq!(name, "main");
    assert_eq!(
        update.fixed,
        [
            (
                "/scoringConfigurationId".to_owned(),
                fixed_property("scoringConfiguration")
            ),
            (
                "/signalConfiguration/name".to_owned(),
                FixedValue {
                    value: ParamValue::Id,
                    integer: false
                }
            ),
        ]
    );
    // The create still names the property in its path only, and the property is still the one the
    // create carries: a name in an update's body writes nothing.
    let create = definition.create.as_ref().unwrap();
    assert_eq!(create.fixed.len(), 1);
    let property = definition.property("scoringConfiguration").unwrap();
    assert!(property.in_create_params);
    assert_eq!(property.write_targets(), ["create"]);
}

#[test]
fn it_is_refused_in_the_fixed_of_create_and_remove() {
    let create = signal_text(SIGNAL_PARAMS, SIGNAL_FIXED).replace(
        "  body: json\n  fixed: { /signalConfiguration/name: $id }\nupdate:",
        "  body: json\n  fixed: { /signalConfiguration/name: $id, /scoringConfigurationId: $property.scoringConfiguration }\nupdate:",
    );
    let remove = signal_text(SIGNAL_PARAMS, SIGNAL_FIXED).replace(
        "  body: none\nproperties:",
        "  body: json\n  fixed: { /scoringConfigurationId: $property.scoringConfiguration }\nproperties:",
    );
    for (yaml, location) in [
        (create, "create.fixed./scoringConfigurationId"),
        (remove, "remove.fixed./scoringConfigurationId"),
    ] {
        let (found, message) = parse_err(&yaml);
        assert_eq!(found, location);
        assert!(
            message.contains("`$property.<name>` is only allowed in the `params` of"),
            "{message}"
        );
        assert!(
            message.contains("and in the `fixed` of an update target"),
            "{message}"
        );
    }
}

#[test]
fn it_is_still_refused_in_the_fixed_of_a_follow_up_call_and_of_an_order() {
    let follow_up = signal_text(SIGNAL_PARAMS, SIGNAL_FIXED).replace(
        "    whole: true\n",
        "    whole: true\n    then:\n      op: PATCH apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}/signals/{signalName}\n      params: { scoringConfigurationId: cfg-1, signalName: x }\n      body: json\n      fixed: { /scoringConfigurationId: $property.scoringConfiguration }\n",
    );
    let order = format!(
        "{}order:\n  op: POST gameinternationalization/v1/game-thumbnails/games/{{gameId}}/language-codes/{{languageCode}}/images/order\n  params: {{ gameId: $experience.id, languageCode: es }}\n  fixed: {{ /note: $property.scoringConfiguration }}\n  ids: /mediaAssetIds\n  type: integer\n",
        signal_text(SIGNAL_PARAMS, SIGNAL_FIXED)
    );
    for (yaml, location) in [
        (follow_up, "update.main.then.fixed./scoringConfigurationId"),
        (order, "order.fixed./note"),
    ] {
        let (found, message) = parse_err(&yaml);
        assert_eq!(found, location);
        assert!(
            message.contains("`$property.<name>` is only allowed in the `params` of"),
            "{message}"
        );
    }
}

#[test]
fn the_update_carries_the_items_value_in_its_body_beside_the_other_fixed_fields() {
    let definition = signal();
    let mut holder = Vec::new();
    let context = context(
        &definition,
        Some("skill"),
        &[("scoringConfiguration", json!("cfg-1"))],
        &mut holder,
    );
    let changed = vec![("description".to_owned(), json!("How far apart"))];
    let (calls, left) = plan_update(&definition, &changed, &context).unwrap();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].op, SIGNAL_UPDATE);
    // In the path, as ever, and now in the body too.
    assert_eq!(
        calls[0].params.get("scoringConfigurationId"),
        Some(&json!("cfg-1"))
    );
    assert_eq!(calls[0].params.get("signalName"), Some(&json!("skill")));
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({
            "scoringConfigurationId": "cfg-1",
            "signalConfiguration": {"name": "skill", "description": "How far apart"}
        }))
    );
    // It is a field of the body and no property's change: only the property that changed is written.
    assert_eq!(calls[0].properties, ["description"]);
}

#[test]
fn a_fixed_value_that_names_a_property_may_be_sent_as_a_number() {
    let fixed = "{ /scoringConfigurationId: { value: $property.scoringConfiguration, type: integer }, /signalConfiguration/name: $id }";
    let definition = Definition::from_yaml_str(&signal_text(SIGNAL_PARAMS, fixed)).unwrap();
    assert_eq!(
        definition.update[0].1.fixed[0].1,
        FixedValue {
            value: ParamValue::Property("scoringConfiguration".to_owned()),
            integer: true
        }
    );
    let mut holder = Vec::new();
    let context = context(
        &definition,
        Some("skill"),
        &[("scoringConfiguration", json!("77"))],
        &mut holder,
    );
    let changed = vec![("description".to_owned(), json!("x"))];
    let (calls, _) = plan_update(&definition, &changed, &context).unwrap();
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({
            "scoringConfigurationId": 77,
            "signalConfiguration": {"name": "skill", "description": "x"}
        }))
    );
}

#[test]
fn an_update_with_no_value_for_a_property_its_body_names_cannot_be_built() {
    // The path names a constant, so the body is the call's only use of the property.
    let definition = signal_named_only_in_the_body();
    let context = ParamContext {
        id: Some("skill"),
        experience_id: Some("5"),
        ..ParamContext::default()
    };
    let changed = vec![("description".to_owned(), json!("x"))];
    let error = plan_update(&definition, &changed, &context).unwrap_err();
    assert!(
        error.contains("`$property.scoringConfiguration`"),
        "{error}"
    );
    assert!(error.contains("/scoringConfigurationId"), "{error}");
    // A value that could not be had says why, there as in a parameter.
    let mut holder = vec![property_unavailable(
        "scoringConfiguration",
        "Roblox's list no longer has it",
    )];
    let context = ParamContext {
        id: Some("skill"),
        experience_id: Some("5"),
        context: &mut holder,
        ..ParamContext::default()
    };
    let error = plan_update(&definition, &changed, &context).unwrap_err();
    assert!(error.contains("Roblox's list no longer has it"), "{error}");
}

#[test]
fn what_an_update_names_is_found_in_its_parameters_and_in_its_fixed_fields() {
    // Named in both, it is named once.
    let definition = signal();
    assert_eq!(
        item_property_params(&definition, "main"),
        ["scoringConfiguration"]
    );
    assert_eq!(
        item_property_params(&definition, "remove"),
        ["scoringConfiguration"]
    );
    // Named in the body alone, it is still named: the call is made with the item's value of it.
    let definition = signal_named_only_in_the_body();
    assert_eq!(
        item_property_params(&definition, "main"),
        ["scoringConfiguration"]
    );
    // What only the create names in a parameter is the create's, and an update's body adds none.
    assert_eq!(
        create_property_params(&definition),
        ["scoringConfiguration"]
    );
    assert!(item_property_params(&definition, "nothing").is_empty());
}

#[test]
fn the_definition_matches_the_pinned_spec_with_the_property_in_the_body() {
    assert_eq!(problems(&signal()), []);
    assert_eq!(problems(&signal_named_only_in_the_body()), []);
}

#[test]
fn a_property_the_kind_does_not_have_is_a_problem_in_an_updates_body_too() {
    let fixed = SIGNAL_FIXED.replace("$property.scoringConfiguration", "$property.configuration");
    let definition = Definition::from_yaml_str(&signal_text(SIGNAL_PARAMS, &fixed)).unwrap();
    assert_eq!(
        problems(&definition),
        [pair(
            "unknown-property",
            "update.main.fixed./scoringConfigurationId"
        )]
    );
}

#[test]
fn an_updates_body_names_a_property_that_is_read_and_not_changed_by_a_call() {
    // No read: the item's own value is not known.
    let no_read = signal_text(SIGNAL_PARAMS, SIGNAL_FIXED)
        .replace("    read: item:/scoringConfiguration\n", "");
    let found = problems(&Definition::from_yaml_str(&no_read).unwrap());
    assert!(
        found.contains(&pair(
            "bad-expression",
            "update.main.fixed./scoringConfigurationId"
        )),
        "{found:?}"
    );
    // Written by an update target: the call could not tell the item's value from the project's.
    let written = signal_text(SIGNAL_PARAMS, SIGNAL_FIXED).replace(
        "    write: create:/scoringConfigurationId\n",
        "    write: [create:/scoringConfigurationId, main:/note]\n",
    );
    let found = problems(&Definition::from_yaml_str(&written).unwrap());
    assert!(
        found.contains(&pair(
            "bad-expression",
            "update.main.fixed./scoringConfigurationId"
        )),
        "{found:?}"
    );
    // A list is not text a field can take from a property.
    let json = signal_text(SIGNAL_PARAMS, SIGNAL_FIXED).replace(
        "  scoringConfiguration:\n    type: string\n",
        "  scoringConfiguration:\n    type: json\n",
    );
    let found = problems(&Definition::from_yaml_str(&json).unwrap());
    assert!(
        found.contains(&pair(
            "bad-expression",
            "update.main.fixed./scoringConfigurationId"
        )),
        "{found:?}"
    );
}

#[test]
fn a_definition_built_another_way_cannot_name_a_property_in_the_body_of_any_other_call() {
    let at = |change: &dyn Fn(&mut Definition)| {
        let mut definition = signal();
        change(&mut definition);
        problems(&definition)
    };
    let named = || ("/note".to_owned(), fixed_property("scoringConfiguration"));
    // A create is given the value the project sets, and `write` carries it.
    let found = at(&|d| {
        if let Some(create) = d.create.as_mut() {
            create.fixed.push(named());
        }
    });
    assert!(
        found.contains(&pair("bad-expression", "create.fixed./note")),
        "{found:?}"
    );
    let found = at(&|d| {
        if let RemoveDef::Call(call) = &mut d.remove {
            call.fixed.push(named());
        }
    });
    assert!(
        found.contains(&pair("bad-expression", "remove.fixed./note")),
        "{found:?}"
    );
    let found = at(&|d| {
        d.update[0].1.then = Some(Box::new(ThenDef {
            op: SIGNAL_UPDATE.to_owned(),
            params: vec![
                (
                    "scoringConfigurationId".to_owned(),
                    ParamValue::Literal(json!("cfg-1")),
                ),
                ("signalName".to_owned(), ParamValue::Literal(json!("x"))),
            ],
            body: BodyKind::Json,
            fixed: vec![named()],
            failed: None,
            nothing_to_publish: None,
        }));
    });
    assert!(
        found.contains(&pair("bad-expression", "update.main.then.fixed./note")),
        "{found:?}"
    );
    let found = at(&|d| {
        d.order = Some(OrderDef {
            op: SIGNAL_UPDATE.to_owned(),
            params: Vec::new(),
            fixed: vec![named()],
            ids: "/ids".to_owned(),
            integer: false,
            failed: None,
        });
    });
    assert!(
        found.contains(&pair("bad-expression", "order.fixed./note")),
        "{found:?}"
    );
}

// ------------------------------------------------- only in the calls it is allowed in

/// A follow-up call of the update target `main`, with `$property.scoringConfiguration` in its params.
fn follow_up_naming_a_property() -> ThenDef {
    ThenDef {
        op: SIGNAL_UPDATE.to_owned(),
        params: vec![
            (
                "scoringConfigurationId".to_owned(),
                ParamValue::Property("scoringConfiguration".to_owned()),
            ),
            ("signalName".to_owned(), ParamValue::Literal(json!("x"))),
        ],
        body: BodyKind::Json,
        fixed: Vec::new(),
        failed: None,
        nothing_to_publish: None,
    }
}

/// A wait of the update target `main`, with `$property.scoringConfiguration` in its params.
fn wait_naming_a_property() -> WaitDef {
    WaitDef {
        op:
            "GET apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}"
                .to_owned(),
        params: vec![(
            "scoringConfigurationId".to_owned(),
            ParamValue::Property("scoringConfiguration".to_owned()),
        )],
        operation: "/scoringConfiguration/id".to_owned(),
        param: "scoringConfigurationId".to_owned(),
        done: crate::Done::Flag("/scoringConfiguration/id".to_owned()),
        failed: None,
        unknown_when: None,
    }
}

/// The fifteenth reading's finding 6 (`r6a`): the contract check let `$property.<name>` stand in the
/// `params` of the follow-up call of an update target, because the check asked whether the place
/// began with `update.`, and `update.main.then` does. Loading refuses it there; only a definition
/// built another way gets as far as this check.
#[test]
fn a_definition_built_another_way_cannot_name_a_property_in_the_params_of_an_update_targets_follow_up()
 {
    let mut definition = signal();
    definition.update[0].1.then = Some(Box::new(follow_up_naming_a_property()));
    let found = problems(&definition);
    assert!(
        found.contains(&pair(
            "bad-expression",
            "update.main.then.params.scoringConfigurationId"
        )),
        "{found:?}"
    );
    // The create's follow-up is no place for it either, and was never accepted.
    let mut definition = signal();
    if let Some(create) = definition.create.as_mut() {
        create.then = Some(Box::new(follow_up_naming_a_property()));
    }
    let found = problems(&definition);
    assert!(
        found.contains(&pair(
            "bad-expression",
            "create.then.params.scoringConfigurationId"
        )),
        "{found:?}"
    );
}

/// The same finding (`r6b`), for the `wait` of an update target.
#[test]
fn a_definition_built_another_way_cannot_name_a_property_in_the_params_of_an_update_targets_wait() {
    let mut definition = signal();
    definition.update[0].1.wait = Some(Box::new(wait_naming_a_property()));
    let found = problems(&definition);
    assert!(
        found.contains(&pair(
            "bad-expression",
            "update.main.wait.params.scoringConfigurationId"
        )),
        "{found:?}"
    );
    let mut definition = signal();
    if let Some(create) = definition.create.as_mut() {
        create.wait = Some(Box::new(wait_naming_a_property()));
    }
    let found = problems(&definition);
    assert!(
        found.contains(&pair(
            "bad-expression",
            "create.wait.params.scoringConfigurationId"
        )),
        "{found:?}"
    );
}

/// The check says the same of the one place it is allowed (the target's own `params`) as before, so
/// the exact match does not take that away: the definitions that name a property there load and
/// pass.
#[test]
fn the_params_of_the_update_target_itself_still_take_a_property() {
    assert_eq!(problems(&signal()), []);
    assert_eq!(problems(&media()), []);
}
