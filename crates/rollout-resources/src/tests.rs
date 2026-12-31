use std::collections::BTreeSet;

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const BADGE: &str = r#"
kind: badge
section: badges
parent: experience

label:
  from: main:/name

list:
  op: GET badges/v1/universes/{universeId}/badges
  params: { universeId: $experience.id, limit: 100 }
  anonymous: true
  items: /data
  id: /id
  page: { param: cursor, next: /nextPageCursor }

read:
  main:
    op: GET badges/v1/badges/{badgeId}
    params: { badgeId: $id }
    anonymous: true

properties:
  name:
    type: string
    read: main:/name
  description:
    type: string
    read: main:/description
    default: ""
  enabled:
    type: boolean
    read: main:/enabled
  icon:
    type: file
    read: main:/iconImageId
    extension: png
    import:
      - op: GET apis/asset-delivery-api/v1/assetId/{assetId}
        params: { assetId: $value }
        location: /location
      - op: GET thumbnails/v1/badges/icons
        params: { badgeIds: $id, size: 150x150, format: Png }
        location: /data/0/imageUrl
        lossy: true
"#;

fn badge() -> Definition {
    Definition::from_yaml_str(BADGE).unwrap()
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

/// A minimal valid singleton with `extra` as its properties.
fn with_properties(extra: &str) -> String {
    format!(
        "kind: thing\nsingleton: true\nread:\n  main:\n    op: GET x/{{id}}\nproperties:\n{extra}"
    )
}

fn single_property(yaml: &str) -> PropertyDef {
    let def = Definition::from_yaml_str(&with_properties(yaml)).unwrap();
    def.properties.into_iter().next().unwrap().1
}

fn lit(v: Value) -> ParamValue {
    ParamValue::Literal(v)
}

fn pairs(found: Vec<ContractProblem>) -> Vec<(String, String)> {
    found.into_iter().map(|p| (p.kind, p.location)).collect()
}

fn pair(kind: &str, location: &str) -> (String, String) {
    (kind.to_owned(), location.to_owned())
}

// ------------------------------------------------------------ parsing

#[test]
fn parses_the_badge_example_completely() {
    let def = badge();
    assert_eq!(def.kind, "badge");
    assert_eq!(def.section.as_deref(), Some("badges"));
    assert!(!def.singleton);
    assert_eq!(def.parent.as_deref(), Some("experience"));
    let label = def.label.as_ref().unwrap();
    assert!(label.fixed.is_empty());
    assert_eq!(
        label.from,
        Some(ReadRef {
            source: "main".into(),
            pointer: "/name".into()
        })
    );
    let list = def.list.as_ref().unwrap();
    assert_eq!(list.op, "GET badges/v1/universes/{universeId}/badges");
    assert_eq!(
        list.params,
        vec![
            ("universeId".to_owned(), ParamValue::ExperienceId),
            ("limit".to_owned(), lit(json!(100))),
        ]
    );
    assert!(list.anonymous);
    assert_eq!(list.items, "/data");
    assert_eq!(list.id, "/id");
    assert_eq!(
        list.page,
        Some(PageDef {
            param: "cursor".into(),
            next: "/nextPageCursor".into(),
        })
    );
    assert_eq!(def.read.len(), 1);
    let main = def.source("main").unwrap();
    assert_eq!(main.op, "GET badges/v1/badges/{badgeId}");
    assert_eq!(main.params, vec![("badgeId".to_owned(), ParamValue::Id)]);
    assert!(main.anonymous);
    assert!(!main.optional);
    assert!(def.source("nope").is_none());

    let names: Vec<&str> = def.properties.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["name", "description", "enabled", "icon"]);
    let name = def.property("name").unwrap();
    assert_eq!(name.kind, PropertyKind::String);
    assert_eq!(
        name.read,
        vec![ReadRef {
            source: "main".into(),
            pointer: "/name".into()
        }]
    );
    assert_eq!(name.default, None);
    assert!(!name.read_only && !name.undocumented);
    assert_eq!(name.verified, Verified::Documented);
    assert!(name.write.is_empty());
    assert_eq!(name.grade(), Grade::Full);
    assert_eq!(
        def.property("description").unwrap().default,
        Some(json!(""))
    );
    assert_eq!(def.property("enabled").unwrap().kind, PropertyKind::Boolean);

    let icon = def.property("icon").unwrap();
    assert_eq!(icon.grade(), Grade::Identity);
    assert_eq!(icon.read[0].pointer, "/iconImageId");
    let PropertyKind::File {
        extension, import, ..
    } = &icon.kind
    else {
        panic!("not a file");
    };
    assert_eq!(extension.as_deref(), Some("png"));
    assert_eq!(import.len(), 2);
    assert_eq!(
        import[0].op,
        "GET apis/asset-delivery-api/v1/assetId/{assetId}"
    );
    assert_eq!(
        import[0].params,
        vec![("assetId".to_owned(), ParamValue::Value)]
    );
    assert_eq!(import[0].location.as_deref(), Some("/location"));
    assert!(!import[0].body && !import[0].lossy && !import[0].anonymous);
    assert_eq!(
        import[1].params,
        vec![
            ("badgeIds".to_owned(), ParamValue::Id),
            ("size".to_owned(), lit(json!("150x150"))),
            ("format".to_owned(), lit(json!("Png"))),
        ]
    );
    assert_eq!(import[1].location.as_deref(), Some("/data/0/imageUrl"));
    assert!(import[1].lossy);
    assert!(def.create.is_none() && def.update.is_empty() && def.remove == RemoveDef::None);
}

#[test]
fn parses_a_singleton_with_write_keys() {
    let def = Definition::from_yaml_str(
        r#"
kind: experience
singleton: true
read:
  cloud: { op: "GET apis/cloud/v2/universes/{universeId}", params: { universeId: $id }, optional: true }
properties:
  name: { type: string, read: "cloud:/displayName", write: "main:/displayName" }
create:
  op: POST x
  body: json
  costs-robux: true
update:
  main: { op: PATCH y, body: json }
remove: none
"#,
    )
    .unwrap();
    assert!(def.singleton);
    assert!(def.section.is_none() && def.list.is_none() && def.label.is_none());
    assert!(def.source("cloud").unwrap().optional);
    let create = def.create.as_ref().unwrap();
    assert_eq!(create.op, "POST x");
    assert_eq!(create.body, BodyKind::Json);
    assert!(create.costs_robux);
    assert_eq!(def.update.len(), 1);
    assert_eq!(def.update[0].0, "main");
    assert_eq!(def.update[0].1.op, "PATCH y");
    assert_eq!(def.remove, RemoveDef::None);
    assert_eq!(
        def.property("name").unwrap().write,
        vec![WriteRef {
            target: "main".to_owned(),
            pointer: "/displayName".to_owned()
        }]
    );
}

#[test]
fn preserves_the_order_of_read_and_properties() {
    let def = Definition::from_yaml_str(
        r#"
kind: k
singleton: true
read:
  zeta: { op: GET a }
  alpha: { op: GET b }
  mid: { op: GET c }
properties:
  z: { type: string }
  a: { type: string }
  m: { type: string }
"#,
    )
    .unwrap();
    let sources: Vec<&str> = def.read.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(sources, ["zeta", "alpha", "mid"]);
    let props: Vec<&str> = def.properties.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(props, ["z", "a", "m"]);
}

