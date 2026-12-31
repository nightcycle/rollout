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
create:
  op: POST badges/v1/universes/{universeId}/badges
  params: { universeId: $experience.id }
  body: multipart
  id: /id
  costs-robux: true
  fixed: { /paymentSourceType: "1" }
update:
  main:
    op: PATCH badges/v1/badges/{badgeId}
    params: { badgeId: $id }
    body: json
  icon:
    op: POST publish/v1/badges/{badgeId}/icon
    params: { badgeId: $id }
    body: multipart
    identity: /targetId
remove:
  set: { enabled: false }
properties:
  name:
    type: string
    read: main:/name
    write: [create:/name, main:/name]
  description:
    type: string
    read: main:/description
    default: ""
    write: [create:/description, main:/description]
  enabled:
    type: boolean
    read: main:/enabled
    write: [create:/isActive, main:/enabled]
  icon:
    type: file
    read: main:/iconImageId
    extension: png
    write: [create:/files, icon:/Files]
"#;

fn badge() -> Definition {
    Definition::from_yaml_str(BADGE).unwrap()
}

fn spec() -> Spec {
    Spec::embedded().unwrap()
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn pairs(found: Vec<ContractProblem>) -> Vec<(String, String)> {
    found.into_iter().map(|p| (p.kind, p.location)).collect()
}

fn pair(kind: &str, location: &str) -> (String, String) {
    (kind.to_owned(), location.to_owned())
}

fn wr(target: &str, pointer: &str) -> WriteRef {
    WriteRef {
        target: target.to_owned(),
        pointer: pointer.to_owned(),
    }
}

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

fn ctx() -> ParamContext<'static> {
    ParamContext {
        id: Some("77"),
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn json_body(call: &WriteCall) -> &Value {
    match &call.body {
        WriteBody::Json(v) => v,
        other => panic!("expected a json body, got {other:?}"),
    }
}

// A singleton around the universe update, for the contract and plan tests.
const UNIVERSE: &str = r#"
kind: experience
singleton: true
read:
  cloud:
    op: GET apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
update:
  main:
    op: PATCH apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
    body: json
    mask: updateMask
    fixed: { /displayName: fixed }
  activate:
    op: POST apis/cloud/v2/universes/{universeId}/memory-store:flush
    params: { universeId: $id }
    body: none
properties:
  visibility:
    type: enum
    values:
      - { name: public, wire: PUBLIC }
      - { name: private, wire: PRIVATE }
    read: cloud:/visibility
    write: main:/visibility
  desktop:
    type: boolean
    read: cloud:/desktopEnabled
    write: main:/desktopEnabled
  tablet:
    type: boolean
    read: cloud:/tabletEnabled
    write: main:/tabletEnabled
  twitch:
    type: string
    read: cloud:/twitchSocialLink/title
    write: main:/twitchSocialLink/title
  devices:
    type: flags
    members:
      mobile: { read: cloud:/mobileEnabled, write: main:/mobileEnabled }
      vr: { read: cloud:/vrEnabled, write: main:/vrEnabled }
      console: cloud:/consoleEnabled
  notes:
    type: string
    read: cloud:/description
"#;

fn universe() -> Definition {
    Definition::from_yaml_str(UNIVERSE).unwrap()
}

fn contract(text: &str) -> Vec<(String, String)> {
    pairs(validate(&Definition::from_yaml_str(text).unwrap(), &spec()))
}

/// The universe definition with `from` replaced by `to`.
fn universe_with(from: &str, to: &str) -> String {
    assert!(UNIVERSE.contains(from), "{from}");
    UNIVERSE.replacen(from, to, 1)
}

// ------------------------------------------------------------ parsing

#[test]
fn no_write_keys_parse_as_before() {
    let text = "kind: thing\nsingleton: true\nread:\n  main:\n    op: GET x/ID\nproperties:\n  a:\n    type: string\n    read: main:/a\n  f:\n    type: flags\n    members: { x: main:/x }\n";
    let def = Definition::from_yaml_str(text).unwrap();
    assert_eq!(def.create, None);
    assert!(def.update.is_empty());
    assert_eq!(def.remove, RemoveDef::None);
    for (_, p) in &def.properties {
        assert!(p.write.is_empty() && p.write_when.is_empty() && p.flag_writes.is_empty());
    }
}

#[test]
fn parses_the_docs_example_completely() {
    let def = badge();
    let create = def.create.as_ref().unwrap();
    assert_eq!(create.op, "POST badges/v1/universes/{universeId}/badges");
    assert_eq!(
        create.params,
        vec![("universeId".to_owned(), ParamValue::ExperienceId)]
    );
    assert_eq!(create.body, BodyKind::Multipart);
    assert_eq!(create.id.as_deref(), Some("/id"));
    assert_eq!(create.mask, None);
    assert_eq!(create.identity, None);
    assert!(create.costs_robux);
    assert_eq!(
        create.fixed,
        vec![(
            "/paymentSourceType".to_owned(),
            FixedValue {
                value: ParamValue::Literal(json!("1")),
                integer: false,
            }
        )]
    );
    let names: Vec<&str> = def.update.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["main", "icon"]);
    let main = &def.update[0].1;
    assert_eq!(main.op, "PATCH badges/v1/badges/{badgeId}");
    assert_eq!(main.body, BodyKind::Json);
    assert!(!main.costs_robux && main.fixed.is_empty() && main.id.is_none());
    let icon = &def.update[1].1;
    assert_eq!(icon.body, BodyKind::Multipart);
    assert_eq!(icon.identity.as_deref(), Some("/targetId"));
    assert_eq!(
        def.remove,
        RemoveDef::Set(vec![("enabled".to_owned(), json!(false))])
    );
    let name = def.property("name").unwrap();
    assert_eq!(name.write, vec![wr("create", "/name"), wr("main", "/name")]);
    assert!(name.write_when.is_empty() && name.flag_writes.is_empty());
    let icon_prop = def.property("icon").unwrap();
    assert_eq!(
        icon_prop.write,
        vec![wr("create", "/files"), wr("icon", "/Files")]
    );
}

#[test]
fn parses_write_when_and_flag_writes() {
    let text = r#"
kind: thing
singleton: true
read:
  main: { op: GET x/ID }
update:
  main: { op: PATCH x/ID, body: json }
  on: { op: POST x/ID/on, body: none }
  off: { op: POST x/ID/off, body: none }
properties:
  active:
    type: boolean
    read: main:/active
    write-when: { true: on, false: off }
  level:
    type: integer
    write-when: { 1: on, "2.5": off, high: on }
  flags:
    type: flags
    members:
      a: { read: main:/a, write: main:/a }
      b: main:/b
"#;
    let def = Definition::from_yaml_str(text).unwrap();
    // An entry that names no field is the call itself: its pointer is empty.
    assert_eq!(
        def.property("active").unwrap().write_when,
        vec![(json!(true), wr("on", "")), (json!(false), wr("off", ""))]
    );
    assert_eq!(
        def.property("level").unwrap().write_when,
        vec![
            (json!(1), wr("on", "")),
            (json!(2.5), wr("off", "")),
            (json!("high"), wr("on", ""))
        ]
    );
    let flags = def.property("flags").unwrap();
    assert_eq!(flags.flag_writes, vec![("a".to_owned(), wr("main", "/a"))]);
    let PropertyKind::Flags { members } = &flags.kind else {
        panic!("not flags");
    };
    assert_eq!(members.len(), 2);
    assert_eq!(members[1].1.pointer, "/b");
    assert_eq!(def.update.len(), 3);
    assert_eq!(def.remove, RemoveDef::None);
}

fn with_targets(extra: &str) -> String {
    format!(
        "kind: thing\nsingleton: true\nread:\n  main: {{ op: GET x/ID }}\nupdate:\n  main: {{ op: PATCH x/ID, body: json }}\n  form: {{ op: POST x/ID/f, body: multipart }}\n{extra}"
    )
}

fn props(body: &str) -> String {
    with_targets(&format!("properties:\n{body}"))
}

#[test]
fn target_parse_errors_have_locations() {
    let err = |text: &str| parse_err(text).0;
    let head = "kind: thing\nsingleton: true\nread:\n  main: { op: GET x/ID }\nproperties:\n  a: { type: string }\n";
    let at = |tail: &str| err(&format!("{head}{tail}"));
    assert_eq!(at("create: { body: json }\n"), "create.op");
    assert_eq!(at("create: { op: POST x }\n"), "create.body");
    assert_eq!(at("create: { op: POST x, body: xml }\n"), "create.body");
    assert_eq!(
        at("create: { op: POST x, body: json, wat: 1 }\n"),
        "create.wat"
    );
    assert_eq!(
        at("create: { op: POST x, body: json, anonymous: true }\n"),
        "create.anonymous"
    );
    assert_eq!(
        at("create: { op: POST x, body: raw, mask: m }\n"),
        "create.mask"
    );
    assert_eq!(
        at("update:\n  m: { op: POST x, body: json, id: /id }\n"),
        "update.m.id"
    );
    assert_eq!(
        at("update:\n  create: { op: POST x, body: json }\n"),
        "update.create"
    );
    assert_eq!(
        at("update:\n  item: { op: POST x, body: json }\n"),
        "update.item"
    );
    assert_eq!(at("update: {}\n"), "update");
    assert_eq!(
        at("update:\n  m: { op: POST x, body: json, fixed: { name: 1 } }\n"),
        "update.m.fixed.name"
    );
    assert_eq!(
        at("update:\n  m: { op: POST x, body: multipart, fixed: { \"\": 1 } }\n"),
        "update.m.fixed."
    );
    assert_eq!(
        at("create: { op: POST x, body: json, id: name }\n"),
        "create.id"
    );
}

#[test]
fn remove_parse_errors_have_locations() {
    let err = |remove: &str| {
        parse_err(&with_targets(&format!(
            "remove: {remove}\nproperties:\n  a: {{ type: string }}\n  n: {{ type: integer }}\n"
        )))
        .0
    };
    assert_eq!(err("sometimes"), "remove");
    assert_eq!(err("{ other: 1 }"), "remove.other");
    assert_eq!(err("{ set: { missing: 1 } }"), "remove.set.missing");
    assert_eq!(err("{ set: { n: text } }"), "remove.set.n");
    assert_eq!(err("{ set: {} }"), "remove.set");
    let ok = Definition::from_yaml_str(&with_targets(
        "remove: none\nproperties:\n  a: { type: string }\n",
    ))
    .unwrap();
    assert_eq!(ok.remove, RemoveDef::None);
    let set = Definition::from_yaml_str(&with_targets(
        "remove: { set: { n: 3.0 } }\nproperties:\n  n: { type: integer }\n",
    ))
    .unwrap();
    assert_eq!(set.remove, RemoveDef::Set(vec![("n".to_owned(), json!(3))]));
}

#[test]
fn property_write_parse_errors_have_locations() {
    let err = |body: &str| parse_err(&props(body)).0;
    assert_eq!(
        err("  a: { type: string, write: main }\n"),
        "properties.a.write"
    );
    assert_eq!(
        err("  a: { type: string, write: [main:/a, nope] }\n"),
        "properties.a.write[1]"
    );
    assert_eq!(
        err("  a: { type: string, write: 5 }\n"),
        "properties.a.write"
    );
    assert_eq!(
        err("  a: { type: string, write: main:a }\n"),
        "properties.a.write"
    );
    assert_eq!(
        err("  a: { type: string, write: 'main:/a~2' }\n"),
        "properties.a.write"
    );
    assert_eq!(
        err("  a: { type: string, write: 'main:' }\n"),
        "properties.a.write"
    );
    assert_eq!(
        err("  a: { type: file, write: 'form:/a/b' }\n"),
        "properties.a.write"
    );
    assert_eq!(
        err("  a: { type: string, write: 'form:' }\n"),
        "properties.a.write"
    );
    assert_eq!(
        err("  a: { type: string, write: main:/a, write-when: { x: main } }\n"),
        "properties.a.write-when"
    );
    assert_eq!(
        err("  a: { type: string, write-when: {} }\n"),
        "properties.a.write-when"
    );
    assert_eq!(
        err("  a: { type: string, write-when: { x: 4 } }\n"),
        "properties.a.write-when.x"
    );
    assert_eq!(
        err("  a: { type: string, write-when: x }\n"),
        "properties.a.write-when"
    );
    assert_eq!(
        err("  a: { type: flags, members: { x: main:/x }, write: main:/x }\n"),
        "properties.a.write"
    );
    assert_eq!(
        err("  a: { type: flags, members: { x: { read: main:/x } } }\n"),
        "properties.a.members.x.write"
    );
    assert_eq!(
        err("  a: { type: flags, members: { x: { write: main:/x } } }\n"),
        "properties.a.members.x.read"
    );
    assert_eq!(
        err("  a: { type: flags, members: { x: { read: main:/x, write: 'form:' } } }\n"),
        "properties.a.members.x.write"
    );
    assert_eq!(
        err("  a: { type: flags, members: { x: { read: main:/x, write: main:/x, extra: 1 } } }\n"),
        "properties.a.members.x.extra"
    );
}

#[test]
fn read_only_properties_cannot_be_written() {
    let err = |body: &str| parse_err(&props(body)).0;
    assert_eq!(
        err("  a: { type: string, read-only: true, write: main:/a }\n"),
        "properties.a.write"
    );
    assert_eq!(
        err("  a: { type: boolean, read-only: true, write-when: { true: main } }\n"),
        "properties.a.write-when"
    );
    assert_eq!(
        err(
            "  a: { type: flags, read-only: true, members: { x: { read: main:/x, write: main:/x } } }\n"
        ),
        "properties.a.members.x.write"
    );
}

#[test]
fn unknown_targets_in_writes_still_parse() {
    // Whether the target exists is a contract rule, not a parse rule.
    let def =
        Definition::from_yaml_str(&props("  a: { type: string, write: 'gone:/a' }\n")).unwrap();
    assert_eq!(def.property("a").unwrap().write, vec![wr("gone", "/a")]);
}

#[test]
fn builtin_definitions_report_no_write_problems() {
    // What the built-in definitions write is asserted in `builtin_tests.rs`.
    let spec = spec();
    for definition in builtin().unwrap() {
        let found = validate(&definition, &spec);
        assert!(
            found.iter().all(|p| !matches!(
                p.kind.as_str(),
                "unknown-target" | "unknown-write-pointer" | "bad-raw-target" | "bad-write"
            )),
            "{}: {found:?}",
            definition.kind
        );
    }
}

// ------------------------------------------------------------ contract

#[test]
fn a_correct_write_definition_passes() {
    assert_eq!(contract(UNIVERSE), []);
    assert_eq!(pairs(validate(&badge(), &spec())), []);
}

#[test]
fn contract_flags_bad_ops_params_and_pointers_on_targets() {
    assert_eq!(
        contract(&universe_with(
            "PATCH apis/cloud/v2/universes/{universeId}\n",
            "PATCH apis/cloud/v2/nothing/{x}\n"
        )),
        [pair("unknown-operation", "update.main.op")]
    );
    assert_eq!(
        contract(&universe_with("mask: updateMask", "mask: wrongMask")),
        [pair("unknown-parameter", "update.main.mask")]
    );
    assert_eq!(
        contract(&universe_with(
            "params: { universeId: $id }\n    body: json",
            "params: { universeId: $id, bogus: 1 }\n    body: json"
        )),
        [pair("unknown-parameter", "update.main.params.bogus")]
    );
    assert_eq!(
        contract(&universe_with(
            "params: { universeId: $id }\n    body: json",
            "params: { universeId: $value }\n    body: json"
        )),
        [pair("bad-expression", "update.main.params.universeId")]
    );
    assert_eq!(
        contract(&universe_with(
            "fixed: { /displayName: fixed }",
            "fixed: { /nope: fixed }"
        )),
        [pair("unknown-write-pointer", "update.main.fixed./nope")]
    );
    let bad = BADGE.replace("identity: /targetId", "identity: /nope");
    assert_eq!(
        contract(&bad),
        [pair("unknown-pointer", "update.icon.identity")]
    );
    let bad = BADGE.replace("id: /id\n  costs", "id: /nope\n  costs");
    assert_eq!(contract(&bad), [pair("unknown-pointer", "create.id")]);
}

#[test]
fn contract_flags_unknown_targets_and_write_pointers() {
    assert_eq!(
        contract(&universe_with(
            "write: main:/tabletEnabled",
            "write: gone:/tabletEnabled"
        )),
        [pair("unknown-target", "properties.tablet.write")]
    );
    assert_eq!(
        contract(&universe_with(
            "write: main:/tabletEnabled",
            "write: [main:/tabletEnabled, create:/x]"
        )),
        [pair("unknown-target", "properties.tablet.write[1]")]
    );
    assert_eq!(
        contract(&universe_with(
            "write: main:/tabletEnabled",
            "write: main:/tabletEnable"
        )),
        [pair("unknown-write-pointer", "properties.tablet.write")]
    );
    assert_eq!(
        contract(&universe_with(
            "write: main:/tabletEnabled",
            "write: [main:/tabletEnabled, main:/nope]"
        )),
        [pair("unknown-write-pointer", "properties.tablet.write[1]")]
    );
    assert_eq!(
        contract(&universe_with(
            "write: main:/twitchSocialLink/title",
            "write: main:/twitchSocialLink/nope"
        )),
        [pair("unknown-write-pointer", "properties.twitch.write")]
    );
    // `undocumented` skips the pointer check.
    assert_eq!(
        contract(&universe_with(
            "    write: main:/tabletEnabled",
            "    undocumented: true\n    write: main:/nothingHere"
        )),
        []
    );
    assert_eq!(
        contract(&universe_with(
            "write: main:/mobileEnabled",
            "write: main:/mobileEnable"
        )),
        [pair(
            "unknown-write-pointer",
            "properties.devices.members.mobile.write"
        )]
    );
    assert_eq!(
        contract(&universe_with(
            "write: main:/vrEnabled",
            "write: gone:/vrEnabled"
        )),
        [pair(
            "unknown-target",
            "properties.devices.members.vr.write"
        )]
    );
}

#[test]
fn contract_checks_write_when_targets() {
    let with = |extra: &str| {
        universe_with(
            "  notes:\n",
            &format!("  live:\n    type: boolean\n    {extra}\n  notes:\n"),
        )
    };
    assert_eq!(
        contract(&with("write-when: { true: activate, false: activate }")),
        []
    );
    assert_eq!(
        contract(&with("write-when: { true: activate, false: gone }")),
        [pair("unknown-target", "properties.live.write-when[1]")]
    );
    assert_eq!(
        contract(&with("write-when: { true: main }")),
        [pair("bad-write", "properties.live.write-when[0]")]
    );
    assert_eq!(
        contract(&with("write-when: { true: create }")),
        [pair("bad-write", "properties.live.write-when[0]")]
    );
    assert_eq!(
        contract(&universe_with(
            "write: main:/tabletEnabled",
            "write: activate:/tabletEnabled"
        )),
        [pair("bad-write", "properties.tablet.write")]
    );
}

#[test]
fn contract_checks_raw_and_multipart_targets() {
    let raw = |writers: &str| {
        format!(
            "kind: thing\nsingleton: true\nread:\n  cloud:\n    op: GET apis/cloud/v2/universes/{{universeId}}\n    params: {{ universeId: $id }}\nupdate:\n  up:\n    op: PATCH apis/cloud/v2/universes/{{universeId}}\n    params: {{ universeId: $id }}\n    body: raw\nproperties:\n{writers}"
        )
    };
    let file = "  f:\n    type: file\n    write: up:/\n";
    assert_eq!(contract(&raw(file)), []);
    assert_eq!(
        contract(&raw("  g:\n    type: string\n")),
        [pair("bad-raw-target", "update.up")]
    );
    assert_eq!(
        contract(&raw(&format!(
            "{file}  f2:\n    type: file\n    write: up:/\n"
        ))),
        [pair("bad-raw-target", "update.up")]
    );
    assert_eq!(
        contract(&raw(&format!(
            "{file}  s:\n    type: string\n    write: up:/\n"
        ))),
        [
            pair("bad-raw-target", "update.up"),
            pair("bad-raw-target", "properties.s.write")
        ]
    );
    // A file property in a json body, and a non-file property in a file part.
    assert_eq!(
        contract(&universe_with(
            "  notes:\n    type: string\n",
            "  notes:\n    type: file\n    write: main:/description\n"
        )),
        [pair("bad-write", "properties.notes.write")]
    );
    let bad_part = BADGE.replace(
        "write: [create:/name, main:/name]",
        "write: [create:/files, main:/name]",
    );
    assert_eq!(
        contract(&bad_part),
        [pair("bad-write", "properties.name.write[0]")]
    );
}

#[test]
fn contract_checks_remove_set_is_writable() {
    let found = contract(&BADGE.replace("main:/enabled]", "gone:/enabled]"));
    assert!(found.contains(&pair("unknown-target", "properties.enabled.write[1]")));
    assert!(found.contains(&pair("bad-write", "remove.set.enabled")));
}

#[test]
fn no_request_schema_reports_nothing_for_pointers() {
    let text = "kind: thing\nsingleton: true\nread:\n  c:\n    op: GET apis/cloud/v2/universes/{universeId}\n    params: { universeId: $id }\nupdate:\n  m:\n    op: POST apis/cloud/v2/universes/{universeId}/memory-store:flush\n    params: { universeId: $id }\n    body: json\nproperties:\n  a:\n    type: string\n    write: m:/anything/at/all\n";
    assert_eq!(contract(text), []);
}

// ------------------------------------------------------------ wire_value

#[test]
fn wire_value_translates_enums_only() {
    let def = universe();
    let visibility = def.property("visibility").unwrap();
    assert_eq!(wire_value(visibility, &json!("public")), json!("PUBLIC"));
    assert_eq!(wire_value(visibility, &Value::Null), Value::Null);
    assert_eq!(wire_value(visibility, &json!("other")), json!("other"));
    let tablet = def.property("tablet").unwrap();
    assert_eq!(wire_value(tablet, &json!(true)), json!(true));
    assert_eq!(
        wire_value(def.property("notes").unwrap(), &json!("x")),
        json!("x")
    );
}

// ------------------------------------------------------------ plan_create

#[test]
fn plan_create_builds_a_multipart_call_and_carries_the_id_pointer() {
    let def = badge();
    let values = desired(&[
        ("icon", json!("art/icon.png")),
        ("enabled", json!(true)),
        ("name", json!("First Capture")),
    ]);
    let (call, left) = plan_create(&def, &values, &ctx()).unwrap();
    assert!(left.is_empty());
    assert_eq!(call.target, "create");
    assert_eq!(call.op, "POST badges/v1/universes/{universeId}/badges");
    assert_eq!(call.params.get("universeId"), Some(&json!("5")));
    assert_eq!(call.properties, ["name", "enabled", "icon"]);
    assert!(call.costs_robux);
    assert_eq!(call.id_pointer.as_deref(), Some("/id"));
    assert_eq!(call.identity_pointer, None);
    let WriteBody::Multipart { fields, files } = &call.body else {
        panic!("not multipart");
    };
    assert_eq!(
        fields,
        &[
            ("paymentSourceType".to_owned(), "1".to_owned()),
            ("name".to_owned(), "First Capture".to_owned()),
            ("isActive".to_owned(), "true".to_owned()),
        ]
    );
    assert_eq!(
        files,
        &[FilePart {
            field: "files".to_owned(),
            property: "icon".to_owned(),
            path: "art/icon.png".to_owned()
        }]
    );
}

#[test]
fn plan_create_renders_numbers_and_leaves_null_out() {
    let text = "kind: thing\nsingleton: true\nread:\n  m: { op: GET x/ID }\ncreate:\n  op: POST x\n  body: multipart\nproperties:\n  n: { type: integer, write: 'create:/n' }\n  f: { type: number, write: 'create:/f' }\n  s: { type: string, write: 'create:/s' }\n  b: { type: boolean, write: 'create:/b' }\n";
    let def = Definition::from_yaml_str(text).unwrap();
    let values = desired(&[
        ("n", json!(10)),
        ("f", json!(2.5)),
        ("s", Value::Null),
        ("b", json!(false)),
    ]);
    let (call, _) = plan_create(&def, &values, &ParamContext::default()).unwrap();
    let WriteBody::Multipart { fields, files } = call.body else {
        panic!("not multipart");
    };
    assert!(files.is_empty());
    assert_eq!(
        fields,
        [
            ("n".to_owned(), "10".to_owned()),
            ("f".to_owned(), "2.5".to_owned()),
            ("b".to_owned(), "false".to_owned()),
        ]
    );
}

fn universe_with_create() -> Definition {
    let text = universe_with(
        "update:\n",
        "create:\n  op: PATCH apis/cloud/v2/universes/{universeId}\n  params: { universeId: $id }\n  body: json\n  mask: updateMask\nupdate:\n",
    );
    Definition::from_yaml_str(&text).unwrap()
}

#[test]
fn plan_create_returns_what_only_an_update_target_carries() {
    let mut def = badge();
    def.properties[3].1.write = vec![wr("icon", "/Files")];
    let values = desired(&[("name", json!("A")), ("icon", json!("i.png"))]);
    let (call, left) = plan_create(&def, &values, &ctx()).unwrap();
    assert_eq!(left, ["icon"]);
    assert_eq!(call.properties, ["name"]);
    // A property with no write at all is also returned.
    let (_, left) = plan_create(
        &universe_with_create(),
        &desired(&[("notes", json!("x"))]),
        &ctx(),
    )
    .unwrap();
    assert_eq!(left, ["notes"]);
}

#[test]
fn plan_create_errors() {
    let err = plan_create(&universe(), &desired(&[]), &ctx()).unwrap_err();
    assert!(err.contains("no `create`"), "{err}");
    let err = plan_create(&badge(), &desired(&[("nope", json!(1))]), &ctx()).unwrap_err();
    assert!(err.contains("nope"), "{err}");
    let err = plan_create(&badge(), &desired(&[]), &ParamContext::default()).unwrap_err();
    assert!(err.contains("$experience.id"), "{err}");
}

#[test]
fn plan_create_json_body_with_mask() {
    let mut def = universe_with_create();
    def.properties[0].1.write = vec![wr("create", "/visibility")];
    def.properties[1].1.write = vec![wr("create", "/desktopEnabled")];
    let values = desired(&[("desktop", json!(true)), ("visibility", json!("private"))]);
    let (call, left) = plan_create(&def, &values, &ctx()).unwrap();
    assert!(left.is_empty());
    assert_eq!(
        json_body(&call),
        &json!({ "desktopEnabled": true, "visibility": "PRIVATE" })
    );
    assert_eq!(
        call.params.get("updateMask"),
        Some(&json!("visibility,desktopEnabled"))
    );
}

// ------------------------------------------------------------ plan_update

#[test]
fn plan_update_makes_one_json_call_with_a_mask() {
    let def = universe();
    let changed = desired(&[("tablet", json!(false)), ("desktop", json!(true))]);
    let (calls, left) = plan_update(&def, &changed, &ctx()).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "main");
    assert_eq!(call.op, "PATCH apis/cloud/v2/universes/{universeId}");
    assert_eq!(call.properties, ["desktop", "tablet"]);
    // `fixed` is in the body, and not in the mask.
    assert_eq!(
        json_body(call),
        &json!({ "displayName": "fixed", "desktopEnabled": true, "tabletEnabled": false })
    );
    assert_eq!(
        call.params.get("updateMask"),
        Some(&json!("desktopEnabled,tabletEnabled"))
    );
    assert_eq!(call.params.get("universeId"), Some(&json!("77")));
    assert!(!call.costs_robux);
    assert_eq!(call.id_pointer, None);
}

