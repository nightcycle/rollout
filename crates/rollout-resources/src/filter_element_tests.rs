//! Tests for `list.except` and a context value in a list filter (the `list` table in `docs/13`),
//! and for an element of a list in a body that nothing is written into ("Lists in a body"). The
//! kinds are written inline over real operations of the embedded spec.

use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

/// The supported languages of an experience: a filter with `where`, `except` and a context value.
const LANGUAGES: &str = r#"
kind: language
section: languages
parent: experience
id: label
context:
  language: source:/languageCode
read:
  source:
    op: GET gameinternationalization/v1/source-language/games/{gameId}
    params: { gameId: $experience.id }
list:
  op: GET gameinternationalization/v1/supported-languages/games/{gameId}
  params: { gameId: $experience.id }
  items: /data
  id: /languageCode
  where: { /languageCodeType: Language }
  except: { /languageCode: $context.language }
properties:
  name:
    type: string
    read: item:/name
    read-only: true
"#;

fn spec() -> Spec {
    Spec::embedded().unwrap()
}

fn with(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "{from}");
    text.replacen(from, to, 1)
}

fn parse(text: &str) -> Definition {
    Definition::from_yaml_str(text).unwrap()
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn list_of(text: &str) -> ListDef {
    parse(text).list.unwrap()
}

fn contract(text: &str) -> Vec<(String, String)> {
    validate(&parse(text), &spec())
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect()
}

fn language(code: &str) -> ContextValues {
    vec![("language".to_owned(), Ok(code.to_owned()))]
}

fn unreadable() -> ContextValues {
    vec![("language".to_owned(), Err("HTTP 403: nope".to_owned()))]
}

fn belongs(list: &ListDef, item: &Value, context: &ContextValues) -> bool {
    list_item_matches(list, item, context).unwrap()
}

// ---------------------------------------------------------------------- parsing

#[test]
fn except_is_parsed_like_where_in_file_order() {
    let list = list_of(&with(
        LANGUAGES,
        "except: { /languageCode: $context.language }",
        "except: { /languageCode: es, /count: 3, /ok: true, /languageCodeType: $context.language }",
    ));
    assert_eq!(
        list.except,
        [
            ("/languageCode".to_owned(), json!("es")),
            ("/count".to_owned(), json!(3)),
            ("/ok".to_owned(), json!(true)),
            ("/languageCodeType".to_owned(), json!("$context.language")),
        ]
    );
    assert_eq!(
        list.filters,
        [("/languageCodeType".to_owned(), json!("Language"))]
    );
}

#[test]
fn a_list_without_except_has_none() {
    let list = list_of(&with(
        LANGUAGES,
        "  except: { /languageCode: $context.language }\n",
        "",
    ));
    assert!(list.except.is_empty());
}

#[test]
fn a_context_value_is_accepted_in_where_too() {
    let list = list_of(&with(
        LANGUAGES,
        "where: { /languageCodeType: Language }",
        "where: { /languageCode: $context.language }",
    ));
    assert_eq!(
        list.filters,
        [("/languageCode".to_owned(), json!("$context.language"))]
    );
}

#[test]
fn except_rejections_name_their_location() {
    for (replacement, location) in [
        ("except: es", "list.except"),
        ("except: {}", "list.except"),
        ("except: { languageCode: es }", "list.except.languageCode"),
        ("except: { /code: [es] }", "list.except./code"),
        ("except: { /code: null }", "list.except./code"),
        ("except: { /code: { a: 1 } }", "list.except./code"),
        ("except: { '': es }", "list.except."),
        ("except: { '/[a=b]': es }", "list.except./[a=b]"),
        ("except: { /code: $id }", "list.except./code"),
        ("except: { /code: $experience.id }", "list.except./code"),
        ("except: { /code: $context. }", "list.except./code"),
        ("except: { /code: $context.1bad }", "list.except./code"),
        ("except: { /code: $nonsense }", "list.except./code"),
    ] {
        let text = with(
            LANGUAGES,
            "except: { /languageCode: $context.language }",
            replacement,
        );
        assert_eq!(parse_err(&text).0, location, "{replacement}");
    }
}

#[test]
fn where_takes_no_expression_but_a_context_value() {
    for replacement in [
        "where: { /code: $id }",
        "where: { /code: $parent.id }",
        "where: { /code: $value }",
        "where: { /code: $context.x y }",
    ] {
        let text = with(
            LANGUAGES,
            "where: { /languageCodeType: Language }",
            replacement,
        );
        let (location, message) = parse_err(&text);
        assert_eq!(location, "list.where./code", "{replacement}");
        assert!(message.contains("$context.<name>"), "{message}");
    }
}

// -------------------------------------------------------------------- predicate

#[test]
fn where_alone_keeps_the_items_that_match() {
    let list = list_of(&with(
        LANGUAGES,
        "  except: { /languageCode: $context.language }\n",
        "",
    ));
    let none = ContextValues::new();
    assert!(belongs(
        &list,
        &json!({"languageCodeType": "Language"}),
        &none
    ));
    assert!(!belongs(
        &list,
        &json!({"languageCodeType": "Locale"}),
        &none
    ));
}

#[test]
fn except_alone_leaves_out_the_items_that_match() {
    let list = list_of(&with(
        LANGUAGES,
        "  where: { /languageCodeType: Language }\n",
        "",
    ));
    let context = language("en");
    assert!(belongs(&list, &json!({"languageCode": "es"}), &context));
    assert!(!belongs(&list, &json!({"languageCode": "en"}), &context));
    // Case matters.
    assert!(belongs(&list, &json!({"languageCode": "EN"}), &context));
}

#[test]
fn where_and_except_together_need_both() {
    let list = list_of(LANGUAGES);
    let context = language("en");
    let item = |code: &str, kind: &str| json!({"languageCode": code, "languageCodeType": kind});
    assert!(belongs(&list, &item("es", "Language"), &context));
    // Left out by `except`.
    assert!(!belongs(&list, &item("en", "Language"), &context));
    // Not matched by `where`.
    assert!(!belongs(&list, &item("es", "Locale"), &context));
    assert!(!belongs(&list, &item("en", "Locale"), &context));
}

#[test]
fn a_missing_field_fails_where_and_passes_except() {
    let list = list_of(LANGUAGES);
    let context = language("en");
    // No `languageCodeType`: `where` fails, so the item is out whatever `except` says.
    assert!(!belongs(&list, &json!({"languageCode": "es"}), &context));
    // No `languageCode`: `except` does not match, so the item stays.
    assert!(belongs(
        &list,
        &json!({"languageCodeType": "Language"}),
        &context
    ));
    assert!(belongs(
        &list,
        &json!({"languageCodeType": "Language"}),
        &language("")
    ));
}

#[test]
fn a_null_field_fails_where_and_passes_except() {
    let list = list_of(LANGUAGES);
    let context = language("en");
    assert!(!belongs(
        &list,
        &json!({"languageCode": "es", "languageCodeType": null}),
        &context
    ));
    assert!(belongs(
        &list,
        &json!({"languageCode": null, "languageCodeType": "Language"}),
        &context
    ));
    // So does a field that is not a scalar.
    assert!(belongs(
        &list,
        &json!({"languageCode": ["en"], "languageCodeType": "Language"}),
        &context
    ));
}

#[test]
fn a_number_is_compared_as_text_in_except_and_in_a_context_value() {
    let list = list_of(&with(
        LANGUAGES,
        "except: { /languageCode: $context.language }",
        "except: { /id: 7 }",
    ));
    let context = ContextValues::new();
    let item = |id: Value| json!({"id": id, "languageCodeType": "Language"});
    assert!(!belongs(&list, &item(json!(7)), &context));
    assert!(!belongs(&list, &item(json!("7")), &context));
    assert!(belongs(&list, &item(json!(8)), &context));
    // A context value is text, and a field that is a number equals it.
    let by_context = list_of(&with(
        LANGUAGES,
        "except: { /languageCode: $context.language }",
        "except: { /id: $context.language }",
    ));
    assert!(!belongs(&by_context, &item(json!(7)), &language("7")));
    assert!(belongs(&by_context, &item(json!(7)), &language("8")));
}

#[test]
fn a_context_value_in_where_is_compared_as_text() {
    let list = list_of(&with(
        LANGUAGES,
        "  except: { /languageCode: $context.language }\n",
        "",
    ));
    let list = ListDef {
        filters: vec![("/languageCode".to_owned(), json!("$context.language"))],
        ..list
    };
    assert!(belongs(
        &list,
        &json!({"languageCode": "fr"}),
        &language("fr")
    ));
    assert!(!belongs(
        &list,
        &json!({"languageCode": "es"}),
        &language("fr")
    ));
    assert!(!belongs(&list, &json!({}), &language("fr")));
}

#[test]
fn a_context_value_with_no_text_is_an_error_not_a_pass_or_a_fail() {
    let list = list_of(LANGUAGES);
    let item = json!({"languageCode": "es", "languageCodeType": "Language"});
    let error = list_item_matches(&list, &item, &unreadable()).unwrap_err();
    assert!(error.contains("`language`"), "{error}");
    assert!(error.contains("HTTP 403"), "{error}");
    // However the item looks: one that would fail `where` and one with no field at all.
    assert!(list_item_matches(&list, &json!({}), &unreadable()).is_err());
    // A context value that is not there at all is no different.
    let error = list_item_matches(&list, &item, &ContextValues::new()).unwrap_err();
    assert!(error.contains("`language`"), "{error}");
    assert!(error.contains("no such context value"), "{error}");
    assert!(list_filters_resolve(&list, &unreadable()).is_err());
    assert!(list_filters_resolve(&list, &ContextValues::new()).is_err());
    assert_eq!(list_filters_resolve(&list, &language("en")), Ok(()));
}

#[test]
fn a_context_value_in_where_alone_is_an_error_too() {
    let list = list_of(&with(
        LANGUAGES,
        "  except: { /languageCode: $context.language }\n",
        "",
    ));
    let list = ListDef {
        filters: vec![("/languageCode".to_owned(), json!("$context.language"))],
        ..list
    };
    assert!(list_item_matches(&list, &json!({"languageCode": "x"}), &unreadable()).is_err());
}

#[test]
fn a_filter_with_no_context_value_needs_none() {
    let list = list_of(&with(
        LANGUAGES,
        "except: { /languageCode: $context.language }",
        "except: { /languageCode: en }",
    ));
    assert_eq!(list_filters_resolve(&list, &unreadable()), Ok(()));
    assert!(
        list_item_matches(
            &list,
            &json!({"languageCode": "es", "languageCodeType": "Language"}),
            &unreadable()
        )
        .unwrap()
    );
}

// ---------------------------------------------------------- needing the context

#[test]
fn a_list_that_uses_a_context_value_only_in_a_filter_needs_it() {
    // Its `params` and `items` use none, so only `except` does.
    assert!(listing_uses_context(&parse(LANGUAGES)));
    let in_where_only = with(
        &with(
            LANGUAGES,
            "  except: { /languageCode: $context.language }\n",
            "",
        ),
        "where: { /languageCodeType: Language }",
        "where: { /languageCode: $context.language }",
    );
    assert!(listing_uses_context(&parse(&in_where_only)));
    let none = with(
        &with(
            LANGUAGES,
            "  except: { /languageCode: $context.language }\n",
            "",
        ),
        "context:\n  language: source:/languageCode\n",
        "",
    );
    assert!(!listing_uses_context(&parse(&none)));
    let literal = with(
        LANGUAGES,
        "except: { /languageCode: $context.language }",
        "except: { /languageCode: en }",
    );
    assert!(!listing_uses_context(&parse(&literal)));
}

#[test]
fn reading_the_item_needs_the_context_when_a_filter_does() {
    let definition = parse(LANGUAGES);
    // `name` is read from `item`, which the list gives, so the list's filters matter.
    assert!(reading_uses_context(&definition, None));
    assert!(reading_uses_context(&definition, Some(&["name"][..])));
    let literal = parse(&with(
        LANGUAGES,
        "except: { /languageCode: $context.language }",
        "except: { /languageCode: en }",
    ));
    assert!(!reading_uses_context(&literal, None));
}

// --------------------------------------------------------------------- contract

#[test]
fn the_language_example_is_valid() {
    assert_eq!(contract(LANGUAGES), []);
}

#[test]
fn an_except_pointer_must_be_a_field_of_an_item() {
    let text = with(
        LANGUAGES,
        "except: { /languageCode: $context.language }",
        "except: { /nope: $context.language }",
    );
    assert_eq!(
        contract(&text),
        [("unknown-pointer".to_owned(), "list.except./nope".to_owned())]
    );
    // A pointer that goes deeper than a scalar is as unknown.
    let deeper = with(
        LANGUAGES,
        "except: { /languageCode: $context.language }",
        "except: { /languageCode/x: en }",
    );
    assert_eq!(
        contract(&deeper),
        [(
            "unknown-pointer".to_owned(),
            "list.except./languageCode/x".to_owned()
        )]
    );
}

#[test]
fn a_context_value_in_a_filter_must_be_one_of_the_kind() {
    let in_except = with(
        LANGUAGES,
        "except: { /languageCode: $context.language }",
        "except: { /languageCode: $context.nope }",
    );
    assert_eq!(
        contract(&in_except),
        [(
            "unknown-context".to_owned(),
            "list.except./languageCode".to_owned()
        )]
    );
    let in_where = with(
        LANGUAGES,
        "where: { /languageCodeType: Language }",
        "where: { /languageCodeType: $context.nope }",
    );
    assert_eq!(
        contract(&in_where),
        [(
            "unknown-context".to_owned(),
            "list.where./languageCodeType".to_owned()
        )]
    );
}

#[test]
fn a_where_pointer_that_is_not_in_the_schema_is_still_found() {
    let text = with(
        LANGUAGES,
        "where: { /languageCodeType: Language }",
        "where: { /nope: Language }",
    );
    assert_eq!(
        contract(&text),
        [("unknown-pointer".to_owned(), "list.where./nope".to_owned())]
    );
}

// ------------------------------------------------------- elements of a list body

/// A translated name and description: one element of `data` for each, sent only when written.
const TRANSLATION: &str = r#"
kind: translation
section: translations
parent: experience
id: label
read:
  current:
    op: GET gameinternationalization/v1/name-description/games/{gameId}
    params: { gameId: $experience.id }
create:
  op: PATCH gameinternationalization/v1/name-description/games/{gameId}
  params: { gameId: $experience.id }
  body: json
  fixed:
    /data/0/languageCode: $id
    /data/0/updateType: Name
    /data/1/languageCode: $id
    /data/1/updateType: Description
update:
  main:
    op: PATCH gameinternationalization/v1/name-description/games/{gameId}
    params: { gameId: $experience.id }
    body: json
    fixed:
      /data/0/languageCode: $id
      /data/0/updateType: Name
      /data/1/languageCode: $id
      /data/1/updateType: Description
properties:
  name:
    type: string
    read: current:/data/0/name
    write: [create:/data/0/name, main:/data/0/name]
  description:
    type: string
    read: current:/data/0/description
    write: [create:/data/1/description, main:/data/1/description]
"#;

fn ctx() -> ParamContext<'static> {
    ParamContext {
        id: Some("es"),
        experience_id: Some("5"),
        ..ParamContext::default()
    }
}

