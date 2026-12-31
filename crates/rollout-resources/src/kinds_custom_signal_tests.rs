//! Tests for the `customSignal` definition: a custom signal of a matchmaking scoring configuration.
//! Roblox returns the signals inside each configuration, as a map keyed by name, and names a signal
//! by its configuration and its name in every call. So the list is every configuration's map of
//! signals, each keeping its configuration's ID and its name, a signal's ID is the two joined, the label
//! is the project's own, and the configuration and the name are the properties a call names in its path.

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;
use crate::spec_sample::response;

const LIST: &str = "GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}";
const CREATE: &str = "POST apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}/signals";
const UPDATE: &str = "PATCH apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}/signals/{signalName}";
const REMOVE: &str = "DELETE apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}/signals/{signalName}";

fn signals() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/custom-signal.yml")).unwrap()
}

fn context<'a>(id: Option<&'a str>, properties: &'a ContextValues) -> ParamContext<'a> {
    ParamContext {
        id,
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: properties,
        fresh: &[],
    }
}

/// What a call on a signal names of it: the configuration it is in and its name, as parameters take
/// them (`$property.scoringConfiguration` and `$property.name`).
fn item(definition: &Definition, configuration: &str, name: &str) -> ContextValues {
    vec![
        property_value(definition, "scoringConfiguration", &json!(configuration)),
        property_value(definition, "name", &json!(name)),
    ]
}

/// What the list reader makes of one signal of the response, with what it keeps: its
/// configuration's ID and its name, the key of its member. Every field of the schema, as the spec
/// describes it.
fn sampled(spec: &Spec) -> Value {
    let body = response(spec, LIST, "skill");
    let group = &body["scoringConfigurations"][0];
    let mut item = group["customSignals"]["skill"].clone();
    item["scoringConfiguration"] = group["id"].clone();
    item["signalName"] = json!("skill");
    item
}

fn sources(item: Value) -> Sources {
    let mut sources = Sources::new();
    sources.insert("item", item);
    sources
}

fn names(definition: &Definition) -> Vec<&str> {
    definition
        .properties
        .iter()
        .map(|(n, _)| n.as_str())
        .collect()
}

// ------------------------------------------------------------------ the definition

#[test]
fn the_definition_matches_the_pinned_spec_including_required_fields() {
    assert_eq!(validate(&signals(), &Spec::embedded().unwrap()), []);
}

#[test]
fn it_is_the_built_in_kind_of_that_name() {
    assert_eq!(
        builtin_definition("customSignal").unwrap().unwrap(),
        signals()
    );
}

#[test]
fn the_shape_is_a_kind_with_labels_of_its_own_that_belongs_to_a_scoring_configuration() {
    let definition = signals();
    assert_eq!(definition.kind, "customSignal");
    assert_eq!(definition.section.as_deref(), Some("customSignals"));
    assert_eq!(definition.parent.as_deref(), Some("scoringConfiguration"));
    assert!(!definition.singleton);
    // A signal is the signal of its configuration, and a name is not unique across configurations
    // (the document does not say so), so the label is not the name: the project chooses it.
    assert!(!definition.id_is_label());
    assert_eq!(definition.id, None);
    assert_eq!(definition.example_label, None);
    // Roblox lists the signals of a configuration in no order of their own.
    assert!(definition.order.is_none());
    assert!(definition.context.is_empty());
    // `rollout import` suggests the signal's name, which the list keeps as a field of each signal.
    let label = definition.label.as_ref().unwrap();
    assert!(label.fixed.is_empty());
    assert_eq!(
        label.from,
        Some(ReadRef {
            source: "item".to_owned(),
            pointer: "/signalName".to_owned(),
        })
    );
}

#[test]
fn it_is_listed_from_every_configurations_map_of_signals() {
    let definition = signals();
    let list = definition.list.as_ref().unwrap();
    assert_eq!(list.op, LIST);
    assert!(!list.anonymous);
    assert_eq!(list.groups.as_deref(), Some("/scoringConfigurations"));
    assert_eq!(list.items, "/customSignals");
    // Each signal keeps its configuration's ID and its name, the key of its member.
    assert_eq!(
        list.keep,
        [
            ("scoringConfiguration".to_owned(), "/id".to_owned()),
            ("signalName".to_owned(), "$key".to_owned()),
        ]
    );
    assert!(list.over_members());
    // Its ID is the two joined: two configurations may hold a signal of one name.
    assert_eq!(list.id, "[/scoringConfiguration, $key]");
    assert_eq!(
        list.id.parts(),
        [
            IdPart::Pointer("/scoringConfiguration".to_owned()),
            IdPart::Key
        ]
    );
    assert!(list.page.is_none());
    assert!(list.filters.is_empty() && list.except.is_empty());
    assert_eq!(
        list.params,
        [("universeId".to_owned(), ParamValue::ExperienceId)]
    );
    // No operation reads one signal: every property is read from the list.
    assert!(definition.read.is_empty());
    assert!(reads_item(&definition, None));
    assert!(sources_needed(&definition, None).is_empty());
    assert!(!listing_uses_context(&definition));
}

