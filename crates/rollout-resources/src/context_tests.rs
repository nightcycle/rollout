//! Tests for context values, selecting from an array, and a value in a parameter.

use std::collections::BTreeSet;

use rbx_web::lenient::{Warning, Warnings};
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

/// An experience that manages its source language and icon, over real operations in the spec.
const EXPERIENCE: &str = r#"
kind: experience
singleton: true
context:
  language: language:/languageCode
read:
  language:
    op: GET gameinternationalization/v1/source-language/games/{gameId}
    params: { gameId: $id }
  icons:
    op: GET gameinternationalization/v1/game-icon/games/{gameId}
    params: { gameId: $id }
update:
  setLanguage:
    op: PATCH gameinternationalization/v1/source-language/games/{gameId}
    params: { gameId: $id, languageCode: $value }
    body: none
  uploadIcon:
    op: POST gameinternationalization/v1/game-icon/games/{gameId}/language-codes/{languageCode}
    params: { gameId: $id, languageCode: $context.language }
    body: multipart
properties:
  sourceLanguage:
    type: string
    read: language:/languageCode
    write: setLanguage:/
  icon:
    type: file
    read: icons:/data/[languageCode=$context.language]/imageId
    omitted-when-unset: true
    extension: png
    write: uploadIcon:/Files
"#;

const CONTEXT_BLOCK: &str = "context:\n  language: language:/languageCode\n";

fn experience() -> Definition {
    Definition::from_yaml_str(EXPERIENCE).unwrap()
}

fn spec() -> Spec {
    Spec::embedded().unwrap()
}

fn pairs(found: Vec<ContractProblem>) -> Vec<(String, String)> {
    found.into_iter().map(|p| (p.kind, p.location)).collect()
}

fn pair(kind: &str, location: &str) -> (String, String) {
    (kind.to_owned(), location.to_owned())
}

fn contract(text: &str) -> Vec<(String, String)> {
    pairs(validate(&Definition::from_yaml_str(text).unwrap(), &spec()))
}

/// The experience with the first `from` replaced by `to`.
fn with(from: &str, to: &str) -> String {
    assert!(EXPERIENCE.contains(from), "{from}");
    EXPERIENCE.replacen(from, to, 1)
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn texts(values: &[(&str, Result<&str, &str>)]) -> ContextValues {
    values
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.map(str::to_owned).map_err(str::to_owned)))
        .collect()
}

fn warning(context: &str, pointer: &str, expected: &str, found: &str) -> Warning {
    Warning {
        context: context.to_owned(),
        pointer: pointer.to_owned(),
        expected: expected.to_owned(),
        found: found.to_owned(),
    }
}

fn read_ref(source: &str, pointer: &str) -> ReadRef {
    ReadRef {
        source: source.to_owned(),
        pointer: pointer.to_owned(),
    }
}

// ------------------------------------------------------------ parsing

#[test]
fn context_is_parsed_in_file_order() {
    let definition = Definition::from_yaml_str(&with(
        CONTEXT_BLOCK,
        "context:\n  zeta: language:/languageCode\n  alpha-1: icons:/data/0/imageId\n",
    ))
    .unwrap();
    assert_eq!(
        definition.context,
        vec![
            ("zeta".to_owned(), read_ref("language", "/languageCode")),
            ("alpha-1".to_owned(), read_ref("icons", "/data/0/imageId")),
        ]
    );
}

#[test]
fn a_definition_without_context_has_none() {
    let text = EXPERIENCE
        .replace(CONTEXT_BLOCK, "")
        .replace("languageCode: $context.language", "languageCode: fr")
        .replace("[languageCode=$context.language]", "0");
    assert!(Definition::from_yaml_str(&text).unwrap().context.is_empty());
}

#[test]
fn a_bad_context_is_a_located_error() {
    let swap = |entry: &str| with(CONTEXT_BLOCK, &format!("context:\n  {entry}\n"));
    assert_eq!(
        parse_err(&swap("1x: language:/languageCode")).0,
        "context.1x"
    );
    assert_eq!(
        parse_err(&swap("bad_name!: language:/languageCode")).0,
        "context.bad_name!"
    );
    assert_eq!(parse_err(&swap("language: nowhere")).0, "context.language");
    assert_eq!(
        parse_err(&with(CONTEXT_BLOCK, "context: {}\n")).0,
        "context"
    );
    assert_eq!(parse_err(&with(CONTEXT_BLOCK, "context: x\n")).0, "context");
}