#[test]
fn plan_update_writes_enums_as_wire_values_and_nulls_as_unset() {
    let def = universe();
    let changed = desired(&[("visibility", json!("public")), ("twitch", Value::Null)]);
    let (calls, _) = plan_update(&def, &changed, &ctx()).unwrap();
    // Nested pointers build nested objects; null is written and masked by its first segment.
    // A field whose every written property is null is sent as null itself.
    assert_eq!(
        json_body(&calls[0]),
        &json!({
            "displayName": "fixed",
            "visibility": "PUBLIC",
            "twitchSocialLink": null
        })
    );
    assert_eq!(
        calls[0].params.get("updateMask"),
        Some(&json!("visibility,twitchSocialLink"))
    );
}

#[test]
fn plan_update_masks_a_shared_first_segment_once() {
    let text = universe_with(
        "write: main:/tabletEnabled",
        "write: main:/twitchSocialLink/uri",
    );
    let def = Definition::from_yaml_str(&text).unwrap();
    let changed = desired(&[("tablet", json!("u")), ("twitch", json!("t"))]);
    let (calls, _) = plan_update(&def, &changed, &ctx()).unwrap();
    assert_eq!(
        calls[0].params.get("updateMask"),
        Some(&json!("twitchSocialLink"))
    );
    assert_eq!(
        json_body(&calls[0])["twitchSocialLink"],
        json!({ "uri": "u", "title": "t" })
    );
}