fn values(values: &[(&str, Value)]) -> Vec<(String, Value)> {
    values
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

fn body_of(call: &WriteCall) -> &Value {
    match &call.body {
        WriteBody::Json(v) => v,
        other => panic!("expected a json body, got {other:?}"),
    }
}

fn updated(text: &str, changed: &[(&str, Value)]) -> Result<Value, String> {
    let definition = parse(text);
    plan_update_target(&definition, &values(changed), "main", &ctx())
        .map(|call| body_of(&call).clone())
}

fn created(text: &str, desired: &[(&str, Value)]) -> Result<Value, String> {
    let definition = parse(text);
    plan_create(&definition, &values(desired), &ctx()).map(|(call, _)| body_of(&call).clone())
}

fn name_element(name: &str) -> Value {
    json!({"languageCode": "es", "updateType": "Name", "name": name})
}

fn description_element(description: &str) -> Value {
    json!({"languageCode": "es", "updateType": "Description", "description": description})
}

#[test]
fn only_the_first_element_written_sends_only_the_first() {
    assert_eq!(
        updated(TRANSLATION, &[("name", json!("Nombre"))]).unwrap(),
        json!({"data": [name_element("Nombre")]})
    );
}

#[test]
fn only_the_second_element_written_is_sent_as_the_only_element() {
    assert_eq!(
        updated(TRANSLATION, &[("description", json!("Texto"))]).unwrap(),
        json!({"data": [description_element("Texto")]})
    );
}

#[test]
fn both_elements_written_are_sent_in_position_order() {
    let both = updated(
        TRANSLATION,
        &[("description", json!("Texto")), ("name", json!("Nombre"))],
    )
    .unwrap();
    assert_eq!(
        both,
        json!({"data": [name_element("Nombre"), description_element("Texto")]})
    );
}

#[test]
fn neither_element_written_sends_an_empty_list() {
    assert_eq!(updated(TRANSLATION, &[]).unwrap(), json!({"data": []}));
    assert_eq!(created(TRANSLATION, &[]).unwrap(), json!({"data": []}));
}

#[test]
fn create_leaves_out_an_element_too() {
    assert_eq!(
        created(TRANSLATION, &[("description", json!("Texto"))]).unwrap(),
        json!({"data": [description_element("Texto")]})
    );
}

#[test]
fn an_element_that_only_fixed_writes_into_is_always_sent() {
    let text = with(
        &with(
            TRANSLATION,
            "    fixed:\n      /data/0/languageCode: $id\n",
            "    fixed:\n      /data/2/languageCode: $id\n      /data/2/updateType: Extra\n      /data/0/languageCode: $id\n",
        ),
        "properties:",
        "properties:",
    );
    let extra = json!({"languageCode": "es", "updateType": "Extra"});
    // Written element 0, left-out element 1, then the fixed-only one moves up to position 1.
    assert_eq!(
        updated(&text, &[("name", json!("Nombre"))]).unwrap(),
        json!({"data": [name_element("Nombre"), extra.clone()]})
    );
    assert_eq!(
        updated(&text, &[("description", json!("Texto"))]).unwrap(),
        json!({"data": [description_element("Texto"), extra.clone()]})
    );
    // With nothing written, the fixed-only element is the only one sent.
    assert_eq!(updated(&text, &[]).unwrap(), json!({"data": [extra]}));
}

/// Three elements, each written by one property.
const THREE: &str = r#"
kind: names
section: names
parent: experience
id: label
read:
  current:
    op: GET gameinternationalization/v1/name-description/games/{gameId}
    params: { gameId: $experience.id }
update:
  main:
    op: PATCH gameinternationalization/v1/name-description/games/{gameId}
    params: { gameId: $experience.id }
    body: json
    fixed:
      /data/0/languageCode: a
      /data/1/languageCode: b
      /data/2/languageCode: c
properties:
  first:
    type: string
    read: current:/data/0/name
    write: main:/data/0/name
  second:
    type: string
    read: current:/data/0/name
    write: main:/data/1/name
  third:
    type: string
    read: current:/data/0/name
    write: main:/data/2/name
"#;

#[test]
fn the_middle_element_left_out_closes_the_gap() {
    assert_eq!(
        updated(THREE, &[("first", json!("1")), ("third", json!("3"))]).unwrap(),
        json!({"data": [
            {"languageCode": "a", "name": "1"},
            {"languageCode": "c", "name": "3"},
        ]})
    );
    assert_eq!(
        updated(THREE, &[("third", json!("3"))]).unwrap(),
        json!({"data": [{"languageCode": "c", "name": "3"}]})
    );
    assert_eq!(
        updated(THREE, &[("second", json!("2")), ("third", json!("3"))]).unwrap(),
        json!({"data": [
            {"languageCode": "b", "name": "2"},
            {"languageCode": "c", "name": "3"},
        ]})
    );
    assert_eq!(
        updated(
            THREE,
            &[
                ("first", json!("1")),
                ("second", json!("2")),
                ("third", json!("3"))
            ]
        )
        .unwrap(),
        json!({"data": [
            {"languageCode": "a", "name": "1"},
            {"languageCode": "b", "name": "2"},
            {"languageCode": "c", "name": "3"},
        ]})
    );
}

#[test]
fn two_properties_in_one_element_send_it_when_either_is_written() {
    let text = with(
        THREE,
        "    write: main:/data/2/name\n",
        "    write: main:/data/2/name\n  fourth:\n    type: string\n    read: current:/data/0/name\n    write: main:/data/2/other\n",
    );
    assert_eq!(
        updated(&text, &[("fourth", json!("4"))]).unwrap(),
        json!({"data": [{"languageCode": "c", "other": "4"}]})
    );
    assert_eq!(
        updated(&text, &[("third", json!("3")), ("fourth", json!("4"))]).unwrap(),
        json!({"data": [{"languageCode": "c", "name": "3", "other": "4"}]})
    );
}

#[test]
fn an_element_inside_an_element_is_left_out_with_its_parent_or_alone() {
    let text = r#"
kind: names
section: names
parent: experience
id: label
read:
  current:
    op: GET gameinternationalization/v1/name-description/games/{gameId}
    params: { gameId: $experience.id }
update:
  main:
    op: PATCH gameinternationalization/v1/name-description/games/{gameId}
    params: { gameId: $experience.id }
    body: json
    fixed:
      /a/0/id: one
      /a/1/id: two
properties:
  x:
    type: string
    read: current:/data/0/name
    write: main:/a/0/b/0/x
  y:
    type: string
    read: current:/data/0/name
    write: main:/a/0/b/1/y
  z:
    type: string
    read: current:/data/0/name
    write: main:/a/1/z
"#;
    // Only `y`: inside the first element of `a`, the second of `b` moves up; `a/1` is left out.
    assert_eq!(
        updated(text, &[("y", json!("Y"))]).unwrap(),
        json!({"a": [{"id": "one", "b": [{"y": "Y"}]}]})
    );
    // Only `z`: the whole first element of `a` is left out with its inner list, and `a/1` moves up.
    assert_eq!(
        updated(text, &[("z", json!("Z"))]).unwrap(),
        json!({"a": [{"id": "two", "z": "Z"}]})
    );
    assert_eq!(
        updated(text, &[("x", json!("X")), ("z", json!("Z"))]).unwrap(),
        json!({"a": [
            {"id": "one", "b": [{"x": "X"}]},
            {"id": "two", "z": "Z"},
        ]})
    );
}

#[test]
fn a_list_in_the_body_that_is_the_whole_body_is_left_out_to_an_empty_list() {
    let text = r#"
kind: language
section: languages
parent: experience
id: label
read:
  current:
    op: GET gameinternationalization/v1/source-language/games/{gameId}
    params: { gameId: $experience.id }
update:
  main:
    op: PATCH gameinternationalization/v1/supported-languages/games/{gameId}
    params: { gameId: $experience.id }
    body: json
    fixed:
      /0/languageCode: $id
properties:
  flag:
    type: boolean
    read: current:/languageCode
    write: main:/0/delete
"#;
    // The one element is a change, so with nothing written into it the body is an empty list.
    assert_eq!(updated(text, &[]).unwrap(), json!([]));
    assert_eq!(
        updated(text, &[("flag", json!(true))]).unwrap(),
        json!([{"languageCode": "es", "delete": true}])
    );
    let bare = with(text, "    fixed:\n      /0/languageCode: $id\n", "");
    assert_eq!(updated(&bare, &[]).unwrap(), json!([]));
    assert_eq!(
        updated(&bare, &[("flag", json!(true))]).unwrap(),
        json!([{"delete": true}])
    );
}

#[test]
fn a_real_hole_is_still_an_error() {
    // Nothing writes position 1, and 2 is sent.
    let text = with(THREE, "      /data/1/languageCode: b\n", "");
    let text = with(&text, "main:/data/1/name", "main:/data/3/name");
    // Positions 0, 2 and 3 are defined; 1 is not.
    let error = updated(&text, &[("third", json!("3"))]).unwrap_err();
    assert!(error.contains("`/data`"), "{error}");
    assert!(error.contains("position 1"), "{error}");
    assert!(error.contains("hole"), "{error}");
    let error = updated(&text, &[("first", json!("1")), ("third", json!("3"))]).unwrap_err();
    assert!(error.contains("position 1"), "{error}");
    // Only position 0 is sent, so nothing is skipped.
    assert_eq!(
        updated(&text, &[("first", json!("1"))]).unwrap(),
        json!({"data": [{"languageCode": "a", "name": "1"}]})
    );
}

#[test]
fn a_left_out_element_does_not_hide_a_hole_below_it() {
    // Position 0 is written by `first` and left out; position 1 is written by nothing; position 2
    // is sent. Closing the gap that 0 leaves must not close the one at 1.
    let text = with(THREE, "      /data/1/languageCode: b\n", "");
    let text = with(
        &text,
        "    write: main:/data/1/name\n",
        "    write: main:/data/5/name\n",
    );
    let error = updated(&text, &[("third", json!("3"))]).unwrap_err();
    assert!(error.contains("position 1"), "{error}");
    assert!(error.contains("hole"), "{error}");
}

#[test]
fn a_hole_through_fixed_alone_is_an_error() {
    let text = with(
        THREE,
        "      /data/1/languageCode: b\n",
        "      /data/4/languageCode: b\n",
    );
    let error = updated(&text, &[]).unwrap_err();
    assert!(error.contains("hole"), "{error}");
}

// ------------------------------------------------------- a document in a form

const FORM: &str = r#"
kind: asset
section: assets
read:
  main:
    op: GET apis/assets/v1/assets/{assetId}
    params: { assetId: $id }
create:
  op: POST apis/assets/v1/assets
  body: multipart
  mask: updateMask
  fixed:
    /request/tags/0/kind: a
    /request/tags/1/kind: b
    /request/assetType: Model
properties:
  first:
    type: string
    read: main:/displayName
    write: create:/request/tags/0/value
  second:
    type: string
    read: main:/displayName
    write: create:/request/tags/1/value
"#;

fn form_document(text: &str, desired: &[(&str, Value)]) -> (Value, Option<Value>) {
    let definition = parse(text);
    let (call, _) = plan_create(&definition, &values(desired), &ctx()).unwrap();
    let WriteBody::Multipart { fields, .. } = &call.body else {
        panic!("expected a form");
    };
    let request = fields
        .iter()
        .find(|(name, _)| name == "request")
        .map(|(_, text)| serde_json::from_str::<Value>(text).unwrap())
        .unwrap();
    (request, call.params.get("updateMask").cloned())
}

#[test]
fn a_document_in_a_form_leaves_out_an_element_nothing_is_written_into() {
    assert_eq!(
        form_document(FORM, &[("second", json!("v"))]).0,
        json!({"assetType": "Model", "tags": [{"kind": "b", "value": "v"}]})
    );
    assert_eq!(
        form_document(FORM, &[("first", json!("v"))]).0,
        json!({"assetType": "Model", "tags": [{"kind": "a", "value": "v"}]})
    );
    assert_eq!(
        form_document(FORM, &[("first", json!("1")), ("second", json!("2"))]).0,
        json!({"assetType": "Model", "tags": [
            {"kind": "a", "value": "1"},
            {"kind": "b", "value": "2"},
        ]})
    );
}

#[test]
fn a_document_in_a_form_with_every_element_left_out_has_an_empty_list() {
    assert_eq!(
        form_document(FORM, &[]).0,
        json!({"assetType": "Model", "tags": []})
    );
}

#[test]
fn the_mask_of_a_form_names_what_was_written_after_the_move() {
    assert_eq!(
        form_document(FORM, &[("second", json!("v"))]).1,
        Some(json!("tags.0.value"))
    );
}

#[test]
fn a_hole_in_a_document_in_a_form_is_still_an_error() {
    let text = with(
        &with(FORM, "    /request/tags/1/kind: b\n", ""),
        "write: create:/request/tags/1/value",
        "write: create:/request/tags/3/value",
    );
    let definition = parse(&text);
    let error = plan_create(&definition, &values(&[("second", json!("v"))]), &ctx()).unwrap_err();
    assert!(error.contains("`request`"), "{error}");
    assert!(error.contains("`/tags`"), "{error}");
    assert!(error.contains("position 1"), "{error}");
}
