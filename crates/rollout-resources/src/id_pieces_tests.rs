//! Tests for an ID made of pieces that can be taken apart ("An ID made of pieces" in `docs/13`) and for a
//! list made once for each value of a property ("A list made for each value"): how pieces are escaped,
//! joined and taken apart, what loading accepts and refuses for `id: pieces`, `$id.<n>` and `scope`, what
//! the contract check says of each, and the values a scoped list is made for.
//!
//! The definitions are the built-in localization entry with one change each, so what a test says is what
//! the change does.

use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const ENTRIES: &str = include_str!("../../../resources/localization-entry.yml");

fn with(from: &str, to: &str) -> String {
    assert!(ENTRIES.contains(from), "`{from}` is not in the definition");
    ENTRIES.replacen(from, to, 1)
}

fn entries() -> Definition {
    Definition::from_yaml_str(ENTRIES).unwrap()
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

fn texts(pieces: &[&str]) -> Vec<String> {
    pieces.iter().map(|piece| (*piece).to_owned()).collect()
}

// ------------------------------------------------------------------ joining and taking apart

#[test]
fn a_piece_is_escaped_so_that_its_slash_is_not_the_joining_one() {
    assert_eq!(escape_piece("plain"), "plain");
    assert_eq!(escape_piece("a/b"), "a%2Fb");
    assert_eq!(escape_piece("100%"), "100%25");
    // The `%` goes first, so what the escape wrote is not escaped again.
    assert_eq!(escape_piece("%2F"), "%252F");
    assert_eq!(escape_piece("/%/"), "%2F%25%2F");
    assert_eq!(escape_piece(""), "");
    assert_eq!(escape_piece("Spiel/Menü 100%"), "Spiel%2FMenü 100%25");
}

#[test]
fn pieces_are_joined_as_they_are_unless_the_kind_escapes_them() {
    let pieces = texts(&["t", "a/b", "c"]);
    assert_eq!(join_pieces(&pieces, false), "t/a/b/c");
    assert_eq!(join_pieces(&pieces, true), "t/a%2Fb/c");
    // An empty piece is an empty text between two slashes.
    assert_eq!(join_pieces(&texts(&["t", "k", "", "s"]), true), "t/k//s");
    assert_eq!(join_pieces(&texts(&[""]), true), "");
    assert_eq!(join_pieces(&[], true), "");
}

#[test]
fn an_id_is_taken_apart_into_the_pieces_it_was_made_of() {
    for pieces in [
        texts(&["t", "k", "c", "s"]),
        texts(&["t", "a/b", "c/d", "e/f"]),
        texts(&["t", "", "", ""]),
        texts(&["t", "100%", "%2F", "%252F"]),
        texts(&["t", "/", "//", "%/%"]),
        texts(&["only"]),
        texts(&["", ""]),
    ] {
        let id = join_pieces(&pieces, true);
        assert_eq!(split_pieces(&id), pieces, "{id}");
    }
}

#[test]
fn two_different_sets_of_pieces_never_make_one_id() {
    // The pairs that joined to one text when pieces were joined as they are.
    let a = texts(&["t", "a/b", "c"]);
    let b = texts(&["t", "a", "b/c"]);
    assert_eq!(join_pieces(&a, false), join_pieces(&b, false));
    assert_ne!(join_pieces(&a, true), join_pieces(&b, true));
    // A piece that holds what the escape writes is another piece than the one it would be taken for.
    let c = texts(&["t", "a%2Fb", "c"]);
    assert_ne!(join_pieces(&a, true), join_pieces(&c, true));
    assert_eq!(split_pieces(&join_pieces(&c, true)), c);
}

#[test]
fn an_id_typed_by_hand_with_a_stray_percent_still_gives_its_piece() {
    assert_eq!(split_pieces("t/100%/s"), texts(&["t", "100%", "s"]));
    assert_eq!(split_pieces("t/100%2"), texts(&["t", "100%2"]));
    assert_eq!(split_pieces("t/a%2fb"), texts(&["t", "a/b"]));
    assert_eq!(split_pieces(""), texts(&[""]));
}

#[test]
fn a_piece_of_an_id_is_counted_from_zero_and_a_missing_one_says_so() {
    let id = "t/k//s";
    assert_eq!(id_piece(id, 0).unwrap(), "t");
    assert_eq!(id_piece(id, 2).unwrap(), "");
    assert_eq!(id_piece(id, 3).unwrap(), "s");
    assert_eq!(
        id_piece(id, 4).unwrap_err(),
        "the ID `t/k//s` has 4 pieces and `$id.4` needs at least 5"
    );
    assert_eq!(
        id_piece("lonely", 1).unwrap_err(),
        "the ID `lonely` has 1 piece and `$id.1` needs at least 2"
    );
}

// ------------------------------------------------------------------ `$id.<n>` in a call

fn call_context(id: Option<&str>) -> ParamContext<'_> {
    ParamContext {
        id,
        experience_id: Some("5"),
        ..ParamContext::default()
    }
}