#[test]
fn plan_update_sends_every_flag_member_with_a_write() {
    let def = universe();
    let changed = desired(&[("devices", json!(["mobile"]))]);
    let (calls, left) = plan_update(&def, &changed, &ctx()).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls[0].properties, ["devices"]);
    assert_eq!(
        json_body(&calls[0]),
        &json!({ "displayName": "fixed", "mobileEnabled": true, "vrEnabled": false })
    );
    assert_eq!(
        calls[0].params.get("updateMask"),
        Some(&json!("mobileEnabled,vrEnabled"))
    );
    let (calls, _) = plan_update(&def, &desired(&[("devices", json!([]))]), &ctx()).unwrap();
    assert_eq!(json_body(&calls[0])["mobileEnabled"], json!(false));
    let on = desired(&[("devices", json!(["console", "vr"]))]);
    let (calls, _) = plan_update(&def, &on, &ctx()).unwrap();
    assert_eq!(json_body(&calls[0])["vrEnabled"], json!(true));
    assert_eq!(json_body(&calls[0])["mobileEnabled"], json!(false));
}

#[test]
fn plan_update_makes_calls_in_target_order() {
    let def = badge();
    // The properties are given in the opposite order to the targets.
    let changed = desired(&[("icon", json!("i.png")), ("name", json!("N"))]);
    let (calls, left) = plan_update(&def, &changed, &ctx()).unwrap();
    assert!(left.is_empty());
    let targets: Vec<&str> = calls.iter().map(|c| c.target.as_str()).collect();
    assert_eq!(targets, ["main", "icon"]);
    assert_eq!(json_body(&calls[0]), &json!({ "name": "N" }));
    assert_eq!(calls[0].params.get("badgeId"), Some(&json!("77")));
    assert_eq!(calls[1].identity_pointer.as_deref(), Some("/targetId"));
    assert_eq!(
        calls[1].body,
        WriteBody::Multipart {
            fields: vec![],
            files: vec![FilePart {
                field: "Files".to_owned(),
                property: "icon".to_owned(),
                path: "i.png".to_owned()
            }]
        }
    );
}

