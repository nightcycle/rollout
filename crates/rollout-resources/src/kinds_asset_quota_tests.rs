//! Tests for the asset upload quota report (`docs/14` section 12), loaded from its file, and for the context value
//! that removes a prefix (`strip-prefix`, "Context values" in `docs/13`) that it reads the owner's ID with.
//!
//! The report is a kind that is only observed, read on request, whose list is addressed by the user that owns the
//! experience. Nothing here has been run against Roblox.

use rollout_lenient::{Warning, Warnings};
use rollout_spec::Spec;
use serde_json::{Value, json};

use super::*;

fn quotas() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/asset-quota.yml")).unwrap()
}

fn spec() -> Spec {
    Spec::embedded().unwrap()
}

fn read(definition: &Definition, item: Value) -> (Vec<(String, Observed)>, Warnings) {
    let mut sources = Sources::new();
    sources.insert("item", item);
    let mut warnings = Warnings::new();
    let out = observe(definition, &sources, "assetQuotas.label", &mut warnings);
    (out, warnings)
}

fn get<'a>(out: &'a [(String, Observed)], name: &str) -> &'a Observed {
    &out.iter().find(|(n, _)| n == name).unwrap().1
}

/// A definition that reads the owner of the universe, with the `context:` block as given.
fn owner(context: &str) -> String {
    format!(
        r#"
kind: owned
section: owneds
parent: experience
label:
  from: item:/path
read:
  universe:
    op: GET apis/cloud/v2/universes/{{universeId}}
    params: {{ universeId: $experience.id }}
context:
{context}
list:
  op: GET apis/cloud/v2/users/{{user_id}}/asset-quotas
  params: {{ user_id: $context.user }}
  items: /assetQuotas
  id: /path
observed: {{ show: 5, on-request: true }}
properties:
  usage:
    type: string
    read: item:/usage
    read-only: true
"#
    )
}

/// The context value `user`, written as a mapping with these lines under it.
fn entry(lines: &str) -> String {
    format!("  user:\n{lines}")
}

fn stripping(prefix: &str) -> String {
    owner(&entry(&format!(
        "    read: universe:/user\n    strip-prefix: {prefix}\n"
    )))
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn resolved(definition: &Definition, universe: Value) -> (ContextValues, Warnings) {
    let mut sources = Sources::new();
    sources.insert("universe", universe);
    let mut warnings = Warnings::new();
    let values = resolve_context(definition, &sources, &mut warnings);
    (values, warnings)
}

// ------------------------------------------------------------------------------------------ the kind

#[test]
fn the_report_is_read_on_request_for_the_experience_and_writes_nothing() {
    let definition = quotas();
    assert_eq!(definition.kind, "assetQuota");
    assert_eq!(definition.section.as_deref(), Some("assetQuotas"));
    assert_eq!(definition.parent.as_deref(), Some("experience"));
    assert!(definition.observed.as_ref().unwrap().on_request);
    assert!(definition.create.is_none());
    assert!(definition.update.is_empty());
    assert!(matches!(definition.remove, RemoveDef::None));
    let list = definition.list.as_ref().unwrap();
    assert_eq!(list.op, "GET apis/cloud/v2/users/{user_id}/asset-quotas");
    assert_eq!(list.items, "/assetQuotas");
    assert_eq!(
        list.params,
        vec![
            ("user_id".to_owned(), ParamValue::Context("user".to_owned())),
            ("maxPageSize".to_owned(), ParamValue::Literal(json!(100))),
        ]
    );
    assert!(list.scope.is_none());
    let page = list.page.as_ref().unwrap();
    assert_eq!(page.param, "pageToken");
    assert_eq!(page.next, "/nextPageToken");
    assert_eq!(
        definition.context_strip,
        vec![("user".to_owned(), "users/".to_owned())]
    );
    assert!(
        definition
            .properties
            .iter()
            .all(|(_, p)| p.read_only && p.write.is_empty())
    );
    let names: Vec<&str> = definition
        .properties
        .iter()
        .map(|(n, _)| n.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "quotaType",
            "assetType",
            "usage",
            "capacity",
            "period",
            "usageResetTime"
        ]
    );
}

#[test]
fn the_enum_values_are_the_ones_the_spec_gives() {
    let spec: Value = serde_json::from_str(include_str!("../../../spec/openapi.json")).unwrap();
    let schemas = &spec["components"]["schemas"];
    let definition = quotas();
    for (property, schema) in [
        ("quotaType", "QuotaType"),
        ("assetType", "Roblox.OpenCloud.Cloud.V2.AssetType"),
        ("period", "Period"),
    ] {
        let PropertyKind::Enum { values } = &definition.property(property).unwrap().kind else {
            panic!("{property} is not an enum");
        };
        let wires: Vec<&str> = values.iter().map(|v| v.wire.as_str()).collect();
        let wanted: Vec<&str> = schemas[schema]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(wires, wanted, "{property}");
    }
}

