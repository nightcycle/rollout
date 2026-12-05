use std::collections::BTreeSet;

use rollout_lenient::Warnings;
use serde_json::{Value, json};

use super::*;

fn kinds() -> [&'static str; 36] {
    [
        "experience",
        "place",
        "pass",
        "product",
        "badge",
        "secret",
        "notification",
        "event",
        "playerAttribute",
        "serverAttribute",
        "scoringConfiguration",
        "customSignal",
        "analyticsAlert",
        "logAttributeRule",
        "thumbnail",
        "asset",
        "assetVersion",
        "config",
        "configRevision",
        "language",
        "translation",
        "translator",
        "translatorGroup",
        "translatorGroupRole",
        "plugin",
        "dashboard",
        "icon",
        "groupEvent",
        "adCreative",
        "adCampaign",
        "homepageThumbnail",
        "homepagePersonalization",
        "creatorStoreProduct",
        "localizedThumbnail",
        "localizationEntry",
        "experiment",
    ]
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

/// `base` with the top-level keys of `changes` set (a null removes the value, not the key).
fn with(base: Value, changes: Value) -> Value {
    let (Value::Object(mut base), Value::Object(changes)) = (base, changes) else {
        panic!("both must be objects");
    };
    for (key, value) in changes {
        base.insert(key, value);
    }
    Value::Object(base)
}

/// A Cloud v2 universe with every field the definition reads, the unset ones null.
fn cloud_universe() -> Value {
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
        "privateServerPriceRobux": null,
        "facebookSocialLink": null,
        "twitterSocialLink": null,
        "youtubeSocialLink": null,
        "twitchSocialLink": null,
        "discordSocialLink": null,
        "robloxGroupSocialLink": null,
        "guildedSocialLink": null,
        "ageRating": "All Ages",
        "user": "users/1",
        "group": null,
        "rootPlace": "universes/3/places/4",
    })
}

/// The legacy universe settings with every field the definition reads.
fn legacy_universe() -> Value {
    json!({
        "genre": "All",
        "universeAvatarType": "MorphToR15",
        "universeAnimationType": "Standard",
        "universeCollisionType": "InnerBox",
        "universeJointPositioningType": "Standard",
        "isFriendsOnly": false,
        "isForSale": false,
        "price": 0,
        "allowPrivateServers": false,
        "isStudioAccessToApisAllowed": false,
        "isMeshTextureApiAccessAllowed": false,
        "isRewardedOnDemandAdsAllowed": false,
        "promotionalText": "",
        "isArchived": false,
    })
}

/// Every source of the experience, complete.
fn experience_sources() -> Vec<(&'static str, Value)> {
    vec![
        ("cloud", cloud_universe()),
        ("public", json!({ "isActive": true })),
        ("legacy", legacy_universe()),
        ("teamCreate", json!({ "isEnabled": false })),
    ]
}

/// Every source of a place, complete.
fn place_sources() -> Vec<(&'static str, Value)> {
    vec![
        (
            "main",
            json!({ "displayName": "Start", "description": "A place", "serverSize": 12 }),
        ),
        (
            "history",
            json!({ "placeVersions": [{ "version": 7 }, { "version": 6 }] }),
        ),
        (
            "legacy",
            json!({ "customSocialSlotsCount": 0, "allowCopying": false, "socialSlotType": "Automatic" }),
        ),
    ]
}