#[test]
fn the_calls_name_the_configuration_in_the_path_and_the_signal_by_its_name() {
    let definition = signals();
    let parent = ParamValue::Property("scoringConfiguration".to_owned());
    let named = ParamValue::Property("name".to_owned());
    let create = definition.create.as_ref().unwrap();
    assert_eq!(create.op, CREATE);
    assert_eq!(create.body, BodyKind::Json);
    // The answer is the whole configuration, which does not say which signal is the new one: the new
    // signal's ID is made of the project's configuration and name, the two pieces of the list's `id`.
    assert_eq!(create.id, None);
    assert_eq!(create.id_from, ["scoringConfiguration", "name"]);
    assert!(!create.costs_robux && !create.spends_money && !create.whole);
    assert_eq!(
        create.params,
        [("scoringConfigurationId".to_owned(), parent.clone())]
    );
    // The name is a property the create writes, and no fixed field.
    assert!(create.fixed.is_empty());
    assert_eq!(definition.update.len(), 1);
    let (name, update) = &definition.update[0];
    assert_eq!(name, "main");
    assert_eq!(update.op, UPDATE);
    assert_eq!(update.body, BodyKind::Json);
    // What an update does to a field it leaves out is not said, so it sends every one it has.
    assert!(update.whole);
    assert_eq!(update.mask, None);
    assert_eq!(
        update.params,
        [
            ("scoringConfigurationId".to_owned(), parent.clone()),
            ("signalName".to_owned(), named.clone()),
        ]
    );
    // Seen live on 2026-12-02: an update with no `scoringConfigurationId` in its body is refused
    // (`Value cannot be null`), and the same body with it is taken. It is the configuration the
    // signal is in, which the item has and a signal cannot change: the item's value, in the body as
    // in the path. So is the signal's name.
    assert_eq!(update.fixed.len(), 2);
    assert_eq!(update.fixed[0].0, "/scoringConfigurationId");
    assert_eq!(update.fixed[0].1.value, parent);
    assert!(!update.fixed[0].1.integer);
    assert_eq!(update.fixed[1].0, "/signalConfiguration/name");
    assert_eq!(update.fixed[1].1.value, named);
    let RemoveDef::Call(remove) = &definition.remove else {
        panic!("expected a removal call, got {:?}", definition.remove);
    };
    assert_eq!(remove.op, REMOVE);
    assert_eq!(remove.body, BodyKind::None);
    assert_eq!(
        remove.params,
        [
            ("scoringConfigurationId".to_owned(), parent),
            ("signalName".to_owned(), named),
        ]
    );
    // A 404 says the signal is gone, as it does for every kind that does not say otherwise.
    assert_eq!(remove.not_found_is_not_gone, None);
    assert_eq!(
        remove.caution.as_deref(),
        Some("Roblox's document does not say whether a deleted custom signal can be recovered.")
    );
}

#[test]
fn the_operations_accept_the_credentials_and_scopes_the_spec_advertises() {
    let spec = Spec::embedded().unwrap();
    for (id, scope) in [
        (LIST, "universe.matchmaking-configuration:read"),
        (CREATE, "universe.matchmaking-configuration:write"),
        (UPDATE, "universe.matchmaking-configuration:write"),
        (REMOVE, "universe.matchmaking-configuration:write"),
    ] {
        let operation = spec.operation(id).unwrap();
        let key = operation
            .transports
            .iter()
            .find(|t| t.auth.api_key)
            .unwrap_or_else(|| panic!("{id} takes no API key"));
        assert_eq!(key.scopes, [scope], "{id}");
        // The cookie is accepted too, and none of them is public.
        assert!(operation.transports.iter().any(|t| t.auth.cookie), "{id}");
        assert!(
            !operation.transports.iter().any(|t| t.auth.is_public()),
            "{id}"
        );
    }
}

// ------------------------------------------------------------------ the properties