#[test]
fn parses_enum_flags_and_alternatives() {
    let def = Definition::from_yaml_str(
        r#"
kind: k
singleton: true
read:
  a: { op: GET a }
  b: { op: GET b }
properties:
  visibility:
    type: enum
    read: [ "a:/visibility", "b:/privacyType" ]
    values:
      - { name: public, wire: Public, number: 1 }
      - { name: private }
    default: private
    verified: probed
    read-only: true
    undocumented: true
  devices:
    type: flags
    members: { desktop: "a:/desktopEnabled", phone: "b:/phone" }
  dotted.name.here: { type: integer, read: "a:" }
"#,
    )
    .unwrap();
    let vis = def.property("visibility").unwrap();
    assert_eq!(vis.read.len(), 2);
    assert_eq!(vis.read[1].source, "b");
    assert_eq!(vis.default, Some(json!("private")));
    assert_eq!(vis.verified, Verified::Probed);
    assert!(vis.read_only && vis.undocumented);
    let PropertyKind::Enum { values } = &vis.kind else {
        panic!()
    };
    assert_eq!(
        values[0],
        EnumValue {
            name: "public".into(),
            wire: "Public".into(),
            number: Some(1),
            read_only: false
        }
    );
    assert_eq!(
        values[1],
        EnumValue {
            name: "private".into(),
            wire: "private".into(),
            number: None,
            read_only: false
        }
    );
    let devices = def.property("devices").unwrap();
    assert_eq!(devices.grade(), Grade::Full);
    assert!(devices.read.is_empty());
    let PropertyKind::Flags { members } = &devices.kind else {
        panic!()
    };
    assert_eq!(members[0].0, "desktop");
    assert_eq!(members[1].1.source, "b");
    let dotted = def.property("dotted.name.here").unwrap();
    assert_eq!(dotted.read[0].pointer, "");
    assert_eq!(
        single_property("  p: { type: string }\n").grade(),
        Grade::None
    );
}

#[test]
fn parses_label_rules() {
    let def = Definition::from_yaml_str(
        r#"
kind: place
section: places
label:
  fixed:
    - { when: main:/root, equals: true, use: start }
  from: main:/displayName
list: { op: GET l, items: /items, id: /id }
read: { main: { op: GET m } }
properties: {}
"#,
    )
    .unwrap();
    let label = def.label.unwrap();
    assert_eq!(label.fixed.len(), 1);
    assert_eq!(label.fixed[0].when.pointer, "/root");
    assert_eq!(label.fixed[0].equals, json!(true));
    assert_eq!(label.fixed[0].label, "start");
    assert_eq!(label.from.unwrap().pointer, "/displayName");
}

#[test]
fn every_param_value_form() {
    let def = Definition::from_yaml_str(
        r#"
kind: k
singleton: true
read:
  main:
    op: GET a
    params:
      a: $id
      b: $experience.id
      c: $parent.id
      d: $value
      e: 5
      f: text
      g: true
      h: [1, 2]
      i: ""
properties: {}
"#,
    )
    .unwrap();
    let params = &def.source("main").unwrap().params;
    let expected = vec![
        ("a".to_owned(), ParamValue::Id),
        ("b".to_owned(), ParamValue::ExperienceId),
        ("c".to_owned(), ParamValue::ParentId),
        ("d".to_owned(), ParamValue::Value),
        ("e".to_owned(), lit(json!(5))),
        ("f".to_owned(), lit(json!("text"))),
        ("g".to_owned(), lit(json!(true))),
        ("h".to_owned(), lit(json!([1, 2]))),
        ("i".to_owned(), lit(json!(""))),
    ];
    assert_eq!(params, &expected);
}

#[test]
fn bad_dollar_expression_is_an_error() {
    let (loc, msg) = parse_err(
        "kind: k\nsingleton: true\nread:\n  main: { op: GET a, params: { x: $nope } }\nproperties: {}\n",
    );
    assert_eq!(loc, "read.main.params.x");
    assert!(msg.contains("$nope"), "{msg}");
}

#[test]
fn error_rules_report_locations() {
    let base =
        |top: &str| format!("kind: k\n{top}read: {{ main: {{ op: GET a }} }}\nproperties: {{}}\n");
    // Unknown top-level key.
    let (loc, msg) = parse_err(&base("singleton: true\nbogus: 1\n"));
    assert_eq!(loc, "bogus");
    assert!(msg.contains("bogus"));
    // Singleton forbids section; a non-singleton requires section, label and list.
    assert_eq!(
        parse_err(&base("singleton: true\nsection: s\n")).0,
        "section"
    );
    assert_eq!(parse_err(&base("")).0, "section");
    // A kind with a list needs label rules; one without a list does not (see `docs/13`).
    assert_eq!(
        parse_err(&base("section: s\nlist: { op: x, items: /a, id: /b }\n")).0,
        "label"
    );
    assert_eq!(
        parse_err(&base("singleton: true\nlabel: { from: \"m:/n\" }\n")).0,
        "label"
    );
    // Missing kind, read, properties.
    assert_eq!(
        parse_err("singleton: true\nread: {m: {op: x}}\nproperties: {}\n").0,
        "kind"
    );
    assert_eq!(
        parse_err("kind: k\nsingleton: true\nproperties: {}\n").0,
        "read"
    );
    assert_eq!(
        parse_err("kind: k\nsingleton: true\nread: {m: {op: x}}\n").0,
        "properties"
    );
    // Wrong type, wrong root.
    assert_eq!(parse_err("kind: 5\n").0, "kind");
    assert_eq!(parse_err("- a\n").0, "");
    // Unknown key inside a source, a property and an import.
    let (loc, _) =
        parse_err("kind: k\nsingleton: true\nread: { m: { op: x, extra: 1 } }\nproperties: {}\n");
    assert_eq!(loc, "read.m.extra");
    let (loc, _) = parse_err(&with_properties("  p: { type: string, extension: png }\n"));
    assert_eq!(loc, "properties.p.extension");
    let (loc, _) = parse_err(&with_properties(
        "  icon:\n    type: file\n    import:\n      - { op: a, body: true }\n      - { op: b, body: true, nope: 1 }\n",
    ));
    assert_eq!(loc, "properties.icon.import[1].nope");
    // A file import needs exactly one of location and body.
    let (loc, msg) = parse_err(&with_properties(
        "  icon:\n    type: file\n    import:\n      - { op: a, body: true }\n      - { op: b }\n",
    ));
    assert_eq!(loc, "properties.icon.import[1]");
    assert!(msg.contains("location"));
    let (loc, _) = parse_err(&with_properties(
        "  icon:\n    type: file\n    import:\n      - { op: b, body: true, location: /x }\n",
    ));
    assert_eq!(loc, "properties.icon.import[0]");
    // Enum rules.
    let (loc, _) = parse_err(&with_properties("  e: { type: enum, values: [] }\n"));
    assert_eq!(loc, "properties.e.values");
    let (loc, _) = parse_err(&with_properties("  e: { type: enum }\n"));
    assert_eq!(loc, "properties.e.values");
    let (loc, _) = parse_err(&with_properties(
        "  e: { type: enum, values: [{ name: a }, { wire: b }] }\n",
    ));
    assert_eq!(loc, "properties.e.values[1].name");
    // Bad type, bad read refs, bad verified.
    assert_eq!(
        parse_err(&with_properties("  p: { type: blob }\n")).0,
        "properties.p.type"
    );
    assert_eq!(
        parse_err(&with_properties("  p: { type: string, read: nocolon }\n")).0,
        "properties.p.read"
    );
    assert_eq!(
        parse_err(&with_properties(
            "  p: { type: string, read: [ \"m:/a\", \"m:a\" ] }\n"
        ))
        .0,
        "properties.p.read[1]"
    );
    assert_eq!(
        parse_err(&with_properties(
            "  p: { type: string, read: \"m:/a~2\" }\n"
        ))
        .0,
        "properties.p.read"
    );
    assert_eq!(
        parse_err(&with_properties("  p: { type: string, verified: sure }\n")).0,
        "properties.p.verified"
    );
    // A default that does not fit the type.
    assert_eq!(
        parse_err(&with_properties("  p: { type: integer, default: abc }\n")).0,
        "properties.p.default"
    );
    // `item` is reserved.
    assert_eq!(
        parse_err("kind: k\nsingleton: true\nread: { item: { op: x } }\nproperties: {}\n").0,
        "read.item"
    );
    // YAML syntax error.
    assert!(matches!(
        Definition::from_yaml_str("kind: [unclosed"),
        Err(DefinitionError::Yaml(_))
    ));
}