/// `sources` with the named source changed by `changes`.
fn changed(
    sources: Vec<(&'static str, Value)>,
    name: &str,
    changes: Value,
) -> Vec<(&'static str, Value)> {
    sources
        .into_iter()
        .map(|(n, v)| {
            if n == name {
                (n, with(v, changes.clone()))
            } else {
                (n, v)
            }
        })
        .collect()
}

#[test]
fn first_live_writes_verify_exactly_the_properties_that_round_tripped() {
    let expected = [
        (
            "experience",
            vec![
                "devices",
                "genre",
                "avatar.collision",
                "socialLinks.twitch.title",
                "socialLinks.twitch.uri",
            ],
        ),
        // A place's scoring configuration: assigned and taken away live on the sandbox on 2026-12-02.
        (
            "place",
            vec![
                "maxPlayers",
                "reservedSlots",
                "file",
                "scoringConfiguration",
            ],
        ),
        (
            "pass",
            vec!["name", "description", "forSale", "price", "icon"],
        ),
        (
            "product",
            vec!["name", "description", "forSale", "price", "icon"],
        ),
        ("badge", vec!["name", "description", "enabled", "icon"]),
        ("notification", vec!["name", "content"]),
        (
            "event",
            vec![
                "title",
                "subtitle",
                "description",
                "visibility",
                "startTime",
                "endTime",
            ],
        ),
        (
            "scoringConfiguration",
            vec!["name", "weights.occupancy", "weights.latency"],
        ),
        (
            "playerAttribute",
            vec![
                "name",
                "dataType",
                "defaultValue.type",
                "defaultValue.numericValue",
                "valueLocation.locationCase",
                "valueLocation.dataStoreName",
                "valueLocation.scope",
                "valueLocation.keyTemplate",
                "valueLocation.valuePath",
            ],
        ),
        (
            "serverAttribute",
            vec![
                "name",
                "dataType",
                "defaultValue.sourceCase",
                "defaultValue.constant.stringValue",
                "defaultValue.constant.type",
            ],
        ),
        ("secret", vec!["domain"]),
        ("asset", vec!["type", "name", "description", "state"]),
        (
            "config",
            vec![
                "entries",
                "conditionalRules.rules",
                "conditionalRules.rulesOrder",
            ],
        ),
        // A thumbnail in another language: uploaded, its alt text written, replaced and removed
        // live on the sandbox on 2026-12-02.
        ("localizedThumbnail", vec!["language", "image", "altText"]),
        // A player-numerical custom signal: made, and read back with its configuration, its type and
        // the five fields of its type's configuration, live on the sandbox on 2026-12-02. Its weight is
        // not one: Roblox ignores it in a signal's own calls. Its name: made in two configurations
        // under one name, and changed by a replacement, live the same day.
        (
            "customSignal",
            vec![
                "scoringConfiguration",
                "name",
                "type",
                "playerNumerical.playerAttribute",
                "playerNumerical.aggregation",
                "playerNumerical.comparison",
                "playerNumerical.maxRelevantDifference",
                "playerNumerical.constant",
                "description",
            ],
        ),
        // The configuration's own write of a custom weight, and its removal, ran live on 2026-12-02.
        ("scoringConfiguration", vec!["customSignalWeights"]),
        // A homepage thumbnail was uploaded, replaced and removed live on the sandbox on 2026-12-03.
        ("homepageThumbnail", vec!["image"]),
        // A localization entry was made, read back, changed and removed live on 2026-12-03, and so were its
        // translations: made, changed and taken away.
        (
            "localizationEntry",
            vec![
                "table",
                "key",
                "context",
                "source",
                "example",
                "translations",
            ],
        ),
        // A draft experiment: made, updated and discarded on the sandbox on 2026-12-04.
        (
            "experiment",
            vec![
                "name",
                "description",
                "exposurePercent",
                "durationSeconds",
                "productType",
                "universeGoalMetric",
                "inGameConfigVariants",
            ],
        ),
    ];
    let expected: BTreeSet<_> = expected
        .into_iter()
        .flat_map(|(kind, properties)| {
            properties
                .into_iter()
                .map(move |name| format!("{kind}.{name}"))
        })
        .collect();
    let actual: BTreeSet<_> = builtin()
        .unwrap()
        .into_iter()
        .flat_map(|definition| {
            definition
                .properties
                .into_iter()
                .filter(|(_, property)| property.verified == Verified::Verified)
                .map(move |(name, _)| format!("{}.{name}", definition.kind))
        })
        .collect();
    assert_eq!(expected.len(), 83);
    assert_eq!(actual, expected);
}

#[test]
fn builtin_lists_every_kind_in_order() {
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
        "sourceLanguage",
        "sourceLanguageName",
        "sourceLanguageNativeName",
        "icon",
        "iconModeration",
        "translationQuota.monthly.remaining",
        "translationQuota.monthly.capacity",
        "translationQuota.monthly.previousRefresh",
        "translationQuota.monthly.nextRefresh",
        "translationQuota.bank.remaining",
        "translationQuota.bank.capacity",
        "translationEligibility.allowed",
        "translationEligibility.switchesEnabled",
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
            "scoringConfiguration",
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
    assert_eq!(experience.read.len(), 8);
    // The cloud and legacy reads, the history, and the matchmaking assignments.
    assert_eq!(get("place").read.len(), 4);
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
    let complete = || {
        if kind == "place" {
            place_sources()
        } else {
            experience_sources()
        }
    };
    for (wire, name) in variants {
        for text in [wire.to_string(), wire.to_ascii_uppercase()] {
            let observed = read(
                &definition,
                &changed(complete(), "legacy", json!({ (field): text })),
            );
            assert_eq!(
                value_of(&observed, property_name),
                Observed::Known(json!(name)),
                "{kind}.{property_name}: {text}"
            );
        }
    }
    let mut sources = Sources::new();
    for (name, value) in changed(complete(), "legacy", json!({ (field): "not-a-variant" })) {
        sources.insert(name, value);
    }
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
    let sources = changed(
        experience_sources(),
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
    );
    let sources = changed(sources, "teamCreate", json!({ "isEnabled": true }));
    let observed = read(&definition, &sources);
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
    let absent = read(
        &definition,
        &changed(
            experience_sources(),
            "legacy",
            json!({ "promotionalText": null }),
        ),
    );
    assert_eq!(
        value_of(&absent, "promotionalText"),
        Observed::Known(json!(""))
    );
}

#[test]
fn place_reads_reserved_slots_and_copying_from_legacy() {
    let observed = read(
        &get("place"),
        &changed(
            place_sources(),
            "legacy",
            json!({ "customSocialSlotsCount": 5, "allowCopying": false }),
        ),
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
    experience_sources.insert(
        "language",
        json!({ "languageCode": "en", "name": "English", "nativeName": "English" }),
    );
    experience_sources.insert(
        "icons",
        json!({ "data": [
            { "languageCode": "fr", "imageId": "800", "imageUrl": "https://t.example/fr.png", "state": "Approved" },
            { "languageCode": "en", "imageId": "900", "imageUrl": "https://t.example/en.png", "state": "Approved" },
        ] }),
    );
    experience_sources.insert(
        "translationQuota",
        json!({
            "monthlyQuota": { "remaining": 5, "capacity": 10,
                "previousRefreshDate": "2026-12-01T00:00:00Z", "nextRefreshDate": "2027-01-01T00:00:00Z" },
            "bankQuota": { "remaining": 1, "capacity": 2 },
        }),
    );
    experience_sources.insert(
        "translationFeature",
        json!({ "gameId": 3, "isAutomaticTranslationAllowed": true, "isAutomaticTranslationSwitchesUIEnabled": false }),
    );
    experience_sources.set_context(vec![("language".to_owned(), Ok("en".to_owned()))]);
    let mut place_sources = Sources::new();
    place_sources.insert(
        "main",
        json!({ "displayName": "Start", "description": "A place", "serverSize": 12 }),
    );
    place_sources.insert("history", json!({ "placeVersions": [{ "version": 7 }] }));
    // The place reads the configuration it uses from the map of assignments, by its own ID.
    place_sources.set_item_id("7");
    place_sources.insert(
        "assignments",
        json!({ "placeScoringConfigurations": { "7": { "id": "cfg" } } }),
    );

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
    let definitions = builtin().unwrap();
    let with_section = definitions.iter().filter(|d| d.section.is_some()).count();
    let sections: Vec<String> = definitions.into_iter().filter_map(|d| d.section).collect();
    let unique: BTreeSet<&String> = sections.iter().collect();
    assert_eq!(sections.len(), with_section);
    assert!(!sections.is_empty());
    assert_eq!(unique.len(), sections.len());
}

#[test]
fn experience_reads_enum_flags_and_nested_links() {
    let sources = changed(
        experience_sources(),
        "cloud",
        json!({
            "visibility": "PRIVATE",
            "desktopEnabled": true,
            "mobileEnabled": false,
            "tabletEnabled": true,
            "consoleEnabled": false,
            "vrEnabled": true,
            "privateServerPriceRobux": 25,
            "discordSocialLink": { "title": "Chat", "uri": "https://discord.gg/x" },
        }),
    );
    let observed = read(&get("experience"), &sources);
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
    let sources = changed(
        place_sources(),
        "main",
        json!({ "displayName": "Start", "description": null, "serverSize": 12 }),
    );
    let sources = changed(
        sources,
        "history",
        json!({ "placeVersions": [{ "version": 7 }, { "version": 6 }] }),
    );
    let observed = read(&get("place"), &sources);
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
                "description": null,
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
                "description": null,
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
            json!({ "name": "First", "description": null, "enabled": true, "iconImageId": 9 }),
        )],
    );
    assert_eq!(value_of(&observed, "enabled"), Observed::Known(json!(true)));
    assert_eq!(value_of(&observed, "name"), Observed::Known(json!("First")));
}