#[test]
fn the_properties_are_the_configuration_the_name_the_type_the_weight_and_the_configuration_of_the_type()
 {
    let definition = signals();
    assert_eq!(
        names(&definition),
        [
            "scoringConfiguration",
            "name",
            "type",
            "weight",
            "description",
            "playerCategorical.playerAttribute",
            "playerCategorical.curve",
            "serverCategorical.serverAttribute",
            "serverCategorical.playerAttribute",
            "serverCategorical.comparison",
            "serverCategorical.constant",
            "serverNumerical.serverAttribute",
            "serverNumerical.playerAttribute",
            "serverNumerical.comparison",
            "serverNumerical.maxRelevantDifference",
            "serverNumerical.constant",
            "playerNumerical.playerAttribute",
            "playerNumerical.aggregation",
            "playerNumerical.comparison",
            "playerNumerical.maxRelevantDifference",
            "playerNumerical.constant",
        ]
    );
    // Seen live on 2026-12-02, on a player-numerical signal: its configuration, its type and the
    // five fields of that type's configuration were made and read back as they were written.
    // Nothing else of a signal has been written: its description and the other types' fields.
    const VERIFIED: [&str; 9] = [
        "scoringConfiguration",
        "name",
        "type",
        "playerNumerical.playerAttribute",
        "playerNumerical.aggregation",
        "playerNumerical.comparison",
        "playerNumerical.maxRelevantDifference",
        "playerNumerical.constant",
        "description",
    ];
    for (name, property) in &definition.properties {
        let expected = if VERIFIED.contains(&name.as_str()) {
            Verified::Verified
        } else {
            Verified::Documented
        };
        assert_eq!(property.verified, expected, "{name}");
        // Roblox lists the fields of the types a signal does not use as null, which is not set, and
        // nothing is known to be left out of a response while unset.
        assert!(!property.omitted_when_unset, "{name}");
        assert_eq!(property.omitted_at, None, "{name}");
        assert!(!property.undocumented, "{name}");
        // The weight alone is reported and never written: Roblox ignores it in a signal's calls.
        assert_eq!(property.read_only, name == "weight", "{name}");
        // The name alone is replaced when it changes: Roblox has no call that renames a signal.
        assert_eq!(property.recreate, name == "name", "{name}");
        assert_eq!(property.default, None, "{name}");
        assert!(
            property.caution.is_none() && property.money == Money::No,
            "{name}"
        );
        assert_eq!(property.read.len(), 1, "{name}");
        assert_eq!(property.read[0].source, "item", "{name}");
    }
}

/// `(property, read pointer, pointer written, type)`: every property but the three that are not a
/// field of a type's configuration, which are checked beside it.
const LEAVES: [(&str, &str, &str, &str); 16] = [
    (
        "playerCategorical.playerAttribute",
        "/playerCategoricalSignalConfiguration/playerAttribute/id",
        "/signalConfiguration/playerCategoricalSignalConfiguration/playerAttribute/id",
        "string",
    ),
    (
        "playerCategorical.curve",
        "/playerCategoricalSignalConfiguration/curveType",
        "/signalConfiguration/playerCategoricalSignalConfiguration/curveType",
        "enum",
    ),
    (
        "serverCategorical.serverAttribute",
        "/serverCategoricalSignalConfiguration/serverAttribute/id",
        "/signalConfiguration/serverCategoricalSignalConfiguration/serverAttribute/id",
        "string",
    ),
    (
        "serverCategorical.playerAttribute",
        "/serverCategoricalSignalConfiguration/playerAttribute/id",
        "/signalConfiguration/serverCategoricalSignalConfiguration/playerAttribute/id",
        "string",
    ),
    (
        "serverCategorical.comparison",
        "/serverCategoricalSignalConfiguration/comparisonType",
        "/signalConfiguration/serverCategoricalSignalConfiguration/comparisonType",
        "enum",
    ),
    (
        "serverCategorical.constant",
        "/serverCategoricalSignalConfiguration/constantValue",
        "/signalConfiguration/serverCategoricalSignalConfiguration/constantValue",
        "string",
    ),
    (
        "serverNumerical.serverAttribute",
        "/serverNumericalSignalConfiguration/serverAttribute/id",
        "/signalConfiguration/serverNumericalSignalConfiguration/serverAttribute/id",
        "string",
    ),
    (
        "serverNumerical.playerAttribute",
        "/serverNumericalSignalConfiguration/playerAttribute/id",
        "/signalConfiguration/serverNumericalSignalConfiguration/playerAttribute/id",
        "string",
    ),
    (
        "serverNumerical.comparison",
        "/serverNumericalSignalConfiguration/comparisonType",
        "/signalConfiguration/serverNumericalSignalConfiguration/comparisonType",
        "enum",
    ),
    (
        "serverNumerical.maxRelevantDifference",
        "/serverNumericalSignalConfiguration/maxRelevantDifference",
        "/signalConfiguration/serverNumericalSignalConfiguration/maxRelevantDifference",
        "number",
    ),
    (
        "serverNumerical.constant",
        "/serverNumericalSignalConfiguration/constantValue",
        "/signalConfiguration/serverNumericalSignalConfiguration/constantValue",
        "number",
    ),
    (
        "playerNumerical.playerAttribute",
        "/playerNumericalSignalConfiguration/playerAttribute/id",
        "/signalConfiguration/playerNumericalSignalConfiguration/playerAttribute/id",
        "string",
    ),
    (
        "playerNumerical.aggregation",
        "/playerNumericalSignalConfiguration/aggregation/aggregationFunction",
        "/signalConfiguration/playerNumericalSignalConfiguration/aggregation/aggregationFunction",
        "enum",
    ),
    (
        "playerNumerical.comparison",
        "/playerNumericalSignalConfiguration/comparisonType",
        "/signalConfiguration/playerNumericalSignalConfiguration/comparisonType",
        "enum",
    ),
    (
        "playerNumerical.maxRelevantDifference",
        "/playerNumericalSignalConfiguration/maxRelevantDifference",
        "/signalConfiguration/playerNumericalSignalConfiguration/maxRelevantDifference",
        "number",
    ),
    (
        "playerNumerical.constant",
        "/playerNumericalSignalConfiguration/constantValue",
        "/signalConfiguration/playerNumericalSignalConfiguration/constantValue",
        "number",
    ),
];