#[test]
fn a_piece_of_the_id_is_a_parameter_taken_apart_from_the_item_id() {
    let params = vec![
        ("tableId".to_owned(), ParamValue::IdPiece(0)),
        ("key".to_owned(), ParamValue::IdPiece(1)),
        ("source".to_owned(), ParamValue::IdPiece(3)),
    ];
    let resolved = resolve_params(&params, &call_context(Some("t/a%2Fb//100%25"))).unwrap();
    assert_eq!(resolved["tableId"], json!("t"));
    assert_eq!(resolved["key"], json!("a/b"));
    assert_eq!(resolved["source"], json!("100%"));
}

#[test]
fn a_piece_of_an_id_the_item_does_not_have_is_an_error_that_names_the_parameter() {
    let params = vec![("source".to_owned(), ParamValue::IdPiece(3))];
    let error = resolve_params(&params, &call_context(Some("t/k"))).unwrap_err();
    assert_eq!(
        error,
        "the ID `t/k` has 2 pieces and `$id.3` needs at least 4 (parameter `source`)"
    );
    let error = resolve_params(&params, &call_context(None)).unwrap_err();
    assert_eq!(
        error,
        "`$id.3` needs the item's ID, and the item has none yet (parameter `source`)"
    );
}

#[test]
fn a_piece_is_written_as_digits_with_no_sign_and_no_leading_zero() {
    let text = with(
        "params: { tableId: $id.0, gameId: $experience.id }\n    body: json\n    failed: /failedEntriesAndTranslations\n    judged-by-read: true\n    fixed:",
        "params: { tableId: $id.0, gameId: $experience.id }\n    body: json\n    failed: /failedEntriesAndTranslations\n    judged-by-read: true\n    fixed:",
    );
    assert!(Definition::from_yaml_str(&text).is_ok());
    for bad in ["$id.", "$id.01", "$id.-1", "$id.x", "$id.1.2", "$id. 1"] {
        let text = with(
            "/entries/0/identifier/key: $id.1",
            &format!("/entries/0/identifier/key: \"{bad}\""),
        );
        let (location, message) = parse_err(&text);
        assert_eq!(
            location, "update.main.fixed./entries/0/identifier/key",
            "{bad}"
        );
        assert!(
            message.contains("is not a piece of an ID"),
            "{bad}: {message}"
        );
    }
}

#[test]
fn a_piece_is_allowed_in_a_call_on_an_item_and_in_no_other_place() {
    // A source, the list and a follow-up call take no piece: the item is not there yet, or is the
    // thing being listed.
    let (location, message) = parse_err(&with(
        "params: { gameId: $experience.id, entryFormat: Legacy }\n  scope:",
        "params: { gameId: $id.0 }\n  scope:",
    ));
    assert_eq!(location, "list.params.gameId");
    assert_eq!(
        message,
        "`$id.<n>` is only allowed in the `params` and `fixed` of a call on an existing item: an update target and `remove`"
    );
}

#[test]
fn a_create_has_no_id_to_take_a_piece_of() {
    let (location, message) = parse_err(&with(
        "params: { tableId: $property.table, gameId: $experience.id }",
        "params: { tableId: $property.table, gameId: $id.1 }",
    ));
    assert_eq!(location, "create.params.gameId");
    assert!(message.contains("a create has no ID yet"), "{message}");
}