#[test]
fn builtin_write_targets_and_removal_policies() {
    for (kind, targets, create_id, remove) in [
        (
            "experience",
            vec![
                "cloud",
                "legacy",
                "teamCreate",
                "activate",
                "deactivate",
                "sourceLanguage",
            ],
            None,
            RemoveDef::None,
        ),
        (
            "place",
            vec!["main", "legacy", "publish", "assign", "unassign"],
            None,
            RemoveDef::None,
        ),
        (
            "pass",
            vec!["main"],
            Some("/gamePassId"),
            RemoveDef::Set(vec![("forSale".into(), json!(false))]),
        ),
        (
            "product",
            vec!["main"],
            Some("/productId"),
            RemoveDef::Set(vec![("forSale".into(), json!(false))]),
        ),
        (
            "badge",
            vec!["main", "icon"],
            Some("/id"),
            RemoveDef::Set(vec![("enabled".into(), json!(false))]),
        ),
    ] {
        let definition = get(kind);
        assert_eq!(
            definition
                .update
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            targets,
            "{kind}"
        );
        assert_eq!(definition.create.is_some(), create_id.is_some(), "{kind}");
        assert_eq!(
            definition
                .create
                .as_ref()
                .and_then(|target| target.id.as_deref()),
            create_id,
            "{kind}"
        );
        assert_eq!(definition.remove, remove, "{kind}");
    }
}