fn write_to(target: &str, pointer: &str) -> WriteRef {
    WriteRef {
        target: target.to_owned(),
        pointer: pointer.to_owned(),
    }
}

#[test]
fn each_property_reads_one_field_of_the_signal_and_writes_it_to_the_create_and_the_update() {
    let definition = signals();
    for (name, read, write, kind) in LEAVES {
        let property = definition.property(name).unwrap();
        assert_eq!(
            property.read,
            [ReadRef {
                source: "item".to_owned(),
                pointer: read.to_owned()
            }],
            "{name}"
        );
        assert_eq!(
            property.write,
            [write_to("create", write), write_to("main", write)],
            "{name}"
        );
        let found = match &property.kind {
            PropertyKind::String => "string",
            PropertyKind::Number => "number",
            PropertyKind::Enum { .. } => "enum",
            other => panic!("{name}: {other:?}"),
        };
        assert_eq!(found, kind, "{name}");
        assert!(property.doubt.is_none(), "{name}");
    }
    for (name, read, kind) in [
        ("type", "/customSignalType", "enum"),
        ("description", "/description", "string"),
    ] {
        let property = definition.property(name).unwrap();
        assert_eq!(property.read[0].pointer, read, "{name}");
        let pointer = format!("/signalConfiguration{read}");
        assert_eq!(
            property.write,
            [write_to("create", &pointer), write_to("main", &pointer)],
            "{name}"
        );
        let found = match &property.kind {
            PropertyKind::String => "string",
            PropertyKind::Number => "number",
            PropertyKind::Enum { .. } => "enum",
            other => panic!("{name}: {other:?}"),
        };
        assert_eq!(found, kind, "{name}");
    }
}

#[test]
fn the_weight_is_reported_and_no_call_of_the_signal_writes_it() {
    // Seen live on 2026-12-02: a signal made with weight 1 was listed at 0.0, and an accepted update
    // with weight 1 left it at 0.0. The scoring configuration's update sets it, as
    // `customSignalWeights`, so the signal reports the weight and the project sets it there.
    let definition = signals();
    let weight = definition.property("weight").unwrap();
    assert_eq!(weight.kind, PropertyKind::Number);
    assert_eq!(
        weight.read,
        [ReadRef {
            source: "item".to_owned(),
            pointer: "/weight".to_owned()
        }]
    );
    assert!(weight.read_only);
    assert!(weight.write.is_empty() && weight.write_when.is_empty());
    assert!(weight.flag_writes.is_empty() && weight.unset.is_none());
    assert!(!weight.is_written() && weight.write_targets().is_empty());
    assert_eq!(weight.default, None);
    // With nothing to write there is nothing in doubt about a write.
    assert!(weight.doubt.is_none() && weight.caution.is_none());
    assert_eq!(weight.money, Money::No);
    // It says where the value is set, which a project that sets it is told.
    let note = weight.read_only_note.as_deref().unwrap();
    assert!(note.contains("scoring configuration"), "{note}");
    assert!(note.contains("customSignalWeights"), "{note}");
    // Nothing else is written together with it, and no call carries a field for it.
    for (name, _) in &definition.properties {
        assert!(
            !written_together(&definition, name).contains(&"weight".to_owned()),
            "{name}"
        );
    }
    let create = definition.create.as_ref().unwrap();
    assert!(
        create
            .fixed
            .iter()
            .all(|(pointer, _)| !pointer.contains("weight"))
    );
    let (_, update) = &definition.update[0];
    assert!(
        update
            .fixed
            .iter()
            .all(|(pointer, _)| !pointer.contains("weight"))
    );
    for (name, property) in &definition.properties {
        for reference in &property.write {
            assert!(!reference.pointer.contains("weight"), "{name}");
        }
    }
}