#[test]
fn plan_update_writes_a_property_to_both_targets() {
    let mut def = badge();
    def.properties[0].1.write = vec![wr("main", "/name"), wr("icon", "/Name")];
    let (calls, _) = plan_update(&def, &desired(&[("name", json!("N"))]), &ctx()).unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(json_body(&calls[0]), &json!({ "name": "N" }));
    assert_eq!(
        calls[1].body,
        WriteBody::Multipart {
            fields: vec![("Name".to_owned(), "N".to_owned())],
            files: vec![]
        }
    );
}

#[test]
fn plan_update_raw_target() {
    let text = "kind: thing\nsingleton: true\nread:\n  m: { op: GET x/ID }\nupdate:\n  up:\n    op: POST x/ID/bin\n    params: { id: $id }\n    body: raw\n    identity: /version\nproperties:\n  data:\n    type: file\n    write: 'up:/'\n  other: { type: string }\n";
    let def = Definition::from_yaml_str(text).unwrap();
    let changed = desired(&[("data", json!("a/b.rbxl")), ("other", json!("x"))]);
    let (calls, left) = plan_update(&def, &changed, &ctx()).unwrap();
    assert_eq!(left, ["other"]);
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].body,
        WriteBody::Raw {
            property: "data".to_owned(),
            path: "a/b.rbxl".to_owned()
        }
    );
    assert_eq!(calls[0].properties, ["data"]);
    assert_eq!(calls[0].identity_pointer.as_deref(), Some("/version"));
    // A raw file cannot be null.
    assert!(plan_update(&def, &desired(&[("data", Value::Null)]), &ctx()).is_err());
}

#[test]
fn plan_update_write_when() {
    let text = "kind: thing\nsingleton: true\nread:\n  m: { op: GET x/ID }\nupdate:\n  main: { op: PATCH x/ID, params: { id: $id }, body: json }\n  activate: { op: POST x/ID/on, params: { id: $id }, body: none, costs-robux: true }\n  deactivate: { op: POST x/ID/off, params: { id: $id }, body: none }\nproperties:\n  active:\n    type: boolean\n    write-when: { true: activate, false: deactivate }\n  tier:\n    type: enum\n    values: [{ name: low }, { name: high }, { name: odd }]\n    write-when: { low: deactivate, high: activate }\n";
    let def = Definition::from_yaml_str(text).unwrap();
    let (calls, left) = plan_update(&def, &desired(&[("active", json!(true))]), &ctx()).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target, "activate");
    assert_eq!(calls[0].op, "POST x/ID/on");
    assert_eq!(calls[0].body, WriteBody::None);
    assert_eq!(calls[0].properties, ["active"]);
    assert!(calls[0].costs_robux);
    let (calls, _) = plan_update(&def, &desired(&[("active", json!(false))]), &ctx()).unwrap();
    assert_eq!(calls[0].target, "deactivate");
    assert_eq!(calls[0].params.get("id"), Some(&json!("77")));
    // Two properties that pick the same target make one call.
    let both = desired(&[("active", json!(true)), ("tier", json!("high"))]);
    let (calls, left) = plan_update(&def, &both, &ctx()).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].properties, ["active", "tier"]);
    // A value with no key is not carried.
    let (calls, left) = plan_update(&def, &desired(&[("tier", json!("odd"))]), &ctx()).unwrap();
    assert!(calls.is_empty());
    assert_eq!(left, ["tier"]);
}