#[test]
fn every_writable_builtin_property_has_a_write() {
    // No exceptions: the pinned request schemas include every non-read-only property.
    let unwritable: &[(&str, &str, &str)] = &[];
    let mut found_exceptions = Vec::new();
    for definition in builtin().unwrap() {
        for (name, property) in &definition.properties {
            // A property the create takes in a parameter is written by it, though no body holds it.
            let any_write = !property.write.is_empty()
                || !property.write_when.is_empty()
                || !property.flag_writes.is_empty()
                || property.in_create_params;
            if property.read_only {
                // The project never sets it, and no built-in definition writes it: a read-only value
                // that a call replacing the item whole carries, with the value Roblox has ("A
                // read-only value a whole call carries" in `docs/13`), was the scoring
                // configuration's custom signal weights until the live check of 2026-12-02 showed
                // they are set through that configuration's update. The format feature stays, with
                // its own tests (`carried_tests.rs`); a built-in that uses it again changes this.
                assert!(
                    !any_write,
                    "{}.{name} is read-only and has a write: no built-in carries a read-only value in a call",
                    definition.kind
                );
                continue;
            }
            if let Some((kind, name, reason)) = unwritable
                .iter()
                .find(|(kind, property, _)| *kind == definition.kind && *property == name)
            {
                assert!(!reason.is_empty());
                assert!(!any_write, "{kind}.{name} no longer needs an exception");
                found_exceptions.push((*kind, *name));
                continue;
            }
            if let PropertyKind::Flags { members } = &property.kind {
                assert_eq!(property.flag_writes.len(), members.len());
                for (member, _) in members {
                    assert!(
                        property.flag_writes.iter().any(|(name, _)| name == member),
                        "{}.{name}.{member} has no write",
                        definition.kind
                    );
                }
            } else {
                assert!(any_write, "{}.{name} has no write", definition.kind);
            }
        }
    }
    assert_eq!(found_exceptions.len(), unwritable.len());
}