#[test]
fn the_configuration_is_set_when_the_signal_is_made_and_is_in_the_path_of_every_call() {
    let definition = signals();
    let property = definition.property("scoringConfiguration").unwrap();
    assert_eq!(property.kind, PropertyKind::String);
    assert_eq!(
        property.read,
        [ReadRef {
            source: "item".to_owned(),
            pointer: "/scoringConfiguration".to_owned(),
        }]
    );
    // Written to the body of the create, and named in its path; an update cannot move a signal.
    assert_eq!(
        property.write,
        [write_to("create", "/scoringConfigurationId")]
    );
    assert!(property.in_create_params);
    assert!(!property.recreate);
    // The create names the configuration in its path and makes the new ID of it and the name; every
    // call on an existing signal names the two of the item the binding names.
    assert_eq!(
        create_property_params(&definition),
        ["scoringConfiguration", "name"]
    );
    assert_eq!(
        item_property_params(&definition, "main"),
        ["scoringConfiguration", "name"]
    );
    assert_eq!(
        item_property_params(&definition, "remove"),
        ["scoringConfiguration", "name"]
    );
    // So no change to it is an update: it can only be set when the signal is made.
    let changed = vec![("scoringConfiguration".to_owned(), json!("cfg-2"))];
    let (targets, left) = update_targets(&definition, &changed).unwrap();
    assert!(targets.is_empty());
    assert_eq!(left, ["scoringConfiguration"]);
}

#[test]
fn the_enums_hold_every_value_the_spec_lists_and_in_its_spelling() {
    let spec = Spec::embedded().unwrap();
    let definition = signals();
    // The spec's own list of each, read from its schemas.
    let document = spec.document();
    let schemas = &document["components"]["schemas"];
    let values = |schema: &str| -> Vec<String> {
        schemas[schema]["enum"]
            .as_array()
            .unwrap_or_else(|| panic!("{schema} has no enum"))
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect()
    };
    for (name, schema) in [
        ("type", "CustomSignalType"),
        ("playerCategorical.curve", "MatchmakingSignalCurveType"),
        (
            "serverCategorical.comparison",
            "MatchmakingCategoricalAttributeComparisonType",
        ),
        (
            "serverNumerical.comparison",
            "MatchmakingNumericalAttributeComparisonType",
        ),
        (
            "playerNumerical.comparison",
            "MatchmakingNumericalAttributeComparisonType",
        ),
        (
            "playerNumerical.aggregation",
            "AttributeAggregationFunction",
        ),
    ] {
        let PropertyKind::Enum { values: found } = &definition.property(name).unwrap().kind else {
            panic!("{name} must be an enum");
        };
        let wires: Vec<&str> = found.iter().map(|v| v.wire.as_str()).collect();
        let wanted = values(schema);
        assert_eq!(wires, wanted, "{name}");
        // The names are the spelling of the wire, as the other matchmaking kinds have them.
        assert!(
            found.iter().all(|v| v.name == v.wire && !v.read_only),
            "{name}"
        );
    }
}

#[test]
fn each_write_says_what_the_document_leaves_unclear() {
    let definition = signals();
    let doubt = |name: &str| definition.property(name).unwrap().doubt.clone();
    // Seen live on 2026-12-02: the update needs the configuration's ID in its body (refused without
    // it, taken with it), and the create takes it there. Nothing is left in doubt about it.
    assert_eq!(doubt("scoringConfiguration"), None);
    // The weight has no write, so there is no write to doubt: Roblox ignores it in the signal's own
    // calls (seen live), and the scoring configuration's update is what sets it.
    assert_eq!(doubt("weight"), None);
    // The type is the one question left: the live run made and updated a signal of one type only.
    let kind = doubt("type").unwrap();
    for said in [
        "no description",
        "lists no error",
        "Invalid",
        "a field it leaves out",
        "a type can be changed",
        "another type",
        "seen live on 2026-12-02",
        "a weight the scoring configuration set",
    ] {
        assert!(kind.contains(said), "{said}: {kind}");
    }
    // No other property of the kind has one.
    let others = definition
        .properties
        .iter()
        .filter(|(name, p)| p.doubt.is_some() && name.as_str() != "type")
        .count();
    assert_eq!(others, 0);
}