#[test]
fn plan_update_write_when_calls_run_where_their_targets_are_written() {
    let text = "kind: thing\nsingleton: true\nread:\n  m: { op: GET x/ID }\nupdate:\n  go: { op: POST x/go, body: none }\n  main: { op: PATCH x/ID, params: { id: $id }, body: json }\nproperties:\n  a: { type: boolean, write-when: { true: go } }\n  b: { type: string, write: 'main:/b' }\n";
    let def = Definition::from_yaml_str(text).unwrap();
    let changed = desired(&[("a", json!(true)), ("b", json!("x"))]);
    let (calls, _) = plan_update(&def, &changed, &ctx()).unwrap();
    let targets: Vec<&str> = calls.iter().map(|c| c.target.as_str()).collect();
    // `go` is written before `main`, so it runs first, though a property's value chose it.
    assert_eq!(targets, ["go", "main"]);
}

#[test]
fn plan_update_returns_what_no_target_carries_and_reports_errors() {
    let def = universe();
    let changed = desired(&[("notes", json!("x")), ("tablet", json!(true))]);
    let (calls, left) = plan_update(&def, &changed, &ctx()).unwrap();
    assert_eq!(left, ["notes"]);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].properties, ["tablet"]);
    // Only `create` writes it: no update call carries it.
    let mut create_only = badge();
    create_only.properties[0].1.write = vec![wr("create", "/name")];
    let (calls, left) =
        plan_update(&create_only, &desired(&[("name", json!("N"))]), &ctx()).unwrap();
    assert!(calls.is_empty());
    assert_eq!(left, ["name"]);
    // Nothing changed, nothing to do.
    let (calls, left) = plan_update(&def, &[], &ctx()).unwrap();
    assert!(calls.is_empty() && left.is_empty());
    // An unresolvable parameter, and an unknown property.
    let err = plan_update(
        &def,
        &desired(&[("tablet", json!(true))]),
        &ParamContext::default(),
    )
    .unwrap_err();
    assert!(err.contains("$id") && err.contains("main"), "{err}");
    let err = plan_update(&def, &desired(&[("nope", json!(1))]), &ctx()).unwrap_err();
    assert!(err.contains("nope"), "{err}");
}

#[test]
fn enums_are_written_as_wire_values_in_multipart_bodies_too() {
    let text = "kind: thing\nsingleton: true\nread:\n  m: { op: GET x/ID }\nupdate:\n  form: { op: POST x/ID, params: { id: $id }, body: multipart }\nproperties:\n  kind:\n    type: enum\n    values: [{ name: big, wire: BIG_ONE }]\n    write: 'form:/kind'\n";
    let def = Definition::from_yaml_str(text).unwrap();
    let (calls, _) = plan_update(&def, &desired(&[("kind", json!("big"))]), &ctx()).unwrap();
    assert_eq!(
        calls[0].body,
        WriteBody::Multipart {
            fields: vec![("kind".to_owned(), "BIG_ONE".to_owned())],
            files: vec![]
        }
    );
}

#[test]
fn pointer_segments_are_unescaped() {
    let text = "kind: thing\nsingleton: true\nread:\n  m: { op: GET x/ID }\nupdate:\n  main: { op: PATCH x/ID, params: { id: $id }, body: json, mask: m }\nproperties:\n  a: { type: string, write: 'main:/a~1b/c~0d' }\n";
    let def = Definition::from_yaml_str(text).unwrap();
    let (calls, _) = plan_update(&def, &desired(&[("a", json!("v"))]), &ctx()).unwrap();
    assert_eq!(json_body(&calls[0]), &json!({ "a/b": { "c~d": "v" } }));
    assert_eq!(calls[0].params.get("m"), Some(&json!("a/b")));
}

// ------------------------------------------------------------ written together

const LINKS: &str = r#"
kind: experience
singleton: true
read:
  cloud:
    op: GET apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
update:
  main:
    op: PATCH apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
    body: json
    mask: updateMask
  plain:
    op: PATCH develop/v2/universes/{universeId}/configuration
    params: { universeId: $id }
    body: json
properties:
  visibility:
    type: string
    read: cloud:/visibility
    write: main:/visibility
  twitchTitle:
    type: string
    read: cloud:/twitchSocialLink/title
    write: main:/twitchSocialLink/title
  twitchUri:
    type: string
    read: cloud:/twitchSocialLink/uri
    write: main:/twitchSocialLink/uri
  discordTitle:
    type: string
    read: cloud:/discordSocialLink/title
    write: main:/discordSocialLink/title
  a:
    type: string
    read: cloud:/displayName
    write: plain:/shared/a
  b:
    type: string
    read: cloud:/description
    write: plain:/shared/b
"#;

#[test]
fn properties_sharing_a_masked_field_are_written_together() {
    let definition = Definition::from_yaml_str(LINKS).unwrap();
    assert_eq!(written_together(&definition, "twitchTitle"), ["twitchUri"]);
    assert_eq!(written_together(&definition, "twitchUri"), ["twitchTitle"]);
}

#[test]
fn a_property_alone_in_its_field_has_no_companions() {
    let definition = Definition::from_yaml_str(LINKS).unwrap();
    assert!(written_together(&definition, "visibility").is_empty());
    assert!(written_together(&definition, "discordTitle").is_empty());
    assert!(written_together(&definition, "no-such-property").is_empty());
}

#[test]
fn a_target_without_a_mask_merges_fields_so_nothing_goes_together() {
    let definition = Definition::from_yaml_str(LINKS).unwrap();
    assert!(written_together(&definition, "a").is_empty());
    assert!(written_together(&definition, "b").is_empty());
}

#[test]
fn every_builtin_social_link_title_goes_with_its_address() {
    let experience = builtin_definition("experience").unwrap().unwrap();
    for link in [
        "facebook",
        "twitter",
        "youtube",
        "twitch",
        "discord",
        "robloxGroup",
        "guilded",
    ] {
        let title = format!("socialLinks.{link}.title");
        let uri = format!("socialLinks.{link}.uri");
        assert_eq!(written_together(&experience, &title), [uri.as_str()]);
        assert_eq!(written_together(&experience, &uri), [title.as_str()]);
    }
    assert!(written_together(&experience, "voiceChat").is_empty());
    assert!(written_together(&experience, "devices").is_empty());
    assert!(written_together(&experience, "genre").is_empty());
}

// ------------------------------------------------------------ fixed values from context

/// A singleton with one update target `main` whose body kind and `fixed` are given.
fn fixed_def(body: &str, fixed: &str) -> String {
    format!(
        "kind: thing\nsingleton: true\nread:\n  main: {{ op: GET x/ID }}\nupdate:\n  main:\n    op: PATCH x/ID\n    body: {body}\n    mask: updateMask\n    fixed: {fixed}\nproperties:\n  a: {{ type: string, read: main:/a, write: main:/a }}\n"
    )
}

fn fixed_def_unmasked(body: &str, fixed: &str) -> String {
    fixed_def(body, fixed).replace("    mask: updateMask\n", "")
}

fn plan_fixed(body: &str, fixed: &str, context: &ParamContext<'_>) -> Result<WriteCall, String> {
    let def = Definition::from_yaml_str(&fixed_def_unmasked(body, fixed)).unwrap();
    let (mut calls, _) = plan_update(&def, &desired(&[("a", json!("v"))]), context)?;
    Ok(calls.remove(0))
}

fn full_ctx<'a>(id: &'a str) -> ParamContext<'a> {
    ParamContext {
        id: Some(id),
        experience_id: Some("5"),
        parent_id: Some("9"),
        value: None,
        context: &[],
        fresh: &[],
    }
}

#[test]
fn fixed_parses_constants_references_and_the_integer_form() {
    let def = Definition::from_yaml_str(&fixed_def_unmasked(
        "json",
        "{ /c: k, /n: 3, /i: $id, /e: $experience.id, /p: $parent.id, /t: { value: $id, type: integer } }",
    ))
    .unwrap();
    let fixed = &def.update[0].1.fixed;
    let plain = |value: ParamValue| FixedValue {
        value,
        integer: false,
    };
    assert_eq!(
        fixed,
        &vec![
            ("/c".to_owned(), plain(ParamValue::Literal(json!("k")))),
            ("/n".to_owned(), plain(ParamValue::Literal(json!(3)))),
            ("/i".to_owned(), plain(ParamValue::Id)),
            ("/e".to_owned(), plain(ParamValue::ExperienceId)),
            ("/p".to_owned(), plain(ParamValue::ParentId)),
            (
                "/t".to_owned(),
                FixedValue {
                    value: ParamValue::Id,
                    integer: true
                }
            ),
        ]
    );
}

