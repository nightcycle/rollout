//! Tests for the four format extensions the homepage thumbnail upload needs ("Waiting for an
//! operation", "A removal whose answer says whether it was made" and "A replacement that waits for
//! the list" in `docs/13`): a `wait` that ends when the operation has a member
//! in a map of the finished ones (`finished-in`), with the operation named by the only member of
//! an object (`$only`), a `remove` whose answer says per ID whether it was removed (`confirmed-by`),
//! and a `create` whose replacement waits for the list (`replace-after-listed`). Every definition is
//! the built-in homepage thumbnail with one thing changed, over the embedded spec.

use rbx_web::spec::Spec;
use serde_json::json;

use super::*;
use crate::member::{Through, through_member};

const BASE: &str = include_str!("../../../resources/homepage-thumbnail.yml");

fn changed_text(from: &str, to: &str) -> String {
    assert!(BASE.contains(from), "`{from}` is not in the definition");
    BASE.replacen(from, to, 1)
}

fn changed(from: &str, to: &str) -> Definition {
    Definition::from_yaml_str(&changed_text(from, to)).unwrap()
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

const FINISHED: &str = "    finished-in: /uploadThumbnailStatusDict\n";
const OPERATION: &str = "    operation: /fileToOperationIdDict/$only\n";

// ------------------------------------------------------------------- the definition

#[test]
fn the_built_in_definition_passes_the_contract() {
    assert_eq!(
        problems(&Definition::from_yaml_str(BASE).unwrap()),
        Vec::<(String, String)>::new()
    );
}

// ------------------------------------------------------------------- reading through a member

#[test]
fn only_takes_the_one_member_of_an_object_whatever_its_key() {
    let answer = json!({"fileToOperationIdDict": {"hero.png": "op-1"}});
    assert_eq!(
        through_member(&answer, "/fileToOperationIdDict/$only", "$only", None),
        Through::Found(&json!("op-1"))
    );
    // A key made of digits, or with a `/` in it, is a key all the same.
    for key in ["1234", "a/b", "~tilde"] {
        let answer = json!({"d": {key: "x"}});
        assert_eq!(
            through_member(&answer, "/d/$only", "$only", None),
            Through::Found(&json!("x")),
            "{key}"
        );
    }
    // The rest of the pointer is read below the member.
    let nested = json!({"d": {"k": {"id": "x"}}});
    assert_eq!(
        through_member(&nested, "/d/$only/id", "$only", None),
        Through::Found(&json!("x"))
    );
    assert_eq!(
        through_member(&nested, "/d/$only/nope", "$only", None),
        Through::Missing
    );
}

#[test]
fn only_says_what_is_wrong_when_there_is_not_exactly_one() {
    let two = json!({"d": {"a": "1", "b": "2"}});
    assert_eq!(
        through_member(&two, "/d/$only", "$only", None),
        Through::Members(2)
    );
    let none = json!({"d": {}});
    assert_eq!(
        through_member(&none, "/d/$only", "$only", None),
        Through::Members(0)
    );
    for (answer, expected) in [
        (json!({}), Through::Missing),
        (json!({"d": null}), Through::Missing),
        (json!({"d": ["a"]}), Through::NotAnObject),
        (json!({"d": "a"}), Through::NotAnObject),
    ] {
        assert_eq!(
            through_member(&answer, "/d/$only", "$only", None),
            expected,
            "{answer}"
        );
    }
}

#[test]
fn a_member_named_by_the_items_id_is_found_by_its_key_even_when_the_key_is_digits() {
    let answer = json!({"4242": true, "7": false});
    assert_eq!(
        through_member(&answer, "/$id", "$id", Some("4242")),
        Through::Found(&json!(true))
    );
    assert_eq!(
        through_member(&answer, "/$id", "$id", Some("7")),
        Through::Found(&json!(false))
    );
    assert_eq!(
        through_member(&answer, "/$id", "$id", Some("8")),
        Through::Missing
    );
    assert_eq!(
        through_member(&json!([true]), "/$id", "$id", Some("0")),
        Through::NotAnObject
    );
}

#[test]
fn a_finished_operation_is_a_member_of_the_map_by_its_id_and_a_null_member_is_not_one() {
    let poll = json!({"uploadStatus": 1, "uploadThumbnailStatusDict": {"op-1": {"assetId": 5}, "op-2": null}});
    assert_eq!(
        member_of(&poll, "/uploadThumbnailStatusDict", "op-1"),
        Some(&json!({"assetId": 5}))
    );
    assert_eq!(member_of(&poll, "/uploadThumbnailStatusDict", "op-2"), None);
    assert_eq!(member_of(&poll, "/uploadThumbnailStatusDict", "op-3"), None);
    assert_eq!(member_of(&poll, "/nothing", "op-1"), None);
    assert_eq!(member_of(&json!({"op-1": 1}), "", "op-1"), Some(&json!(1)));
    assert_eq!(member_of(&json!({"a": ["op-1"]}), "/a", "op-1"), None);
}

// ------------------------------------------------------------------- finished-in

#[test]
fn a_wait_ends_by_a_flag_or_by_a_member_and_never_both() {
    let Done::Member(map) = &Definition::from_yaml_str(BASE)
        .unwrap()
        .create
        .unwrap()
        .wait
        .unwrap()
        .done
    else {
        panic!("expected a member");
    };
    assert_eq!(map, "/uploadThumbnailStatusDict");
    // Neither: the error is at `done`, where a person looks first.
    let neither = changed_text(FINISHED, "");
    assert_eq!(parse_err(&neither).0, "create.wait.done");
    // Both: at `finished-in`.
    let both = changed_text(FINISHED, &format!("{FINISHED}    done: /uploadStatus\n"));
    assert_eq!(parse_err(&both).0, "create.wait.finished-in");
    // An empty pointer names nothing.
    let empty = changed_text(FINISHED, "    finished-in: ''\n");
    assert_eq!(parse_err(&empty).0, "create.wait.finished-in");
    let flag = changed_text(FINISHED, "    done: /uploadStatus\n");
    assert!(matches!(
        Definition::from_yaml_str(&flag)
            .unwrap()
            .create
            .unwrap()
            .wait
            .unwrap()
            .done,
        Done::Flag(_)
    ));
}

#[test]
fn the_map_must_be_in_the_polls_answer_and_be_a_map() {
    let missing = changed(FINISHED, "    finished-in: /nothing\n");
    assert!(problems(&missing).contains(&pair("bad-wait", "create.wait.finished-in")));
    // A text field is not a map of operations: the personalization list's cursor is one.
    let text = changed_text(FINISHED, "    finished-in: /nextCursor\n")
        .replace(
            "    op: GET apis/thumbnail-personalization-api/v1/universes/{universeId}/thumbnails/uploads/status\n",
            "    op: GET apis/thumbnail-personalization-api/v1/universes/{universeId}/personalization\n",
        )
        .replace("    param: operationIds\n", "    param: cursor\n");
    let number = Definition::from_yaml_str(&text).unwrap();
    assert!(
        problems(&number).contains(&pair("bad-wait", "create.wait.finished-in")),
        "{:?}",
        problems(&number)
    );
}

#[test]
fn the_new_id_is_checked_below_the_member_and_not_at_the_top_of_the_answer() {
    // Below the member: `homepageThumbnailId` is a field of what the poll returns for an operation.
    assert_eq!(
        problems(&Definition::from_yaml_str(BASE).unwrap()),
        Vec::<(String, String)>::new()
    );
    // At the top of the answer there is no such field: it is a map's member that has it.
    let wrong = changed(
        "  id: /homepageThumbnailId\n  # The file's identity",
        "  id: /uploadStatus\n  # The file's identity",
    );
    assert!(
        problems(&wrong).contains(&pair("unknown-pointer", "create.id")),
        "{:?}",
        problems(&wrong)
    );
    let missing = changed(
        "  id: /homepageThumbnailId\n  # The file's identity",
        "  id: /thumbnailId\n  # The file's identity",
    );
    assert_eq!(problems(&missing), [pair("unknown-pointer", "create.id")]);
    // A failure reason is read below the member too.
    let failed = changed(
        FINISHED,
        &format!("{FINISHED}    failed: /moderationStatus\n"),
    );
    assert_eq!(
        problems(&failed),
        Vec::<(String, String)>::new(),
        "a field of the member is a place to read a reason"
    );
    let failed = changed(FINISHED, &format!("{FINISHED}    failed: /nothing\n"));
    assert_eq!(problems(&failed), [pair("bad-wait", "create.wait.failed")]);
}

// ------------------------------------------------------------------- $only

#[test]
fn only_names_the_operation_and_is_checked_against_the_upload_answer() {
    // The upload's answer is a map from a file's name to its operation.
    assert_eq!(
        problems(&Definition::from_yaml_str(BASE).unwrap()),
        Vec::<(String, String)>::new()
    );
    let missing = changed(OPERATION, "    operation: /nothing/$only\n");
    assert_eq!(
        problems(&missing),
        [pair("bad-wait", "create.wait.operation")]
    );
    // Without the segment the pointer names the map, which is no operation ID; the contract says
    // nothing against it (it is an object), and the engine finds no ID there.
    let plain = changed(OPERATION, "    operation: /fileToOperationIdDict\n");
    assert_eq!(problems(&plain), Vec::<(String, String)>::new());
}

#[test]
fn only_is_allowed_in_the_operation_pointer_and_nowhere_else() {
    // Twice in one pointer.
    let twice = changed_text(OPERATION, "    operation: /$only/$only\n");
    assert_eq!(parse_err(&twice).0, "create.wait.operation");
    // In a pointer that is read, or an ID, `$only` would name a field called `$only`.
    for (from, to, location) in [
        (
            "  id: /homepageThumbnailId\n  # The file's identity",
            "  id: /$only\n  # The file's identity",
            "create.id",
        ),
        (
            "  id: /homepageThumbnailId\n  page:",
            "  id: /$only\n  page:",
            "list.id",
        ),
        (
            "    read: item:/assetId\n    extension: png",
            "    read: item:/$only\n    extension: png",
            "properties.image.read",
        ),
    ] {
        let text = changed_text(from, to);
        let (found, message) = parse_err(&text);
        assert_eq!(found, location, "{message}");
        assert!(message.contains("$only"), "{message}");
    }
    // The wait's own failure pointer and the target's are read, so they refuse it too.
    let failed = changed_text(FINISHED, &format!("{FINISHED}    failed: /$only\n"));
    assert_eq!(parse_err(&failed).0, "create.wait.failed");
}

// ------------------------------------------------------------------- confirmed-by

const CONFIRMED: &str = "  confirmed-by: /$id\n";

#[test]
fn confirmed_by_names_the_flag_for_the_item_with_one_id_segment() {
    let RemoveDef::Call(call) = Definition::from_yaml_str(BASE).unwrap().remove else {
        panic!("expected a call");
    };
    assert_eq!(call.confirmed_by.as_deref(), Some("/$id"));
    for (text, ok) in [
        ("  confirmed-by: /$id\n", true),
        ("  confirmed-by: /removed/$id\n", true),
        ("  confirmed-by: /removed/$id/done\n", true),
        // None, or two: it must name one member of the answer.
        ("  confirmed-by: /removed\n", false),
        ("  confirmed-by: /$id/$id\n", false),
        ("  confirmed-by: ''\n", false),
        ("  confirmed-by: 3\n", false),
    ] {
        let result = Definition::from_yaml_str(&changed_text(CONFIRMED, text));
        match (ok, result) {
            (true, Ok(_)) => {}
            (false, Err(DefinitionError::Invalid { location, .. })) => {
                assert_eq!(location, "remove.confirmed-by", "{text}");
            }
            (_, other) => panic!("{text}: {other:?}"),
        }
    }
}

#[test]
fn confirmed_by_is_only_for_remove() {
    let on_create = changed_text(
        "  replace-after-listed: true\n",
        "  replace-after-listed: true\n  confirmed-by: /$id\n",
    );
    let (location, message) = parse_err(&on_create);
    assert_eq!(location, "create.confirmed-by");
    assert!(message.contains("only allowed on `remove`"), "{message}");
}

#[test]
fn the_flag_is_checked_in_the_answer_of_the_removal() {
    // The member's type: the spec types the answer as a map of booleans.
    assert_eq!(
        problems(&Definition::from_yaml_str(BASE).unwrap()),
        Vec::<(String, String)>::new()
    );
    // A pointer below the member is a field of a boolean, which the spec does not have.
    let below = changed(CONFIRMED, "  confirmed-by: /$id/done\n");
    assert!(
        problems(&below).contains(&pair("unknown-pointer", "remove.confirmed-by")),
        "{:?}",
        problems(&below)
    );
    // Not a member of a map at all.
    let nowhere = changed(CONFIRMED, "  confirmed-by: /removed/$id\n");
    assert!(problems(&nowhere).contains(&pair("unknown-pointer", "remove.confirmed-by")));
}

// ------------------------------------------------------------------- replace-after-listed

#[test]
fn a_replacement_waits_for_the_list_only_on_a_create_of_a_kind_that_has_one() {
    let listed = "  replace-after-listed: true\n";
    assert!(
        Definition::from_yaml_str(BASE)
            .unwrap()
            .create
            .unwrap()
            .replace_after_listed
    );
    let without = changed(
        &format!(
            "{listed}  approved-when: {{ at: /moderationStatus, is: Approved, refused: Rejected }}
"
        ),
        "",
    );
    assert!(!without.create.as_ref().unwrap().replace_after_listed);
    // On a removal, or an update target, it is an error where it is written.
    let on_remove = changed_text(
        CONFIRMED,
        &format!("{CONFIRMED}  replace-after-listed: true\n"),
    );
    assert_eq!(parse_err(&on_remove).0, "remove.replace-after-listed");
    // Not a flag.
    let text = changed_text(listed, "  replace-after-listed: yes please\n");
    assert_eq!(parse_err(&text).0, "create.replace-after-listed");
}

#[test]
fn the_contract_says_it_of_a_kind_with_no_list() {
    let mut definition = Definition::from_yaml_str(BASE).unwrap();
    definition.list = None;
    let found = problems(&definition);
    assert!(
        found.contains(&pair("bad-write", "create.replace-after-listed")),
        "{found:?}"
    );
}

// ------------------------------------------------------------------- the form

#[test]
fn a_file_may_fill_a_form_field_the_spec_types_as_a_list_of_binary_parts_and_nothing_else_may() {
    // `files` is an array of binary parts in the spec, and the image fills it.
    assert_eq!(
        problems(&Definition::from_yaml_str(BASE).unwrap()),
        Vec::<(String, String)>::new()
    );
    // A property that is not a file cannot.
    let text = changed_text(
        "  assetId:\n    type: integer\n    read: item:/assetId\n    read-only: true\n",
        "  assetId:\n    type: integer\n    read: item:/assetId\n    write: create:/files\n",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    assert!(
        problems(&definition).contains(&pair("bad-write", "properties.assetId.write")),
        "{:?}",
        problems(&definition)
    );
}

// ------------------------------------------------------------------- round 29

const APPROVED: &str =
    "  approved-when: { at: /moderationStatus, is: Approved, refused: Rejected }\n";
/// The definition with the `warn-when` of its removal written as `block` says.
fn with_warning(block: &str) -> String {
    let start = BASE
        .find("  # A thumbnail the configuration shows")
        .unwrap();
    let end = BASE
        .find(
            "
properties:",
        )
        .unwrap();
    format!("{}{block}{}", &BASE[..start], &BASE[end..])
}

#[test]
fn the_built_in_definition_reads_the_upload_from_the_poll_and_says_when_a_thumbnail_is_approved() {
    let definition = Definition::from_yaml_str(BASE).unwrap();
    let create = definition.create.as_ref().unwrap();
    assert_eq!(create.identity.as_deref(), Some("/assetId"));
    let approval = create.approved_when.as_ref().unwrap();
    assert_eq!(approval.at, "/moderationStatus");
    assert_eq!(approval.is, "Approved");
    assert_eq!(approval.refused.as_deref(), Some("Rejected"));
    let RemoveDef::Call(remove) = &definition.remove else {
        panic!("a call");
    };
    let warning = remove.warn_when.as_ref().unwrap();
    assert_eq!(warning.at, "/personalizedConfigStatus");
    assert_eq!(warning.is, "Active");
    assert!(
        warning
            .text
            .contains("active personalization configuration")
    );
}

#[test]
fn approved_when_needs_a_replacement_that_waits_and_is_for_create_only() {
    // Without `replace-after-listed` there is no replacement that waits for an approval.
    let text = changed_text("  replace-after-listed: true\n", "");
    assert_eq!(parse_err(&text).0, "create.approved-when");
    // On a removal it is an error where it is written.
    let on_remove = changed_text(CONFIRMED, &format!("{CONFIRMED}{APPROVED}"));
    assert_eq!(parse_err(&on_remove).0, "remove.approved-when");
    // Its keys are checked.
    let missing = changed_text(APPROVED, "  approved-when: { at: /moderationStatus }\n");
    assert_eq!(parse_err(&missing).0, "create.approved-when.is");
    let unknown = changed_text(
        APPROVED,
        "  approved-when: { at: /moderationStatus, is: Approved, soon: yes }\n",
    );
    assert_eq!(parse_err(&unknown).0, "create.approved-when.soon");
}

#[test]
fn warn_when_is_for_remove_only_and_its_keys_are_checked() {
    let on_create = changed_text(
        APPROVED,
        &format!("{APPROVED}  warn-when: {{ at: /x, is: A, text: t }}\n"),
    );
    assert_eq!(parse_err(&on_create).0, "create.warn-when");
    let no_text = with_warning(
        "  warn-when:
    at: /personalizedConfigStatus
    is: Active
",
    );
    assert_eq!(parse_err(&no_text).0, "remove.warn-when.text");
    let no_at = with_warning("  warn-when: { is: Active, text: x }\n");
    assert_eq!(parse_err(&no_at).0, "remove.warn-when.at");
}

#[test]
fn the_pointers_of_approved_when_and_warn_when_are_checked_in_the_lists_row() {
    let wrong = changed(
        "  approved-when: { at: /moderationStatus,",
        "  approved-when: { at: /nothing,",
    );
    assert_eq!(
        problems(&wrong),
        [pair("unknown-pointer", "create.approved-when.at")]
    );
    let wrong = changed("    at: /personalizedConfigStatus\n", "    at: /nothing\n");
    assert_eq!(
        problems(&wrong),
        [pair("unknown-pointer", "remove.warn-when.at")]
    );
}

#[test]
fn a_replacement_that_waits_needs_a_call_that_removes_the_old_item_later_and_an_id_roblox_gives() {
    let mut definition = Definition::from_yaml_str(BASE).unwrap();
    definition.remove = RemoveDef::None;
    assert!(
        problems(&definition).contains(&pair("bad-write", "create.replace-after-listed")),
        "{:?}",
        problems(&definition)
    );
    let mut definition = Definition::from_yaml_str(BASE).unwrap();
    definition.id = Some("label".to_owned());
    assert!(
        problems(&definition).contains(&pair("bad-write", "create.replace-after-listed")),
        "{:?}",
        problems(&definition)
    );
}
