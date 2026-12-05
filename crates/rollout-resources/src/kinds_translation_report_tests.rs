//! Tests for the automatic translation reports: the quota and the eligibility of the experience, and
//! whether Roblox allows automatic translation into each language.
//!
//! All of them are read-only. Nothing here has been run against Roblox, so none is checked.

use rollout_lenient::Warnings;
use rollout_spec::Spec;
use serde_json::{Value, json};

use super::*;

const QUOTA: &str = "GET gameinternationalization/v1/automatic-translation/games/{gameId}/quota";
const FEATURE: &str =
    "GET gameinternationalization/v1/automatic-translation/games/{gameId}/feature-status";
const TARGETS: &str = "GET gameinternationalization/v1/automatic-translation/languages/{languageCode}/target-languages";

/// Each new experience property, with the source and pointer it reads and its type.
const EXPERIENCE: [(&str, &str, &str, bool); 8] = [
    (
        "translationQuota.monthly.remaining",
        "translationQuota",
        "/monthlyQuota/remaining",
        false,
    ),
    (
        "translationQuota.monthly.capacity",
        "translationQuota",
        "/monthlyQuota/capacity",
        false,
    ),
    (
        "translationQuota.monthly.previousRefresh",
        "translationQuota",
        "/monthlyQuota/previousRefreshDate",
        false,
    ),
    (
        "translationQuota.monthly.nextRefresh",
        "translationQuota",
        "/monthlyQuota/nextRefreshDate",
        true,
    ),
    (
        "translationQuota.bank.remaining",
        "translationQuota",
        "/bankQuota/remaining",
        false,
    ),
    (
        "translationQuota.bank.capacity",
        "translationQuota",
        "/bankQuota/capacity",
        false,
    ),
    (
        "translationEligibility.allowed",
        "translationFeature",
        "/isAutomaticTranslationAllowed",
        false,
    ),
    (
        "translationEligibility.switchesEnabled",
        "translationFeature",
        "/isAutomaticTranslationSwitchesUIEnabled",
        false,
    ),
];

fn experience() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/experience.yml")).unwrap()
}

fn language() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/language.yml")).unwrap()
}

fn quota_body() -> Value {
    json!({
        "monthlyQuota": {
            "previousRefreshDate": "2026-12-01T00:00:00Z",
            "nextRefreshDate": "2027-01-01T00:00:00Z",
            "remaining": 480,
            "capacity": 500
        },
        "bankQuota": {"remaining": 20, "capacity": 100}
    })
}

fn feature_body() -> Value {
    json!({
        "gameId": 100,
        "isAutomaticTranslationAllowed": true,
        "isAutomaticTranslationSwitchesUIEnabled": false
    })
}

fn sources(quota: Value, feature: Value) -> Sources {
    let mut sources = Sources::new();
    sources.insert("translationQuota", quota);
    sources.insert("translationFeature", feature);
    sources
}

fn value_of(out: &[(String, Observed)], name: &str) -> Observed {
    out.iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.clone())
        .unwrap()
}

#[test]
fn both_kinds_still_match_the_pinned_spec() {
    let spec = Spec::embedded().unwrap();
    assert_eq!(validate(&experience(), &spec), []);
    assert_eq!(validate(&language(), &spec), []);
}

#[test]
fn the_properties_are_read_only_untested_and_read_from_the_pointers_the_spec_names() {
    let d = experience();
    for (name, source, pointer, is_time) in EXPERIENCE {
        let property = d.property(name).unwrap();
        assert!(property.read_only, "{name}");
        assert!(property.write.is_empty(), "{name}");
        // Read live on the sandbox on 2026-12-05, but not the previous refresh (read as text since).
        let want_verified = if name.ends_with("previousRefresh") {
            Verified::Documented
        } else {
            Verified::Probed
        };
        assert_eq!(property.verified, want_verified, "{name}");
        assert!(!property.omitted_when_unset, "{name}");
        assert_eq!(
            property.read,
            [ReadRef {
                source: source.to_owned(),
                pointer: pointer.to_owned()
            }],
            "{name}"
        );
        let want = if name.ends_with("allowed") || name.ends_with("switchesEnabled") {
            PropertyKind::Boolean
        } else if name.ends_with("previousRefresh") {
            PropertyKind::String
        } else if is_time {
            PropertyKind::Time
        } else {
            PropertyKind::Integer
        };
        assert_eq!(property.kind, want, "{name}");
    }
    // The sources are optional reads of the documented operations, with the experience's ID.
    for (source, op) in [("translationQuota", QUOTA), ("translationFeature", FEATURE)] {
        let read = d.source(source).unwrap();
        assert_eq!(read.op, op);
        assert!(read.optional, "{source}");
    }
    let targets = language().source("targets").unwrap().clone();
    assert_eq!(targets.op, TARGETS);
    assert!(targets.optional);
    let allowed = language();
    let allowed = allowed.property("automaticTranslationAllowed").unwrap();
    assert!(allowed.read_only);
    assert!(allowed.write.is_empty());
    assert_eq!(allowed.verified, Verified::Documented);
    assert_eq!(allowed.kind, PropertyKind::Boolean);
    assert_eq!(
        allowed.read,
        [ReadRef {
            source: "targets".to_owned(),
            pointer: "/targetLanguages/[languageCode=$id]/isAutomaticTranslationAllowed".to_owned()
        }]
    );
}