// ------------------------------------------------------------------ reading

#[test]
fn a_signal_read_from_a_response_built_from_the_schema_has_every_property() {
    let spec = Spec::embedded().unwrap();
    let definition = signals();
    let mut warnings = Warnings::new();
    let observed = observe(
        &definition,
        &sources(sampled(&spec)),
        "customSignals.skill",
        &mut warnings,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(observed.len(), 21);
    let value = |name: &str| {
        observed
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, o)| o.clone())
            .unwrap_or_else(|| panic!("no property {name}"))
    };
    assert_eq!(
        value("scoringConfiguration"),
        Observed::Known(json!("sample"))
    );
    // The name is the key of the signal's member, which the list keeps: the member's own `name` field
    // (`sample` in the response built from the schema) is not what is read.
    assert_eq!(value("name"), Observed::Known(json!("skill")));
    assert_eq!(value("type"), Observed::Known(json!("Invalid")));
    assert_eq!(value("weight"), Observed::Known(json!(2.5)));
    assert_eq!(value("description"), Observed::Known(json!("sample")));
    assert_eq!(
        value("serverNumerical.maxRelevantDifference"),
        Observed::Known(json!(2.5))
    );
    assert_eq!(
        value("playerNumerical.aggregation"),
        Observed::Known(json!("Invalid"))
    );
    // Every one is read: the schema has a field for each.
    for (name, o) in &observed {
        assert!(matches!(o, Observed::Known(_)), "{name}: {o:?}");
    }
}