#[test]
fn builtin_writes_validate_and_use_exact_spec_field_spelling() {
    let spec = rollout_spec::Spec::embedded().unwrap();
    let mut document = spec.document().clone();
    // The existing place-list overlay supplies the list's item ID for full validation.
    // Use the checked-in patch instead of duplicating its schema in this test.
    let overlay: Value =
        serde_yaml_ng::from_str(include_str!("../../../overlays/place-list-items.yml")).unwrap();
    for (op, patch) in overlay["operations"].as_object().unwrap() {
        for transport in &spec.operation(op).unwrap().transports {
            rollout_spec::merge_patch(document.pointer_mut(&transport.pointer).unwrap(), patch);
        }
    }
    let spec = rollout_spec::Spec::from_value(document).unwrap();
    for definition in builtin().unwrap() {
        assert_eq!(validate(&definition, &spec), [], "{}", definition.kind);
        for (name, target) in definition
            .create
            .iter()
            .map(|t| ("create", t))
            .chain(definition.update.iter().map(|(name, t)| (name.as_str(), t)))
        {
            let op = spec.operation(&target.op).unwrap();
            assert_eq!(op.id, target.op);
            let transport = op
                .transports
                .iter()
                .find(|t| t.auth.api_key)
                .unwrap_or(&op.transports[0]);
            for parameter in target
                .params
                .iter()
                .map(|(name, _)| name)
                .chain(target.mask.iter())
            {
                assert!(
                    transport.parameters.iter().any(|p| p.name == *parameter),
                    "{}.{name}: {parameter}",
                    definition.kind
                );
            }
            let responses = rollout_spec::response_fields(&spec, transport);
            // With `finished-in`, the ID is below a member of a map in the poll's answer, which the
            // flattened fields leave out: the contract check above reads it there.
            let in_member = target
                .wait
                .as_ref()
                .is_some_and(|w| matches!(w.done, crate::Done::Member(_)));
            for pointer in target
                .id
                .iter()
                .chain(target.identity.iter())
                .filter(|_| !in_member)
            {
                assert!(
                    responses.contains_key(pointer),
                    "{}.{name}: {pointer}",
                    definition.kind
                );
            }
            if matches!(target.body, BodyKind::Raw | BodyKind::None) {
                continue;
            }
            let fields = rollout_spec::request_fields(&spec, transport);
            // The spec writes a position in a list as `[]`.
            let spelled = |pointer: &str| -> String {
                pointer
                    .split('/')
                    .map(|segment| {
                        if !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit()) {
                            "[]"
                        } else {
                            segment
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("/")
            };
            for (pointer, _) in &target.fixed {
                assert!(
                    fields.contains_key(&spelled(pointer)),
                    "{}.{name}: {pointer}",
                    definition.kind
                );
            }
            for (property_name, property) in &definition.properties {
                for reference in property
                    .write
                    .iter()
                    .chain(property.flag_writes.iter().map(|(_, reference)| reference))
                    .filter(|reference| reference.target == name)
                {
                    // `/` is the whole body: the value by itself, not a field. Its type is checked
                    // by the contract check.
                    if reference.pointer == "/" {
                        continue;
                    }
                    assert!(
                        fields.contains_key(&spelled(&reference.pointer)),
                        "{}.{property_name}: {}",
                        definition.kind,
                        reference.pointer
                    );
                    if matches!(property.kind, PropertyKind::File { .. }) {
                        // A form field typed as a list of binary parts (an upload that takes several files)
                        // is filled by one part.
                        assert!(
                            fields[&reference.pointer].contains("(binary)")
                                || fields
                                    .get(&format!("{}/[]", reference.pointer))
                                    .is_some_and(|kind| kind.contains("(binary)")),
                            "{}.{property_name}",
                            definition.kind
                        );
                    }
                }
            }
        }
    }
}

fn write_context() -> ParamContext<'static> {
    ParamContext {
        id: Some("42"),
        experience_id: Some("7"),
        ..ParamContext::default()
    }
}

fn desired_writes(values: &[(&str, Value)]) -> Vec<(String, Value)> {
    values
        .iter()
        .map(|(name, value)| ((*name).into(), value.clone()))
        .collect()
}

fn update_calls(kind: &str, values: &[(&str, Value)]) -> Vec<WriteCall> {
    let (calls, left) = plan_update(&get(kind), &desired_writes(values), &write_context()).unwrap();
    assert!(left.is_empty(), "{kind}: {left:?}");
    calls
}

fn icon_part(field: &str) -> FilePart {
    FilePart {
        field: field.into(),
        property: "icon".into(),
        path: "icon.png".into(),
    }
}

#[test]
fn experience_groups_visibility_and_all_device_flags_with_a_mask() {
    for (visibility, wire) in [("public", "PUBLIC"), ("private", "PRIVATE")] {
        let calls = update_calls(
            "experience",
            &[
                ("devices", json!(["desktop", "tablet", "vr"])),
                ("visibility", json!(visibility)),
            ],
        );
        assert_eq!(calls.len(), 1);
        let call = &calls[0];
        assert_eq!(call.target, "cloud");
        assert_eq!(call.op, "PATCH apis/cloud/v2/universes/{universeId}");
        assert_eq!(call.params, json!({
            "universeId": "42",
            "updateMask": "visibility,desktopEnabled,mobileEnabled,tabletEnabled,consoleEnabled,vrEnabled"
        }).as_object().unwrap().clone());
        assert_eq!(
            call.body,
            WriteBody::Json(json!({
                "visibility": wire, "desktopEnabled": true, "mobileEnabled": false,
                "tabletEnabled": true, "consoleEnabled": false, "vrEnabled": true,
            }))
        );
        assert_eq!(call.properties, ["visibility", "devices"]);
        assert!(!call.costs_robux);
    }
}

#[test]
fn experience_writes_legacy_enum_names_and_the_studio_write_field() {
    let calls = update_calls(
        "experience",
        &[
            ("genre", json!("building")),
            ("avatar.type", json!("r15")),
            ("studioAccessToApis", json!(true)),
        ],
    );
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target, "legacy");
    assert_eq!(
        calls[0].op,
        "PATCH develop/v2/universes/{universeId}/configuration"
    );
    assert_eq!(
        calls[0].params,
        json!({"universeId": "42"}).as_object().unwrap().clone()
    );
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({
            "genre": "Tutorial", "universeAvatarType": "MorphToR15", "studioAccessToApisAllowed": true
        }))
    );
}