#[test]
fn a_piece_beyond_the_ids_pieces_is_refused_when_the_definition_is_loaded() {
    let (location, message) = parse_err(&with(
        "/entries/0/identifier/source: $id.3",
        "/entries/0/identifier/source: $id.4",
    ));
    assert_eq!(location, "update.main.fixed./entries/0/identifier/source");
    assert_eq!(
        message,
        "`$id.4` is the piece at position 4, and the ID has 4 pieces (the first is `$id.0`)"
    );
    let (location, _) = parse_err(&with(
        "params: { tableId: $id.0, gameId: $experience.id }\n  body: json\n  failed: /failedEntriesAndTranslations\n  caution",
        "params: { tableId: $id.9, gameId: $experience.id }\n  body: json\n  failed: /failedEntriesAndTranslations\n  caution",
    ));
    assert_eq!(location, "remove.params.tableId");
}

#[test]
fn a_piece_needs_a_kind_whose_id_is_made_of_pieces() {
    // With the scope still there it is the scope that is noticed first, since it is the list's.
    let (location, message) = parse_err(&with("id: pieces\n", ""));
    assert_eq!(location, "list.scope");
    assert!(message.contains("`id: pieces`"), "{message}");
    // With no scope either, it is the first `$id.<n>` of a call on an item.
    let without_scope =
        with("id: pieces\n", "").replace("  scope: { param: tableId, property: table }\n", "");
    let (location, message) = parse_err(&without_scope);
    assert_eq!(location, "update.main.params.tableId");
    assert_eq!(
        message,
        "`$id.0` is a piece of an ID, and the kind's ID is not made of pieces: it needs `id: pieces`"
    );
}

// ------------------------------------------------------------------ `id: pieces`

#[test]
fn id_pieces_is_what_the_built_in_entry_says_and_the_list_knows_it() {
    let definition = entries();
    assert_eq!(definition.id.as_deref(), Some("pieces"));
    assert!(definition.id_is_pieces());
    assert!(!definition.id_is_label());
    assert!(definition.list.as_ref().unwrap().pieces);
    // The other built-in kinds are as they were: no list is made of pieces, and `$id.<n>` is not
    // theirs.
    for other in builtin().unwrap() {
        if other.kind != "localizationEntry" {
            assert!(!other.id_is_pieces(), "{}", other.kind);
            assert!(
                !other.list.as_ref().is_some_and(|l| l.pieces),
                "{}",
                other.kind
            );
        }
    }
}

#[test]
fn id_pieces_needs_a_list_with_an_id_of_several_pieces() {
    let (location, message) = parse_err(&with(
        "id: [/table, /identifier/key, /identifier/context, /identifier/source]",
        "id: /table",
    ));
    // The create's pieces no longer match the list's, which loading says first.
    assert_eq!(location, "create.id");
    assert!(
        message.contains("one ID, so they have as many pieces"),
        "{message}"
    );
    let (location, message) = parse_err(
        &with(
            "id: [/table, /identifier/key, /identifier/context, /identifier/source]",
            "id: /table",
        )
        .replace(
            "  id: [$property.table, $property.key, $property.context, $property.source]\n",
            "  id: /entries/0/identifier/key\n",
        ),
    );
    assert_eq!(location, "list.id");
    assert!(message.contains("two or more pieces"), "{message}");
}

#[test]
fn with_id_pieces_a_create_makes_its_id_of_the_pieces() {
    let (location, message) = parse_err(&with(
        "  id: [$property.table, $property.key, $property.context, $property.source]\n",
        "  id: /entries/0/identifier/key\n",
    ));
    assert_eq!(location, "create.id");
    assert!(
        message.contains("`id: [$property.<name>, ...]`"),
        "{message}"
    );
}

#[test]
fn a_singleton_has_no_id_of_pieces() {
    let (location, message) = parse_err(
        "kind: x\nsingleton: true\nid: pieces\nread:\n  main:\n    op: GET develop/v1/universes/{universeId}\n    params: { universeId: $id }\nproperties:\n  name:\n    type: string\n    read: main:/name\n",
    );
    assert_eq!(location, "id");
    assert_eq!(message, "a singleton has no ID to be made of pieces");
}

