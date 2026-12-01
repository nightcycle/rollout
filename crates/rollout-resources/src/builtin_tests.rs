use std::collections::BTreeSet;

use rollout_lenient::Warnings;
use serde_json::{Value, json};

use super::*;

fn kinds() -> [&'static str; 5] {
    ["experience", "place", "pass", "product", "badge"]
}

fn get(kind: &str) -> Definition {
    builtin_definition(kind).unwrap().unwrap()
}

fn names(definition: &Definition) -> Vec<&str> {
    definition
        .properties
        .iter()
        .map(|(n, _)| n.as_str())
        .collect()
}

fn read(definition: &Definition, sources: &[(&str, Value)]) -> Vec<(String, Observed)> {
    let mut s = Sources::new();
    for (name, value) in sources {
        s.insert(name, value.clone());
    }
    let mut warnings = Warnings::new();
    let out = observe(definition, &s, "test", &mut warnings);
    assert!(warnings.is_empty(), "unexpected warnings");
    out
}

fn value_of(observed: &[(String, Observed)], name: &str) -> Observed {
    observed
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, o)| o.clone())
        .unwrap_or_else(|| panic!("no property {name}"))
}

#[test]
fn builtin_lists_five_kinds_in_order() {
    let all = builtin().unwrap();
    let found: Vec<&str> = all.iter().map(|d| d.kind.as_str()).collect();
    assert_eq!(found, kinds());
    assert_eq!(builtin_definition("badge").unwrap().unwrap().kind, "badge");
    assert_eq!(builtin_definition("nope").unwrap(), None);
}

#[test]
fn builtin_patches_empty_matches_original_files() {
    let original: Vec<_> = kinds().into_iter().map(get).collect();
    assert_eq!(builtin::builtin_with_patches(&[]).unwrap(), original);
    assert_eq!(
        builtin::builtin_with_patches(&[]).unwrap(),
        builtin().unwrap()
    );
}

#[test]
fn builtin_patches_change_reads_in_order_and_remove_properties() {
    let first = json!({"properties": {"name": {"read": "cloud:/description"}}});
    let second = json!({"properties": {"name": {"read": "public:/name"}, "description": null}});
    let definitions = builtin::builtin_with_patches(&[("experience", &first)]).unwrap();
    let name = definitions[0].property("name").unwrap();
    assert_eq!(
        name.read,
        [ReadRef {
            source: "cloud".into(),
            pointer: "/description".into()
        }]
    );
    let definitions =
        builtin::builtin_with_patches(&[("experience", &first), ("experience", &second)]).unwrap();
    let experience = &definitions[0];
    assert_eq!(
        experience.property("name").unwrap().read,
        [ReadRef {
            source: "public".into(),
            pointer: "/name".into()
        }]
    );
    assert!(experience.property("description").is_none());
    assert_eq!(definitions[1..], builtin().unwrap()[1..]);
}

#[test]
fn builtin_patches_reject_unknown_kinds_and_invalid_definitions_with_locations() {
    let error = builtin::builtin_with_patches(&[("missing-kind", &json!({}))]).unwrap_err();
    assert!(error.to_string().contains("missing-kind"));
    let error = builtin::builtin_with_patches(&[(
        "experience",
        &json!({"properties": {"name": {"type": "invalid"}}}),
    )])
    .unwrap_err();
    assert!(
        matches!(&error, DefinitionError::Invalid { location, .. } if location == "properties.name.type"),
        "{error}"
    );
}

#[test]
fn builtin_patches_parse_only_after_all_patches_are_applied() {
    let remove_type = json!({"properties": {"name": {"type": null}}});
    let restore_type = json!({"properties": {"name": {"type": "string"}}});
    assert!(builtin::builtin_with_patches(&[("experience", &remove_type)]).is_err());
    let definitions = builtin::builtin_with_patches(&[
        ("experience", &remove_type),
        ("experience", &restore_type),
    ])
    .unwrap();
    assert_eq!(definitions, builtin().unwrap());
}

#[test]
fn property_names_match_the_brief() {
    let mut experience = vec![
        "name".to_owned(),
        "description".to_owned(),
        "visibility".to_owned(),
        "active".to_owned(),
        "devices".to_owned(),
        "voiceChat".to_owned(),
        "privateServers.price".to_owned(),
    ];
    for link in [
        "facebook",
        "twitter",
        "youtube",
        "twitch",
        "discord",
        "robloxGroup",
        "guilded",
    ] {
        experience.push(format!("socialLinks.{link}.title"));
        experience.push(format!("socialLinks.{link}.uri"));
    }
    for tail in ["ageRating", "owner.user", "owner.group", "startPlace"] {
        experience.push(tail.to_owned());
    }
    let found: Vec<String> = names(&get("experience"))
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(found, experience);

    assert_eq!(
        names(&get("place")),
        ["name", "description", "maxPlayers", "file"]
    );
    assert_eq!(
        names(&get("pass")),
        [
            "name",
            "description",
            "forSale",
            "price",
            "regionalPricing",
            "trial",
            "icon"
        ]
    );
    assert_eq!(
        names(&get("product")),
        [
            "name",
            "description",
            "forSale",
            "price",
            "regionalPricing",
            "icon"
        ]
    );
    assert_eq!(
        names(&get("badge")),
        ["name", "description", "enabled", "icon"]
    );
}