#[test]
fn experience_selects_activate_and_deactivate_without_a_body() {
    for (active, target) in [(true, "activate"), (false, "deactivate")] {
        let calls = update_calls("experience", &[("active", json!(active))]);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].target, target);
        assert_eq!(
            calls[0].op,
            format!("POST develop/v1/universes/{{universeId}}/{target}")
        );
        assert_eq!(
            calls[0].params,
            json!({"universeId": "42"}).as_object().unwrap().clone()
        );
        assert_eq!(calls[0].body, WriteBody::None);
        assert_eq!(calls[0].properties, ["active"]);
    }
}

#[test]
fn experience_social_links_write_nested_objects_with_one_mask_field() {
    for link in [
        "facebook",
        "twitter",
        "youtube",
        "twitch",
        "discord",
        "robloxGroup",
        "guilded",
    ] {
        let field = format!("{link}SocialLink");
        let calls = update_calls(
            "experience",
            &[
                (&format!("socialLinks.{link}.title"), json!("Community")),
                (
                    &format!("socialLinks.{link}.uri"),
                    json!("https://example.com/community"),
                ),
            ],
        );
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].target, "cloud");
        assert_eq!(calls[0].params["updateMask"], field);
        assert_eq!(
            calls[0].body,
            WriteBody::Json(json!({
                (field): {"title": "Community", "uri": "https://example.com/community"}
            }))
        );
    }
}

#[test]
fn experience_groups_updates_in_target_order() {
    let calls = update_calls(
        "experience",
        &[
            ("teamCreate", json!(true)),
            ("archived", json!(false)),
            ("voiceChat", json!(true)),
        ],
    );
    assert_eq!(
        calls
            .iter()
            .map(|call| call.target.as_str())
            .collect::<Vec<_>>(),
        ["cloud", "legacy", "teamCreate"]
    );
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({"voiceChatEnabled": true}))
    );
    assert_eq!(calls[0].params["updateMask"], "voiceChatEnabled");
    assert_eq!(calls[1].body, WriteBody::Json(json!({"isArchived": false})));
    assert_eq!(calls[2].body, WriteBody::Json(json!({"isEnabled": true})));
    assert_eq!(
        calls[2].op,
        "PATCH develop/v1/universes/{universeId}/teamcreate"
    );
}