#[test]
fn the_report_agrees_with_the_spec() {
    let found = validate(&quotas(), &spec());
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn an_item_is_read_property_by_property() {
    let (out, warnings) = read(
        &quotas(),
        json!({
            "path": "users/123/asset-quotas/q1",
            "quotaType": "RATE_LIMIT_UPLOAD",
            "assetType": "AUDIO",
            "usage": "3",
            "capacity": "100",
            "period": "MONTH",
            "usageResetTime": "2026-12-31T00:00:00Z",
        }),
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        get(&out, "quotaType"),
        &Observed::Known(json!("rateLimitUpload"))
    );
    assert_eq!(get(&out, "assetType"), &Observed::Known(json!("audio")));
    assert_eq!(get(&out, "usage"), &Observed::Known(json!("3")));
    assert_eq!(get(&out, "capacity"), &Observed::Known(json!("100")));
    assert_eq!(get(&out, "period"), &Observed::Known(json!("month")));
    assert_eq!(
        get(&out, "usageResetTime"),
        &Observed::Known(json!("2026-12-31T00:00:00Z"))
    );
}

#[test]
fn a_missing_or_mistyped_field_makes_that_property_unknown_with_a_warning() {
    let (out, warnings) = read(
        &quotas(),
        json!({
            "quotaType": 7,
            "assetType": "NOT_A_TYPE",
            "usage": {"a": 1},
            "capacity": "100",
        }),
    );
    for name in ["quotaType", "assetType", "usage", "period"] {
        assert!(matches!(get(&out, name), Observed::Unknown), "{name}");
    }
    assert_eq!(get(&out, "capacity"), &Observed::Known(json!("100")));
    assert!(!warnings.is_empty());
}

// ---------------------------------------------------------------------------------- strip-prefix: loading

#[test]
fn an_observed_kind_may_have_a_context_value() {
    // Its list is addressed by it. A context value that is a bare `source:/pointer` still loads.
    let text = owner("  user: universe:/user\n");
    let definition = Definition::from_yaml_str(&text).unwrap();
    assert!(definition.observed.is_some());
    assert_eq!(definition.context.len(), 1);
    assert!(definition.context_strip.is_empty());
    assert_eq!(definition.context_strip_of("user"), None);
}

#[test]
fn the_prefix_is_kept_with_the_value_it_belongs_to() {
    let definition = Definition::from_yaml_str(&stripping("users/")).unwrap();
    assert_eq!(definition.context_strip_of("user"), Some("users/"));
    assert_eq!(
        definition.context,
        vec![(
            "user".to_owned(),
            ReadRef {
                source: "universe".to_owned(),
                pointer: "/user".to_owned()
            }
        )]
    );
}

#[test]
fn a_bad_strip_prefix_entry_is_a_located_error() {
    // An empty prefix, a prefix that is not text, a read that is missing, a key nobody asked for, a bad read.
    assert_eq!(parse_err(&stripping("''")).0, "context.user.strip-prefix");
    // A prefix of only whitespace is as good as none: refused, as an empty one is.
    assert_eq!(parse_err(&stripping("' '")).0, "context.user.strip-prefix");
    assert_eq!(
        parse_err(&stripping("\"\t \"")).0,
        "context.user.strip-prefix"
    );
    assert_eq!(parse_err(&stripping("7")).0, "context.user.strip-prefix");
    assert_eq!(parse_err(&stripping("[a]")).0, "context.user.strip-prefix");
    assert_eq!(
        parse_err(&owner(&entry("    strip-prefix: users/\n"))).0,
        "context.user.read"
    );
    assert_eq!(
        parse_err(&owner(&entry(
            "    read: universe:/user\n    strip-prefix: users/\n    also: x\n"
        )))
        .0,
        "context.user.also"
    );
    assert_eq!(
        parse_err(&owner(&entry(
            "    read: nowhere\n    strip-prefix: users/\n"
        )))
        .0,
        "context.user.read"
    );
    // A mapping that is not one, and a value that is neither.
    assert_eq!(parse_err(&owner("  user: 5\n")).0, "context.user");
}

// ---------------------------------------------------------------------------------- strip-prefix: reading

#[test]
fn the_prefix_is_removed() {
    let definition = Definition::from_yaml_str(&stripping("users/")).unwrap();
    let (values, warnings) = resolved(&definition, json!({"user": "users/123"}));
    assert_eq!(values, vec![("user".to_owned(), Ok("123".to_owned()))]);
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn only_the_start_is_taken_off() {
    let definition = Definition::from_yaml_str(&stripping("users/")).unwrap();
    let (values, _) = resolved(&definition, json!({"user": "users/users/5"}));
    assert_eq!(values, vec![("user".to_owned(), Ok("users/5".to_owned()))]);
}

#[test]
fn a_value_without_the_prefix_cannot_be_read_and_the_reason_names_the_prefix() {
    let definition = Definition::from_yaml_str(&stripping("users/")).unwrap();
    for given in [
        json!("groups/9"),
        json!("123"),
        json!(123),
        json!("Users/1"),
    ] {
        let (values, warnings) = resolved(&definition, json!({ "user": given }));
        let Err(reason) = &values[0].1 else {
            panic!("{given} was read: {values:?}");
        };
        assert!(reason.contains("does not start with `users/`"), "{reason}");
        assert_eq!(warnings.len(), 1, "{given}");
    }
}

#[test]
fn nothing_after_the_prefix_is_not_a_value() {
    let definition = Definition::from_yaml_str(&stripping("users/")).unwrap();
    let (values, warnings) = resolved(&definition, json!({"user": "users/"}));
    let Err(reason) = &values[0].1 else {
        panic!("read: {values:?}");
    };
    assert!(reason.contains("nothing follows `users/`"), "{reason}");
    assert_eq!(warnings.len(), 1);
}

#[test]
fn a_missing_null_or_mistyped_value_is_as_without_a_prefix() {
    let definition = Definition::from_yaml_str(&stripping("users/")).unwrap();
    let (values, warnings) = resolved(&definition, json!({"group": "groups/9"}));
    assert_eq!(
        values,
        vec![(
            "user".to_owned(),
            Err("the field `/user` is not in the response".to_owned())
        )]
    );
    assert_eq!(
        warnings.iter().cloned().collect::<Vec<Warning>>(),
        vec![Warning {
            context: "context user".to_owned(),
            pointer: "/user".to_owned(),
            expected: "the field to be in the response".to_owned(),
            found: "no such field".to_owned(),
        }]
    );
    let (values, _) = resolved(&definition, json!({"user": null}));
    assert_eq!(
        values,
        vec![(
            "user".to_owned(),
            Err("the field `/user` is null".to_owned())
        )]
    );
    let (values, _) = resolved(&definition, json!({"user": {"a": 1}}));
    assert!(values[0].1.is_err());
}

#[test]
fn a_value_with_no_prefix_named_is_read_as_before() {
    let definition = Definition::from_yaml_str(&owner("  user: universe:/user\n")).unwrap();
    let (values, _) = resolved(&definition, json!({"user": "users/123"}));
    assert_eq!(
        values,
        vec![("user".to_owned(), Ok("users/123".to_owned()))]
    );
}

// ---------------------------------------------------------------------------------- strip-prefix: contract

#[test]
fn the_contract_accepts_a_prefix_on_text() {
    let definition = Definition::from_yaml_str(&stripping("users/")).unwrap();
    let found = validate(&definition, &spec());
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn the_contract_refuses_a_prefix_on_a_field_that_is_not_text() {
    // `privateServerPriceRobux` is a whole number in the universe's schema: it has no start to take off.
    let text = owner(&entry(
        "    read: universe:/privateServerPriceRobux\n    strip-prefix: users/\n",
    ));
    let found = validate(&Definition::from_yaml_str(&text).unwrap(), &spec());
    let at: Vec<(&str, &str)> = found
        .iter()
        .map(|p| (p.kind.as_str(), p.location.as_str()))
        .collect();
    assert_eq!(
        at,
        [("bad-context", "context.user.strip-prefix")],
        "{found:?}"
    );
    assert!(found[0].message.contains("taken off text"), "{found:?}");
}

// ---------------------------------------------------------------------- what Roblox sent live (2026-12-06)

#[test]
fn the_id_is_made_of_the_two_types_and_the_period_and_nothing_reads_path() {
    let definition = quotas();
    let list = definition.list.as_ref().unwrap();
    let parts: Vec<&IdPart> = list.id.parts().iter().collect();
    assert_eq!(
        parts,
        [
            &IdPart::Pointer("/assetType".to_owned()),
            &IdPart::Pointer("/quotaType".to_owned()),
            &IdPart::Pointer("/period".to_owned())
        ]
    );
    assert!(!list.pieces, "wire values have no `/`: not `id: pieces`");
    let reads_path = definition
        .properties
        .iter()
        .flat_map(|(_, p)| p.read.iter())
        .any(|r| r.pointer == "/path");
    assert!(!reads_path);
}

#[test]
fn an_item_as_roblox_sent_it_live_reads_with_usage_and_reset_time_not_set_and_no_warning() {
    let (out, warnings) = read(
        &quotas(),
        json!({
            "quotaType": "RATE_LIMIT_CREATOR_STORE_DISTRIBUTE",
            "assetType": "MESH_PART",
            "capacity": "10",
            "period": "MONTH",
        }),
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(get(&out, "usage"), &Observed::Absent);
    assert_eq!(get(&out, "usageResetTime"), &Observed::Absent);
    assert_eq!(get(&out, "capacity"), &Observed::Known(json!("10")));
    assert_eq!(get(&out, "assetType"), &Observed::Known(json!("meshPart")));
    // Only those two are left out: a missing `capacity` is still unknown, with a warning.
    let (out, warnings) = read(&quotas(), json!({"quotaType": "RATE_LIMIT_UPLOAD"}));
    assert!(matches!(get(&out, "capacity"), Observed::Unknown));
    assert!(!warnings.is_empty());
}