#[test]
fn fixed_sends_constants_and_ids_as_text() {
    let call = plan_fixed(
        "json",
        "{ /c: k, /e: $experience.id, /i: $id, /p: $parent.id }",
        &full_ctx("77"),
    )
    .unwrap();
    assert_eq!(
        json_body(&call),
        &json!({ "c": "k", "e": "5", "i": "77", "p": "9", "a": "v" })
    );
}

#[test]
fn fixed_integer_sends_an_id_as_a_number() {
    let call = plan_fixed(
        "json",
        "{ /i: { value: $id, type: integer }, /e: { value: $experience.id, type: integer } }",
        &full_ctx("77"),
    )
    .unwrap();
    assert_eq!(json_body(&call), &json!({ "i": 77, "e": 5, "a": "v" }));
    assert!(json_body(&call)["i"].is_u64());
}

#[test]
fn fixed_integer_keeps_a_nineteen_digit_id_exactly() {
    let call = plan_fixed(
        "json",
        "{ /i: { value: $id, type: integer } }",
        &full_ctx("9007199254740993123"),
    )
    .unwrap();
    assert_eq!(
        json_body(&call)["i"].as_u64(),
        Some(9_007_199_254_740_993_123)
    );
    assert_eq!(json_body(&call)["i"].to_string(), "9007199254740993123");
}

#[test]
fn fixed_integer_needs_digits_and_names_the_pointer() {
    for bad in ["abc", "12x", "-5", "", "99999999999999999999999"] {
        let err = plan_fixed(
            "json",
            "{ /theId: { value: $id, type: integer } }",
            &full_ctx(bad),
        )
        .unwrap_err();
        assert!(err.contains("/theId"), "{bad}: {err}");
    }
    // A constant that is already a number is not an ID of digits either.
    let err = plan_fixed(
        "json",
        "{ /n: { value: 5, type: integer } }",
        &full_ctx("1"),
    )
    .unwrap_err();
    assert!(err.contains("/n"), "{err}");
}

#[test]
fn fixed_reference_that_cannot_be_resolved_is_an_error() {
    let err = plan_fixed("json", "{ /p: $parent.id }", &ctx()).unwrap_err();
    assert!(err.contains("$parent.id") && err.contains("/p"), "{err}");
    let err = plan_fixed(
        "json",
        "{ /p: { value: $parent.id, type: integer } }",
        &ctx(),
    )
    .unwrap_err();
    assert!(err.contains("$parent.id"), "{err}");
}

#[test]
fn fixed_parse_errors_have_locations() {
    let at = |fixed: &str| parse_err(&fixed_def_unmasked("json", fixed)).0;
    assert_eq!(at("{ /a: $value }"), "update.main.fixed./a");
    assert_eq!(
        at("{ /a: { value: $value, type: integer } }"),
        "update.main.fixed./a.value"
    );
    assert_eq!(
        at("{ /a: { value: $id, type: integer, extra: 1 } }"),
        "update.main.fixed./a.extra"
    );
    assert_eq!(
        at("{ /a: { value: $id, type: string } }"),
        "update.main.fixed./a.type"
    );
    assert_eq!(
        at("{ /a: { value: $id, type: 5 } }"),
        "update.main.fixed./a.type"
    );
    assert_eq!(at("{ /a: { value: $id } }"), "update.main.fixed./a.type");
    assert_eq!(
        at("{ /a: { type: integer } }"),
        "update.main.fixed./a.value"
    );
    assert_eq!(
        at("{ /a: { value: { x: 1 }, type: integer } }"),
        "update.main.fixed./a.value"
    );
    assert_eq!(at("{ /a: $nope }"), "update.main.fixed./a");
}

#[test]
fn fixed_in_a_multipart_body_is_a_text_field() {
    let def = Definition::from_yaml_str(&fixed_def_unmasked(
        "multipart",
        "{ /f: { value: $experience.id, type: integer }, /g: $id, /h: k }",
    ))
    .unwrap();
    let (calls, _) = plan_update(&def, &desired(&[("a", json!("v"))]), &full_ctx("77")).unwrap();
    assert_eq!(
        calls[0].body,
        WriteBody::Multipart {
            fields: vec![
                ("f".to_owned(), "5".to_owned()),
                ("g".to_owned(), "77".to_owned()),
                ("h".to_owned(), "k".to_owned()),
                ("a".to_owned(), "v".to_owned()),
            ],
            files: vec![],
        }
    );
    // The integer flag does not reject text that is not digits in a form.
    let (calls, _) = plan_update(&def, &desired(&[("a", json!("v"))]), &full_ctx("abc")).unwrap();
    assert!(
        matches!(&calls[0].body, WriteBody::Multipart { fields, .. } if fields.contains(&("g".to_owned(), "abc".to_owned())))
    );
}

#[test]
fn fixed_context_values_stay_out_of_the_mask() {
    let def = Definition::from_yaml_str(&fixed_def(
        "json",
        "{ /i: { value: $id, type: integer }, /e: $experience.id }",
    ))
    .unwrap();
    let (calls, _) = plan_update(&def, &desired(&[("a", json!("v"))]), &full_ctx("77")).unwrap();
    assert_eq!(calls[0].params.get("updateMask"), Some(&json!("a")));
    assert_eq!(
        json_body(&calls[0]),
        &json!({ "i": 77, "e": "5", "a": "v" })
    );
}

fn notification_text() -> String {
    include_str!("../../../resources/notification.yml").to_owned()
}

fn problems_of(text: &str) -> Vec<(String, String)> {
    contract(text)
}

#[test]
fn contract_checks_fixed_types_in_both_directions() {
    let base = notification_text();
    assert_eq!(problems_of(&base), []);
    // The create body types `universeId` as an integer: a plain ID is wrong.
    let plain = base.replacen(
        "{ value: $experience.id, type: integer }",
        "$experience.id",
        1,
    );
    assert_eq!(
        problems_of(&plain),
        [pair("bad-write", "create.fixed./universeId")]
    );
    // The update body types `id` as a string: `type: integer` is wrong.
    let typed = base.replacen(
        "fixed: { /id: $id }",
        "fixed: { /id: { value: $id, type: integer } }",
        1,
    );
    assert_eq!(
        problems_of(&typed),
        [pair("bad-write", "update.main.fixed./id")]
    );
    // The same rule applies to the removal call.
    let typed = base.replacen(
        "  body: json\n  fixed: { /id: $id }",
        "  body: json\n  fixed: { /id: { value: $id, type: integer } }",
        1,
    );
    assert_ne!(typed, base);
    assert_eq!(problems_of(&typed), [pair("bad-write", "remove.fixed./id")]);
}

#[test]
fn contract_is_silent_about_fixed_types_when_the_schema_gives_none() {
    // `video` is described only by a reference wrapped in `allOf`, so the spec gives it no type.
    let text = "kind: thing\nsingleton: true\nread:\n  main:
    op: GET apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }\nupdate:\n  main:\n    op: POST apis/ads-management/v1/campaigns\n    body: json\n    fixed: { FIXED }\nproperties:\n  a: { type: string, read: main:/path }\n";
    let spec = spec();
    let fields = {
        let op = spec
            .operation("POST apis/ads-management/v1/campaigns")
            .unwrap();
        rbx_web::spec::request_fields(&spec, &op.transports[0])
    };
    assert!(
        fields
            .get("/video")
            .is_some_and(|k| k.split(" | ").any(|k| k == "unknown"))
    );
    for fixed in ["/video: { value: $id, type: integer }", "/video: $id"] {
        let found = contract(&text.replace("FIXED", fixed));
        assert!(
            found.iter().all(|(kind, _)| kind != "bad-write"),
            "{fixed}: {found:?}"
        );
    }
}

// ------------------------------------------------------------ remove by calling an operation

fn remove_def(remove: &str) -> String {
    props(&format!(
        "  a: {{ type: string, read: main:/a }}\nremove: {remove}\n"
    ))
    // `remove` is a top-level key, so it must come before `properties`.
    .replace("properties:\n", "")
    .replace("  a: { type: string, read: main:/a }\n", "")
        + "properties:\n  a: { type: string, read: main:/a }\n"
}

#[test]
fn remove_call_parses_every_key() {
    let def = Definition::from_yaml_str(&remove_def(
        "\n  op: POST x/archive\n  params: { Id: $id, u: $experience.id }\n  body: json\n  fixed: { /id: { value: $id, type: integer }, /k: v }",
    ))
    .unwrap();
    let RemoveDef::Call(target) = &def.remove else {
        panic!("expected a call, got {:?}", def.remove);
    };
    assert_eq!(target.op, "POST x/archive");
    assert_eq!(
        target.params,
        vec![
            ("Id".to_owned(), ParamValue::Id),
            ("u".to_owned(), ParamValue::ExperienceId)
        ]
    );
    assert_eq!(target.body, BodyKind::Json);
    assert_eq!(target.mask, None);
    assert_eq!(target.id, None);
    assert_eq!(target.identity, None);
    assert!(!target.costs_robux);
    assert_eq!(target.fixed.len(), 2);
    assert!(target.fixed[0].1.integer);
    let def = Definition::from_yaml_str(&remove_def("\n  op: DELETE x/ID\n  body: none")).unwrap();
    assert!(
        matches!(&def.remove, RemoveDef::Call(t) if t.body == BodyKind::None && t.params.is_empty() && t.fixed.is_empty())
    );
}

