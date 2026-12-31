//! Tests for "A list in groups" in `docs/13`: a list whose response holds its items inside groups,
//! each item keeping a field of its group. The definitions here are written inline over the
//! pinned spec's per-language thumbnail list, not taken from a built-in file.

use rbx_web::spec::Spec;
use serde_json::json;

use super::*;

const LIST: &str = "GET gameinternationalization/v1/game-thumbnails/games/{gameId}/images";

/// A kind read from the thumbnail list, with `list` as the text of its `list` key and `extra` as
/// further properties.
fn thumbnails(list: &str, extra: &str) -> String {
    format!(
        "kind: media\nsection: medias\nparent: experience\nlabel:\n  from: item:/mediaAssetAltText\nlist:\n  op: {LIST}\n  params: {{ gameId: $experience.id }}\n{list}properties:\n  altText:\n    type: string\n    read: item:/mediaAssetAltText\n    read-only: true\n{extra}"
    )
}

/// The list the way a grouped kind writes it: the groups, the items in a group, what an item keeps.
const GROUPED: &str = "  groups: /data\n  items: /mediaAssets\n  keep: { language: /languageCode }\n  id: /mediaAssetId\n";

fn grouped() -> Definition {
    Definition::from_yaml_str(&thumbnails(GROUPED, "")).unwrap()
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

// ------------------------------------------------------------------ parsing

#[test]
fn a_list_in_groups_says_where_the_groups_are_where_the_items_are_in_a_group_and_what_an_item_keeps()
 {
    let definition = grouped();
    let list = definition.list.as_ref().unwrap();
    assert_eq!(list.groups.as_deref(), Some("/data"));
    assert_eq!(list.items, "/mediaAssets");
    assert_eq!(
        list.keep,
        [("language".to_owned(), "/languageCode".to_owned())]
    );
    assert_eq!(list.id, "/mediaAssetId");
}

#[test]
fn a_list_not_in_groups_has_no_groups_and_keeps_nothing() {
    let definition = Definition::from_yaml_str(&thumbnails(
        "  items: /data/[languageCode=en]/mediaAssets\n  id: /mediaAssetId\n",
        "",
    ))
    .unwrap();
    let list = definition.list.as_ref().unwrap();
    assert_eq!(list.groups, None);
    assert!(list.keep.is_empty());
    assert_eq!(list.items, "/data/[languageCode=en]/mediaAssets");
}

#[test]
fn a_group_is_left_out_by_except_on_a_member_its_items_keep() {
    let definition = Definition::from_yaml_str(&thumbnails(
        &format!("{GROUPED}  except: {{ /language: $context.language }}\n"),
        "",
    ))
    .unwrap();
    let list = definition.list.as_ref().unwrap();
    let context = vec![("language".to_owned(), Ok("en".to_owned()))];
    // A row is an item of the group's list with the members it keeps. Every row of the left-out
    // group is left out, and nothing else is.
    let row = |language: &str| json!({"mediaAssetId": "1", "language": language});
    assert!(list_item_matches(list, &row("es"), &context).unwrap());
    assert!(!list_item_matches(list, &row("en"), &context).unwrap());
    // A row that kept nothing (its group had no such field) is not left out.
    assert!(list_item_matches(list, &json!({"mediaAssetId": "1"}), &context).unwrap());
}

#[test]
fn keep_needs_groups() {
    let (location, message) = parse_err(&thumbnails(
        "  items: /data\n  keep: { language: /languageCode }\n  id: /mediaAssetId\n",
        "",
    ));
    assert_eq!(location, "list.keep");
    assert!(message.contains("needs `groups`"), "{message}");
}

#[test]
fn with_groups_items_names_a_field_of_the_group() {
    // An empty pointer would make the group the item, and there would be nothing to group.
    let (location, message) = parse_err(&thumbnails(
        "  groups: /data\n  items: \"\"\n  id: /mediaAssetId\n",
        "",
    ));
    assert_eq!(location, "list.items");
    assert!(message.contains("field of the group"), "{message}");
}

#[test]
fn what_an_item_keeps_has_a_plain_name_and_names_a_field_of_the_group() {
    for (keep, location, expected) in [
        ("{ \"a b\": /languageCode }", "list.keep.a b", "name"),
        (
            "{ 1language: /languageCode }",
            "list.keep.1language",
            "name",
        ),
        ("{ language: \"\" }", "list.keep.language", "field"),
        (
            "{ language: languageCode }",
            "list.keep.language",
            "pointer",
        ),
        (
            "{ language: \"/[languageCode=en]/x\" }",
            "list.keep.language",
            "selection",
        ),
        ("{}", "list.keep", "at least one"),
    ] {
        let (found, message) = parse_err(&thumbnails(
            &format!(
                "  groups: /data\n  items: /mediaAssets\n  keep: {keep}\n  id: /mediaAssetId\n"
            ),
            "",
        ));
        assert_eq!(found, location, "{keep}");
        assert!(message.contains(expected), "{keep}: {message}");
    }
}

#[test]
fn a_selection_by_the_item_is_refused_in_groups_and_items_as_it_is_in_items() {
    for list in [
        "  groups: /data/[languageCode=$id]\n  items: /mediaAssets\n  id: /mediaAssetId\n",
        "  groups: /data\n  items: /mediaAssets/[mediaAssetId=$id]\n  id: /mediaAssetId\n",
    ] {
        let (_, message) = parse_err(&thumbnails(list, ""));
        assert!(message.contains("`$id`"), "{message}");
    }
}

// ----------------------------------------------------------------- contract

#[test]
fn the_grouped_definition_matches_the_pinned_spec() {
    let definition = Definition::from_yaml_str(&thumbnails(
        &format!("{GROUPED}  except: {{ /language: $context.language }}\n"),
        "  language:\n    type: string\n    read: item:/language\n    read-only: true\n  state:\n    type: string\n    read: item:/state\n    read-only: true\nread:\n  language:\n    op: GET gameinternationalization/v1/source-language/games/{gameId}\n    params: { gameId: $experience.id }\ncontext:\n  language: language:/languageCode\n",
    ));
    // `read` and `context` are top-level keys, so they come after the properties in this text.
    let definition = definition.unwrap();
    assert_eq!(problems(&definition), []);
}

#[test]
fn the_groups_and_the_items_are_checked_against_the_response() {
    let wrong_groups = "  groups: /zzz\n  items: /mediaAssets\n  id: /mediaAssetId\n";
    let wrong_items = "  groups: /data\n  items: /zzz\n  id: /mediaAssetId\n";
    // The items are inside a group, not beside the groups.
    let items_of_the_response = "  groups: /data\n  items: /data\n  id: /mediaAssetId\n";
    for (list, expected) in [
        (wrong_groups, vec![pair("unknown-pointer", "list.groups")]),
        (wrong_items, vec![pair("unknown-pointer", "list.items")]),
        (
            items_of_the_response,
            vec![pair("unknown-pointer", "list.items")],
        ),
    ] {
        let definition = Definition::from_yaml_str(&thumbnails(list, "")).unwrap();
        let found = problems(&definition);
        // `list.id` and `read` follow from the same wrong place; the first problem is the cause.
        assert_eq!(found.first(), expected.first(), "{list}: {found:?}");
    }
}

#[test]
fn the_id_is_checked_in_the_item_and_a_kept_name_is_a_field_of_it() {
    let definition = Definition::from_yaml_str(&thumbnails(
        "  groups: /data\n  items: /mediaAssets\n  keep: { language: /languageCode }\n  id: /languageCode\n",
        "",
    ))
    .unwrap();
    // `languageCode` is a field of the group, not of the item.
    assert_eq!(problems(&definition), [pair("unknown-pointer", "list.id")]);
    // Its kept name is one.
    let definition = Definition::from_yaml_str(&thumbnails(
        "  groups: /data\n  items: /mediaAssets\n  keep: { language: /languageCode }\n  id: /language\n",
        "",
    ))
    .unwrap();
    assert_eq!(problems(&definition), []);
}

#[test]
fn what_an_item_keeps_is_checked_in_the_group() {
    let definition = Definition::from_yaml_str(&thumbnails(
        "  groups: /data\n  items: /mediaAssets\n  keep: { language: /zzz }\n  id: /mediaAssetId\n",
        "",
    ))
    .unwrap();
    assert_eq!(
        problems(&definition),
        [pair("unknown-pointer", "list.keep.language")]
    );
    // The items array itself is a field of the group: it is not worth keeping, but it is there.
    // What the item keeps must not be a name the item already has.
    let definition = Definition::from_yaml_str(&thumbnails(
        "  groups: /data\n  items: /mediaAssets\n  keep: { state: /languageCode }\n  id: /mediaAssetId\n",
        "",
    ))
    .unwrap();
    let found = validate(&definition, &Spec::embedded().unwrap());
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].kind, "bad-list");
    assert_eq!(found[0].location, "list.keep.state");
    assert!(
        found[0].message.contains("already has"),
        "{}",
        found[0].message
    );
}