#[test]
fn a_signal_of_one_type_has_the_others_configurations_null() {
    let spec = Spec::embedded().unwrap();
    let definition = signals();
    let mut item = sampled(&spec);
    item["customSignalType"] = json!("ServerNumerical");
    item["weight"] = json!(8);
    item["description"] = Value::Null;
    item["serverNumericalSignalConfiguration"] = json!({
        "serverAttribute": {"id": "attr-s"},
        "playerAttribute": {"id": "attr-p"},
        "comparisonType": "AbsoluteDifferentToPlayer",
        "maxRelevantDifference": 10.0,
        "constantValue": null
    });
    for other in [
        "playerCategoricalSignalConfiguration",
        "serverCategoricalSignalConfiguration",
        "playerNumericalSignalConfiguration",
    ] {
        item[other] = Value::Null;
    }
    let mut warnings = Warnings::new();
    let observed = observe(
        &definition,
        &sources(item),
        "customSignals.skill",
        &mut warnings,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let known: Vec<(&str, &Value)> = observed
        .iter()
        .filter_map(|(name, o)| match o {
            Observed::Known(value) => Some((name.as_str(), value)),
            _ => None,
        })
        .collect();
    assert_eq!(
        known,
        [
            ("scoringConfiguration", &json!("sample")),
            ("name", &json!("skill")),
            ("type", &json!("ServerNumerical")),
            ("weight", &json!(8)),
            ("serverNumerical.serverAttribute", &json!("attr-s")),
            ("serverNumerical.playerAttribute", &json!("attr-p")),
            (
                "serverNumerical.comparison",
                &json!("AbsoluteDifferentToPlayer")
            ),
            ("serverNumerical.maxRelevantDifference", &json!(10)),
        ]
    );
    // What is null is not set; nothing is unknown.
    assert!(
        observed
            .iter()
            .all(|(_, o)| matches!(o, Observed::Known(_) | Observed::Absent))
    );
}

#[test]
fn a_field_the_response_leaves_out_is_unknown_and_not_unset() {
    // Nothing here is known to be left out while unset, so a response without a field is a field
    // that was renamed as far as rollout can tell.
    let spec = Spec::embedded().unwrap();
    let definition = signals();
    let mut item = sampled(&spec);
    item.as_object_mut().unwrap().remove("description");
    item.as_object_mut()
        .unwrap()
        .remove("playerCategoricalSignalConfiguration");
    let mut warnings = Warnings::new();
    let observed = observe(
        &definition,
        &sources(item),
        "customSignals.skill",
        &mut warnings,
    );
    let unknown: Vec<&str> = observed
        .iter()
        .filter(|(_, o)| *o == Observed::Unknown)
        .map(|(n, _)| n.as_str())
        .collect();
    assert_eq!(
        unknown,
        [
            "description",
            "playerCategorical.playerAttribute",
            "playerCategorical.curve"
        ]
    );
    assert_eq!(warnings.len(), 3);
}

// ------------------------------------------------------------------ the calls

/// What the project sets for a signal: its weight is not among them, since a project sets it under the
/// scoring configuration.
fn skill() -> Vec<(String, Value)> {
    vec![
        ("scoringConfiguration".to_owned(), json!("cfg-1")),
        ("name".to_owned(), json!("skill")),
        ("type".to_owned(), json!("ServerNumerical")),
        ("description".to_owned(), json!("How far apart")),
        (
            "serverNumerical.serverAttribute".to_owned(),
            json!("attr-s"),
        ),
        (
            "serverNumerical.playerAttribute".to_owned(),
            json!("attr-p"),
        ),
        (
            "serverNumerical.comparison".to_owned(),
            json!("AbsoluteDifferentToPlayer"),
        ),
        (
            "serverNumerical.maxRelevantDifference".to_owned(),
            json!(10),
        ),
    ]
}

#[test]
fn create_sends_the_signal_to_its_configuration_with_the_exact_body() {
    let definition = signals();
    let parent = item(&definition, "cfg-1", "skill");
    let (call, left) = plan_create(&definition, &skill(), &context(None, &parent)).unwrap();
    assert_eq!(call.target, "create");
    assert_eq!(call.op, CREATE);
    assert_eq!(call.params.len(), 1);
    assert_eq!(
        call.params.get("scoringConfigurationId"),
        Some(&json!("cfg-1"))
    );
    assert_eq!(
        call.body,
        WriteBody::Json(json!({
            "scoringConfigurationId": "cfg-1",
            "signalConfiguration": {
                "name": "skill",
                "customSignalType": "ServerNumerical",
                "description": "How far apart",
                "serverNumericalSignalConfiguration": {
                    "serverAttribute": {"id": "attr-s"},
                    "playerAttribute": {"id": "attr-p"},
                    "comparisonType": "AbsoluteDifferentToPlayer",
                    "maxRelevantDifference": 10
                }
            }
        }))
    );
    assert!(left.is_empty(), "{left:?}");
    // No weight: Roblox ignores it in a create, and a project sets it under the configuration.
    assert_eq!(call.properties.len(), 8);
    assert_eq!(call.properties[0], "scoringConfiguration");
    assert_eq!(call.properties[1], "name");
    // Its ID is made of the configuration's and the name: the call names no ID pointer, says the ID
    // the new signal has, and spends nothing.
    assert_eq!(call.new_id.as_deref(), Some("cfg-1/skill"));
    assert!(call.id_pointer.is_none() && call.identity_pointer.is_none());
    assert!(!call.costs_robux && !call.spends_money);
    assert_eq!(missing_required(&call, &Spec::embedded().unwrap()), []);
}

#[test]
fn a_create_sends_only_what_the_project_sets() {
    let definition = signals();
    let parent = item(&definition, "cfg-1", "rank");
    let desired = vec![
        ("scoringConfiguration".to_owned(), json!("cfg-1")),
        ("name".to_owned(), json!("rank")),
        ("description".to_owned(), json!("Rank")),
    ];
    let (call, _) = plan_create(&definition, &desired, &context(None, &parent)).unwrap();
    assert_eq!(call.new_id.as_deref(), Some("cfg-1/rank"));
    assert_eq!(
        call.body,
        WriteBody::Json(json!({
            "scoringConfigurationId": "cfg-1",
            "signalConfiguration": {"name": "rank", "description": "Rank"}
        }))
    );
}

#[test]
fn an_update_carries_the_whole_signal_to_the_signal_by_name() {
    let definition = signals();
    let parent = item(&definition, "cfg-1", "skill");
    // What a plan sends for a description that changes: the description, and every other value of the
    // signal, the project's or Roblox's. The configuration and the name are the item's, in the path and
    // the body, and no call of the update writes them.
    let mut values: Vec<(String, Value)> = skill()
        .into_iter()
        .filter(|(name, _)| name != "scoringConfiguration" && name != "name")
        .collect();
    for (name, value) in &mut values {
        if name == "description" {
            *value = json!("How near");
        }
    }
    // Every property written to the update but the one that changes: the weight is not written.
    let companions = written_together(&definition, "description");
    assert_eq!(companions.len(), 17);
    assert!(!companions.contains(&"scoringConfiguration".to_owned()));
    assert!(!companions.contains(&"name".to_owned()));
    assert!(!companions.contains(&"weight".to_owned()));
    let (calls, left) =
        plan_update(&definition, &values, &context(Some("cfg-1/skill"), &parent)).unwrap();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "main");
    assert_eq!(call.op, UPDATE);
    assert_eq!(call.params.len(), 2);
    assert_eq!(
        call.params.get("scoringConfigurationId"),
        Some(&json!("cfg-1"))
    );
    assert_eq!(call.params.get("signalName"), Some(&json!("skill")));
    // The configuration the signal is in is in the body as well as in the path: Roblox refuses an
    // update without it (seen live on 2026-12-02). The weight is in neither: the update ignores it.
    assert_eq!(
        call.body,
        WriteBody::Json(json!({
            "scoringConfigurationId": "cfg-1",
            "signalConfiguration": {
                "name": "skill",
                "customSignalType": "ServerNumerical",
                "description": "How near",
                "serverNumericalSignalConfiguration": {
                    "serverAttribute": {"id": "attr-s"},
                    "playerAttribute": {"id": "attr-p"},
                    "comparisonType": "AbsoluteDifferentToPlayer",
                    "maxRelevantDifference": 10
                }
            }
        }))
    );
    assert_eq!(missing_required(call, &Spec::embedded().unwrap()), []);
    let WriteBody::Json(body) = &call.body else {
        panic!("a JSON body");
    };
    assert_eq!(body["scoringConfigurationId"], json!("cfg-1"));
    assert!(body["signalConfiguration"].get("weight").is_none());
    // The properties the call writes are the six above: the ID is a field of the body and no property.
    assert_eq!(call.properties.len(), 6);
    assert!(!call.properties.contains(&"scoringConfiguration".to_owned()));
}