#[test]
fn place_groups_cloud_and_legacy_updates_and_publishes_raw_files() {
    let calls = update_calls(
        "place",
        &[
            ("file", json!("start.rbxl")),
            ("serverFill", json!("reservedSlots")),
            ("name", json!("Start")),
        ],
    );
    assert_eq!(
        calls
            .iter()
            .map(|call| call.target.as_str())
            .collect::<Vec<_>>(),
        ["main", "legacy", "publish"]
    );
    assert_eq!(
        calls[0].op,
        "PATCH apis/cloud/v2/universes/{universeId}/places/{placeId}"
    );
    assert_eq!(
        calls[0].params,
        json!({
            "universeId": "7", "placeId": "42", "updateMask": "displayName"
        })
        .as_object()
        .unwrap()
        .clone()
    );
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({"displayName": "Start"}))
    );
    assert_eq!(calls[1].op, "PATCH develop/v2/places/{placeId}");
    assert_eq!(
        calls[1].params,
        json!({"placeId": "42"}).as_object().unwrap().clone()
    );
    assert_eq!(
        calls[1].body,
        WriteBody::Json(json!({"socialSlotType": "Custom"}))
    );

    let publish = &calls[2];
    assert_eq!(
        publish.op,
        "POST apis/universes/v1/{universeId}/places/{placeId}/versions"
    );
    assert_eq!(
        publish.params,
        json!({
            "universeId": "7", "placeId": "42", "versionType": "Published"
        })
        .as_object()
        .unwrap()
        .clone()
    );
    assert_eq!(
        publish.body,
        WriteBody::Raw {
            property: "file".into(),
            path: "start.rbxl".into()
        }
    );
    assert_eq!(publish.identity_pointer.as_deref(), Some("/versionNumber"));
    assert_eq!(publish.properties, ["file"]);
    assert_eq!(
        update_calls("place", &[("file", json!("start.rbxl"))]),
        std::slice::from_ref(publish)
    );
}

#[test]
fn pass_and_product_create_multipart_fields_and_files_without_leftovers() {
    for (kind, op, id) in [
        (
            "pass",
            "POST apis/game-passes/v1/universes/{universeId}/game-passes",
            "/gamePassId",
        ),
        (
            "product",
            "POST apis/developer-products/v2/universes/{universeId}/developer-products",
            "/productId",
        ),
    ] {
        let (call, left) = plan_create(
            &get(kind),
            &desired_writes(&[
                ("icon", json!("icon.png")),
                ("price", json!(99)),
                ("name", json!("Item")),
            ]),
            &write_context(),
        )
        .unwrap();
        assert!(left.is_empty(), "{kind}: {left:?}");
        assert_eq!(call.target, "create");
        assert_eq!(call.op, op);
        assert_eq!(
            call.params,
            json!({"universeId": "7"}).as_object().unwrap().clone()
        );
        assert_eq!(call.id_pointer.as_deref(), Some(id));
        assert!(!call.costs_robux);
        assert_eq!(
            call.body,
            WriteBody::Multipart {
                fields: vec![
                    ("name".into(), "Item".into()),
                    ("price".into(), "99".into())
                ],
                files: vec![icon_part("imageFile")],
            }
        );
        assert_eq!(call.properties, ["name", "price", "icon"]);
    }
}

#[test]
fn pass_and_product_update_multipart_text_and_upload_icons_alone() {
    for (kind, op, parameter) in [
        (
            "pass",
            "PATCH apis/game-passes/v1/universes/{universeId}/game-passes/{gamePassId}",
            "gamePassId",
        ),
        (
            "product",
            "PATCH apis/developer-products/v2/universes/{universeId}/developer-products/{productId}",
            "productId",
        ),
    ] {
        let calls = update_calls(
            kind,
            &[
                ("price", json!(25)),
                ("forSale", json!(true)),
                ("regionalPricing", json!(false)),
            ],
        );
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].target, "main");
        assert_eq!(calls[0].op, op);
        assert_eq!(
            calls[0].params,
            json!({"universeId": "7", (parameter): "42"})
                .as_object()
                .unwrap()
                .clone()
        );
        assert_eq!(
            calls[0].body,
            WriteBody::Multipart {
                fields: vec![
                    ("isForSale".into(), "true".into()),
                    ("price".into(), "25".into()),
                    ("isManagedPricingEnabled".into(), "false".into())
                ],
                files: vec![],
            }
        );
        let icon = update_calls(kind, &[("icon", json!("icon.png"))]);
        assert_eq!(icon.len(), 1);
        assert_eq!(icon[0].target, "main");
        assert_eq!(icon[0].op, op);
        assert_eq!(icon[0].params, calls[0].params);
        assert_eq!(
            icon[0].body,
            WriteBody::Multipart {
                fields: vec![],
                files: vec![icon_part("imageFile")],
            }
        );
        assert_eq!(icon[0].properties, ["icon"]);
    }
}

