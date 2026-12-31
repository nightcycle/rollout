#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Round 66: the groups of a kind's properties, as its definition gives them, and what an import writes over them
//! (L2 of the fifty-second reading). Nothing here calls Roblox.

use rollout_resources::PropertyKind;
use serde_json::{Map, Value, json};

use crate::import::{ImportResult, import_overrides};
use crate::plan::parse_desired;
use crate::project::{Project, groups_of, merge};
use crate::reader::EngineError;
use crate::testing::definition;

fn config() -> rollout_resources::Definition {
    definition("config")
}

/// Every group of every built-in kind, as `kind: group, group` lines. The list is the one `docs/13` gives; a kind
/// added later with a dotted property name joins it, and this test says so.
#[test]
fn the_groups_of_the_built_in_kinds_are_these() {
    let mut found = Vec::new();
    for definition in rollout_resources::builtin().unwrap() {
        let mut groups = groups_of(&definition);
        groups.sort();
        if !groups.is_empty() {
            found.push(format!("{}: {}", definition.kind, groups.join(", ")));
        }
    }
    found.sort();
    println!("{}", found.join("\n"));
    assert!(
        found.contains(&"config: conditionalRules".to_owned()),
        "{found:?}"
    );
    assert_eq!(found, GROUPS.map(str::to_owned), "{found:#?}");
}

const GROUPS: [&str; 11] = [
    "adCampaign: budget, schedule, video",
    "analyticsAlert: condition",
    "asset: creator",
    "assetVersion: creator",
    "config: conditionalRules",
    "creatorStoreProduct: basePrice, basePrice.quantity, seller",
    "customSignal: playerCategorical, playerNumerical, serverCategorical, serverNumerical",
    "experience: avatar, owner, paidAccess, privateServers, socialLinks, socialLinks.discord, socialLinks.facebook, socialLinks.guilded, socialLinks.robloxGroup, socialLinks.twitch, socialLinks.twitter, socialLinks.youtube, translationEligibility, translationQuota, translationQuota.bank, translationQuota.monthly",
    "playerAttribute: defaultValue, valueLocation",
    "scoringConfiguration: weights",
    "serverAttribute: defaultValue, defaultValue.constant",
];

/// No `json` property is ever a group, whatever the definition names it, and a group is never a property.
#[test]
fn a_group_is_never_a_property_and_a_json_property_is_never_one() {
    for definition in rollout_resources::builtin().unwrap() {
        let groups = groups_of(&definition);
        for group in &groups {
            assert!(
                definition.property(group).is_none(),
                "{}: {group}",
                definition.kind
            );
            assert!(
                definition
                    .properties
                    .iter()
                    .any(|(name, _)| name.starts_with(&format!("{group}."))),
                "{}: {group}",
                definition.kind
            );
        }
        for (name, property) in &definition.properties {
            if matches!(property.kind, PropertyKind::Json) {
                assert!(!groups.contains(name), "{}: {name}", definition.kind);
            }
        }
    }
    let config = config();
    assert_eq!(groups_of(&config), ["conditionalRules"]);
}

/// A hand-written group with nothing in it gets a message that says what happened and what to do; the loader is
/// strict about it as before.
#[test]
fn an_empty_group_is_refused_with_a_message_that_says_what_to_do() {
    let definition = config();
    let error =
        parse_desired(&definition, "configs.X", &json!({"conditionalRules": {}})).unwrap_err();
    let EngineError::Invalid { location, message } = error else {
        panic!("{error:?}");
    };
    assert_eq!(location, "configs.X.conditionalRules");
    assert_eq!(
        message,
        "`conditionalRules` sets none of its properties (`conditionalRules.rules`, `conditionalRules.rulesOrder`): an override's `null` may have taken them all away. Set one of them, or write `conditionalRules: null` to take the group away."
    );
    // A map that holds one member is no empty group, and an unknown name is still unknown.
    assert!(
        parse_desired(
            &definition,
            "configs.X",
            &json!({"conditionalRules": {"rulesOrder": []}})
        )
        .is_ok()
    );
    let error = parse_desired(&definition, "configs.X", &json!({"nonsense": {}})).unwrap_err();
    assert!(error.to_string().contains("unknown property"), "{error}");
}

fn project_of(yaml: &str) -> Project {
    Project::from_yaml_str(yaml).unwrap()
}

