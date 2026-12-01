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
    for tail in [
        "ageRating",
        "owner.user",
        "owner.group",
        "startPlace",
        "genre",
        "avatar.type",
        "avatar.animation",
        "avatar.collision",
        "avatar.jointPositioning",
        "friendsOnly",
        "paidAccess.enabled",
        "paidAccess.price",
        "privateServers.allowed",
        "studioAccessToApis",
        "meshTextureApiAccess",
        "rewardedAds",
        "promotionalText",
        "archived",
        "teamCreate",
    ] {
        experience.push(tail.to_owned());
    }
    let found: Vec<String> = names(&get("experience"))
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(found, experience);

    assert_eq!(
        names(&get("place")),
        [
            "name",
            "description",
            "maxPlayers",
            "serverFill",
            "reservedSlots",
            "allowCopying",
            "file",
        ]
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
    assert_eq!(experience.read.len(), 4);
    assert_eq!(get("place").read.len(), 3);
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
fn cookie_sources_are_optional_and_resolve_the_resource_id() {
    for (kind, source_name, parameter) in [
        ("experience", "legacy", "universeId"),
        ("experience", "teamCreate", "universeId"),
        ("place", "legacy", "placeId"),
    ] {
        let definition = get(kind);
        let source = definition.source(source_name).unwrap();
        assert!(source.optional, "{kind}.{source_name}");
        assert!(!source.anonymous, "{kind}.{source_name}");
        assert_eq!(source.params, [(parameter.to_owned(), ParamValue::Id)]);
    }
}

#[test]
fn experience_and_place_enums_have_unique_names_and_wire_values() {
    for kind in ["experience", "place"] {
        for (name, property) in get(kind).properties {
            if let PropertyKind::Enum { values } = property.kind {
                let mut names = BTreeSet::new();
                let mut wires = BTreeSet::new();
                for value in values {
                    assert!(
                        names.insert(value.name.to_ascii_lowercase()),
                        "{kind}.{name}: duplicate name {}",
                        value.name
                    );
                    assert!(
                        wires.insert(value.wire.to_ascii_lowercase()),
                        "{kind}.{name}: duplicate wire value {}",
                        value.wire
                    );
                }
            }
        }
    }
}

fn check_legacy_enum_reads(
    kind: &str,
    property_name: &str,
    field: &str,
    variants: &[(&str, &str)],
) {
    let definition = get(kind);
    let property = definition.property(property_name).unwrap();
    let PropertyKind::Enum { values } = &property.kind else {
        panic!("{kind}.{property_name} is not an enum");
    };
    assert_eq!(values.len(), variants.len());
    assert!(values.iter().all(|value| value.number.is_none()));
    for (wire, name) in variants {
        for text in [wire.to_string(), wire.to_ascii_uppercase()] {
            let observed = read(&definition, &[("legacy", json!({ (field): text }))]);
            assert_eq!(
                value_of(&observed, property_name),
                Observed::Known(json!(name)),
                "{kind}.{property_name}: {text}"
            );
        }
    }
    let mut sources = Sources::new();
    sources.insert("legacy", json!({ (field): "not-a-variant" }));
    let mut warnings = Warnings::new();
    let observed = observe(&definition, &sources, kind, &mut warnings);
    assert_eq!(value_of(&observed, property_name), Observed::Unknown);
    assert_eq!(warnings.len(), 1, "{kind}.{property_name}: {warnings:?}");
    let warning = warnings.iter().next().unwrap();
    assert_eq!(warning.context, kind);
    assert_eq!(warning.pointer, format!("/{field}"));
    assert!(warning.found.contains("not-a-variant"));
}

#[test]
fn experience_genre_reads_wire_names_in_any_case_and_warns_for_unknown_variants() {
    check_legacy_enum_reads(
        "experience",
        "genre",
        "genre",
        &[
            ("All", "all"),
            ("Adventure", "adventure"),
            ("Tutorial", "building"),
            ("Funny", "comedy"),
            ("Ninja", "fighting"),
            ("Fps", "fps"),
            ("Scary", "horror"),
            ("Fantasy", "medieval"),
            ("War", "military"),
            ("Pirate", "naval"),
            ("Rpg", "rpg"),
            ("SciFi", "sciFi"),
            ("Sports", "sports"),
            ("TownAndCity", "townAndCity"),
            ("WildWest", "western"),
        ],
    );
}

#[test]
fn experience_avatar_type_reads_wire_names_in_any_case_and_warns_for_unknown_variants() {
    check_legacy_enum_reads(
        "experience",
        "avatar.type",
        "universeAvatarType",
        &[
            ("MorphToR6", "r6"),
            ("MorphToR15", "r15"),
            ("PlayerChoice", "playerChoice"),
        ],
    );
}

#[test]
fn experience_avatar_animation_reads_wire_names_in_any_case_and_warns_for_unknown_variants() {
    check_legacy_enum_reads(
        "experience",
        "avatar.animation",
        "universeAnimationType",
        &[("Standard", "standard"), ("PlayerChoice", "playerChoice")],
    );
}

#[test]
fn experience_avatar_collision_reads_wire_names_in_any_case_and_warns_for_unknown_variants() {
    check_legacy_enum_reads(
        "experience",
        "avatar.collision",
        "universeCollisionType",
        &[("InnerBox", "innerBox"), ("OuterBox", "outerBox")],
    );
}

#[test]
fn experience_avatar_joints_read_wire_names_in_any_case_and_warn_for_unknown_variants() {
    check_legacy_enum_reads(
        "experience",
        "avatar.jointPositioning",
        "universeJointPositioningType",
        &[("Standard", "standard"), ("ArtistIntent", "artistIntent")],
    );
}

#[test]
fn place_server_fill_reads_wire_names_in_any_case_and_warns_for_unknown_variants() {
    check_legacy_enum_reads(
        "place",
        "serverFill",
        "socialSlotType",
        &[
            ("Automatic", "robloxOptimized"),
            ("Empty", "maximum"),
            ("Custom", "reservedSlots"),
        ],
    );
}

#[test]
fn experience_selects_cookie_sources_only_for_properties_that_need_them() {
    let definition = get("experience");
    assert_eq!(
        sources_needed(&definition, Some(&["visibility"])),
        ["cloud"]
    );
    assert_eq!(sources_needed(&definition, Some(&["genre"])), ["legacy"]);
    assert_eq!(
        sources_needed(&definition, Some(&["visibility", "genre"])),
        ["cloud", "legacy"]
    );
    assert_eq!(
        sources_needed(&definition, Some(&["teamCreate"])),
        ["teamCreate"]
    );
}

#[test]
fn experience_reads_cookie_settings_and_defaults_absent_promotional_text() {
    let definition = get("experience");
    let observed = read(
        &definition,
        &[
            (
                "legacy",
                json!({
                    "isFriendsOnly": true,
                    "isForSale": false,
                    "price": 100,
                    "allowPrivateServers": true,
                    "isStudioAccessToApisAllowed": false,
                    "isMeshTextureApiAccessAllowed": true,
                    "isRewardedOnDemandAdsAllowed": false,
                    "promotionalText": "Welcome",
                    "isArchived": true,
                }),
            ),
            ("teamCreate", json!({ "isEnabled": true })),
        ],
    );
    for (name, expected) in [
        ("friendsOnly", json!(true)),
        ("paidAccess.enabled", json!(false)),
        ("paidAccess.price", json!(100)),
        ("privateServers.allowed", json!(true)),
        ("studioAccessToApis", json!(false)),
        ("meshTextureApiAccess", json!(true)),
        ("rewardedAds", json!(false)),
        ("promotionalText", json!("Welcome")),
        ("archived", json!(true)),
        ("teamCreate", json!(true)),
    ] {
        assert_eq!(
            value_of(&observed, name),
            Observed::Known(expected),
            "{name}"
        );
    }
    let absent = read(&definition, &[("legacy", json!({}))]);
    assert_eq!(
        value_of(&absent, "promotionalText"),
        Observed::Known(json!(""))
    );
}

#[test]
fn place_reads_reserved_slots_and_copying_from_legacy() {
    let observed = read(
        &get("place"),
        &[(
            "legacy",
            json!({ "customSocialSlotsCount": 5, "allowCopying": false }),
        )],
    );
    assert_eq!(
        value_of(&observed, "reservedSlots"),
        Observed::Known(json!(5))
    );
    assert_eq!(
        value_of(&observed, "allowCopying"),
        Observed::Known(json!(false))
    );
}

#[test]
fn failed_legacy_sources_preserve_all_cloud_reads_and_warn_once() {
    let mut experience_sources = Sources::new();
    experience_sources.insert(
        "cloud",
        json!({
            "displayName": "Game",
            "description": "A game",
            "visibility": "PUBLIC",
            "desktopEnabled": true,
            "mobileEnabled": false,
            "tabletEnabled": true,
            "consoleEnabled": false,
            "vrEnabled": true,
            "voiceChatEnabled": true,
            "privateServerPriceRobux": 25,
            "facebookSocialLink": { "title": "Facebook", "uri": "https://facebook.com/example" },
            "twitterSocialLink": { "title": "Twitter", "uri": "https://twitter.com/example" },
            "youtubeSocialLink": { "title": "YouTube", "uri": "https://youtube.com/example" },
            "twitchSocialLink": { "title": "Twitch", "uri": "https://twitch.tv/example" },
            "discordSocialLink": { "title": "Discord", "uri": "https://discord.gg/example" },
            "robloxGroupSocialLink": { "title": "Group", "uri": "https://www.roblox.com/groups/1" },
            "guildedSocialLink": { "title": "Guilded", "uri": "https://guilded.gg/example" },
            "ageRating": "All Ages",
            "user": "users/1",
            "group": "groups/2",
            "rootPlace": "universes/3/places/4",
        }),
    );
    experience_sources.insert("public", json!({ "isActive": true }));
    experience_sources.insert("teamCreate", json!({ "isEnabled": false }));
    let mut place_sources = Sources::new();
    place_sources.insert(
        "main",
        json!({ "displayName": "Start", "description": "A place", "serverSize": 12 }),
    );
    place_sources.insert("history", json!({ "placeVersions": [{ "version": 7 }] }));

    let reason = "this operation only accepts a cookie; set ROBLOSECURITY";
    for (kind, cloud, cloud_count, legacy_count, mut sources) in [
        ("experience", "cloud", 24, 14, experience_sources),
        ("place", "main", 3, 3, place_sources),
    ] {
        let definition = get(kind);
        let mut before_warnings = Warnings::new();
        let before = observe(&definition, &sources, kind, &mut before_warnings);
        assert!(before_warnings.is_empty(), "{kind}: {before_warnings:?}");

        sources.insert_failure("legacy", reason);
        let mut warnings = Warnings::new();
        let observed = observe(&definition, &sources, kind, &mut warnings);
        let mut cloud_reads = 0;
        let mut legacy_reads = 0;
        for (name, property) in &definition.properties {
            if property.read_refs().any(|r| r.source == "legacy") {
                legacy_reads += 1;
                assert_eq!(
                    value_of(&observed, name),
                    Observed::Unknown,
                    "{kind}.{name}"
                );
            } else {
                let expected = value_of(&before, name);
                assert!(matches!(expected, Observed::Known(_)), "{kind}.{name}");
                assert_eq!(value_of(&observed, name), expected, "{kind}.{name}");
            }
            if property.read_refs().any(|r| r.source == cloud) {
                cloud_reads += 1;
            }
        }
        assert_eq!(cloud_reads, cloud_count, "{kind}");
        assert_eq!(legacy_reads, legacy_count, "{kind}");
        assert_eq!(warnings.len(), 1, "{kind}: {warnings:?}");
        let warning = warnings.iter().next().unwrap();
        assert_eq!(warning.context, kind);
        assert_eq!(warning.pointer, "legacy:");
        assert_eq!(warning.found, reason);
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