#[test]
fn remove_call_parse_errors_have_locations() {
    let at = |extra: &str| {
        parse_err(&remove_def(&format!(
            "\n  op: POST x/ID\n  body: none{extra}"
        )))
        .0
    };
    assert_eq!(at("\n  mask: updateMask"), "remove.mask");
    assert_eq!(at("\n  id: /id"), "remove.id");
    assert_eq!(at("\n  identity: /id"), "remove.identity");
    assert_eq!(at("\n  costs-robux: true"), "remove.costs-robux");
    assert_eq!(at("\n  other: 1"), "remove.other");
    assert_eq!(at("\n  fixed: { /a: $value }"), "remove.fixed./a");
    assert_eq!(at("\n  set: { a: x }"), "remove.set");
    let body = |kind: &str| parse_err(&remove_def(&format!("\n  op: POST x/ID\n  body: {kind}"))).0;
    assert_eq!(body("multipart"), "remove.body");
    assert_eq!(body("raw"), "remove.body");
    assert_eq!(body("sometimes"), "remove.body");
    assert_eq!(parse_err(&remove_def("\n  op: POST x/ID")).0, "remove.body");
    assert_eq!(parse_err(&remove_def("\n  params: {}")).0, "remove.params");
}

#[test]
fn remove_is_a_reserved_name() {
    let (location, message) = parse_err(&with_targets("").replacen(
        "  form:",
        "  remove: { op: POST x/ID, body: json }\n  form:",
        1,
    ));
    assert_eq!(location, "update.remove");
    assert!(message.contains("reserved"), "{message}");
    assert_eq!(
        parse_err(&props("  a: { type: string, write: remove:/a }\n")).0,
        "properties.a.write"
    );
    assert_eq!(
        parse_err(&props(
            "  a: { type: string, write: [main:/a, remove:/b] }\n"
        ))
        .0,
        "properties.a.write[1]"
    );
    assert_eq!(
        parse_err(&props(
            "  a: { type: boolean, write-when: { true: remove } }\n"
        ))
        .0,
        "properties.a.write-when.true"
    );
    assert_eq!(
        parse_err(&props(
            "  f: { type: flags, members: { x: { read: main:/x, write: remove:/x } } }\n"
        ))
        .0,
        "properties.f.members.x.write"
    );
}

#[test]
fn plan_remove_builds_the_call() {
    let def = Definition::from_yaml_str(&remove_def(
        "\n  op: DELETE x/ID/{id}\n  params: { id: $id }\n  body: none",
    ))
    .unwrap();
    let call = plan_remove(&def, &full_ctx("77")).unwrap().unwrap();
    assert_eq!(call.target, "remove");
    assert_eq!(call.op, "DELETE x/ID/{id}");
    assert_eq!(call.params.get("id"), Some(&json!("77")));
    assert_eq!(call.body, WriteBody::None);
    assert!(call.properties.is_empty());
    assert!(!call.costs_robux);
    assert_eq!(call.id_pointer, None);

    let def = Definition::from_yaml_str(&remove_def(
        "\n  op: POST x/archive\n  body: json\n  fixed: { /id: { value: $id, type: integer }, /u: $experience.id, /k: v }",
    ))
    .unwrap();
    let call = plan_remove(&def, &full_ctx("77")).unwrap().unwrap();
    assert!(call.params.is_empty());
    assert_eq!(json_body(&call), &json!({ "id": 77, "u": "5", "k": "v" }));
    assert!(call.properties.is_empty());

    let def =
        Definition::from_yaml_str(&remove_def("\n  op: POST x/archive\n  body: json")).unwrap();
    let call = plan_remove(&def, &full_ctx("77")).unwrap().unwrap();
    assert_eq!(json_body(&call), &json!({}));

    // An ID that cannot be resolved is an error.
    let def = Definition::from_yaml_str(&remove_def(
        "\n  op: POST x/archive\n  body: json\n  fixed: { /p: $parent.id }",
    ))
    .unwrap();
    assert!(plan_remove(&def, &ctx()).unwrap_err().contains("remove"));
}

#[test]
fn plan_remove_is_none_without_a_call() {
    assert_eq!(plan_remove(&universe(), &ctx()), Ok(None));
    assert_eq!(plan_remove(&badge(), &ctx()), Ok(None));
    assert!(matches!(badge().remove, RemoveDef::Set(_)));
}

#[test]
fn contract_checks_the_remove_call() {
    let notification = notification_text();
    let bad_op = notification.replacen(
        "POST apis/notifications/v1/developer-configuration/archive-notification",
        "POST apis/notifications/v1/developer-configuration/nope",
        1,
    );
    assert_eq!(
        problems_of(&bad_op),
        [pair("unknown-operation", "remove.op")]
    );
    let bad_param = notification.replacen(
        "  body: json\n  fixed: { /id: $id }",
        "  params: { bogus: 1 }\n  body: json\n  fixed: { /id: $id }",
        1,
    );
    assert_ne!(bad_param, notification);
    assert_eq!(
        problems_of(&bad_param),
        [pair("unknown-parameter", "remove.params.bogus")]
    );
    let bad_pointer = notification.replacen(
        "  body: json\n  fixed: { /id: $id }",
        "  body: json\n  fixed: { /nope: $id }",
        1,
    );
    assert_eq!(
        problems_of(&bad_pointer),
        [pair("unknown-write-pointer", "remove.fixed./nope")]
    );
    let secret = include_str!("../../../resources/secret.yml");
    let bad_param = secret.replacen(
        "secretId: $id }\n  body: none",
        "secretId: $id, bogus: 1 }\n  body: none",
        1,
    );
    assert_ne!(bad_param, secret);
    assert_eq!(
        problems_of(&bad_param),
        [pair("unknown-parameter", "remove.params.bogus")]
    );
}

// ------------------------------------------------------------ a definition with no `read`

const LISTED_ONLY: &str = r#"
kind: secret
section: secrets
parent: experience
label:
  from: item:/id
list:
  op: GET apis/cloud/v2/universes/{universeId}/secrets
  params: { universeId: $experience.id }
  items: /secrets
  id: /id
  page: { param: cursor, next: /nextPageCursor }
properties:
  domain:
    type: string
    read: item:/domain
"#;

#[test]
fn a_definition_with_a_list_and_no_read_is_valid() {
    let def = Definition::from_yaml_str(LISTED_ONLY).unwrap();
    assert!(def.read.is_empty());
    assert_eq!(validate(&def, &spec()), []);
    assert!(sources_needed(&def, None).is_empty());
    assert!(sources_needed(&def, Some(&["domain"])).is_empty());
    // An empty `read` mapping means the same.
    let with_empty = LISTED_ONLY.replacen("properties:", "read: {}\nproperties:", 1);
    assert_eq!(Definition::from_yaml_str(&with_empty).unwrap(), def);

    let mut sources = Sources::new();
    sources.insert("item", json!({ "id": "k", "domain": "example.com" }));
    let mut warnings = rbx_web::lenient::Warnings::new();
    let out = observe(&def, &sources, "test", &mut warnings);
    assert!(warnings.is_empty());
    assert_eq!(
        out,
        [("domain".to_owned(), Observed::Known(json!("example.com")))]
    );
}

#[test]
fn a_definition_with_neither_read_nor_list_is_rejected() {
    let singleton = "kind: thing\nsingleton: true\nproperties:\n  a: { type: string }\n";
    assert_eq!(parse_err(singleton).0, "read");
    let empty = "kind: thing\nsingleton: true\nread: {}\nproperties:\n  a: { type: string }\n";
    let (location, message) = parse_err(empty);
    assert_eq!(location, "read");
    assert!(message.contains("at least one source"), "{message}");
    // A kind that is not a singleton has to give `list` first.
    let listless = LISTED_ONLY.replacen("list:", "nolist:", 1);
    assert!(Definition::from_yaml_str(&listless).is_err());
}

#[test]
fn a_named_source_in_a_definition_with_no_read_is_an_unknown_source() {
    let text = LISTED_ONLY.replacen("read: item:/domain", "read: main:/domain", 1);
    let def = Definition::from_yaml_str(&text).unwrap();
    assert_eq!(
        pairs(validate(&def, &spec())),
        [pair("unknown-source", "properties.domain.read")]
    );
    let text = LISTED_ONLY.replacen("from: item:/id", "from: main:/id", 1);
    let def = Definition::from_yaml_str(&text).unwrap();
    assert_eq!(
        pairs(validate(&def, &spec())),
        [pair("unknown-source", "label.from")]
    );
}