#[test]
fn the_pinned_document_gives_these_fields_and_their_credentials_and_scope() {
    let spec = Spec::embedded().unwrap();
    let operation = |id: &str| spec.pointer(&spec.operation(id).unwrap().transports[0].pointer);
    for (id, cookie) in [(QUOTA, true), (FEATURE, true), (TARGETS, false)] {
        let op = operation(id).unwrap();
        let security = op["security"].to_string();
        assert!(security.contains("roblox-api-key"), "{id}");
        assert_eq!(security.contains("roblox-legacy-cookie"), cookie, "{id}");
        assert_eq!(
            op["x-roblox-scopes"][0]["name"],
            json!("universe.localization:read"),
            "{id}"
        );
    }
    let schema_of = |id: &str| {
        let op = operation(id).unwrap();
        spec.resolve(&op["responses"]["200"]["content"]["application/json"]["schema"])
            .clone()
    };
    let quota = schema_of(QUOTA);
    let monthly = spec.resolve(&quota["properties"]["monthlyQuota"]);
    let bank = spec.resolve(&quota["properties"]["bankQuota"]);
    for field in ["remaining", "capacity"] {
        assert_eq!(monthly["properties"][field]["type"], json!("integer"));
        assert_eq!(bank["properties"][field]["type"], json!("integer"));
    }
    for field in ["previousRefreshDate", "nextRefreshDate"] {
        assert_eq!(monthly["properties"][field]["format"], json!("date-time"));
        assert!(bank["properties"].get(field).is_none());
    }
    let feature = schema_of(FEATURE);
    for field in [
        "isAutomaticTranslationAllowed",
        "isAutomaticTranslationSwitchesUIEnabled",
    ] {
        assert_eq!(feature["properties"][field]["type"], json!("boolean"));
    }
    let targets = schema_of(TARGETS);
    let row = spec.resolve(&targets["properties"]["targetLanguages"]["items"]);
    assert_eq!(row["properties"]["languageCode"]["type"], json!("string"));
    assert_eq!(
        row["properties"]["isAutomaticTranslationAllowed"]["type"],
        json!("boolean")
    );
}