#[test]
fn a_property_reads_a_kept_member_as_any_field_of_the_item() {
    let good = "  language:\n    type: string\n    read: item:/language\n    read-only: true\n";
    let bad = "  language:\n    type: string\n    read: item:/lang\n    read-only: true\n";
    let list = "  groups: /data\n  items: /mediaAssets\n  keep: { language: /languageCode }\n  id: /mediaAssetId\n";
    let definition = Definition::from_yaml_str(&thumbnails(list, good)).unwrap();
    assert_eq!(problems(&definition), []);
    let definition = Definition::from_yaml_str(&thumbnails(list, bad)).unwrap();
    assert_eq!(
        problems(&definition),
        [pair("unknown-pointer", "properties.language.read")]
    );
    // The label can be read from one too.
    let by_language =
        thumbnails(list, good).replace("item:/mediaAssetAltText\nlist", "item:/language\nlist");
    let definition = Definition::from_yaml_str(&by_language).unwrap();
    assert_eq!(problems(&definition), []);
}

#[test]
fn a_filter_on_a_kept_member_is_checked_like_a_filter_on_a_field_of_the_item() {
    let list = |except: &str| {
        format!(
            "  groups: /data\n  items: /mediaAssets\n  keep: {{ language: /languageCode }}\n  id: /mediaAssetId\n  except: {{ {except}: en }}\n"
        )
    };
    let definition = Definition::from_yaml_str(&thumbnails(&list("/language"), "")).unwrap();
    assert_eq!(problems(&definition), []);
    let definition = Definition::from_yaml_str(&thumbnails(&list("/lang"), "")).unwrap();
    assert_eq!(
        problems(&definition),
        [pair("unknown-pointer", "list.except./lang")]
    );
}

#[test]
fn a_kept_member_is_not_a_field_without_keep() {
    // Without `keep`, `/language` is no field of the item, whatever the groups are.
    let definition = Definition::from_yaml_str(&thumbnails(
        "  groups: /data\n  items: /mediaAssets\n  id: /mediaAssetId\n",
        "  language:\n    type: string\n    read: item:/language\n    read-only: true\n",
    ))
    .unwrap();
    assert_eq!(
        problems(&definition),
        [pair("unknown-pointer", "properties.language.read")]
    );
}