#[test]
fn shapes_of_the_kinds() {
    let experience = get("experience");
    assert!(experience.singleton);
    assert_eq!(experience.read.len(), 2);
    for kind in ["place", "pass", "product", "badge"] {
        let d = get(kind);
        assert!(!d.singleton, "{kind}");
        assert!(d.section.is_some(), "{kind} section");
        assert!(d.label.is_some(), "{kind} label");
        let list = d.list.as_ref().unwrap_or_else(|| panic!("{kind} list"));
        assert!(list.page.is_some(), "{kind} paging");
    }
}

#[test]
fn file_properties_have_one_way_to_download() {
    for definition in builtin().unwrap() {
        for (name, property) in &definition.properties {
            if let PropertyKind::File { import, .. } = &property.kind {
                assert!(
                    !import.is_empty(),
                    "{}.{name} has no import",
                    definition.kind
                );
                for source in import {
                    assert!(
                        !(source.location.is_some() && source.body),
                        "{}.{name} has both location and body",
                        definition.kind
                    );
                }
            }
        }
    }
}

#[test]
fn sections_are_unique() {
    let sections: Vec<String> = builtin()
        .unwrap()
        .into_iter()
        .filter_map(|d| d.section)
        .collect();
    let unique: BTreeSet<&String> = sections.iter().collect();
    assert_eq!(sections.len(), 4);
    assert_eq!(unique.len(), sections.len());
}

#[test]
fn experience_reads_enum_flags_and_nested_links() {
    let observed = read(
        &get("experience"),
        &[
            (
                "cloud",
                json!({
                    "displayName": "Game",
                    "visibility": "PRIVATE",
                    "desktopEnabled": true,
                    "mobileEnabled": false,
                    "tabletEnabled": true,
                    "consoleEnabled": false,
                    "vrEnabled": true,
                    "voiceChatEnabled": true,
                    "privateServerPriceRobux": 25,
                    "discordSocialLink": { "title": "Chat", "uri": "https://discord.gg/x" },
                }),
            ),
            ("public", json!({ "isActive": true })),
        ],
    );
    assert_eq!(
        value_of(&observed, "visibility"),
        Observed::Known(json!("private"))
    );
    assert_eq!(
        value_of(&observed, "devices"),
        Observed::Known(json!(["desktop", "tablet", "vr"]))
    );
    assert_eq!(value_of(&observed, "active"), Observed::Known(json!(true)));
    assert_eq!(
        value_of(&observed, "privateServers.price"),
        Observed::Known(json!(25))
    );
    assert_eq!(
        value_of(&observed, "socialLinks.discord.title"),
        Observed::Known(json!("Chat"))
    );
    assert_eq!(
        value_of(&observed, "socialLinks.twitch.uri"),
        Observed::Absent
    );
}

#[test]
fn place_reads_the_file_version_from_history() {
    let observed = read(
        &get("place"),
        &[
            ("main", json!({ "displayName": "Start", "serverSize": 12 })),
            (
                "history",
                json!({ "placeVersions": [{ "version": 7 }, { "version": 6 }] }),
            ),
        ],
    );
    assert_eq!(value_of(&observed, "file"), Observed::Known(json!("7")));
    assert_eq!(
        value_of(&observed, "maxPlayers"),
        Observed::Known(json!(12))
    );
    assert_eq!(
        value_of(&observed, "description"),
        Observed::Known(json!(""))
    );
}

#[test]
fn pass_reads_the_nested_price() {
    let observed = read(
        &get("pass"),
        &[(
            "main",
            json!({
                "name": "VIP",
                "isForSale": true,
                "priceInformation": { "defaultPriceInRobux": 99 },
                "isManagedPricingEnabled": false,
                "isTrialEnabled": false,
                "iconAssetId": "123",
            }),
        )],
    );
    assert_eq!(value_of(&observed, "price"), Observed::Known(json!(99)));
    assert_eq!(value_of(&observed, "forSale"), Observed::Known(json!(true)));
    assert_eq!(value_of(&observed, "icon"), Observed::Known(json!("123")));
}

#[test]
fn product_and_badge_read_their_fields() {
    let observed = read(
        &get("product"),
        &[(
            "main",
            json!({
                "name": "Coins",
                "isForSale": false,
                "priceInformation": { "defaultPriceInRobux": 5 },
                "isManagedPricingEnabled": true,
                "iconImageAssetId": "77",
            }),
        )],
    );
    assert_eq!(value_of(&observed, "price"), Observed::Known(json!(5)));
    assert_eq!(value_of(&observed, "icon"), Observed::Known(json!("77")));

    let observed = read(
        &get("badge"),
        &[(
            "main",
            json!({ "name": "First", "enabled": true, "iconImageId": 9 }),
        )],
    );
    assert_eq!(value_of(&observed, "enabled"), Observed::Known(json!(true)));
    assert_eq!(value_of(&observed, "name"), Observed::Known(json!("First")));
}