#[test]
fn badge_create_has_free_quota_fixed_fields_and_the_purchase_guard() {
    let (call, left) = plan_create(
        &get("badge"),
        &desired_writes(&[
            ("name", json!("First")),
            ("enabled", json!(true)),
            ("icon", json!("icon.png")),
        ]),
        &write_context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(call.target, "create");
    assert_eq!(call.op, "POST badges/v1/universes/{universeId}/badges");
    assert_eq!(
        call.params,
        json!({"universeId": "7"}).as_object().unwrap().clone()
    );
    assert_eq!(call.id_pointer.as_deref(), Some("/id"));
    assert!(call.costs_robux);
    assert_eq!(
        call.body,
        WriteBody::Multipart {
            fields: vec![
                ("paymentSourceType".into(), "1".into()),
                ("expectedCost".into(), "0".into()),
                ("name".into(), "First".into()),
                ("isActive".into(), "true".into())
            ],
            files: vec![icon_part("files")],
        }
    );
}

#[test]
fn badge_updates_metadata_before_the_separate_icon_target() {
    let calls = update_calls(
        "badge",
        &[
            ("icon", json!("icon.png")),
            ("enabled", json!(false)),
            ("name", json!("First")),
        ],
    );
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].target, "main");
    assert_eq!(calls[0].op, "PATCH badges/v1/badges/{badgeId}");
    assert_eq!(
        calls[0].params,
        json!({"badgeId": "42"}).as_object().unwrap().clone()
    );
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({"name": "First", "enabled": false}))
    );
    assert_eq!(calls[1].target, "icon");
    assert_eq!(calls[1].op, "POST publish/v1/badges/{badgeId}/icon");
    assert_eq!(calls[1].params, calls[0].params);
    assert_eq!(
        calls[1].body,
        WriteBody::Multipart {
            fields: vec![],
            files: vec![icon_part("Files")],
        }
    );
    assert_eq!(
        update_calls("badge", &[("icon", json!("icon.png"))]),
        [calls[1].clone()]
    );
}

#[test]
fn removal_plans_disable_sales_or_the_badge() {
    for kind in ["pass", "product", "badge"] {
        let definition = get(kind);
        let RemoveDef::Set(values) = &definition.remove else {
            panic!("{kind} has no removal values");
        };
        let (calls, left) = plan_update(&definition, values, &write_context()).unwrap();
        assert!(left.is_empty());
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].target, "main");
        if kind == "badge" {
            assert_eq!(calls[0].body, WriteBody::Json(json!({"enabled": false})));
        } else {
            assert_eq!(
                calls[0].body,
                WriteBody::Multipart {
                    fields: vec![("isForSale".into(), "false".into())],
                    files: vec![],
                }
            );
        }
    }
}

#[test]
fn experience_reads_unset_cloud_fields_that_roblox_leaves_out_as_absent() {
    let mut cloud = cloud_universe();
    let Value::Object(map) = &mut cloud else {
        panic!("an object");
    };
    for key in [
        "privateServerPriceRobux",
        "facebookSocialLink",
        "twitterSocialLink",
        "youtubeSocialLink",
        "twitchSocialLink",
        "discordSocialLink",
        "robloxGroupSocialLink",
        "guildedSocialLink",
        "group",
    ] {
        map.remove(key);
    }
    let sources: Vec<_> = experience_sources()
        .into_iter()
        .map(|(n, v)| {
            if n == "cloud" {
                (n, cloud.clone())
            } else {
                (n, v)
            }
        })
        .collect();
    let observed = read(&get("experience"), &sources);
    let mut checked = 0;
    for (name, _) in &get("experience").properties {
        if name == "privateServers.price"
            || name == "owner.group"
            || name.starts_with("socialLinks.")
        {
            assert_eq!(value_of(&observed, name), Observed::Absent, "{name}");
            checked += 1;
        }
    }
    assert_eq!(checked, 16);
    assert_eq!(
        value_of(&observed, "owner.user"),
        Observed::Known(json!("users/1"))
    );
}

#[test]
fn experience_reads_a_missing_visibility_as_unknown() {
    let mut cloud = cloud_universe();
    let Value::Object(map) = &mut cloud else {
        panic!("an object");
    };
    map.remove("visibility");
    let mut sources = Sources::new();
    for (name, value) in experience_sources() {
        sources.insert(
            name,
            if name == "cloud" {
                cloud.clone()
            } else {
                value
            },
        );
    }
    let mut warnings = Warnings::new();
    let observed = observe(&get("experience"), &sources, "experience", &mut warnings);
    assert_eq!(value_of(&observed, "visibility"), Observed::Unknown);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let warning = warnings.iter().next().unwrap();
    assert_eq!(warning.pointer, "/visibility");
    assert_eq!(warning.found, "no such field");
}