#[test]
fn a_response_shaped_as_the_spec_says_is_read_into_every_property() {
    let mut warnings = Warnings::new();
    let out = observe(
        &experience(),
        &sources(quota_body(), feature_body()),
        "experience",
        &mut warnings,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let has = |name: &str, value: Value| assert_eq!(value_of(&out, name), Observed::Known(value));
    has("translationQuota.monthly.remaining", json!(480));
    has("translationQuota.monthly.capacity", json!(500));
    has("translationQuota.bank.remaining", json!(20));
    has("translationQuota.bank.capacity", json!(100));
    has("translationEligibility.allowed", json!(true));
    has("translationEligibility.switchesEnabled", json!(false));
    for name in [
        "translationQuota.monthly.previousRefresh",
        "translationQuota.monthly.nextRefresh",
    ] {
        assert!(matches!(value_of(&out, name), Observed::Known(_)), "{name}");
    }
}

#[test]
fn a_missing_or_mistyped_field_makes_only_that_value_unknown_with_a_warning() {
    let quota = json!({
        "monthlyQuota": {"remaining": "many", "capacity": 500,
            "previousRefreshDate": {"at": 7}},
        "bankQuota": {"remaining": 20}
    });
    let feature = json!({"isAutomaticTranslationAllowed": "yes",
        "isAutomaticTranslationSwitchesUIEnabled": true});
    let mut warnings = Warnings::new();
    let out = observe(
        &experience(),
        &sources(quota, feature),
        "experience",
        &mut warnings,
    );
    for name in [
        "translationQuota.monthly.remaining",
        "translationQuota.monthly.previousRefresh",
        "translationQuota.monthly.nextRefresh",
        "translationQuota.bank.capacity",
        "translationEligibility.allowed",
    ] {
        assert_eq!(value_of(&out, name), Observed::Unknown, "{name}");
    }
    // The values beside them are still read.
    assert_eq!(
        value_of(&out, "translationQuota.monthly.capacity"),
        Observed::Known(json!(500))
    );
    assert_eq!(
        value_of(&out, "translationQuota.bank.remaining"),
        Observed::Known(json!(20))
    );
    assert_eq!(
        value_of(&out, "translationEligibility.switchesEnabled"),
        Observed::Known(json!(true))
    );
    assert_eq!(warnings.len(), 5, "{warnings:?}");
}

#[test]
fn a_failed_report_leaves_only_its_own_values_unknown() {
    let mut sources = Sources::new();
    sources.insert_failure("translationQuota", "HTTP 503: Feature is disabled");
    sources.insert("translationFeature", feature_body());
    let d = experience();
    let mut warnings = Warnings::new();
    let out = observe(&d, &sources, "experience", &mut warnings);
    for (name, source, _, _) in EXPERIENCE {
        let value = value_of(&out, name);
        if source == "translationQuota" {
            assert_eq!(value, Observed::Unknown, "{name}");
            let reason = read_failure(d.property(name).unwrap(), &sources).unwrap();
            assert!(reason.contains("503"), "{name}: {reason}");
        } else {
            assert!(matches!(value, Observed::Known(_)), "{name}");
        }
    }
}

fn targets_sources(id: &str, body: Value) -> Sources {
    let mut sources = Sources::new();
    sources.set_item_id(id);
    sources.insert("targets", body);
    sources
}

fn allowed(id: &str, body: Value) -> (Observed, Warnings) {
    let mut warnings = Warnings::new();
    let out = observe(
        &language(),
        &targets_sources(id, body),
        "languages",
        &mut warnings,
    );
    (value_of(&out, "automaticTranslationAllowed"), warnings)
}

fn targets_body() -> Value {
    json!({"sourceLanguage": "en", "targetLanguages": [
        {"languageCode": "es", "isAutomaticTranslationAllowed": true},
        {"languageCode": "tlh", "isAutomaticTranslationAllowed": false},
    ]})
}

#[test]
fn each_language_reads_its_own_row_of_the_allowed_list() {
    for (id, want) in [("es", true), ("tlh", false)] {
        let (value, warnings) = allowed(id, targets_body());
        assert_eq!(value, Observed::Known(json!(want)), "{id}");
        assert!(warnings.is_empty(), "{id}");
    }
}

#[test]
fn a_language_the_list_does_not_name_or_a_mistyped_flag_is_unknown_with_a_warning() {
    let (value, warnings) = allowed("fr", targets_body());
    assert_eq!(value, Observed::Unknown);
    assert_eq!(warnings.len(), 1);
    let (value, warnings) = allowed(
        "es",
        json!({"targetLanguages": [{"languageCode": "es", "isAutomaticTranslationAllowed": "maybe"}]}),
    );
    assert_eq!(value, Observed::Unknown);
    assert_eq!(warnings.len(), 1);
    let (value, warnings) = allowed("es", json!({"sourceLanguage": "en"}));
    assert_eq!(value, Observed::Unknown);
    assert_eq!(warnings.len(), 1);
}

#[test]
fn a_failed_allowed_list_leaves_only_that_value_unknown() {
    let mut sources = targets_sources("es", targets_body());
    sources.insert_failure("targets", "HTTP 403: forbidden");
    let d = language();
    let reason =
        read_failure(d.property("automaticTranslationAllowed").unwrap(), &sources).unwrap();
    assert!(reason.contains("403"), "{reason}");
    assert!(read_failure(d.property("name").unwrap(), &sources).is_none());
}

/// The quota as the sandbox answered on 2026-12-05: the previous refresh is .NET's minimum date with no zone, where no
/// refresh has happened, which is not RFC 3339.
#[test]
fn the_quota_as_roblox_answered_on_2026_12_05_is_read_into_every_property_with_no_warning() {
    let quota = json!({
        "monthlyQuota": {"previousRefreshDate": "0001-01-01T00:00:00",
            "nextRefreshDate": "2027-01-05T17:41:03.452Z", "remaining": 7, "capacity": 9},
        "bankQuota": {"remaining": 3, "capacity": 4}
    });
    let mut warnings = Warnings::new();
    let out = observe(
        &experience(),
        &sources(quota, feature_body()),
        "experience",
        &mut warnings,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(
        out.iter()
            .filter(|(name, _)| name.starts_with("translation"))
            .all(|(_, value)| matches!(value, Observed::Known(_)))
    );
    assert_eq!(
        value_of(&out, "translationQuota.monthly.previousRefresh"),
        Observed::Known(json!("0001-01-01T00:00:00"))
    );
    assert!(matches!(
        value_of(&out, "translationQuota.monthly.nextRefresh"),
        Observed::Known(_)
    ));
    assert_eq!(
        value_of(&out, "translationQuota.monthly.remaining"),
        Observed::Known(json!(7))
    );
    assert_eq!(
        value_of(&out, "translationQuota.bank.capacity"),
        Observed::Known(json!(4))
    );
}