#[test]
fn the_contract_says_what_loading_says_of_a_definition_built_another_way() {
    let spec = Spec::embedded().unwrap();
    let mut definition = entries();
    assert_eq!(validate(&definition, &spec), []);
    // `id` is not `label`, `pieces` or absent.
    definition.id = Some("other".to_owned());
    let found: Vec<(String, String)> = validate(&definition, &spec)
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect();
    assert!(found.contains(&pair("bad-id", "id")), "{found:?}");
    // A `$id.<n>` in the update of a kind that is not `pieces`.
    definition.id = None;
    let found: Vec<(String, String)> = validate(&definition, &spec)
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect();
    assert!(
        found.contains(&pair("bad-expression", "update.main.params.tableId")),
        "{found:?}"
    );
    assert!(
        found.contains(&pair(
            "bad-expression",
            "remove.fixed./entries/0/identifier/key"
        )),
        "{found:?}"
    );
    assert!(found.contains(&pair("bad-list", "list.scope")), "{found:?}");
}

// ------------------------------------------------------------------ `scope`

#[test]
fn a_scope_names_a_parameter_and_a_property() {
    let definition = entries();
    let scope = definition.list.as_ref().unwrap().scope.as_ref().unwrap();
    assert_eq!(scope.param, "tableId");
    assert_eq!(scope.property, "table");
}

#[test]
fn a_list_of_a_built_in_kind_is_made_once_unless_it_says_a_scope() {
    for definition in builtin().unwrap() {
        if let Some(list) = &definition.list {
            // A list made for each value the project names, or for each item of the parent (the asset's versions).
            assert_eq!(
                list.scope.is_some(),
                matches!(
                    definition.kind.as_str(),
                    "localizationEntry" | "assetVersion" | "configRevision"
                ),
                "{}",
                definition.kind
            );
        }
    }
}

#[test]
fn the_scopes_keys_are_a_parameter_and_a_property_and_nothing_else() {
    let (location, message) = parse_err(&with(
        "scope: { param: tableId, property: table }",
        "scope: { param: tableId }",
    ));
    assert_eq!(location, "list.scope.property");
    assert_eq!(message, "required key is missing");
    let (location, _) = parse_err(&with(
        "scope: { param: tableId, property: table }",
        "scope: { param: tableId, property: table, also: x }",
    ));
    assert_eq!(location, "list.scope.also");
    let (location, message) = parse_err(&with(
        "scope: { param: tableId, property: table }",
        "scope: { param: tableId, property: a.b }",
    ));
    assert_eq!(location, "list.scope.property");
    assert!(message.contains("letters, digits"), "{message}");
    let (location, message) = parse_err(&with(
        "scope: { param: tableId, property: table }",
        "scope: x",
    ));
    assert_eq!(location, "list.scope");
    assert!(message.contains("expected a mapping"), "{message}");
}

#[test]
fn the_scopes_parameter_is_the_scopes_to_give() {
    let (location, message) = parse_err(&with(
        "params: { gameId: $experience.id, entryFormat: Legacy }\n  scope:",
        "params: { gameId: $experience.id, tableId: x }\n  scope:",
    ));
    assert_eq!(location, "list.params.tableId");
    assert!(
        message.contains("the parameter is the scope's"),
        "{message}"
    );
}

#[test]
fn a_scope_and_groups_do_not_go_together() {
    let (location, message) = parse_err(&with(
        "  items: /data\n",
        "  groups: /data\n  items: /data\n",
    ));
    assert_eq!(location, "list.scope");
    assert!(message.contains("cannot be used together"), "{message}");
}

#[test]
fn a_scope_needs_id_pieces() {
    let (location, message) = parse_err(&with("id: pieces\n", ""));
    assert_eq!(location, "list.scope");
    assert!(message.contains("`id: pieces`"), "{message}");
}

#[test]
fn a_scope_property_is_a_property_of_the_kind_that_reads_what_the_list_keeps() {
    // No such property.
    let (location, message) = parse_err(&with(
        "scope: { param: tableId, property: table }",
        "scope: { param: tableId, property: tables }",
    ));
    assert_eq!(location, "list.scope.property");
    assert!(
        message.contains("`/tables`") || message.contains("there is no property"),
        "{message}"
    );
}