#[test]
fn error_display_includes_location() {
    let err = Definition::from_yaml_str("kind: k\nbogus: 1\n").unwrap_err();
    assert_eq!(err.to_string(), "bogus: unknown key `bogus`");
}

// ------------------------------------------------------------ params

#[test]
fn resolve_params_each_expression() {
    let value = json!("v");
    let ctx = ParamContext {
        id: Some("1"),
        experience_id: Some("2"),
        parent_id: Some("3"),
        value: Some(&value),
        context: &[],
        fresh: &[],
    };
    let params = vec![
        ("a".to_owned(), ParamValue::Id),
        ("b".to_owned(), ParamValue::ExperienceId),
        ("c".to_owned(), ParamValue::ParentId),
        ("d".to_owned(), ParamValue::Value),
        ("e".to_owned(), lit(json!(100))),
    ];
    let map = resolve_params(&params, &ctx).unwrap();
    assert_eq!(
        Value::Object(map),
        json!({"a": "1", "b": "2", "c": "3", "d": "v", "e": 100})
    );
    assert!(
        resolve_params(&[], &ParamContext::default())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn resolve_params_missing_context_names_the_expression() {
    let none = ParamContext::default();
    for (param, name) in [
        (ParamValue::Id, "$id"),
        (ParamValue::ExperienceId, "$experience.id"),
        (ParamValue::ParentId, "$parent.id"),
        (ParamValue::Value, "$value"),
    ] {
        let err = resolve_params(&[("p".to_owned(), param)], &none).unwrap_err();
        assert!(err.contains(name), "{err}");
    }
}

// ------------------------------------------------------------ observe

fn sources(value: Value) -> Sources {
    let mut s = Sources::new();
    s.insert("main", value);
    s
}

fn observe_one(yaml: &str, value: Value) -> (Observed, Warnings) {
    let property = single_property(yaml);
    let s = sources(value);
    let mut w = Warnings::new();
    let observed = observe_property("p", &property, &s, "ctx", &mut w);
    (observed, w)
}

#[test]
fn observe_scalars_known_absent_unknown() {
    let cases = [
        (
            "string",
            json!({"v": "hi"}),
            json!("hi"),
            json!({"v": {"x": 1}}),
        ),
        ("integer", json!({"v": 7}), json!(7), json!({"v": "seven"})),
        ("number", json!({"v": 2.5}), json!(2.5), json!({"v": "x"})),
        (
            "boolean",
            json!({"v": true}),
            json!(true),
            json!({"v": "maybe"}),
        ),
    ];
    for (ty, known, expect, bad) in cases {
        let yaml = format!("  p: {{ type: {ty}, read: \"main:/v\" }}\n");
        assert_eq!(observe_one(&yaml, known).0, Observed::Known(expect), "{ty}");
        let (absent, w) = observe_one(&yaml, json!({"v": null}));
        assert_eq!(absent, Observed::Absent, "{ty}");
        assert!(w.is_empty());
        let (unknown, w) = observe_one(&yaml, bad);
        assert_eq!(unknown, Observed::Unknown, "{ty}");
        assert_eq!(w.len(), 1, "{ty}");
    }
    // Null is absent; a whole number reads as an integer-valued number.
    let yaml = "  p: { type: number, read: \"main:/v\" }\n";
    assert_eq!(observe_one(yaml, json!({"v": null})).0, Observed::Absent);
    assert_eq!(
        observe_one(yaml, json!({"v": 5})).0,
        Observed::Known(json!(5))
    );
}

#[test]
fn observe_absent_with_default_is_known() {
    let yaml = "  p: { type: string, read: \"main:/v\", default: \"\" }\n";
    assert_eq!(
        observe_one(yaml, json!({"v": null})).0,
        Observed::Known(json!(""))
    );
    // But unknown stays unknown.
    assert_eq!(observe_one(yaml, json!({"v": []})).0, Observed::Unknown);
}

#[test]
fn observe_alternatives_use_the_second_when_the_first_is_absent() {
    let yaml = "  p: { type: string, read: [ \"main:/new\", \"main:/old\" ] }\n";
    assert_eq!(
        observe_one(yaml, json!({"old": "o"})).0,
        Observed::Known(json!("o"))
    );
    assert_eq!(
        observe_one(yaml, json!({"new": "n", "old": "o"})).0,
        Observed::Known(json!("n"))
    );
    assert_eq!(
        observe_one(yaml, json!({"new": null, "old": null})).0,
        Observed::Absent
    );
    // First unknown, second known: known wins. First unknown, second absent: unknown.
    assert_eq!(
        observe_one(yaml, json!({"new": {}, "old": "o"})).0,
        Observed::Known(json!("o"))
    );
    assert_eq!(observe_one(yaml, json!({"new": {}})).0, Observed::Unknown);
}

const ENUM: &str = "  p:\n    type: enum\n    read: \"main:/v\"\n    values:\n      - { name: public, wire: PUBLIC_ACCESS, number: 1 }\n      - { name: private, number: 2 }\n";

#[test]
fn observe_enum_by_wire_name_number_and_case() {
    let known = |v: Value| observe_one(ENUM, json!({ "v": v })).0;
    assert_eq!(
        known(json!("PUBLIC_ACCESS")),
        Observed::Known(json!("public"))
    );
    assert_eq!(
        known(json!("public_access")),
        Observed::Known(json!("public"))
    );
    assert_eq!(known(json!("private")), Observed::Known(json!("private")));
    assert_eq!(known(json!("PRIVATE")), Observed::Known(json!("private")));
    assert_eq!(known(json!(1)), Observed::Known(json!("public")));
    assert_eq!(known(json!(2)), Observed::Known(json!("private")));
    let (none, w) = observe_one(ENUM, json!({"v": "friends"}));
    assert_eq!(none, Observed::Unknown);
    assert_eq!(w.len(), 1);
    assert_eq!(observe_one(ENUM, json!({"v": 9})).0, Observed::Unknown);
    assert_eq!(observe_one(ENUM, json!({"v": null})).0, Observed::Absent);
}

const FLAGS: &str =
    "  p:\n    type: flags\n    members: { a: \"main:/a\", b: \"main:/b\", c: \"main:/c\" }\n";

#[test]
fn observe_flags() {
    let all = observe_one(FLAGS, json!({"a": true, "b": true, "c": true})).0;
    assert_eq!(all, Observed::Known(json!(["a", "b", "c"])));
    let some = observe_one(FLAGS, json!({"c": true, "a": true, "b": false})).0;
    assert_eq!(some, Observed::Known(json!(["a", "c"])));
    let none = observe_one(FLAGS, json!({"a": false, "b": false, "c": false})).0;
    assert_eq!(none, Observed::Known(json!([])));
    // A null member counts as false.
    let nulls = observe_one(FLAGS, json!({"a": true, "b": null, "c": null})).0;
    assert_eq!(nulls, Observed::Known(json!(["a"])));
    // A member that cannot be read makes the property unknown.
    let (unknown, w) = observe_one(FLAGS, json!({"a": true, "b": "perhaps", "c": false}));
    assert_eq!(unknown, Observed::Unknown);
    assert_eq!(w.len(), 1);
}

fn only_warning(w: &Warnings) -> rbx_web::lenient::Warning {
    assert_eq!(w.len(), 1, "{:?}", w.iter().collect::<Vec<_>>());
    w.iter().next().cloned().unwrap()
}

#[test]
fn omitted_when_unset_parses_and_defaults_to_false() {
    assert!(!single_property("  p: { type: string, read: \"main:/v\" }\n").omitted_when_unset);
    assert!(
        single_property("  p: { type: string, read: \"main:/v\", omitted-when-unset: true }\n")
            .omitted_when_unset
    );
    assert!(
        !single_property("  p: { type: string, read: \"main:/v\", omitted-when-unset: false }\n")
            .omitted_when_unset
    );
    let flags = single_property(
        "  p: { type: flags, omitted-when-unset: true, members: { a: \"main:/a\" } }\n",
    );
    assert!(flags.omitted_when_unset);
}

#[test]
fn omitted_when_unset_needs_a_read() {
    let (location, message) = parse_err(&with_properties(
        "  p: { type: string, omitted-when-unset: true }\n",
    ));
    assert_eq!(location, "properties.p.omitted-when-unset");
    assert_eq!(
        message,
        "only a property with a `read` can be omitted when unset"
    );
    let (location, _) = parse_err(&with_properties(
        "  p: { type: string, read: \"main:/v\", omitted-when-unset: yes-please }\n",
    ));
    assert_eq!(location, "properties.p.omitted-when-unset");
}

#[test]
fn observe_missing_field_is_unknown_with_one_warning() {
    let (observed, w) = observe_one("  p: { type: string, read: \"main:/v\" }\n", json!({}));
    assert_eq!(observed, Observed::Unknown);
    let warning = only_warning(&w);
    assert_eq!(warning.context, "ctx");
    assert_eq!(warning.pointer, "/v");
    assert_eq!(warning.expected, "the field to be in the response");
    assert_eq!(warning.found, "no such field");
}

#[test]
fn observe_missing_field_with_omitted_when_unset_is_absent_or_the_default() {
    let yaml = "  p: { type: string, read: \"main:/v\", omitted-when-unset: true }\n";
    let (observed, w) = observe_one(yaml, json!({}));
    assert_eq!(observed, Observed::Absent);
    assert!(w.is_empty());
    let yaml = "  p: { type: string, read: \"main:/v\", omitted-when-unset: true, default: d }\n";
    let (observed, w) = observe_one(yaml, json!({}));
    assert_eq!(observed, Observed::Known(json!("d")));
    assert!(w.is_empty());
}

#[test]
fn observe_null_field_is_absent_or_the_default_without_a_warning() {
    let (observed, w) = observe_one(
        "  p: { type: string, read: \"main:/v\" }\n",
        json!({"v": null}),
    );
    assert_eq!(observed, Observed::Absent);
    assert!(w.is_empty());
    let (observed, w) = observe_one(
        "  p: { type: string, read: \"main:/v\", default: d }\n",
        json!({"v": null}),
    );
    assert_eq!(observed, Observed::Known(json!("d")));
    assert!(w.is_empty());
}

#[test]
fn observe_missing_field_with_a_default_but_no_flag_is_still_unknown() {
    let (observed, w) = observe_one(
        "  p: { type: string, read: \"main:/v\", default: d }\n",
        json!({}),
    );
    assert_eq!(observed, Observed::Unknown);
    assert_eq!(only_warning(&w).pointer, "/v");
}

#[test]
fn observe_alternatives_missing_then_value_is_the_value() {
    let yaml = "  p: { type: string, read: [ \"main:/new\", \"main:/old\" ] }\n";
    let (observed, w) = observe_one(yaml, json!({"old": "o"}));
    assert_eq!(observed, Observed::Known(json!("o")));
    assert!(w.is_empty());
}

#[test]
fn observe_alternatives_one_missing_and_one_null_is_absent() {
    let yaml = "  p: { type: string, read: [ \"main:/new\", \"main:/old\" ] }\n";
    for body in [json!({"old": null}), json!({"new": null})] {
        let (observed, w) = observe_one(yaml, body.clone());
        assert_eq!(observed, Observed::Absent, "{body}");
        assert!(w.is_empty(), "{body}");
    }
}

#[test]
fn observe_alternatives_both_missing_is_unknown_naming_the_first() {
    let yaml = "  p: { type: string, read: [ \"main:/new\", \"main:/old\" ] }\n";
    let (observed, w) = observe_one(yaml, json!({}));
    assert_eq!(observed, Observed::Unknown);
    assert_eq!(only_warning(&w).pointer, "/new");
}

#[test]
fn observe_alternatives_a_missing_field_does_not_hide_an_unusable_one() {
    let yaml = "  p: { type: string, read: [ \"main:/new\", \"main:/old\" ] }\n";
    let (observed, w) = observe_one(yaml, json!({"old": {}}));
    assert_eq!(observed, Observed::Unknown);
    let warning = only_warning(&w);
    assert_eq!(warning.pointer, "/old");
    assert_eq!(warning.expected, "string");
}

#[test]
fn observe_wrong_shape_is_unknown_despite_omitted_when_unset_or_default() {
    for (pointer, parent, expected, found) in [
        ("/parent/value", json!("text"), "object", "string \"text\""),
        ("/parent/value", json!(7), "object", "number 7"),
        ("/parent/value", json!(false), "object", "boolean false"),
        ("/parent/value", json!([]), "object", "array"),
        ("/parent/0", json!({}), "array", "object"),
        ("/parent/[name=wanted]/value", json!({}), "array", "object"),
        (
            "/parent/[name=wanted]/value",
            json!("text"),
            "array",
            "string \"text\"",
        ),
        ("/parent/[name=wanted]/value", json!(7), "array", "number 7"),
    ] {
        for omitted in [false, true] {
            for default in ["", ", default: fallback"] {
                let yaml = format!(
                    "  p: {{ type: string, read: 'main:{pointer}', omitted-when-unset: {omitted}{default} }}\n"
                );
                let (observed, warnings) = observe_one(&yaml, json!({"parent": parent}));
                assert_eq!(observed, Observed::Unknown, "{yaml}");
                let warning = only_warning(&warnings);
                assert_eq!(warning.pointer, "/parent");
                assert_eq!(warning.expected, expected);
                assert_eq!(warning.found, found);
            }
        }
    }
}

#[test]
fn observe_alternatives_a_value_wins_over_wrong_shape_without_warnings() {
    for read in [
        "['main:/parent/[name=wanted]/value', 'main:/other']",
        "['main:/other', 'main:/parent/[name=wanted]/value']",
    ] {
        let yaml = format!(
            "  p: {{ type: string, read: {read}, omitted-when-unset: true, default: fallback }}\n"
        );
        let (observed, warnings) = observe_one(&yaml, json!({"parent": {}, "other": "usable"}));
        assert_eq!(observed, Observed::Known(json!("usable")));
        assert!(warnings.is_empty(), "{warnings:?}");
    }
}

#[test]
fn observe_alternatives_wrong_shape_and_null_are_unknown_in_either_order() {
    for read in [
        "['main:/parent/[name=wanted]/value', 'main:/other']",
        "['main:/other', 'main:/parent/[name=wanted]/value']",
    ] {
        let yaml = format!(
            "  p: {{ type: string, read: {read}, omitted-when-unset: true, default: fallback }}\n"
        );
        let (observed, warnings) = observe_one(&yaml, json!({"parent": {}, "other": null}));
        assert_eq!(observed, Observed::Unknown);
        let warning = only_warning(&warnings);
        assert_eq!(warning.pointer, "/parent");
        assert_eq!(warning.expected, "array");
        assert_eq!(warning.found, "object");
    }
}

#[test]
fn successful_alternatives_do_not_suppress_another_propertys_source_warning() {
    let definition = Definition::from_yaml_str(
        r#"
kind: k
singleton: true
read: { failed: { op: GET a }, main: { op: GET b } }
properties:
  recovered: { type: string, read: ['failed:/value', 'main:/value'] }
  unknown: { type: string, read: 'failed:/value' }
  recoveredAgain: { type: string, read: ['failed:/value', 'main:/value'] }
  unknownAgain: { type: string, read: 'failed:/value' }
"#,
    )
    .unwrap();
    let mut sources = Sources::new();
    sources.insert_failure("failed", "offline test failure");
    sources.insert("main", json!({"value": "usable"}));
    let mut warnings = Warnings::new();
    let recovered = definition.property("recovered").unwrap();
    assert_eq!(
        observe_property("recovered", recovered, &sources, "ctx", &mut warnings),
        Observed::Known(json!("usable"))
    );
    assert!(warnings.is_empty());
    let observed = observe(&definition, &sources, "ctx", &mut warnings);
    assert_eq!(
        observed,
        vec![
            ("recovered".into(), Observed::Known(json!("usable"))),
            ("unknown".into(), Observed::Unknown),
            ("recoveredAgain".into(), Observed::Known(json!("usable"))),
            ("unknownAgain".into(), Observed::Unknown),
        ]
    );
    assert_eq!(only_warning(&warnings).pointer, "failed:");
}

#[test]
fn observe_missing_parent_object_is_unknown() {
    let yaml = "  p: { type: integer, read: \"main:/priceInformation/defaultPriceInRobux\" }\n";
    let (observed, w) = observe_one(yaml, json!({"name": "x"}));
    assert_eq!(observed, Observed::Unknown);
    assert_eq!(
        only_warning(&w).pointer,
        "/priceInformation/defaultPriceInRobux"
    );
    // The parent is there and the child is not: also missing.
    let (observed, _) = observe_one(yaml, json!({"priceInformation": {}}));
    assert_eq!(observed, Observed::Unknown);
    // A null parent is a null.
    let (observed, w) = observe_one(yaml, json!({"priceInformation": null}));
    assert_eq!(observed, Observed::Absent);
    assert!(w.is_empty());
}

#[test]
fn observe_flags_with_a_missing_member_is_unknown() {
    let (observed, w) = observe_one(FLAGS, json!({"a": true, "b": false}));
    assert_eq!(observed, Observed::Unknown);
    let warning = only_warning(&w);
    assert_eq!(warning.pointer, "/c");
    assert_eq!(warning.found, "no such field");
}

#[test]
fn observe_flags_with_omitted_when_unset_reads_a_missing_member_as_off() {
    let yaml = "  p:\n    type: flags\n    omitted-when-unset: true\n    members: { a: \"main:/a\", b: \"main:/b\", c: \"main:/c\" }\n";
    let (observed, w) = observe_one(yaml, json!({"a": true}));
    assert_eq!(observed, Observed::Known(json!(["a"])));
    assert!(w.is_empty());
    let (observed, w) = observe_one(yaml, json!({}));
    assert_eq!(observed, Observed::Known(json!([])));
    assert!(w.is_empty());
}

#[test]
fn a_failed_source_keeps_its_reason_and_adds_no_missing_field_warning() {
    let property = single_property("  p: { type: string, read: \"gone:/v\" }\n");
    let mut s = Sources::new();
    s.insert_failure("gone", "401 unauthorized");
    let mut w = Warnings::new();
    assert_eq!(
        observe_property("p", &property, &s, "ctx", &mut w),
        Observed::Unknown
    );
    let warning = only_warning(&w);
    assert_eq!(warning.pointer, "gone:");
    assert_eq!(warning.expected, "a successful read");
    assert_eq!(warning.found, "401 unauthorized");
    // A source that was never asked for is not a missing field either.
    let mut w = Warnings::new();
    let observed = observe_property("p", &property, &Sources::new(), "ctx", &mut w);
    assert_eq!(observed, Observed::Absent);
    assert!(w.is_empty());
}

#[test]
fn observe_file_reads_the_identity() {
    let yaml = "  p: { type: file, read: \"main:/icon\" }\n";
    assert_eq!(
        observe_one(yaml, json!({"icon": 12345})).0,
        Observed::Known(json!("12345"))
    );
    assert_eq!(
        observe_one(yaml, json!({"icon": "rbxassetid://9"})).0,
        Observed::Known(json!("rbxassetid://9"))
    );
    assert_eq!(observe_one(yaml, json!({"icon": null})).0, Observed::Absent);
    assert_eq!(observe_one(yaml, json!({"icon": []})).0, Observed::Unknown);
}

#[test]
fn observe_missing_and_failed_sources() {
    let property = single_property("  p: { type: string, read: \"gone:/v\" }\n");
    let mut w = Warnings::new();
    let missing = observe_property("p", &property, &Sources::new(), "ctx", &mut w);
    assert_eq!(missing, Observed::Absent);
    assert!(w.is_empty());

    let mut s = Sources::new();
    s.insert_failure("gone", "401 unauthorized");
    assert_eq!(s.failure("gone"), Some("401 unauthorized"));
    assert!(s.get("gone").is_none());
    let observed = observe_property("p", &property, &s, "ctx", &mut w);
    assert_eq!(observed, Observed::Unknown);
    assert_eq!(w.len(), 1);
    let warning = w.iter().next().unwrap();
    assert_eq!(warning.context, "ctx");
    assert!(warning.found.contains("401 unauthorized"));
    assert!(warning.pointer.starts_with("gone"));
}

#[test]
fn a_failed_source_warns_once_for_several_properties() {
    let def = Definition::from_yaml_str(
        r#"
kind: k
singleton: true
read: { cookie: { op: GET a, optional: true }, main: { op: GET b } }
properties:
  a: { type: string, read: "cookie:/a" }
  b: { type: boolean, read: "cookie:/b" }
  c: { type: flags, members: { x: "cookie:/x", y: "cookie:/y" } }
  d: { type: string, read: "main:/d" }
  e: { type: string }
"#,
    )
    .unwrap();
    let mut s = Sources::new();
    s.insert_failure("cookie", "no cookie");
    s.insert("main", json!({"d": "dd"}));
    let mut w = Warnings::new();
    let out = observe(&def, &s, "things.one", &mut w);
    let names: Vec<&str> = out.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["a", "b", "c", "d"]); // `e` has no read
    assert_eq!(out[0].1, Observed::Unknown);
    assert_eq!(out[1].1, Observed::Unknown);
    assert_eq!(out[2].1, Observed::Unknown);
    assert_eq!(out[3].1, Observed::Known(json!("dd")));
    assert_eq!(w.len(), 1, "{:?}", w.iter().collect::<Vec<_>>());
}

#[test]
fn observe_reads_the_item_source_and_whole_source_refs() {
    let def = Definition::from_yaml_str(
        r#"
kind: k
singleton: true
read: { main: { op: GET a } }
properties:
  a: { type: string, read: "item:/name" }
  b: { type: string, read: "main:" }
"#,
    )
    .unwrap();
    let mut s = Sources::new();
    s.insert("item", json!({"name": "x"}));
    s.insert("main", json!("whole"));
    let out = observe(&def, &s, "c", &mut Warnings::new());
    assert_eq!(out[0].1, Observed::Known(json!("x")));
    assert_eq!(out[1].1, Observed::Known(json!("whole")));
}

// ------------------------------------------------------------ desired values

#[test]
fn normalize_scalars() {
    let string = single_property("  p: { type: string }\n");
    assert_eq!(normalize_desired("p", &string, &json!("x")), Ok(json!("x")));
    assert!(normalize_desired("p", &string, &json!(5)).is_err());
    let integer = single_property("  p: { type: integer }\n");
    assert_eq!(normalize_desired("p", &integer, &json!(5)), Ok(json!(5)));
    assert_eq!(normalize_desired("p", &integer, &json!(5.0)), Ok(json!(5)));
    assert!(normalize_desired("p", &integer, &json!(5.5)).is_err());
    assert!(normalize_desired("p", &integer, &json!("5")).is_err());
    let number = single_property("  p: { type: number }\n");
    assert_eq!(normalize_desired("p", &number, &json!(5.0)), Ok(json!(5)));
    assert_eq!(normalize_desired("p", &number, &json!(2.5)), Ok(json!(2.5)));
    assert!(normalize_desired("p", &number, &json!("1")).is_err());
    let boolean = single_property("  p: { type: boolean }\n");
    assert_eq!(
        normalize_desired("p", &boolean, &json!(false)),
        Ok(json!(false))
    );
    assert!(normalize_desired("p", &boolean, &json!("true")).is_err());
    for property in [&string, &integer, &number, &boolean] {
        assert_eq!(
            normalize_desired("p", property, &Value::Null),
            Ok(Value::Null)
        );
    }
}

#[test]
fn normalize_enum() {
    let property = single_property(ENUM);
    assert_eq!(
        normalize_desired("p", &property, &json!("public")),
        Ok(json!("public"))
    );
    assert_eq!(
        normalize_desired("p", &property, &json!("Public")),
        Ok(json!("public"))
    );
    assert_eq!(
        normalize_desired("p", &property, &json!("friends")).unwrap_err(),
        "expected one of public, private; found \"friends\""
    );
    assert!(normalize_desired("p", &property, &json!(1)).is_err());
    assert_eq!(
        normalize_desired("p", &property, &Value::Null),
        Ok(Value::Null)
    );
}

#[test]
fn normalize_flags() {
    let property = single_property(FLAGS);
    assert_eq!(
        normalize_desired("p", &property, &json!(["c", "a"])),
        Ok(json!(["a", "c"]))
    );
    assert_eq!(normalize_desired("p", &property, &json!([])), Ok(json!([])));
    assert!(
        normalize_desired("p", &property, &json!(["z"]))
            .unwrap_err()
            .contains("z")
    );
    assert!(
        normalize_desired("p", &property, &json!(["a", "a"]))
            .unwrap_err()
            .contains("more than once")
    );
    assert!(normalize_desired("p", &property, &json!("a")).is_err());
    assert!(normalize_desired("p", &property, &json!([1])).is_err());
}

#[test]
fn normalize_file() {
    let property = single_property("  p: { type: file }\n");
    assert_eq!(
        normalize_desired("p", &property, &json!("assets/icon.png")),
        Ok(json!("assets/icon.png"))
    );
    assert!(normalize_desired("p", &property, &json!("")).is_err());
    assert!(normalize_desired("p", &property, &json!(3)).is_err());
    assert_eq!(
        normalize_desired("p", &property, &Value::Null),
        Ok(Value::Null)
    );
}

#[test]
fn compare_basics_and_unknown() {
    let property = single_property("  p: { type: string }\n");
    let known = Observed::Known;
    assert_eq!(
        compare(&property, &json!("a"), &known(json!("a"))),
        Difference::Same
    );
    assert_eq!(
        compare(&property, &json!("a"), &known(json!("b"))),
        Difference::Changed {
            from: Some(json!("b")),
            to: json!("a")
        }
    );
    assert_eq!(
        compare(&property, &json!("a"), &Observed::Absent),
        Difference::Changed {
            from: None,
            to: json!("a")
        }
    );
    assert_eq!(
        compare(&property, &json!("a"), &Observed::Unknown),
        Difference::Unknown
    );
    // Null means unset.
    assert_eq!(
        compare(&property, &Value::Null, &Observed::Absent),
        Difference::Same
    );
    assert_eq!(
        compare(&property, &Value::Null, &known(json!("b"))),
        Difference::Changed {
            from: Some(json!("b")),
            to: Value::Null
        }
    );
    assert_eq!(
        compare(&property, &Value::Null, &Observed::Unknown),
        Difference::Unknown
    );
}

#[test]
fn compare_numbers_by_value() {
    let property = single_property("  p: { type: number }\n");
    assert_eq!(
        compare(&property, &json!(5), &Observed::Known(json!(5.0))),
        Difference::Same
    );
    assert_eq!(
        compare(&property, &json!(5.0), &Observed::Known(json!(5))),
        Difference::Same
    );
    assert_ne!(
        compare(&property, &json!(5), &Observed::Known(json!(6))),
        Difference::Same
    );
}

#[test]
fn compare_default_equals_absent() {
    let property = single_property("  p: { type: string, read: \"main:/v\", default: \"\" }\n");
    assert_eq!(
        compare(&property, &json!(""), &Observed::Absent),
        Difference::Same
    );
    assert_eq!(
        compare(&property, &json!(""), &Observed::Known(json!(""))),
        Difference::Same
    );
    assert_eq!(
        compare(&property, &Value::Null, &Observed::Known(json!(""))),
        Difference::Same
    );
    assert_eq!(
        compare(&property, &json!("x"), &Observed::Known(json!(""))),
        Difference::Changed {
            from: Some(json!("")),
            to: json!("x")
        }
    );
    assert_eq!(
        compare(&property, &json!(""), &Observed::Known(json!("x"))),
        Difference::Changed {
            from: Some(json!("x")),
            to: json!("")
        }
    );
}

#[test]
fn compare_flags_and_files() {
    let flags = single_property(FLAGS);
    assert_eq!(
        compare(
            &flags,
            &json!(["a", "b"]),
            &Observed::Known(json!(["a", "b"]))
        ),
        Difference::Same
    );
    assert_ne!(
        compare(&flags, &json!(["a"]), &Observed::Known(json!(["a", "b"]))),
        Difference::Same
    );
    let file = single_property("  p: { type: file, read: \"main:/i\" }\n");
    assert_eq!(
        compare(&file, &json!("a.png"), &Observed::Known(json!("123"))),
        Difference::Unknown
    );
    assert_eq!(
        compare(&file, &json!("a.png"), &Observed::Absent),
        Difference::Unknown
    );
    assert_eq!(
        compare(&file, &Value::Null, &Observed::Absent),
        Difference::Unknown
    );
}

// ------------------------------------------------------------ helpers

#[test]
fn sources_needed_all_and_subset() {
    let def = Definition::from_yaml_str(
        r#"
kind: k
section: ks
label: { from: "item:/name" }
list: { op: GET l, items: /d, id: /id }
read:
  first: { op: GET a }
  second: { op: GET b }
  third: { op: GET c }
properties:
  a: { type: string, read: "third:/a" }
  b: { type: string, read: ["item:/b", "first:/b"] }
  c: { type: flags, members: { x: "second:/x" } }
  d: { type: string }
"#,
    )
    .unwrap();
    assert_eq!(sources_needed(&def, None), ["first", "second", "third"]);
    assert_eq!(sources_needed(&def, Some(&["b"])), ["first"]);
    assert_eq!(sources_needed(&def, Some(&["a", "c"])), ["second", "third"]);
    assert!(sources_needed(&def, Some(&["d", "nonexistent"])).is_empty());
    assert!(sources_needed(&def, Some(&[])).is_empty());
}

#[test]
fn to_label_cases() {
    assert_eq!(to_label("First Capture!"), "firstCapture");
    assert_eq!(to_label("  hello   world  "), "helloWorld");
    assert_eq!(to_label("VIP"), "vip");
    assert_eq!(to_label("NPC Hunter"), "npcHunter");
    assert_eq!(to_label("firstCapture"), "firstCapture");
    assert_eq!(to_label("snake_case-name"), "snakeCaseName");
    assert_eq!(to_label("Level 2 Boss"), "level2Boss");
    assert_eq!(to_label("3rd Place"), "rdPlace");
    assert_eq!(to_label("123"), "");
    assert_eq!(to_label("Café Owner"), "caféOwner");
    assert_eq!(to_label("日本語"), "日本語");
    assert_eq!(to_label("!!!"), "");
    assert_eq!(to_label(""), "");
}

fn labelled(yaml_label: &str) -> Definition {
    Definition::from_yaml_str(&format!(
        "kind: game-pass\nsection: passes\nlabel:\n{yaml_label}\nlist: {{ op: GET l, items: /d, id: /id }}\nread: {{ main: {{ op: GET m }} }}\nproperties: {{}}\n"
    ))
    .unwrap()
}

#[test]
fn suggest_label_rules() {
    let def = labelled(
        "  fixed:\n    - { when: \"main:/root\", equals: true, use: start }\n  from: \"main:/displayName\"",
    );
    let none = BTreeSet::new();
    // A fixed rule that matches.
    let s = sources(json!({"root": true, "displayName": "Lobby"}));
    assert_eq!(suggest_label(&def, &s, &none), "start");
    // One that does not match falls back to `from`.
    let s = sources(json!({"root": false, "displayName": "Big Arena"}));
    assert_eq!(suggest_label(&def, &s, &none), "bigArena");
    // A taken label gets a number.
    let taken: BTreeSet<String> = ["bigArena".to_owned()].into();
    assert_eq!(suggest_label(&def, &s, &taken), "bigArena2");
    let taken: BTreeSet<String> = ["bigArena".to_owned(), "bigArena2".to_owned()].into();
    assert_eq!(suggest_label(&def, &s, &taken), "bigArena3");
    // A fixed label that is taken is numbered too.
    let s = sources(json!({"root": true}));
    let taken: BTreeSet<String> = ["start".to_owned()].into();
    assert_eq!(suggest_label(&def, &s, &taken), "start2");
    // No usable name: the kind's name.
    let s = sources(json!({"displayName": "!!!"}));
    assert_eq!(suggest_label(&def, &s, &none), "gamePass");
    assert_eq!(suggest_label(&def, &Sources::new(), &none), "gamePass");
    let mut failed = Sources::new();
    failed.insert_failure("main", "boom");
    assert_eq!(suggest_label(&def, &failed, &none), "gamePass");
    let taken: BTreeSet<String> = ["gamePass".to_owned()].into();
    assert_eq!(suggest_label(&def, &Sources::new(), &taken), "gamePass2");
}

// ------------------------------------------------------------ contract

fn spec() -> Spec {
    Spec::embedded().unwrap()
}

fn problems(text: &str) -> Vec<(String, String)> {
    let def = Definition::from_yaml_str(text).unwrap();
    pairs(validate(&def, &spec()))
}

const UNIVERSE: &str = "GET apis/cloud/v2/universes/{universeId}";

fn experience(properties: &str) -> String {
    format!(
        "kind: experience\nsingleton: true\nread:\n  cloud:\n    op: {UNIVERSE}\n    params: {{ universeId: $id }}\nproperties:\n{properties}"
    )
}

fn with_import(op: &str, how: &str) -> String {
    experience(&format!(
        "  icon:\n    type: file\n    import:\n      - {{ op: \"{UNIVERSE}\", params: {{ universeId: $value }}, body: true }}\n      - {{ op: \"{op}\", {how} }}\n"
    ))
}

#[test]
fn a_correct_definition_passes() {
    let text = experience(
        "  name: { type: string, read: \"cloud:/displayName\" }\n  visibility:\n    type: enum\n    read: \"cloud:/visibility\"\n    values: [{ name: public, wire: PUBLIC }, { name: private, wire: PRIVATE }]\n  devices: { type: flags, members: { desktop: \"cloud:/desktopEnabled\" } }\n  whole: { type: string, read: \"cloud:\" }\n",
    );
    assert_eq!(problems(&text), []);
}

#[test]
fn the_badge_example_passes_against_the_pinned_spec() {
    let found = validate(&badge(), &spec());
    assert_eq!(found, [], "{found:?}");
}

#[test]
fn contract_unknown_operation() {
    let text = experience("  n: { type: string }\n").replace(UNIVERSE, "GET nope/v1/nothing");
    assert_eq!(
        problems(&text),
        [pair("unknown-operation", "read.cloud.op")]
    );
    let text = with_import("GET nope/x", "body: true");
    assert_eq!(
        problems(&text),
        [pair("unknown-operation", "properties.icon.import[1].op")]
    );
    let mut def = badge();
    if let Some(list) = def.list.as_mut() {
        list.op = "GET nope/list".to_owned();
    }
    assert_eq!(
        pairs(validate(&def, &spec())),
        [pair("unknown-operation", "list.op")]
    );
}

#[test]
fn contract_unknown_parameter() {
    let text = experience("  n: { type: string }\n").replace("universeId: $id", "bogus: $id");
    assert_eq!(
        problems(&text),
        [pair("unknown-parameter", "read.cloud.params.bogus")]
    );
    // Names compare ignoring case and underscores.
    let text = experience("  n: { type: string }\n").replace("universeId: $id", "UNIVERSE_ID: $id");
    assert_eq!(problems(&text), []);
    // On a list, including the page parameter.
    let mut def = badge();
    if let Some(list) = def.list.as_mut() {
        list.params.push(("wrong".to_owned(), lit(json!(1))));
        if let Some(page) = list.page.as_mut() {
            page.param = "nextPage".to_owned();
        }
    }
    assert_eq!(
        pairs(validate(&def, &spec())),
        [
            pair("unknown-parameter", "list.params.wrong"),
            pair("unknown-parameter", "list.page.param"),
        ]
    );
}

#[test]
fn contract_unknown_pointer() {
    let text = experience(
        "  a: { type: string, read: \"cloud:/displayNam\" }\n  b: { type: string, read: [\"cloud:/displayName\", \"cloud:/nope\"] }\n  c: { type: string, read: \"cloud:/nope\", undocumented: true }\n  d: { type: string, read: \"cloud:/DISPLAYNAME\" }\n",
    );
    assert_eq!(
        problems(&text),
        [
            pair("unknown-pointer", "properties.a.read"),
            pair("unknown-pointer", "properties.b.read[1]"),
        ]
    );
}

#[test]
fn contract_list_pointers_and_item_source() {
    let mut def = badge();
    if let Some(list) = def.list.as_mut() {
        list.items = "/dat".to_owned();
        list.id = ListId::pointer("/idd");
        if let Some(page) = list.page.as_mut() {
            page.next = "/next".to_owned();
        }
    }
    assert_eq!(
        pairs(validate(&def, &spec())),
        [
            pair("unknown-pointer", "list.items"),
            pair("unknown-pointer", "list.id"),
            pair("unknown-pointer", "list.page.next"),
        ]
    );
    // `item` is checked against the list response under items.
    let mut def = badge();
    let template = def.properties[0].1.clone();
    for (name, pointer) in [("listed", "/name"), ("bad", "/zzz")] {
        def.properties.push((
            name.to_owned(),
            PropertyDef {
                read: vec![ReadRef {
                    source: "item".to_owned(),
                    pointer: pointer.to_owned(),
                }],
                ..template.clone()
            },
        ));
    }
    assert_eq!(
        pairs(validate(&def, &spec())),
        [pair("unknown-pointer", "properties.bad.read")]
    );
}

#[test]
fn contract_import_location_is_checked_and_array_indices_match() {
    let list = "GET badges/v1/universes/{universeId}/badges";
    // An index in a pointer matches any array element; names compare ignoring case.
    assert_eq!(problems(&with_import(list, "location: /data/0/NAME")), []);
    assert_eq!(
        problems(&with_import(list, "location: /data/0/nam")),
        [pair(
            "unknown-pointer",
            "properties.icon.import[1].location"
        )]
    );
    assert_eq!(
        problems(&with_import(UNIVERSE, "location: /displayName")),
        []
    );
    assert_eq!(
        problems(&with_import(UNIVERSE, "location: /displayNam")),
        [pair(
            "unknown-pointer",
            "properties.icon.import[1].location"
        )]
    );
    // An operation whose response has no schema has nothing to check against.
    let mut def = badge();
    if let Some((_, property)) = def.properties.iter_mut().find(|(n, _)| n == "icon")
        && let PropertyKind::File { import, .. } = &mut property.kind
    {
        import[1].location = Some("/data/0/imageUr".to_owned());
    }
    assert_eq!(pairs(validate(&def, &spec())), []);
}

#[test]
fn contract_unknown_source() {
    let text = experience(
        "  a: { type: string, read: \"other:/x\" }\n  b: { type: string, read: \"item:/x\" }\n  c: { type: flags, members: { m: \"gone:/x\" } }\n",
    );
    assert_eq!(
        problems(&text),
        [
            pair("unknown-source", "properties.a.read"),
            pair("unknown-source", "properties.b.read"),
            pair("unknown-source", "properties.c.members.m"),
        ]
    );
}

#[test]
fn contract_expressions() {
    let text = experience("  n: { type: string }\n").replace("$id", "$value");
    assert_eq!(
        problems(&text),
        [pair("bad-expression", "read.cloud.params.universeId")]
    );
    let text = experience("  n: { type: string }\n").replace("$id", "$parent.id");
    assert_eq!(
        problems(&text),
        [pair("bad-expression", "read.cloud.params.universeId")]
    );
    // With a parent, `$parent.id` is fine.
    let text = format!(
        "parent: experience\n{}",
        experience("  n: { type: string }\n")
    )
    .replace("$id", "$parent.id");
    assert_eq!(problems(&text), []);
    // `$value` is fine in an import.
    assert_eq!(problems(&with_import(UNIVERSE, "body: true")), []);
}

/// Round 14, fix 2. This text used to hold the duplicate wire values itself. Loading refuses an enum
/// whose values share a wire value now ("A guard on spending" in `docs/13`), so the duplicates are
/// put in by hand after the definition is loaded: the contract check still says it of a definition
/// built another way.
#[test]
fn contract_enum_duplicates() {
    let text = experience(
        "  e:\n    type: enum\n    values:\n      - { name: a, wire: X, number: 1 }\n      - { name: a, wire: Y, number: 2 }\n      - { name: b, wire: Z, number: 1 }\n      - { name: c, wire: W }\n",
    );
    let mut def = Definition::from_yaml_str(&text).unwrap();
    let (_, property) = def
        .properties
        .iter_mut()
        .find(|(name, _)| name == "e")
        .unwrap();
    let PropertyKind::Enum { values } = &mut property.kind else {
        panic!("e is an enum");
    };
    values[2].wire = "X".to_owned();
    values[3].wire = "x".to_owned();
    assert_eq!(
        pairs(validate(&def, &spec())),
        [
            pair("duplicate-enum-value", "properties.e.values[1].name"),
            pair("duplicate-enum-value", "properties.e.values[2].wire"),
            pair("duplicate-enum-value", "properties.e.values[2].number"),
            pair("duplicate-enum-value", "properties.e.values[3].wire"),
        ]
    );
}

#[test]
fn contract_flag_member_must_be_boolean() {
    let text = experience(
        "  f: { type: flags, members: { ok: \"cloud:/desktopEnabled\", bad: \"cloud:/displayName\", missing: \"cloud:/nope\" } }\n",
    );
    assert_eq!(
        problems(&text),
        [
            pair("flag-not-boolean", "properties.f.members.bad"),
            pair("unknown-pointer", "properties.f.members.missing"),
        ]
    );
}

// ------------------------------------------------------------ times

const TIME_PROPERTY: &str = "  p: { type: time, read: main:/p }\n";

#[test]
fn time_compares_as_instants() {
    let property = single_property(TIME_PROPERTY);
    let same = |desired: &str, live: &str| {
        compare(&property, &json!(desired), &Observed::Known(json!(live))) == Difference::Same
    };
    assert!(same("2026-12-20T18:00:00Z", "2026-12-20T18:00:00+00:00"));
    assert!(same("2026-12-20T13:00:00-05:00", "2026-12-20T18:00:00Z"));
    assert!(same("2026-12-20T18:00:00Z", "2026-12-20T18:00:00.000Z"));
    assert!(!same("2026-12-20T18:00:00Z", "2026-12-20T18:00:00.5Z"));
    assert!(!same("2026-12-20T18:00:00Z", "2026-12-20T19:00:00Z"));
    assert_eq!(
        compare(
            &property,
            &json!("2026-12-20T18:00:00Z"),
            &Observed::Known(json!("2026-12-20T19:00:00+00:00"))
        ),
        Difference::Changed {
            from: Some(json!("2026-12-20T19:00:00+00:00")),
            to: json!("2026-12-20T18:00:00Z")
        }
    );
    assert_eq!(
        compare(&property, &Value::Null, &Observed::Absent),
        Difference::Same
    );
}

#[test]
fn time_project_value_must_be_a_time() {
    let property = single_property(TIME_PROPERTY);
    assert_eq!(
        normalize_desired("p", &property, &json!("2026-12-20T18:00:00Z")),
        Ok(json!("2026-12-20T18:00:00Z"))
    );
    assert_eq!(
        normalize_desired("p", &property, &json!("2026-12-20T13:00:00-05:00")),
        Ok(json!("2026-12-20T13:00:00-05:00"))
    );
    assert_eq!(
        normalize_desired("p", &property, &Value::Null),
        Ok(Value::Null)
    );
    for bad in [json!("next friday"), json!("2026-12-20"), json!(5)] {
        let message = normalize_desired("p", &property, &bad).unwrap_err();
        assert!(message.contains("RFC 3339"), "{message}");
    }
}

#[test]
fn time_live_value_that_is_not_a_time_is_unknown_with_a_warning() {
    let (observed, warnings) = observe_one(TIME_PROPERTY, json!({"p": "soon"}));
    assert_eq!(observed, Observed::Unknown);
    assert_eq!(warnings.len(), 1);
    let (observed, warnings) =
        observe_one(TIME_PROPERTY, json!({"p": "2026-12-20T18:00:00+00:00"}));
    assert_eq!(
        observed,
        Observed::Known(json!("2026-12-20T18:00:00+00:00"))
    );
    assert!(warnings.is_empty());
}