#[test]
fn reads_item_tells_whether_the_list_item_is_needed() {
    let listed = Definition::from_yaml_str(LISTED_ONLY).unwrap();
    assert!(reads_item(&listed, None));
    assert!(reads_item(&listed, Some(&["domain"])));
    assert!(!reads_item(&listed, Some(&["other"])));
    assert!(!reads_item(&listed, Some(&[])));
    // A definition whose reads all use named sources never needs the item.
    assert!(!reads_item(&badge(), None));
    assert!(!reads_item(&universe(), None));
    // A mix: only the properties named count.
    let mixed = LISTED_ONLY.replacen(
        "properties:\n",
        "read:\n  main:
    op: GET apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }\nproperties:\n  other: { type: string, read: main:/path }\n",
        1,
    );
    let mixed = Definition::from_yaml_str(&mixed).unwrap();
    assert!(reads_item(&mixed, None));
    assert!(reads_item(&mixed, Some(&["other", "domain"])));
    assert!(!reads_item(&mixed, Some(&["other"])));
}

// ------------------------------------------------------------ order of an update's calls

fn order_of(def: &Definition, changed: &[(&str, Value)]) -> Vec<String> {
    let (calls, _) = plan_update(def, &desired(changed), &ctx()).unwrap();
    calls.iter().map(|c| c.target.clone()).collect()
}

fn ordered(targets: &str) -> Definition {
    let text = format!(
        "kind: thing\nsingleton: true\nread:\n  main: {{ op: GET x/ID }}\nupdate:\n{targets}properties:\n  name:\n    type: string\n    read: main:/name\n    write: main:/name\n  active:\n    type: boolean\n    write-when: {{ true: on, false: off }}\n"
    );
    Definition::from_yaml_str(&text).unwrap()
}

#[test]
fn a_write_when_target_written_first_runs_first() {
    let def = ordered(
        "  on: { op: POST x/ID/on, body: none }\n  off: { op: POST x/ID/off, body: none }\n  main: { op: PATCH x/ID, body: json }\n",
    );
    let changed = [("name", json!("N")), ("active", json!(true))];
    assert_eq!(order_of(&def, &changed), ["on", "main"]);
}

#[test]
fn a_write_when_target_written_last_runs_last() {
    let def = ordered(
        "  main: { op: PATCH x/ID, body: json }\n  on: { op: POST x/ID/on, body: none }\n  off: { op: POST x/ID/off, body: none }\n",
    );
    let changed = [("name", json!("N")), ("active", json!(false))];
    assert_eq!(order_of(&def, &changed), ["main", "off"]);
}

#[test]
fn a_write_when_target_between_two_others_runs_between_them() {
    let def = Definition::from_yaml_str(
        "kind: thing\nsingleton: true\nread:\n  main: { op: GET x/ID }\nupdate:\n  one: { op: PATCH x/ID, body: json }\n  on: { op: POST x/ID/on, body: none }\n  two: { op: POST x/ID/f, body: multipart }\nproperties:\n  a:\n    type: string\n    read: main:/a\n    write: one:/a\n  b:\n    type: string\n    read: main:/b\n    write: two:/b\n  active:\n    type: boolean\n    write-when: { true: on }\n",
    )
    .unwrap();
    let changed = [
        ("b", json!("x")),
        ("active", json!(true)),
        ("a", json!("y")),
    ];
    assert_eq!(order_of(&def, &changed), ["one", "on", "two"]);
}

#[test]
fn a_value_target_keeps_its_place_among_the_others() {
    let def = Definition::from_yaml_str(
        "kind: thing\nsingleton: true\nread:\n  main: { op: GET x/ID }\nupdate:\n  lang: { op: 'PATCH x/ID/{languageCode}', params: { languageCode: $value }, body: none }\n  on: { op: POST x/ID/on, body: none }\n  main: { op: PATCH x/ID, body: json }\nproperties:\n  language:\n    type: string\n    read: main:/language\n    write: lang:/\n  name:\n    type: string\n    read: main:/name\n    write: main:/name\n  active:\n    type: boolean\n    write-when: { true: on }\n",
    )
    .unwrap();
    let changed = [
        ("name", json!("N")),
        ("active", json!(true)),
        ("language", json!("fr")),
    ];
    assert_eq!(order_of(&def, &changed), ["lang", "on", "main"]);
}

// ------------------------------------------------------------ whole targets

const WHOLE: &str = r#"
kind: experience
singleton: true
read:
  cloud:
    op: GET apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
update:
  replace:
    op: PATCH develop/v2/universes/{universeId}/configuration
    params: { universeId: $id }
    body: json
    whole: true
  other:
    op: PATCH apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
    body: json
    mask: updateMask
properties:
  a:
    type: string
    read: cloud:/displayName
    write: replace:/a
  b:
    type: string
    read: cloud:/description
    write: replace:/nested/b
  c:
    type: string
    read: cloud:/visibility
    write: other:/visibility
"#;

#[test]
fn every_property_of_a_whole_target_goes_with_the_others() {
    let definition = Definition::from_yaml_str(WHOLE).unwrap();
    assert!(definition.update[0].1.whole);
    assert!(!definition.update[1].1.whole);
    assert_eq!(written_together(&definition, "a"), ["b"]);
    assert_eq!(written_together(&definition, "b"), ["a"]);
    assert!(written_together(&definition, "c").is_empty());
}

#[test]
fn whole_is_refused_with_a_mask_and_outside_update() {
    let with_mask = WHOLE.replace(
        "    whole: true\n",
        "    whole: true\n    mask: updateMask\n",
    );
    let error = Definition::from_yaml_str(&with_mask)
        .unwrap_err()
        .to_string();
    assert!(error.contains("update.replace.whole"), "{error}");
    let on_create = format!(
        "{WHOLE}create:\n  op: POST apis/cloud/v2/universes/{{universeId}}/places\n  body: json\n  whole: true\n"
    );
    let error = Definition::from_yaml_str(&on_create)
        .unwrap_err()
        .to_string();
    assert!(error.contains("create.whole"), "{error}");
}

#[test]
fn unsetting_every_property_of_a_masked_field_sends_the_field_as_null() {
    let definition = Definition::from_yaml_str(LINKS).unwrap();
    let both = desired(&[
        ("twitchTitle", Value::Null),
        ("twitchUri", Value::Null),
        ("visibility", json!("v")),
    ]);
    let (calls, _) = plan_update(&definition, &both, &ctx()).unwrap();
    assert_eq!(
        json_body(&calls[0]),
        &json!({ "twitchSocialLink": null, "visibility": "v" })
    );
    assert_eq!(
        calls[0].params.get("updateMask"),
        Some(&json!("visibility,twitchSocialLink"))
    );
    let only = desired(&[("twitchTitle", Value::Null), ("twitchUri", Value::Null)]);
    let (calls, _) = plan_update(&definition, &only, &ctx()).unwrap();
    assert_eq!(json_body(&calls[0]), &json!({ "twitchSocialLink": null }));
    assert_eq!(
        calls[0].params.get("updateMask"),
        Some(&json!("twitchSocialLink"))
    );
}

#[test]
fn unsetting_one_of_two_properties_of_a_masked_field_sends_an_object() {
    let definition = Definition::from_yaml_str(LINKS).unwrap();
    let mixed = desired(&[("twitchTitle", Value::Null), ("twitchUri", json!("u"))]);
    let (calls, _) = plan_update(&definition, &mixed, &ctx()).unwrap();
    assert_eq!(
        json_body(&calls[0]),
        &json!({ "twitchSocialLink": { "title": null, "uri": "u" } })
    );
    assert_eq!(
        calls[0].params.get("updateMask"),
        Some(&json!("twitchSocialLink"))
    );
}

#[test]
fn a_target_without_a_mask_keeps_nested_nulls() {
    let text = "kind: thing\nsingleton: true\nread:\n  m: { op: GET x/ID }\nupdate:\n  main: { op: PATCH x/ID, params: { id: $id }, body: json }\nproperties:\n  a: { type: string, write: 'main:/f/a' }\n  b: { type: string, write: 'main:/f/b' }\n";
    let definition = Definition::from_yaml_str(text).unwrap();
    let both = desired(&[("a", Value::Null), ("b", Value::Null)]);
    let (calls, _) = plan_update(&definition, &both, &ctx()).unwrap();
    assert_eq!(
        json_body(&calls[0]),
        &json!({ "f": { "a": null, "b": null } })
    );
}