#[test]
fn a_scope_property_that_reads_another_field_than_the_list_keeps_is_a_problem_of_the_scope() {
    // Loading says the create's ID first (the property no longer reads the piece the list's ID has at
    // its place), so the scope's own check is seen in a definition built another way.
    let mut definition = entries();
    for (name, property) in &mut definition.properties {
        if name == "table" {
            property.read = vec![ReadRef {
                source: "item".to_owned(),
                pointer: "/identifier/key".to_owned(),
            }];
        }
    }
    let found = validate(&definition, &Spec::embedded().unwrap());
    let scope: Vec<_> = found
        .iter()
        .filter(|p| p.location == "list.scope.property")
        .collect();
    assert_eq!(scope.len(), 1, "{found:?}");
    assert_eq!(scope[0].kind, "bad-list");
    assert!(
        scope[0]
            .message
            .contains("does not read `/table` from the item"),
        "{}",
        scope[0].message
    );
}

#[test]
fn a_scope_property_is_a_piece_of_the_ids() {
    let (location, message) = parse_err(
        &with(
            "id: [/table, /identifier/key, /identifier/context, /identifier/source]",
            "id: [/identifier/key, /identifier/context, /identifier/source]",
        )
        .replace(
            "  id: [$property.table, $property.key, $property.context, $property.source]\n",
            "  id: [$property.key, $property.context, $property.source]\n",
        ),
    );
    assert_eq!(location, "list.scope.property");
    assert!(
        message.contains("is not a piece of the list's `id`"),
        "{message}"
    );
}

#[test]
fn the_contract_says_a_scope_parameter_the_operation_does_not_have() {
    assert_eq!(contract(ENTRIES), []);
    assert_eq!(
        contract(&with(
            "scope: { param: tableId, property: table }",
            "scope: { param: table, property: table }"
        )),
        [pair("unknown-parameter", "list.scope.param"),]
    );
}

#[test]
fn the_contract_checks_the_pieces_of_the_id_against_the_response() {
    // A piece of the list's ID that the response does not have, and the property that reads the same
    // field (loading holds the two to each other, so both change).
    let mut found = contract(
        &with("/identifier/context,", "/identifier/contxt,").replace(
            "read: item:/identifier/context",
            "read: item:/identifier/contxt",
        ),
    );
    found.sort();
    assert_eq!(
        found,
        [
            pair("unknown-pointer", "list.id[2]"),
            pair("unknown-pointer", "properties.context.read"),
        ]
    );
    // The kept member is a field of the item, and text: there is nothing below it to read. (Built in
    // code, since loading holds the property to the piece of the ID that reads the same field.)
    let mut definition = entries();
    for (name, property) in &mut definition.properties {
        if name == "table" {
            property.read = vec![ReadRef {
                source: "item".to_owned(),
                pointer: "/table/x".to_owned(),
            }];
        }
    }
    let found: Vec<(String, String)> = validate(&definition, &Spec::embedded().unwrap())
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect();
    assert!(
        found.contains(&pair("unknown-pointer", "properties.table.read")),
        "{found:?}"
    );
}

// ------------------------------------------------------------------ the values a scoped list is made for

fn list() -> ListDef {
    entries().list.unwrap()
}

fn desired(values: &[Value]) -> impl Iterator<Item = &Value> {
    values.iter()
}

#[test]
fn the_scope_of_an_id_is_the_piece_at_the_place_the_list_keeps_it() {
    let list = list();
    assert_eq!(list.scope_of_id("t-1/k/c/s").as_deref(), Some("t-1"));
    assert_eq!(list.scope_of_id("t-1//").as_deref(), Some("t-1"));
    assert_eq!(list.scope_of_id("t%2F1/k/c/s").as_deref(), Some("t/1"));
    // A list with no scope has none to take out.
    let mut plain = list.clone();
    plain.scope = None;
    assert_eq!(plain.scope_of_id("t/k/c/s"), None);
    // Nor does a list whose ID is not made of pieces.
    let mut unpieced = list;
    unpieced.pieces = false;
    assert_eq!(unpieced.scope_of_id("t/k/c/s"), None);
}