fn imported(config: Value) -> ImportResult {
    ImportResult {
        sections: json!({"configs": {"InExperienceConfig": config}})
            .as_object()
            .unwrap()
            .clone(),
        bindings: Vec::new(),
        files: Vec::new(),
        skipped: Vec::new(),
        notes: Vec::new(),
        observed: Vec::new(),
        unbound: Vec::new(),
        warnings: rbx_web::lenient::Warnings::new(),
    }
}

fn overrides_after(shared: &str, over: &str, live: Value) -> Map<String, Value> {
    let project = project_of(&format!(
        "environments:\n  production:\n    universe: 1\n  staging:\n    universe: 2\n    overrides:\n      configs:\n        InExperienceConfig:\n{over}state: local\nconfigs:\n  InExperienceConfig:\n{shared}"
    ));
    let staging = project
        .environments
        .iter()
        .find(|e| e.name == "staging")
        .unwrap();
    import_overrides(&[config()], &project, staging, &imported(live)).overrides
}

const RULE: &str =
    "{ r1: { tokens: [ { type: PlaceId, values: [\"1\"] } ], overrides: { a: 9 } } }";

/// Rules in the override, nothing live: one `null` for the group, and what the project then says is no rules.
#[test]
fn rules_in_the_override_and_none_live_are_taken_away_with_one_null() {
    let after = overrides_after(
        "    entries: { a: 1 }\n    conditionalRules: { rules: {}, rulesOrder: [] }\n",
        &format!(
            "          conditionalRules:\n            rules: {RULE}\n            rulesOrder: [r1]\n"
        ),
        json!({"entries": {"a": 1}}),
    );
    assert_eq!(
        Value::Object(after),
        json!({"configs": {"InExperienceConfig": {"conditionalRules": null}}})
    );
}

/// Rules in the shared section, nothing live: the same one `null`.
#[test]
fn rules_in_the_shared_section_and_none_live_are_taken_away_with_one_null() {
    let after = overrides_after(
        &format!(
            "    entries: {{ a: 1 }}\n    conditionalRules: {{ rules: {RULE}, rulesOrder: [r1] }}\n"
        ),
        "          entries: { a: 1 }\n",
        json!({"entries": {"a": 1}}),
    );
    assert_eq!(
        Value::Object(after.clone()),
        json!({"configs": {"InExperienceConfig": {"entries": {"a": 1}, "conditionalRules": null}}})
    );
    // What the project says is then no group at all.
    let mut merged = Value::Object(Map::new());
    merge(
        &mut merged,
        &json!({"conditionalRules": {"rules": 1, "rulesOrder": 2}}),
    );
    merge(&mut merged, &after["configs"]["InExperienceConfig"]);
    assert!(merged.get("conditionalRules").is_none(), "{merged}");
}

/// The shared section sets one member and the override another: both go, and the group is one `null`.
#[test]
fn members_split_between_the_shared_section_and_the_override_go_with_one_null() {
    let after = overrides_after(
        "    entries: { a: 1 }\n    conditionalRules: { rules: { r1: { a: 1 } } }\n",
        "          conditionalRules:\n            rulesOrder: [r1]\n",
        json!({"entries": {"a": 1}}),
    );
    assert_eq!(
        Value::Object(after),
        json!({"configs": {"InExperienceConfig": {"conditionalRules": null}}})
    );
}

/// A group that keeps a member keeps the member-by-member form.
#[test]
fn a_group_that_keeps_a_member_is_not_collapsed() {
    let after = overrides_after(
        "    entries: { a: 1 }\n    conditionalRules: { rules: { r1: { a: 1 } }, rulesOrder: [r1] }\n",
        "          entries: { a: 1 }\n",
        json!({"entries": {"a": 1}, "conditionalRules": {"rules": { "r1": { "a": 1 } }}}),
    );
    assert_eq!(
        Value::Object(after),
        json!({"configs": {"InExperienceConfig": {"entries": {"a": 1}, "conditionalRules": {"rulesOrder": null}}}})
    );
}

/// A `json` property is never pruned: a key taken away is a `null` for the key, and the property stays.
#[test]
fn a_json_property_is_never_pruned() {
    let after = overrides_after(
        "    entries: { a: 1 }\n",
        "          entries: { a: 1 }\n",
        json!({"entries": {}}),
    );
    assert_eq!(
        Value::Object(after),
        json!({"configs": {"InExperienceConfig": {"entries": {"a": null}}}})
    );
}