#[test]
fn the_configuration_in_the_body_of_an_update_is_the_items_and_never_the_projects() {
    // A signal cannot move: a project that names another configuration for a signal that exists is
    // refused by the plan, and even a value that reached the call would not be the one sent. The
    // call is made with what the item has, which is what the context holds.
    let definition = signals();
    let items = item(&definition, "cfg-1", "skill");
    let values = vec![
        ("scoringConfiguration".to_owned(), json!("cfg-2")),
        ("description".to_owned(), json!("Moved")),
    ];
    let (calls, left) =
        plan_update(&definition, &values, &context(Some("cfg-1/skill"), &items)).unwrap();
    assert_eq!(left, ["scoringConfiguration"]);
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].params.get("scoringConfigurationId"),
        Some(&json!("cfg-1"))
    );
    let WriteBody::Json(body) = &calls[0].body else {
        panic!("a JSON body");
    };
    assert_eq!(body["scoringConfigurationId"], json!("cfg-1"));
}

#[test]
fn remove_deletes_the_signal_from_the_configuration_it_is_in_with_no_body() {
    let definition = signals();
    let parent = item(&definition, "cfg-1", "skill");
    let call = plan_remove(&definition, &context(Some("cfg-1/skill"), &parent))
        .unwrap()
        .unwrap();
    assert_eq!(call.target, "remove");
    assert_eq!(call.op, REMOVE);
    assert_eq!(call.params.len(), 2);
    assert_eq!(
        call.params.get("scoringConfigurationId"),
        Some(&json!("cfg-1"))
    );
    assert_eq!(call.params.get("signalName"), Some(&json!("skill")));
    assert_eq!(call.body, WriteBody::None);
    assert!(call.properties.is_empty());
    assert_eq!(missing_required(&call, &Spec::embedded().unwrap()), []);
}

#[test]
fn a_call_without_the_configuration_cannot_be_built() {
    let definition = signals();
    let none = ContextValues::new();
    let error = plan_remove(&definition, &context(Some("cfg-1/skill"), &none)).unwrap_err();
    assert!(
        error.contains("`$property.scoringConfiguration`"),
        "{error}"
    );
    let error = plan_update(
        &definition,
        &[("description".to_owned(), json!("x"))],
        &context(Some("cfg-1/skill"), &none),
    )
    .unwrap_err();
    assert!(
        error.contains("`$property.scoringConfiguration`"),
        "{error}"
    );
}

// The scoring configuration is the group a signal sits in, and every call of the signal names it in its path.
#[test]
fn the_group_a_signal_sits_in_is_its_scoring_configuration() {
    let places = group_places(&signals());
    assert_eq!(places.len(), 1, "{places:?}");
    assert_eq!(places[0].property, "scoringConfiguration");
    assert_eq!(places[0].member, "scoringConfiguration");
    assert_eq!(places[0].index, 0);
    // The group's value is the ID's first piece, when the ID has the two the kind's has.
    assert_eq!(places[0].value_in("cfg-1/skill").as_deref(), Some("cfg-1"));
    assert_eq!(places[0].value_in("cfg-1/skill/extra"), None);
    assert_eq!(places[0].value_in("cfg-1"), None);
}

// A kind whose list is not in groups has no group a call names, and neither has one that is scoped by a table.
#[test]
fn a_kind_that_is_not_in_groups_has_no_group_place() {
    let entries =
        Definition::from_yaml_str(include_str!("../../../resources/localization-entry.yml"))
            .unwrap();
    assert!(group_places(&entries).is_empty());
}