#[test]
fn the_values_are_the_projects_then_the_ones_of_the_ids_state_holds_each_once() {
    let list = list();
    let project = [json!("t-2"), json!("t-1"), json!("t-2")];
    let ids = ["t-1/k/c/s", "t-3/k//s", "t-3/x/y/z", "t-2/a/b/c"];
    assert_eq!(
        scope_values(&list, desired(&project), ids),
        ["t-2", "t-1", "t-3"]
    );
}

#[test]
fn a_value_that_is_not_text_or_is_empty_is_left_out() {
    let list = list();
    let project = [json!(5), json!(""), json!(null), json!(["x"]), json!("t")];
    assert_eq!(
        scope_values(&list, desired(&project), ["", "/k/c/s"]),
        ["t"]
    );
}

#[test]
fn a_list_with_no_scope_has_no_values() {
    let mut plain = list();
    plain.scope = None;
    let project = [json!("t")];
    assert!(scope_values(&plain, desired(&project), ["t/k/c/s"]).is_empty());
}

// ------------------------------------------------------------------ a create's pieces that the project leaves out

#[test]
fn a_piece_the_project_leaves_out_is_its_default_in_the_new_ids_and_the_table_is_not() {
    let definition = entries();
    let table = "3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10";
    let set = |pairs: &[(&str, Value)]| -> Vec<(String, Value)> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect()
    };
    // No context and no source: both are empty, and the ID says so.
    let desired = set(&[("table", json!(table)), ("key", json!("Play"))]);
    assert_eq!(
        new_item_id(&definition, &desired),
        Some(Ok(format!("{table}/Play//")))
    );
    assert!(create_params_unset(&definition, &desired).is_empty());
    // No table: nothing stands in for it.
    let desired = set(&[("key", json!("Play"))]);
    assert_eq!(create_params_unset(&definition, &desired), ["table"]);
    assert!(matches!(new_item_id(&definition, &desired), Some(Err(_))));
    // What the project sets is what is used, and a key with a slash is escaped.
    let desired = set(&[
        ("table", json!(table)),
        ("key", json!("menu/play")),
        ("context", json!("Menu")),
        ("source", json!("Play 100%")),
    ]);
    assert_eq!(
        new_item_id(&definition, &desired),
        Some(Ok(format!("{table}/menu%2Fplay/Menu/Play 100%25")))
    );
}

#[test]
fn a_kind_that_is_not_made_of_pieces_still_needs_each_piece_set() {
    // A custom signal's pieces are its configuration and its name: neither has a default to stand in.
    let signal = builtin_definition("customSignal").unwrap().unwrap();
    let desired = vec![("scoringConfiguration".to_owned(), json!("cfg-1"))];
    assert_eq!(create_params_unset(&signal, &desired), ["name"]);
    assert!(matches!(new_item_id(&signal, &desired), Some(Err(_))));
}

// ------------------------------------------------------------------ the number of pieces, and a table in one form

const TABLE_ID: &str = "3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10";

#[test]
fn an_id_with_another_number_of_pieces_than_the_kinds_is_a_problem() {
    let kind = entries();
    assert_eq!(kind.id_piece_count(), Some(4));
    assert_eq!(
        id_pieces_problem(&kind, &format!("{TABLE_ID}/Play/Menu/Play")),
        None
    );
    assert_eq!(id_pieces_problem(&kind, &format!("{TABLE_ID}///")), None);
    let five = format!("{TABLE_ID}/menu/play//Play");
    let problem = id_pieces_problem(&kind, &five).unwrap();
    assert!(
        problem.starts_with(&format!(
            "the ID `{five}` has 5 pieces, and the ID of a localizationEntry has 4"
        )),
        "{problem}"
    );
    assert!(
        id_pieces_problem(&kind, "one")
            .unwrap()
            .contains("has 1 piece,")
    );
    // A kind whose ID is not made of pieces has no such problem.
    let pass = builtin_definition("pass").unwrap().unwrap();
    assert_eq!(pass.id_piece_count(), None);
    assert_eq!(id_pieces_problem(&pass, "a/b/c"), None);
}

