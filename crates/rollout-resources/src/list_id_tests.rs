//! Tests for an ID that is made of several pieces ("A list over a map's members" and "A create the list
//! shows under another ID" in `docs/13`): a list's `id` written as a list of pointers and `$key`, joined
//! by `/`; the key of a member kept as a field of the item (`keep: { name: $key }`); and a create whose
//! `id` is the project's values of some properties, joined the same way. What loading accepts, what the
//! contract check says of each, and the ID a create makes.
//!
//! The definitions are the built-in custom signal with one change each, so what a test says is what
//! the change does.

use rbx_web::spec::Spec;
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
    // The built-in kinds that have an ID of one piece still read it as one pointer. A custom signal's is
    // its configuration and its name, and a localization entry's is its table and the three parts of its
    // identifier; a config revision's is its repository and its revision ID.
    for definition in builtin().unwrap() {
        let Some(list) = &definition.list else {
            continue;
        };
        match definition.kind.as_str() {
            "customSignal" => assert_eq!(list.id.parts().len(), 2),
            "localizationEntry" => assert_eq!(list.id.parts().len(), 4),
            "configRevision" => assert_eq!(list.id.parts().len(), 2),
            // An asset quota's is its asset type, its quota type and its period: Roblox sends no `path`.
            "assetQuota" => assert_eq!(list.id.parts().len(), 3),
            _ => assert!(list.id.parts().len() == 1, "{}", definition.kind),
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
    // The member has a field called `name` already: a kept member of that name would hide it. The
    // property that reads the key reads it under that name too, so that the definition loads: the create's
    // ID is still made of the pieces the list's is.
    let found = contract(&with("signalName: $key", "name: $key").replacen(
        "    read: item:/signalName\n    write: create:/signalConfiguration/name",
        "    read: item:/name\n    write: create:/signalConfiguration/name",
        1,
    ));
    assert!(
        found.contains(&pair("bad-list", "list.keep.name")),
        "{found:?}"
    );
}

// ------------------------------------------------------------------ the list's id, against the spec

#[test]
fn every_pointer_piece_is_checked_in_the_item_the_kept_names_are_fields_of() {
    // The property that makes the create's first piece reads the same field, so that the definition
    // loads: the create's ID is still made of the pieces the list's is.
    let found = contract(&with(ID, "id: [/scoringConfigurationX, $key]").replacen(
        "    read: item:/scoringConfiguration\n    write: create:/scoringConfigurationId",
        "    read: item:/scoringConfigurationX\n    write: create:/scoringConfigurationId",
        1,
    ));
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
    // One expression written alone is one piece, against a list whose ID is one piece too (the key).
    let one = Definition::from_yaml_str(
        &with(CREATE_ID, "id: $property.name").replacen(ID, "id: $key", 1),
    )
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

/// The built-in custom signal, changed in code after it has loaded: a definition built another way than
/// from text, which loading never saw. The contract check says what loading says of the same mistake.
fn built_with(change: impl FnOnce(&mut Definition)) -> Vec<(String, String)> {
    let mut definition = Definition::from_yaml_str(SIGNALS).unwrap();
    change(&mut definition);
    validate(&definition, &Spec::embedded().unwrap())
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect()
}

fn create_of(definition: &mut Definition) -> &mut TargetDef {
    definition.create.as_mut().unwrap()
}

#[test]
fn a_create_id_is_checked_against_the_properties_and_the_lists_id() {
    // A property the kind has not got, in a definition built another way (loading refuses it: see
    // `a_create_id_that_does_not_match_the_lists_id_is_refused_when_the_definition_loads`).
    let found =
        built_with(|d| create_of(d).id_from = vec!["scoringConfiguration".into(), "nam".into()]);
    assert!(
        found.contains(&pair("unknown-property", "create.id[1]")),
        "{found:?}"
    );
    // The right number of pieces, each the property that reads the piece of the list's `id` at that
    // place: the ID the create records is the ID the list gives.
    let swapped =
        built_with(|d| create_of(d).id_from = vec!["name".into(), "scoringConfiguration".into()]);
    assert!(
        swapped.contains(&pair("bad-id", "create.id[0]")),
        "{swapped:?}"
    );
    assert!(
        swapped.contains(&pair("bad-id", "create.id[1]")),
        "{swapped:?}"
    );
    let fewer = built_with(|d| create_of(d).id_from = vec!["name".into()]);
    assert!(fewer.contains(&pair("bad-id", "create.id")), "{fewer:?}");
    // The list's `id` uses the key, and the list keeps it nowhere: no property can read it.
    let unkept = built_with(|d| {
        if let Some(list) = d.list.as_mut() {
            list.keep.retain(|(_, pointer)| pointer != "$key");
        }
    });
    assert!(
        unkept.contains(&pair("bad-id", "create.id[1]")),
        "{unkept:?}"
    );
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

// ------------------------------------------------------------------ the pieces of a create's ID, when a definition loads

/// What loading the built-in custom signal with this patch says: the location and the reason of the
/// refusal. A patch that loads is a failure of the test.
fn refused(patch: &serde_json::Value) -> (String, String) {
    match builtin_with_patches(&[("customSignal", patch)]) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        Err(other) => panic!("another error: {other}"),
        Ok(all) => panic!("the patch loaded ({} definitions)", all.len()),
    }
}

/// `r16_patch_breaking_the_id_correspondence_loads_and_binds_an_unlisted_id`. A project patch that puts
/// the list's `id` back to the key alone (the form before the signal's ID was its configuration's and its
/// name together) leaves a create that makes its ID of two properties against a list that gives it of one
/// piece: every create would bind an ID the list never gives. Only the contract check said so, and `plan`
/// and `apply` do not run it. Loading refuses it now.
#[test]
fn a_patch_that_puts_the_lists_id_back_to_the_key_is_refused_when_the_definition_loads() {
    let (location, message) = refused(&json!({"list": {"id": "$key"}}));
    assert_eq!(location, "create.id");
    assert_eq!(
        message,
        "the new item's ID is made of 2 properties and the list's `id` of 1 pieces: they are one ID, so they have as many pieces"
    );
}

#[test]
fn a_patch_that_changes_what_a_piece_reads_is_refused_with_the_piece_and_the_property() {
    // `name` is the second piece of the create's ID, and the list's second piece is the key, kept as
    // `signalName`: a `name` that reads another field no longer makes the ID the list gives.
    let (location, message) =
        refused(&json!({"properties": {"name": {"read": "item:/description"}}}));
    assert_eq!(location, "create.id[1]");
    assert_eq!(
        message,
        "`name` does not read `/signalName` from the item, which is the piece of the list's `id` at this place, so the ID the create records may not be the ID the list gives the item"
    );
}

#[test]
fn a_patch_that_stops_the_list_keeping_the_key_is_refused_where_the_key_is_a_piece() {
    let (location, message) = refused(&json!({"list": {"keep": {"signalName": null}}}));
    assert_eq!(location, "create.id[1]");
    assert_eq!(
        message,
        "the list's `id` uses `$key` here, and the list keeps no field for the key, so no property reads it"
    );
}

#[test]
fn a_create_id_with_pieces_in_another_order_than_the_lists_is_refused_at_the_first_piece_that_differs()
 {
    let (location, message) = parse_err(&with(
        CREATE_ID,
        "id: [$property.name, $property.scoringConfiguration]",
    ));
    assert_eq!(location, "create.id[0]");
    assert_eq!(
        message,
        "`name` does not read `/scoringConfiguration` from the item, which is the piece of the list's `id` at this place, so the ID the create records may not be the ID the list gives the item"
    );
}

#[test]
fn a_create_id_with_more_or_fewer_pieces_than_the_lists_is_refused() {
    let (location, message) = parse_err(&with(CREATE_ID, "id: $property.name"));
    assert_eq!(location, "create.id");
    assert_eq!(
        message,
        "the new item's ID is made of 1 properties and the list's `id` of 2 pieces: they are one ID, so they have as many pieces"
    );
    let (location, message) = parse_err(&with(
        CREATE_ID,
        "id: [$property.scoringConfiguration, $property.name, $property.description]",
    ));
    assert_eq!(location, "create.id");
    assert!(message.contains("made of 3 properties"), "{message}");
}

#[test]
fn a_create_id_that_names_a_property_the_kind_has_not_got_is_refused_with_the_name() {
    let (location, message) = parse_err(&with(
        CREATE_ID,
        "id: [$property.scoringConfiguration, $property.nam]",
    ));
    assert_eq!(location, "create.id[1]");
    assert_eq!(
        message,
        "`nam` is not a property of the kind, so nothing reads `/signalName` from the item, which is the piece of the list's `id` at this place, and the ID the create records may not be the ID the list gives the item"
    );
}

/// The rule is about the two agreeing, not about the built-in order: both sides changed together load.
#[test]
fn a_change_that_moves_both_sides_together_loads() {
    let text = with(
        CREATE_ID,
        "id: [$property.name, $property.scoringConfiguration]",
    )
    .replacen(ID, "id: [$key, /scoringConfiguration]", 1);
    let definition = Definition::from_yaml_str(&text).unwrap();
    assert_eq!(
        definition.list.unwrap().id.parts(),
        [
            IdPart::Key,
            IdPart::Pointer("/scoringConfiguration".to_owned())
        ]
    );
    assert_eq!(
        definition.create.unwrap().id_from,
        ["name", "scoringConfiguration"]
    );
    // And a patch that changes nothing about the ID loads, with the same definition.
    let patch = json!({"properties": {"description": {"doubt": "a sentence"}}});
    assert!(builtin_with_patches(&[("customSignal", &patch)]).is_ok());
}

/// Every built-in kind still loads with the rule in force, and the custom signal still passes the contract
/// check, which keeps saying the same of a definition built another way.
#[test]
fn every_built_in_kind_still_loads_and_the_custom_signal_passes_the_contract() {
    assert!(builtin().is_ok());
    assert_eq!(contract(SIGNALS), []);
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
fn the_id_a_plan_looks_up_is_the_id_a_create_records() {
    let definition = Definition::from_yaml_str(SIGNALS).unwrap();
    let desired = vec![
        ("name".to_owned(), json!("skill")),
        ("scoringConfiguration".to_owned(), json!("cfg-1")),
        ("description".to_owned(), json!("How far apart")),
    ];
    // The same ID whatever order the project gave the values in, and whatever else it sets.
    assert_eq!(
        new_item_id(&definition, &desired),
        Some(Ok("cfg-1/skill".to_owned()))
    );
    // It is what the create records for the same values.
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
    let (call, _) = plan_create(&definition, &desired, &context).unwrap();
    assert_eq!(
        call.new_id,
        new_item_id(&definition, &desired).and_then(Result::ok)
    );
    // A name that holds the joiner is the name.
    let slashed = vec![
        ("scoringConfiguration".to_owned(), json!("cfg-1")),
        ("name".to_owned(), json!("a/b")),
    ];
    assert_eq!(
        new_item_id(&definition, &slashed),
        Some(Ok("cfg-1/a/b".to_owned()))
    );
}

#[test]
fn a_piece_the_project_does_not_set_gives_no_id_and_the_reason_names_it() {
    let definition = Definition::from_yaml_str(SIGNALS).unwrap();
    let desired = vec![("scoringConfiguration".to_owned(), json!("cfg-1"))];
    match new_item_id(&definition, &desired) {
        Some(Err(reason)) => assert_eq!(reason, "`$property.name` has no value"),
        other => panic!("expected the reason, found {other:?}"),
    }
    // A null is no value either.
    let null = vec![
        ("scoringConfiguration".to_owned(), json!("cfg-1")),
        ("name".to_owned(), json!(null)),
    ];
    assert!(matches!(new_item_id(&definition, &null), Some(Err(_))));
}

#[test]
fn a_kind_whose_create_does_not_make_its_id_of_properties_has_none_to_look_up() {
    // The ID is a pointer in the answer, as every other built-in kind's is.
    let definition = builtin()
        .unwrap()
        .into_iter()
        .find(|d| d.kind == "playerAttribute")
        .unwrap();
    let desired = vec![("name".to_owned(), json!("skill"))];
    assert_eq!(new_item_id(&definition, &desired), None);
    // And a kind that cannot create at all has none either.
    let place = builtin()
        .unwrap()
        .into_iter()
        .find(|d| d.kind == "place")
        .unwrap();
    assert_eq!(new_item_id(&place, &[]), None);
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
