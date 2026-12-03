//! Tests for an ID that is made of several pieces ("A list over a map's members" and "A create the list
//! shows under another ID" in `docs/13`): a list's `id` written as a list of pointers and `$key`, joined
//! by `/`; the key of a member kept as a field of the item (`keep: { name: $key }`); and a create whose
//! `id` is the project's values of some properties, joined the same way. What loading accepts, what the
//! contract check says of each, and the ID a create makes.
//!
//! The definitions are the built-in custom signal with one change each, so what a test says is what
//! the change does.

use rollout_spec::Spec;
use serde_json::json;

use super::*;

const SIGNALS: &str = include_str!("../../../resources/custom-signal.yml");

fn with(from: &str, to: &str) -> String {
    assert!(SIGNALS.contains(from), "`{from}` is not in the definition");
    SIGNALS.replacen(from, to, 1)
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

const ID: &str = "id: [/scoringConfiguration, $key]";
const CREATE_ID: &str = "id: [$property.scoringConfiguration, $property.name]";

// ------------------------------------------------------------------ the list's id

#[test]
fn an_id_written_as_a_list_is_its_pieces_in_order() {
    let list = Definition::from_yaml_str(SIGNALS).unwrap().list.unwrap();
    assert_eq!(
        list.id.parts(),
        [
            IdPart::Pointer("/scoringConfiguration".to_owned()),
            IdPart::Key
        ]
    );
    assert!(list.id.uses_key());
    assert!(list.over_members());
    // Not one pointer: there is none to point at.
    assert_eq!(list.id.as_pointer(), None);
    assert_eq!(list.id, "[/scoringConfiguration, $key]");
}

#[test]
fn an_id_written_as_one_piece_is_what_it_was() {
    let by_pointer = ListId::pointer("/id");
    assert_eq!(by_pointer.as_pointer(), Some("/id"));
    assert!(!by_pointer.uses_key());
    assert_eq!(by_pointer, "/id");
    let by_key = ListId::key();
    assert_eq!(by_key.as_pointer(), None);
    assert!(by_key.uses_key());
    assert_eq!(by_key, "$key");
    // The built-in kinds that have an ID of one piece still read it as one pointer.
    for definition in builtin().unwrap() {
        let Some(list) = &definition.list else {
            continue;
        };
        if definition.kind != "customSignal" {
            assert!(list.id.parts().len() == 1, "{}", definition.kind);
        }
    }
}

#[test]
fn an_id_that_is_a_list_joins_two_or_more_pieces() {
    let (location, message) = parse_err(&with(ID, "id: [$key]"));
    assert_eq!(location, "list.id");
    assert_eq!(
        message,
        "an `id` written as a list joins two or more pieces; write one piece alone"
    );
    let (location, _) = parse_err(&with(ID, "id: []"));
    assert_eq!(location, "list.id");
}

#[test]
fn a_piece_is_a_pointer_or_the_key_and_the_key_is_one_piece_at_most() {
    let (location, message) = parse_err(&with(ID, "id: [/scoringConfiguration, 3]"));
    assert_eq!(location, "list.id[1]");
    assert!(
        message.starts_with("expected a JSON pointer such as /id, or `$key`"),
        "{message}"
    );
    let (location, message) = parse_err(&with(ID, "id: [/scoringConfiguration, name]"));
    assert_eq!(location, "list.id[1]");
    assert!(message.contains("expected a JSON pointer"), "{message}");
    let (location, message) = parse_err(&with(ID, "id: [$key, $key]"));
    assert_eq!(location, "list.id[1]");
    assert!(
        message.contains("one piece of an `id` at most"),
        "{message}"
    );
}

#[test]
fn a_pointer_that_names_a_member_by_id_is_no_piece() {
    // A `$id` segment names a member by the item's ID, which the item has not got yet.
    let (location, _) = parse_err(&with(ID, "id: [/scoringConfiguration, /a/$id]"));
    assert_eq!(location, "list.id[1]");
}

// ------------------------------------------------------------------ the key, kept

#[test]
fn the_key_of_a_member_is_kept_as_a_field_when_the_items_are_members() {
    let list = Definition::from_yaml_str(SIGNALS).unwrap().list.unwrap();
    assert_eq!(
        list.keep,
        [
            ("scoringConfiguration".to_owned(), "/id".to_owned()),
            ("signalName".to_owned(), "$key".to_owned()),
        ]
    );
}

#[test]
fn a_key_is_kept_only_where_the_items_are_members() {
    // `id` has no `$key`, so the items are elements of an array, which have no key to keep.
    let (location, message) = parse_err(&with(ID, "id: [/scoringConfiguration, /description]"));
    assert_eq!(location, "list.keep.signalName");
    assert!(
        message.contains("`$key`") && message.contains("`id` uses `$key`"),
        "{message}"
    );
}

#[test]
fn a_key_is_kept_in_a_list_in_groups_as_a_list_in_groups_keeps_a_field() {
    // `keep` still needs `groups`, whatever it keeps.
    let list = "list:\n  op: GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}\n  params: { universeId: $experience.id }\n  items: /scoringConfigurations\n  keep: { key: $key }\n  id: $key\n";
    let text = SIGNALS.replace(
        &SIGNALS[SIGNALS.find("list:\n").unwrap()
            ..SIGNALS.find("# No operation reads one signal").unwrap()],
        list,
    );
    let (location, message) = parse_err(&text);
    assert_eq!(location, "list.keep");
    assert!(message.contains("`keep` needs `groups`"), "{message}");
}

#[test]
fn the_contract_types_a_kept_key_as_text_and_refuses_one_that_hides_a_field() {
    assert_eq!(contract(SIGNALS), []);
    // The member has a field called `name` already: a kept member of that name would hide it.
    let found = contract(&with("signalName: $key", "name: $key"));
    assert!(
        found.contains(&pair("bad-list", "list.keep.name")),
        "{found:?}"
    );
}

// ------------------------------------------------------------------ the list's id, against the spec

#[test]
fn every_pointer_piece_is_checked_in_the_item_the_kept_names_are_fields_of() {
    let found = contract(&with(ID, "id: [/scoringConfigurationX, $key]"));
    assert!(
        found.contains(&pair("unknown-pointer", "list.id[0]")),
        "{found:?}"
    );
    // The kept name is a field of the item, so a piece may name it.
    assert_eq!(contract(&with(ID, "id: [/scoringConfiguration, $key]")), []);
}

#[test]
fn the_key_in_an_id_needs_the_spec_to_type_the_items_as_an_object() {
    // `/id` of a configuration is text, not a map of members.
    let found = contract(&with("items: /customSignals", "items: /id"));
    assert!(found.contains(&pair("bad-list", "list.id")), "{found:?}");
}

// ------------------------------------------------------------------ the create's id

#[test]
fn a_create_may_make_the_new_ids_of_the_projects_values() {
    let create = Definition::from_yaml_str(SIGNALS).unwrap().create.unwrap();
    assert_eq!(create.id, None);
    assert_eq!(create.id_from, ["scoringConfiguration", "name"]);
    // One expression written alone is one piece.
    let one = Definition::from_yaml_str(&with(CREATE_ID, "id: $property.name"))
        .unwrap()
        .create
        .unwrap();
    assert_eq!(one.id_from, ["name"]);
    // A pointer is what it was, and takes no property.
    let pointer = Definition::from_yaml_str(&with(CREATE_ID, "id: /scoringConfiguration/id"))
        .unwrap()
        .create
        .unwrap();
    assert_eq!(pointer.id.as_deref(), Some("/scoringConfiguration/id"));
    assert!(pointer.id_from.is_empty());
}

#[test]
fn a_piece_of_a_create_id_is_a_property_written_once() {
    let (location, message) = parse_err(&with(
        CREATE_ID,
        "id: [$property.scoringConfiguration, /scoringConfiguration/id]",
    ));
    assert_eq!(location, "create.id[1]");
    assert!(
        message.starts_with("expected `$property.<name>`"),
        "{message}"
    );
    let (location, message) = parse_err(&with(CREATE_ID, "id: [$property.name, $property.name]"));
    assert_eq!(location, "create.id[1]");
    assert!(
        message.contains("one piece of an `id` at most"),
        "{message}"
    );
    let (location, _) = parse_err(&with(CREATE_ID, "id: []"));
    assert_eq!(location, "create.id");
}

#[test]
fn an_update_target_and_a_removal_have_no_id_to_make() {
    let (location, message) = parse_err(&with(
        "    body: json\n    # The document does not say what an update does",
        "    body: json\n    id: [$property.name]\n    # The document does not say what an update does",
    ));
    assert_eq!(location, "update.main.id");
    assert_eq!(message, "`id` is only allowed on `create`");
    let (location, _) = parse_err(&with(
        "  body: none\n  caution:",
        "  body: none\n  id: [$property.name]\n  caution:",
    ));
    assert_eq!(location, "remove.id");
}

#[test]
fn a_create_id_is_checked_against_the_properties_and_the_lists_id() {
    // A property the kind has not got.
    let found = contract(&with(
        CREATE_ID,
        "id: [$property.scoringConfiguration, $property.nam]",
    ));
    assert!(
        found.contains(&pair("unknown-property", "create.id[1]")),
        "{found:?}"
    );
    // The right number of pieces, each the property that reads the piece of the list's `id` at that
    // place: the ID the create records is the ID the list gives.
    let swapped = contract(&with(
        CREATE_ID,
        "id: [$property.name, $property.scoringConfiguration]",
    ));
    assert!(
        swapped.contains(&pair("bad-id", "create.id[0]")),
        "{swapped:?}"
    );
    assert!(
        swapped.contains(&pair("bad-id", "create.id[1]")),
        "{swapped:?}"
    );
    let fewer = contract(&with(CREATE_ID, "id: $property.name"));
    assert!(fewer.contains(&pair("bad-id", "create.id")), "{fewer:?}");
    // A property that no create sends is no piece of the ID it makes.
    let note = "  note:\n    type: string\n    read: item:/signalName\n    write: main:/signalConfiguration/description\n";
    let unsent = contract(
        &with(
            CREATE_ID,
            "id: [$property.scoringConfiguration, $property.note]",
        )
        .replacen("  description:\n", &format!("{note}  description:\n"), 1),
    );
    assert!(
        unsent.contains(&pair("bad-id", "create.id[1]")),
        "{unsent:?}"
    );
    // The item's ID is its label when the kind says so: the create has none of its own to make.
    let named = contract(&format!("id: label\n{SIGNALS}"));
    assert!(named.contains(&pair("bad-id", "create.id")), "{named:?}");
}

// ------------------------------------------------------------------ what a create makes

fn values(definition: &Definition, items: &[(&str, serde_json::Value)]) -> ContextValues {
    items
        .iter()
        .map(|(name, value)| property_value(definition, name, value))
        .collect()
}

#[test]
fn the_new_id_is_the_projects_values_joined_by_a_slash_in_the_order_written() {
    let definition = Definition::from_yaml_str(SIGNALS).unwrap();
    let held = values(
        &definition,
        &[
            ("scoringConfiguration", json!("cfg-1")),
            ("name", json!("skill")),
        ],
    );
    let context = ParamContext {
        experience_id: Some("5"),
        context: &held,
        ..ParamContext::default()
    };
    let desired = vec![
        ("name".to_owned(), json!("skill")),
        ("scoringConfiguration".to_owned(), json!("cfg-1")),
    ];
    let (call, _) = plan_create(&definition, &desired, &context).unwrap();
    // The order is the one the definition writes, whatever order the project gave the values in.
    assert_eq!(call.new_id.as_deref(), Some("cfg-1/skill"));
    // A name that holds the joiner is the name: the first piece is an ID that has none.
    let slashed = values(
        &definition,
        &[
            ("scoringConfiguration", json!("cfg-1")),
            ("name", json!("a/b")),
        ],
    );
    let context = ParamContext {
        experience_id: Some("5"),
        context: &slashed,
        ..ParamContext::default()
    };
    let (call, _) = plan_create(&definition, &desired, &context).unwrap();
    assert_eq!(call.new_id.as_deref(), Some("cfg-1/a/b"));
}

#[test]
fn a_create_cannot_be_built_without_a_value_for_every_piece() {
    let definition = Definition::from_yaml_str(SIGNALS).unwrap();
    let held = values(&definition, &[("scoringConfiguration", json!("cfg-1"))]);
    let context = ParamContext {
        experience_id: Some("5"),
        context: &held,
        ..ParamContext::default()
    };
    let error = plan_create(
        &definition,
        &[("scoringConfiguration".to_owned(), json!("cfg-1"))],
        &context,
    )
    .unwrap_err();
    assert!(error.contains("the new item's ID"), "{error}");
    assert!(error.contains("`$property.name`"), "{error}");
}

#[test]
fn a_create_that_names_no_properties_says_no_id() {
    // A create whose ID is a pointer in the answer, as every other kind's, makes none of its own.
    let definition = builtin()
        .unwrap()
        .into_iter()
        .find(|d| d.kind == "playerAttribute")
        .unwrap();
    let context = ParamContext {
        experience_id: Some("5"),
        ..ParamContext::default()
    };
    let (call, _) = plan_create(
        &definition,
        &[("name".to_owned(), json!("skill"))],
        &context,
    )
    .unwrap();
    assert_eq!(call.new_id, None);
    assert_eq!(
        call.id_pointer.as_deref(),
        Some("/playerAttributeDefinition/id")
    );
}