#[test]
fn only_the_table_of_an_id_is_written_in_lower_case() {
    let kind = entries();
    let upper = TABLE_ID.to_ascii_uppercase();
    assert_eq!(
        canonical_id(&kind, &format!("{upper}/Menu%2FPlay/A/B")).as_deref(),
        Some(format!("{TABLE_ID}/Menu%2FPlay/A/B").as_str())
    );
    // Already in one form, not a UUID, or too short: left as it is.
    assert_eq!(canonical_id(&kind, &format!("{TABLE_ID}/A//B")), None);
    assert_eq!(canonical_id(&kind, "TABLE/A//B"), None);
    assert_eq!(canonical_id(&kind, ""), None);
    // A kind with no scope has nothing to change.
    let pass = builtin_definition("pass").unwrap().unwrap();
    assert_eq!(canonical_id(&pass, &format!("{upper}/a")), None);
}

#[test]
fn a_uuid_is_kept_in_lower_case_and_text_that_is_not_one_is_refused() {
    let kind = entries();
    let table = kind.property("table").unwrap();
    assert_eq!(table.kind, PropertyKind::Uuid);
    let upper = TABLE_ID.to_ascii_uppercase();
    assert_eq!(
        normalize_desired("table", table, &json!(upper)),
        Ok(json!(TABLE_ID))
    );
    assert_eq!(
        normalize_desired("table", table, &json!(TABLE_ID)),
        Ok(json!(TABLE_ID))
    );
    assert_eq!(
        normalize_desired("table", table, &Value::Null),
        Ok(Value::Null)
    );
    for bad in [
        json!("my table"),
        json!(""),
        json!("3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f1"),
        json!("3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f1g"),
        json!("3f2c0a525b0f4d6a9c1e7a5b8e2d4f10"),
        json!(5),
        json!(["x"]),
    ] {
        let error = normalize_desired("table", table, &bad).unwrap_err();
        assert!(error.starts_with("expected a UUID"), "{bad}: {error}");
    }
}

#[test]
fn the_ids_of_state_give_one_value_for_a_table_written_two_ways() {
    let kind = entries();
    let list = kind.list.as_ref().unwrap();
    assert!(list.scope.as_ref().unwrap().uuid);
    let upper = TABLE_ID.to_ascii_uppercase();
    let project = [json!(TABLE_ID)];
    let ids = [format!("{upper}/k/c/s"), format!("{TABLE_ID}/x//y")];
    assert_eq!(
        scope_values(list, project.iter(), ids.iter().map(String::as_str)),
        [TABLE_ID]
    );
}

#[test]
fn the_projects_table_written_in_capitals_is_the_table_in_small_letters() {
    let kind = entries();
    let list = kind.list.as_ref().unwrap();
    let upper = TABLE_ID.to_ascii_uppercase();
    // The project's values are put in one form as state's are, so import, check and the plan list one table.
    let project = [json!(upper), json!(TABLE_ID)];
    assert_eq!(
        scope_values(list, project.iter(), std::iter::empty::<&str>()),
        [TABLE_ID]
    );
    // A project value that is not a UUID is left as it is: the definition refuses it where it is parsed.
    let odd = [json!("Not-A-Uuid")];
    assert_eq!(
        scope_values(list, odd.iter(), std::iter::empty::<&str>()),
        ["Not-A-Uuid"]
    );
}
#[test]
fn a_scope_that_is_text_may_be_a_string_or_a_uuid_and_nothing_else() {
    let (location, message) = parse_err(&with(
        "  table:\n    verified: verified\n    type: uuid",
        "  table:\n    verified: verified\n    type: integer",
    ));
    assert_eq!(location, "list.scope.property");
    assert!(message.contains("which is text"), "{message}");
    // A string stays allowed, and then the value is not changed.
    let plain = Definition::from_yaml_str(&with(
        "  table:\n    verified: verified\n    type: uuid",
        "  table:\n    verified: verified\n    type: string",
    ))
    .unwrap();
    assert!(!plain.list.as_ref().unwrap().scope.as_ref().unwrap().uuid);
}