#[test]
fn context_expressions_parse_in_params_and_fixed() {
    let definition = experience();
    assert_eq!(
        definition.update[1].1.params,
        vec![
            ("gameId".to_owned(), ParamValue::Id),
            (
                "languageCode".to_owned(),
                ParamValue::Context("language".to_owned())
            ),
        ]
    );
    let text = with(
        "    body: multipart\n",
        "    body: json\n    fixed:\n      /a: $context.language\n      /b: { value: $context.language, type: integer }\n",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let fixed = &definition.update[1].1.fixed;
    assert_eq!(fixed[0].1.value, ParamValue::Context("language".to_owned()));
    assert!(!fixed[0].1.integer);
    assert_eq!(fixed[1].1.value, ParamValue::Context("language".to_owned()));
    assert!(fixed[1].1.integer);
    let (location, message) = parse_err(&with(
        "languageCode: $context.language",
        "languageCode: $context.",
    ));
    assert_eq!(location, "update.uploadIcon.params.languageCode");
    assert!(message.contains("$context"), "{message}");
}

#[test]
fn a_value_in_an_update_target_and_a_slash_write_parse() {
    let definition = experience();
    let set = &definition.update[0].1;
    assert_eq!(set.body, BodyKind::None);
    assert_eq!(
        set.params[1],
        ("languageCode".to_owned(), ParamValue::Value)
    );
    assert_eq!(
        definition.property("sourceLanguage").unwrap().write,
        vec![WriteRef {
            target: "setLanguage".to_owned(),
            pointer: "/".to_owned()
        }]
    );
}

const LISTED: &str = r#"
kind: thing
section: things
label:
  fixed:
    - { when: "item:/tags/[k=root]/v", equals: true, use: start }
  from: "item:/names/[lang=en]/value"
list:
  op: GET badges/v1/universes/{universeId}/badges
  params: { universeId: $experience.id }
  items: /data/[kind=a]/rows
  id: /id
properties:
  alpha:
    type: string
    read: "item:/names/[lang=fr]/value"
  beta:
    type: string
    read: ["item:/a/[k=v]/x", "item:/b/[k=~1]/x"]
  gamma:
    type: flags
    members:
      one: "item:/flags/[name=one]/on"
  delta:
    type: file
    read: item:/icon
    import:
      - op: GET thumbnails/v1/badges/icons
        params: { badgeIds: $id }
        location: "/data/[state=Completed]/imageUrl"
"#;

#[test]
fn a_selection_step_is_accepted_where_a_read_is() {
    let definition = Definition::from_yaml_str(LISTED).unwrap();
    assert_eq!(
        definition.list.as_ref().unwrap().items,
        "/data/[kind=a]/rows"
    );
    let label = definition.label.as_ref().unwrap();
    assert_eq!(label.fixed[0].when.pointer, "/tags/[k=root]/v");
    assert_eq!(
        label.from.as_ref().unwrap().pointer,
        "/names/[lang=en]/value"
    );
    assert_eq!(
        definition.property("alpha").unwrap().read[0].pointer,
        "/names/[lang=fr]/value"
    );
    assert_eq!(
        definition.property("beta").unwrap().read[1].pointer,
        "/b/[k=~1]/x"
    );
    match &definition.property("gamma").unwrap().kind {
        PropertyKind::Flags { members } => {
            assert_eq!(members[0].1.pointer, "/flags/[name=one]/on");
        }
        other => panic!("{other:?}"),
    }
    match &definition.property("delta").unwrap().kind {
        PropertyKind::File { import, .. } => assert_eq!(
            import[0].location.as_deref(),
            Some("/data/[state=Completed]/imageUrl")
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_selection_step_is_an_error_where_it_cannot_apply() {
    // A write.
    let (location, message) = parse_err(&with(
        "write: uploadIcon:/Files",
        "write: uploadIcon:/[a=b]",
    ));
    assert_eq!(location, "properties.icon.write");
    assert!(message.contains("selection step"), "{message}");
    // A `fixed` pointer.
    let (location, _) = parse_err(&with(
        "    body: multipart\n",
        "    body: json\n    fixed:\n      /a/[k=v]/b: x\n",
    ));
    assert_eq!(location, "update.uploadIcon.fixed./a/[k=v]/b");
    // A context entry's own read.
    let (location, _) = parse_err(&with(
        CONTEXT_BLOCK,
        "context:\n  language: language:/data/[k=v]/x\n",
    ));
    assert_eq!(location, "context.language");
    // Neither the list's item ID nor its cursor.
    let (location, _) = parse_err(&LISTED.replace("id: /id", "id: /rows/[k=v]/id"));
    assert_eq!(location, "list.id");
    let (location, _) = parse_err(&LISTED.replace(
        "  id: /id",
        "  id: /id\n  page: { param: cursor, next: \"/p/[k=v]/n\" }",
    ));
    assert_eq!(location, "list.page.next");
}

#[test]
fn a_malformed_selection_step_is_an_error_with_its_location() {
    for bad in [
        "[lang]",
        "[=x]",
        "[lang=x",
        "[lang=x]y",
        "[lang=$context.]",
        "[lang=$context.1a]",
    ] {
        let text = LISTED.replace(
            "item:/names/[lang=fr]/value",
            &format!("item:/names/{bad}/value"),
        );
        let (location, message) = parse_err(&text);
        assert_eq!(location, "properties.alpha.read", "{bad}");
        assert!(!message.is_empty(), "{bad}");
    }
}

// ------------------------------------------------------------ resolving

const MANY: &str = r#"
kind: experience
singleton: true
context:
  language: language:/languageCode
  count: language:/count
  missing: language:/nope
  nothing: language:/nul
  object: language:/obj
  flag: language:/flag
  broken: icons:/x
read:
  language:
    op: GET gameinternationalization/v1/source-language/games/{gameId}
    params: { gameId: $id }
  icons:
    op: GET gameinternationalization/v1/game-icon/games/{gameId}
    params: { gameId: $id }
properties:
  sourceLanguage:
    type: string
    read: language:/languageCode
"#;

#[test]
fn context_sources_are_the_sources_context_values_read_from() {
    let many = Definition::from_yaml_str(MANY).unwrap();
    assert_eq!(context_sources(&many), ["language", "icons"]);
    assert_eq!(context_sources(&experience()), ["language"]);
    // A source that only a context value reads from is not needed by properties.
    assert_eq!(sources_needed(&many, None), ["language"]);
    assert_eq!(sources_needed(&experience(), None), ["language", "icons"]);
}

#[test]
fn resolve_context_reads_every_kind_of_value() {
    let definition = Definition::from_yaml_str(MANY).unwrap();
    let mut sources = Sources::new();
    sources.insert(
        "language",
        json!({"languageCode": "fr", "count": 12, "nul": null, "obj": {"a": 1}, "flag": true}),
    );
    sources.insert_failure("icons", "HTTP 403: forbidden");
    let mut warnings = Warnings::new();
    let values = resolve_context(&definition, &sources, &mut warnings);
    assert_eq!(
        values,
        texts(&[
            ("language", Ok("fr")),
            ("count", Ok("12")),
            ("missing", Err("the field `/nope` is not in the response")),
            ("nothing", Err("the field `/nul` is null")),
            (
                "object",
                Err("expected text or a number at `/obj`, found object")
            ),
            (
                "flag",
                Err("expected text or a number at `/flag`, found boolean")
            ),
            ("broken", Err("HTTP 403: forbidden")),
        ])
    );
    let found: Vec<Warning> = warnings.iter().cloned().collect();
    assert_eq!(
        found,
        vec![
            warning(
                "context missing",
                "/nope",
                "the field to be in the response",
                "no such field"
            ),
            warning("context nothing", "/nul", "text or a number", "null"),
            warning("context object", "/obj", "text or a number", "object"),
            warning("context flag", "/flag", "text or a number", "boolean"),
        ]
    );
}

#[test]
fn resolve_context_without_the_source_is_an_error_without_a_warning() {
    let mut warnings = Warnings::new();
    let values = resolve_context(&experience(), &Sources::new(), &mut warnings);
    assert_eq!(
        values,
        texts(&[("language", Err("source `language` was not read"))])
    );
    assert!(warnings.is_empty());
}

#[test]
fn resolve_params_reads_a_context_value() {
    let values = texts(&[("language", Ok("fr")), ("bad", Err("HTTP 403: no"))]);
    let ctx = ParamContext {
        id: Some("7"),
        context: &values,
        ..ParamContext::default()
    };
    let params = vec![
        ("a".to_owned(), ParamValue::Context("language".to_owned())),
        ("b".to_owned(), ParamValue::Id),
    ];
    let resolved = resolve_params(&params, &ctx).unwrap();
    assert_eq!(resolved.get("a"), Some(&json!("fr")));
    assert_eq!(resolved.get("b"), Some(&json!("7")));
    let failed = resolve_params(
        &[("a".to_owned(), ParamValue::Context("bad".to_owned()))],
        &ctx,
    );
    assert_eq!(
        failed.unwrap_err(),
        "context value `bad` could not be read: HTTP 403: no"
    );
    let unknown = resolve_params(
        &[("a".to_owned(), ParamValue::Context("nope".to_owned()))],
        &ctx,
    );
    assert_eq!(
        unknown.unwrap_err(),
        "context value `nope` could not be read: there is no such context value"
    );
}

#[test]
fn a_pointer_is_resolved_with_the_value_escaped() {
    let values = texts(&[
        ("a", Ok("fr")),
        ("slash", Ok("a/b~c")),
        ("bad", Err("nope")),
    ]);
    assert_eq!(
        resolve_pointer("/data/[lang=$context.a]/id", &values).unwrap(),
        "/data/[lang=fr]/id"
    );
    assert_eq!(
        resolve_pointer("/x/[k=$context.slash]/[j=$context.a]", &values).unwrap(),
        "/x/[k=a~1b~0c]/[j=fr]"
    );
    assert_eq!(
        resolve_pointer("/plain/[k=v]", &values).unwrap(),
        "/plain/[k=v]"
    );
    assert_eq!(
        resolve_pointer("/x/[k=$context.bad]", &values).unwrap_err(),
        "context value `bad` could not be read: nope"
    );
    assert!(resolve_pointer("/x/[k=$context.zip]", &values).is_err());
}

// ------------------------------------------------------------ observing

fn icon_property() -> PropertyDef {
    experience().property("icon").unwrap().clone()
}

fn observe_icon(
    property: &PropertyDef,
    body: Value,
    context: ContextValues,
) -> (Observed, Warnings) {
    let mut sources = Sources::new();
    sources.insert("icons", body);
    sources.set_context(context);
    let mut warnings = Warnings::new();
    let observed = observe_property("icon", property, &sources, "experience.icon", &mut warnings);
    (observed, warnings)
}

fn icons() -> Value {
    json!({"data": [
        {"languageCode": "en", "imageId": "11"},
        {"languageCode": "fr", "imageId": "22"},
        {"languageCode": "fr", "imageId": "33"}
    ]})
}

#[test]
fn a_property_is_read_through_a_selection_step() {
    let (observed, warnings) =
        observe_icon(&icon_property(), icons(), texts(&[("language", Ok("fr"))]));
    assert_eq!(observed, Observed::Known(json!("22")));
    assert!(warnings.is_empty());
    let (observed, _) = observe_icon(&icon_property(), icons(), texts(&[("language", Ok("en"))]));
    assert_eq!(observed, Observed::Known(json!("11")));
}

#[test]
fn no_matching_element_is_absent_only_when_omitted_when_unset() {
    let ctx = texts(&[("language", Ok("de"))]);
    let (observed, warnings) = observe_icon(&icon_property(), icons(), ctx.clone());
    assert_eq!(observed, Observed::Absent);
    assert!(warnings.is_empty());

    let mut strict = icon_property();
    strict.omitted_when_unset = false;
    let (observed, warnings) = observe_icon(&strict, icons(), ctx);
    assert_eq!(observed, Observed::Unknown);
    assert_eq!(warnings.len(), 1);
}

#[test]
fn an_unreadable_context_value_makes_the_property_unknown_with_the_reason() {
    let ctx = texts(&[("language", Err("HTTP 403: forbidden"))]);
    let (observed, warnings) = observe_icon(&icon_property(), icons(), ctx.clone());
    assert_eq!(observed, Observed::Unknown);
    let found: Vec<Warning> = warnings.iter().cloned().collect();
    assert_eq!(
        found,
        vec![warning(
            "experience.icon",
            "/data/[languageCode=$context.language]/imageId",
            "a context value that could be read",
            "context value `language` could not be read: HTTP 403: forbidden"
        )]
    );
    let mut sources = Sources::new();
    sources.insert("icons", icons());
    sources.set_context(ctx);
    assert_eq!(
        read_failure(&icon_property(), &sources).as_deref(),
        Some("context value `language` could not be read: HTTP 403: forbidden")
    );
    // With no context value at all, there is nothing to resolve the name with.
    let (observed, _) = observe_icon(&icon_property(), icons(), Vec::new());
    assert_eq!(observed, Observed::Unknown);
}

#[test]
fn a_label_rule_reads_through_a_selection_step() {
    let definition = Definition::from_yaml_str(LISTED).unwrap();
    let names = json!([
        {"lang": "fr", "value": "Bonjour"},
        {"lang": "en", "value": "First Capture"}
    ]);
    let mut sources = Sources::new();
    sources.insert(
        "item",
        json!({"tags": [{"k": "x", "v": false}, {"k": "root", "v": true}], "names": names}),
    );
    let taken = BTreeSet::new();
    assert_eq!(suggest_label(&definition, &sources, &taken), "start");
    sources.insert(
        "item",
        json!({"tags": [{"k": "root", "v": false}], "names": names}),
    );
    assert_eq!(suggest_label(&definition, &sources, &taken), "firstCapture");
}

#[test]
fn a_label_rule_with_a_context_value_resolves_it() {
    let text = LISTED.replace("[lang=en]", "[lang=$context.lang]").replace(
        "list:\n",
        "context:\n  lang: other:/code\nread:\n  other:\n    op: GET gameinternationalization/v1/source-language/games/{gameId}\n    params: { gameId: $experience.id }\nlist:\n",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let mut sources = Sources::new();
    sources.insert(
        "item",
        json!({"names": [
            {"lang": "fr", "value": "Bonjour"},
            {"lang": "en", "value": "First Capture"}
        ]}),
    );
    sources.set_context(texts(&[("lang", Ok("fr"))]));
    let taken = BTreeSet::new();
    assert_eq!(suggest_label(&definition, &sources, &taken), "bonjour");
    // An unreadable value gives no label, so the kind's name is used.
    sources.set_context(texts(&[("lang", Err("gone"))]));
    assert_eq!(suggest_label(&definition, &sources, &taken), "thing");
}

// ------------------------------------------------------------ planning writes

fn param_context(values: &ContextValues) -> ParamContext<'_> {
    ParamContext {
        id: Some("100"),
        experience_id: Some("5"),
        context: values,
        ..ParamContext::default()
    }
}

#[test]
fn a_value_target_sends_the_new_value_as_text() {
    let definition = experience();
    let values = texts(&[("language", Ok("fr"))]);
    let ctx = param_context(&values);
    let changed = vec![("sourceLanguage".to_owned(), json!("de"))];
    let (calls, left) = plan_update(&definition, &changed, &ctx).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "setLanguage");
    assert_eq!(
        call.op,
        "PATCH gameinternationalization/v1/source-language/games/{gameId}"
    );
    assert_eq!(call.params.get("gameId"), Some(&json!("100")));
    assert_eq!(call.params.get("languageCode"), Some(&json!("de")));
    assert_eq!(call.body, WriteBody::None);
    assert_eq!(call.properties, ["sourceLanguage"]);
    // The property unchanged is no call at all.
    let (calls, left) = plan_update(&definition, &[], &ctx).unwrap();
    assert!(calls.is_empty() && left.is_empty());
}

#[test]
fn a_value_target_sends_an_enum_as_its_wire_value_and_a_number_as_text() {
    let text = with(
        "    type: string\n    read: language:/languageCode\n",
        "    type: enum\n    values:\n      - { name: english, wire: en-us }\n      - { name: french, wire: fr-fr }\n    read: language:/languageCode\n",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let values = ContextValues::new();
    let ctx = param_context(&values);
    let changed = vec![("sourceLanguage".to_owned(), json!("french"))];
    let (calls, _) = plan_update(&definition, &changed, &ctx).unwrap();
    assert_eq!(calls[0].params.get("languageCode"), Some(&json!("fr-fr")));

    let numeric = with(
        "    type: string\n    read: language:/languageCode\n",
        "    type: integer\n    read: language:/languageCode\n",
    );
    let definition = Definition::from_yaml_str(&numeric).unwrap();
    let changed = vec![("sourceLanguage".to_owned(), json!(42))];
    let (calls, _) = plan_update(&definition, &changed, &ctx).unwrap();
    assert_eq!(calls[0].params.get("languageCode"), Some(&json!("42")));
}

#[test]
fn context_values_fill_the_parameters_of_update_and_remove_targets() {
    let text = EXPERIENCE.replace(
        "    body: multipart\nproperties",
        "    body: multipart\n    fixed:\n      /code: $context.language\nremove:\n  op: DELETE gameinternationalization/v1/game-icon/games/{gameId}/language-codes/{languageCode}\n  params: { gameId: $id, languageCode: $context.language }\n  body: none\nproperties",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let good = texts(&[("language", Ok("fr"))]);
    let bad = texts(&[("language", Err("HTTP 403: forbidden"))]);

    let changed = vec![("icon".to_owned(), json!("icon.png"))];
    let (calls, _) = plan_update(&definition, &changed, &param_context(&good)).unwrap();
    assert_eq!(calls[0].params.get("languageCode"), Some(&json!("fr")));
    match &calls[0].body {
        WriteBody::Multipart { fields, files } => {
            assert_eq!(fields, &[("code".to_owned(), "fr".to_owned())]);
            assert_eq!(files.len(), 1);
        }
        other => panic!("{other:?}"),
    }
    let error = plan_update(&definition, &changed, &param_context(&bad)).unwrap_err();
    assert!(
        error.contains("context value `language` could not be read: HTTP 403: forbidden"),
        "{error}"
    );

    let call = plan_remove(&definition, &param_context(&good))
        .unwrap()
        .unwrap();
    assert_eq!(call.params.get("languageCode"), Some(&json!("fr")));
    let error = plan_remove(&definition, &param_context(&bad)).unwrap_err();
    assert!(
        error.contains("context value `language` could not be read: HTTP 403: forbidden"),
        "{error}"
    );
}

const PASS: &str = r#"
kind: pass
section: passes
parent: experience
label:
  from: main:/name
list:
  op: GET apis/game-passes/v1/universes/{universeId}/game-passes/creator
  params: { universeId: $experience.id }
  items: /gamePasses
  id: /gamePassId
context:
  language: lang:/languageCode
read:
  lang:
    op: GET gameinternationalization/v1/source-language/games/{gameId}
    params: { gameId: $experience.id }
  main:
    op: GET apis/game-passes/v1/universes/{universeId}/game-passes/{gamePassId}/creator
    params: { universeId: $experience.id, gamePassId: $id }
create:
  op: POST apis/game-passes/v1/universes/{universeId}/game-passes
  params: { universeId: $experience.id }
  body: multipart
  id: /gamePassId
  fixed:
    /description: $context.language
properties:
  name:
    type: string
    read: main:/name
    write: create:/name
"#;

#[test]
fn create_resolves_context_in_fixed() {
    let definition = Definition::from_yaml_str(PASS).unwrap();
    let values = texts(&[("language", Ok("fr"))]);
    let desired = vec![("name".to_owned(), json!("VIP"))];
    let (call, _) = plan_create(&definition, &desired, &param_context(&values)).unwrap();
    match call.body {
        WriteBody::Multipart { fields, .. } => assert_eq!(
            fields,
            [
                ("description".to_owned(), "fr".to_owned()),
                ("name".to_owned(), "VIP".to_owned())
            ]
        ),
        other => panic!("{other:?}"),
    }
    let failed = texts(&[("language", Err("no cookie"))]);
    let error = plan_create(&definition, &desired, &param_context(&failed)).unwrap_err();
    assert!(
        error.contains("context value `language` could not be read: no cookie"),
        "{error}"
    );
}

#[test]
fn create_resolves_context_in_params() {
    let text = PASS.replace(
        "  params: { universeId: $experience.id }\n  body: multipart",
        "  params: { universeId: $context.language }\n  body: multipart",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    let values = texts(&[("language", Ok("fr"))]);
    let desired = vec![("name".to_owned(), json!("VIP"))];
    let (call, _) = plan_create(&definition, &desired, &param_context(&values)).unwrap();
    assert_eq!(call.params.get("universeId"), Some(&json!("fr")));
    let failed = texts(&[("language", Err("no cookie"))]);
    assert!(plan_create(&definition, &desired, &param_context(&failed)).is_err());
}

// ------------------------------------------------------------ contract

#[test]
fn a_definition_that_uses_all_three_features_passes_the_contract() {
    assert_eq!(contract(EXPERIENCE), []);
    assert_eq!(contract(PASS), []);
}

#[test]
fn a_context_with_an_unknown_source_is_flagged() {
    assert_eq!(
        contract(&with(
            CONTEXT_BLOCK,
            "context:\n  language: nowhere:/languageCode\n"
        )),
        [pair("unknown-source", "context.language")]
    );
}

#[test]
fn a_context_source_that_chains_or_uses_the_item_is_flagged() {
    let chained = with(
        "    params: { gameId: $id }\n  icons:",
        "    params: { gameId: $context.language }\n  icons:",
    );
    assert_eq!(
        contract(&chained),
        [pair("bad-context", "context.language")]
    );

    // `$id` is allowed for a singleton and not for a kind with a list.
    let by_id = PASS.replace("gameId: $experience.id", "gameId: $id");
    assert_eq!(contract(&by_id), [pair("bad-context", "context.language")]);
    let from_item = PASS.replace("lang:/languageCode", "item:/name");
    assert_eq!(
        contract(&from_item),
        [pair("bad-context", "context.language")]
    );
}

#[test]
fn an_unknown_context_name_is_flagged_wherever_it_is_used() {
    assert_eq!(
        contract(&with(
            "languageCode: $context.language",
            "languageCode: $context.nope"
        )),
        [pair(
            "unknown-context",
            "update.uploadIcon.params.languageCode"
        )]
    );
    assert_eq!(
        contract(&with(
            "[languageCode=$context.language]",
            "[languageCode=$context.nope]"
        )),
        [pair("unknown-context", "properties.icon.read")]
    );
    assert_eq!(
        contract(&with(
            "op: GET gameinternationalization/v1/game-icon/games/{gameId}\n    params: { gameId: $id }",
            "op: GET gameinternationalization/v1/game-icon/games/{gameId}\n    params: { gameId: $context.nope }"
        )),
        [pair("unknown-context", "read.icons.params.gameId")]
    );
    let fixed = with(
        "    body: multipart\n",
        "    body: json\n    fixed:\n      /x: $context.nope\n",
    );
    let found = contract(&fixed);
    assert!(
        found.contains(&pair("unknown-context", "update.uploadIcon.fixed./x")),
        "{found:?}"
    );
}

#[test]
fn a_selection_step_must_apply_to_an_array_whose_elements_have_the_member() {
    let selecting = "icons:/data/[languageCode=$context.language]/imageId";
    // Not an array: the source language response is an object.
    assert_eq!(
        contract(&with(
            selecting,
            "language:/[languageCode=$context.language]/imageId"
        )),
        [pair("unknown-pointer", "properties.icon.read")]
    );
    // Selecting from a scalar.
    assert_eq!(
        contract(&with(selecting, "icons:/data/0/imageId/[x=y]")),
        [pair("unknown-pointer", "properties.icon.read")]
    );
    // A member the elements do not have.
    assert_eq!(
        contract(&with("[languageCode=", "[nope=")),
        [pair("unknown-pointer", "properties.icon.read")]
    );
    // A field that exists but is not an array.
    assert_eq!(
        contract(&with(
            selecting,
            "language:/languageCode/[languageCode=$context.language]/imageId"
        )),
        [pair("unknown-pointer", "properties.icon.read")]
    );
    // An undocumented property skips the check.
    let undocumented = with(
        "    omitted-when-unset: true\n",
        "    omitted-when-unset: true\n    undocumented: true\n",
    )
    .replace("[languageCode=", "[nope=");
    assert_eq!(contract(&undocumented), []);
}

#[test]
fn a_selection_step_in_an_item_pointer_is_checked_against_the_list_response() {
    let text = r#"
kind: pass
section: passes
parent: experience
label:
  from: item:/name
list:
  op: GET apis/game-passes/v1/universes/{universeId}/game-passes/creator
  params: { universeId: $experience.id }
  items: /gamePasses
  id: /gamePassId
properties:
  name:
    type: string
    read: item:/name
"#;
    assert_eq!(contract(text), []);
    assert_eq!(
        contract(&text.replace("from: item:/name", "from: item:/[name=x]/y")),
        [pair("unknown-pointer", "label.from")]
    );
}

#[test]
fn a_value_target_must_be_written_by_exactly_one_property_with_a_slash() {
    // Written by two properties.
    let two = with(
        "properties:\n",
        "properties:\n  second:\n    type: string\n    write: setLanguage:/\n",
    );
    assert_eq!(contract(&two), [pair("bad-write", "update.setLanguage")]);
    // Written by none.
    let none = with("    write: setLanguage:/\n", "");
    assert_eq!(contract(&none), [pair("bad-write", "update.setLanguage")]);
    // Written by a pointer other than `/`.
    let other = with("write: setLanguage:/\n", "write: setLanguage:/x\n");
    assert_eq!(contract(&other), [pair("bad-write", "update.setLanguage")]);
    // Selected by a write-when as well.
    let selected = with(
        "properties:\n",
        "properties:\n  second:\n    type: string\n    write-when: { fr: setLanguage }\n",
    );
    assert_eq!(
        contract(&selected),
        [pair("bad-write", "update.setLanguage")]
    );
}

#[test]
fn a_value_where_a_body_is_sent_or_in_create_and_remove_is_a_bad_expression() {
    let json_body = with(
        "languageCode: $value }\n    body: none\n",
        "languageCode: $value }\n    body: json\n",
    );
    assert!(contract(&json_body).contains(&pair(
        "bad-expression",
        "update.setLanguage.params.languageCode"
    )));
    let remove = with(
        "properties:\n",
        "remove:\n  op: DELETE gameinternationalization/v1/game-icon/games/{gameId}/language-codes/{languageCode}\n  params: { gameId: $id, languageCode: $value }\n  body: none\nproperties:\n",
    );
    assert_eq!(
        contract(&remove),
        [pair("bad-expression", "remove.params.languageCode")]
    );
}

#[test]
fn a_body_none_target_without_value_is_still_written_only_by_write_when() {
    let plain = with(
        "params: { gameId: $id, languageCode: $value }",
        "params: { gameId: $id, languageCode: en }",
    );
    assert_eq!(
        contract(&plain),
        [pair("bad-write", "properties.sourceLanguage.write")]
    );
}

#[test]
fn only_the_experience_thumbnails_languages_and_secrets_use_context_among_the_builtin_definitions()
{
    // `builtin_tests` validates each of them against the spec with its overlay.
    for definition in builtin().unwrap() {
        let names: Vec<&str> = definition
            .context
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        if [
            "experience",
            "thumbnail",
            "language",
            "translation",
            "icon",
            "localizedThumbnail",
        ]
        .contains(&definition.kind.as_str())
        {
            // Icons and thumbnails are stored per language, so the source language is read first;
            // the supported languages, the translations, and the icons and thumbnails of other
            // languages leave the source language out of their lists.
            assert_eq!(names, ["language"], "{}", definition.kind);
            assert_eq!(context_sources(&definition), ["language"]);
        } else if definition.kind == "assetQuota" {
            // The report lists the quotas of the user that owns the experience, read from the universe.
            assert_eq!(names, ["user"]);
            assert_eq!(context_sources(&definition), ["universe"]);
            assert_eq!(definition.context_strip_of("user"), Some("users/"));
        } else if definition.kind == "secret" {
            // A secret is sealed to the experience's public key, and sent with the ID of that key.
            assert_eq!(names, ["publicKey", "keyId"]);
            assert_eq!(context_sources(&definition), ["key"]);
        } else {
            assert!(names.is_empty(), "{}", definition.kind);
        }
    }
}

#[test]
fn the_builtin_icon_is_read_for_the_source_language_only() {
    let experience = builtin_definition("experience").unwrap().unwrap();
    let icon = experience.property("icon").unwrap();
    let mut sources = Sources::new();
    sources.insert(
        "icons",
        json!({ "data": [
            { "languageCode": "fr", "imageId": "800" },
            { "languageCode": "en", "imageId": "900" },
        ] }),
    );
    sources.set_context(vec![("language".to_owned(), Ok("en".to_owned()))]);
    let mut warnings = Warnings::new();
    assert_eq!(
        observe_property("icon", icon, &sources, "experience", &mut warnings),
        Observed::Known(json!("900"))
    );
    // No icon for that language is "not set", not a broken read.
    sources.set_context(vec![("language".to_owned(), Ok("de".to_owned()))]);
    assert_eq!(
        observe_property("icon", icon, &sources, "experience", &mut warnings),
        Observed::Absent
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    // Without the source language, the icon cannot be found at all.
    sources.set_context(vec![(
        "language".to_owned(),
        Err("HTTP 403: Scope not authorized.".to_owned()),
    )]);
    assert_eq!(
        observe_property("icon", icon, &sources, "experience", &mut warnings),
        Observed::Unknown
    );
}

#[test]
fn the_builtin_source_language_is_written_in_the_query() {
    let experience = builtin_definition("experience").unwrap().unwrap();
    let context = ParamContext {
        id: Some("100"),
        experience_id: Some("100"),
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    };
    let (calls, left) = plan_update(
        &experience,
        &[("sourceLanguage".to_owned(), json!("fr"))],
        &context,
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].op,
        "PATCH gameinternationalization/v1/source-language/games/{gameId}"
    );
    assert_eq!(
        serde_json::Value::Object(calls[0].params.clone()),
        json!({ "gameId": "100", "languageCode": "fr" })
    );
    assert_eq!(calls[0].body, WriteBody::None);
    assert_eq!(calls[0].properties, ["sourceLanguage"]);
}

#[test]
fn an_icon_upload_is_addressed_by_the_source_language() {
    // The built-in experience offers no upload (Roblox refused it for the source language), so the
    // upload is put back with the patch a project would use.
    let patch = json!({
        "update": {"icon": {
            "op": "POST gameinternationalization/v1/game-icon/games/{gameId}/language-codes/{languageCode}",
            "params": {"gameId": "$id", "languageCode": "$context.language"},
            "body": "multipart"
        }},
        "properties": {"icon": {"read-only": null, "write": "icon:/Files", "doubt": null}}
    });
    let experience = builtin_with_patches(&[("experience", &patch)])
        .unwrap()
        .into_iter()
        .find(|d| d.kind == "experience")
        .unwrap();
    let values = [("language".to_owned(), Ok("en".to_owned()))];
    let context = ParamContext {
        id: Some("100"),
        experience_id: Some("100"),
        parent_id: None,
        value: None,
        context: &values,
        fresh: &[],
    };
    let (calls, left) = plan_update(
        &experience,
        &[("icon".to_owned(), json!("assets/icon.png"))],
        &context,
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(
        serde_json::Value::Object(calls[0].params.clone()),
        json!({ "gameId": "100", "languageCode": "en" })
    );
    match &calls[0].body {
        WriteBody::Multipart { fields, files } => {
            assert!(fields.is_empty());
            assert_eq!(files.len(), 1);
            assert_eq!(files[0].field, "Files");
            assert_eq!(files[0].path, "assets/icon.png");
        }
        other => panic!("expected a form, found {other:?}"),
    }
    // Without the source language the upload cannot be addressed.
    let unread = [("language".to_owned(), Err("HTTP 403".to_owned()))];
    let context = ParamContext {
        context: &unread,
        ..context
    };
    let error = plan_update(
        &experience,
        &[("icon".to_owned(), json!("assets/icon.png"))],
        &context,
    )
    .unwrap_err();
    assert!(
        error.contains("language") && error.contains("403"),
        "{error}"
    );
}

#[test]
fn reading_uses_context_by_pointer_source_params_or_item() {
    let definition = experience();
    assert!(reading_uses_context(&definition, None));
    assert!(reading_uses_context(&definition, Some(&["icon"])));
    assert!(!reading_uses_context(
        &definition,
        Some(&["sourceLanguage"])
    ));
    assert!(!reading_uses_context(&definition, Some(&[])));
    // A source whose parameters use a context value.
    let text = with(
        "    params: { gameId: $id }\n  icons:",
        "    params: { gameId: $id }\n  icons2:\n    op: GET gameinternationalization/v1/game-icon/games/{gameId}\n    params: { gameId: $context.language }\n  icons:",
    )
    .replace("    read: language:/languageCode\n    write", "    read: icons2:/data/0/imageId\n    write");
    let definition = Definition::from_yaml_str(&text).unwrap();
    assert!(reading_uses_context(&definition, Some(&["sourceLanguage"])));
    // `item` of a list that uses a context value.
    let listed = Definition::from_yaml_str(PASS).unwrap();
    assert!(!reading_uses_context(&listed, None));
    let by_item = PASS
        .replace(
            "params: { universeId: $experience.id }\n  items",
            "params: { universeId: $context.language }\n  items",
        )
        .replace("    read: main:/name\n", "    read: item:/name\n");
    let listed = Definition::from_yaml_str(&by_item).unwrap();
    assert!(reading_uses_context(&listed, Some(&["name"])));
    assert!(listing_uses_context(&listed));
    assert!(!listing_uses_context(&experience()));
    let items = PASS.replace("items: /gamePasses", "items: \"/a/[k=$context.language]\"");
    assert!(listing_uses_context(
        &Definition::from_yaml_str(&items).unwrap()
    ));
}

#[test]
fn labelling_and_importing_use_context_by_pointer_or_params() {
    assert!(!labelling_uses_context(&experience()));
    let text = PASS.replace(
        "from: main:/name",
        "from: \"main:/names/[l=$context.language]\"",
    );
    assert!(labelling_uses_context(
        &Definition::from_yaml_str(&text).unwrap()
    ));
    assert!(!importing_uses_context(&experience(), None));
    let by_location = with(
        "    extension: png\n",
        "    extension: png\n    import:\n      - op: GET gameinternationalization/v1/game-icon/games/{gameId}\n        params: { gameId: $id }\n        location: \"/data/[languageCode=$context.language]/imageUrl\"\n",
    );
    let definition = Definition::from_yaml_str(&by_location).unwrap();
    assert!(importing_uses_context(&definition, None));
    assert!(importing_uses_context(&definition, Some(&["icon"])));
    assert!(!importing_uses_context(
        &definition,
        Some(&["sourceLanguage"])
    ));
    let by_params = by_location
        .replace(
            "params: { gameId: $id }\n        location",
            "params: { gameId: $context.language }\n        location",
        )
        .replace("[languageCode=$context.language]/imageUrl", "0/imageUrl");
    assert!(importing_uses_context(
        &Definition::from_yaml_str(&by_params).unwrap(),
        None
    ));
}

#[test]
fn writing_uses_context_by_the_targets_the_properties_write_to() {
    let definition = experience();
    assert!(writing_uses_context(&definition, &["icon"], false, false));
    // `$value` is not a context value.
    assert!(!writing_uses_context(
        &definition,
        &["sourceLanguage"],
        false,
        false
    ));
    assert!(!writing_uses_context(&definition, &[], false, false));
    // Through `write-when`.
    let selected = with(
        "properties:\n",
        "properties:\n  toggle:\n    type: boolean\n    write-when: { true: uploadIcon }\n",
    );
    let definition = Definition::from_yaml_str(&selected).unwrap();
    assert!(writing_uses_context(&definition, &["toggle"], false, false));
    // `create` and `remove`, only when that is what is happening.
    let definition = Definition::from_yaml_str(PASS).unwrap();
    assert!(writing_uses_context(&definition, &["name"], true, false));
    assert!(!writing_uses_context(&definition, &["name"], false, false));
    let removing = with(
        "properties:\n",
        "remove:\n  op: DELETE gameinternationalization/v1/game-icon/games/{gameId}/language-codes/{languageCode}\n  params: { gameId: $id, languageCode: $context.language }\n  body: none\nproperties:\n",
    );
    let definition = Definition::from_yaml_str(&removing).unwrap();
    assert!(writing_uses_context(&definition, &[], false, true));
    assert!(!writing_uses_context(&definition, &[], false, false));
    // `fixed` counts too.
    let fixed = with(
        "    body: multipart\n",
        "    body: multipart\n    fixed:\n      /code: $context.language\n",
    )
    .replace("languageCode: $context.language", "languageCode: fr");
    let definition = Definition::from_yaml_str(&fixed).unwrap();
    assert!(writing_uses_context(&definition, &["icon"], false, false));
}
