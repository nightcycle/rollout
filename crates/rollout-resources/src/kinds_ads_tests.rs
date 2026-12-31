//! Tests for the definitions of an ad campaign and of the image asset registered as a creative for
//! it: what each reads and writes, that a campaign spends money and is never replaced, and what the
//! pinned spec says of every field they use.
//!
//! Nothing here is run against Roblox.

use std::collections::BTreeSet;

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const CAMPAIGN_LIST: &str = "GET apis/ads-management/v1/campaigns";
const CAMPAIGN_READ: &str = "GET apis/ads-management/v1/campaigns/{id}";
const CAMPAIGN_CREATE: &str = "POST apis/ads-management/v1/campaigns";
const CAMPAIGN_UPDATE: &str = "PATCH apis/ads-management/v1/campaigns/{id}";
const CREATIVE_LIST: &str = "GET apis/ads-management/v1/creatives";
const CREATIVE_CREATE: &str = "POST apis/ads-management/v1/creatives";
const CREATIVE_UPDATE: &str = "PATCH apis/ads-management/v1/creatives/{id}";

fn campaign() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/ad-campaign.yml")).unwrap()
}

fn creative() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/ad-creative.yml")).unwrap()
}

fn context() -> ParamContext<'static> {
    ParamContext {
        id: Some("555"),
        experience_id: Some("100"),
        parent_id: Some("100"),
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

fn json_body(call: &WriteCall) -> &Value {
    match &call.body {
        WriteBody::Json(value) => value,
        other => panic!("expected a json body, got {other:?}"),
    }
}

fn names(d: &Definition) -> Vec<&str> {
    d.properties.iter().map(|(n, _)| n.as_str()).collect()
}

/// The names of the properties of `d` for which `test` holds.
fn those(d: &Definition, test: impl Fn(&PropertyDef) -> bool) -> Vec<&str> {
    d.properties
        .iter()
        .filter(|(_, p)| test(p))
        .map(|(n, _)| n.as_str())
        .collect()
}

fn writes_to(property: &PropertyDef, target: &str) -> bool {
    property.write.iter().any(|w| w.target == target)
}

/// A campaign as Roblox answers for one, with every field the kind reads.
fn campaign_body() -> Value {
    json!({
        "id": "555",
        "name": "Summer Sale",
        "objective": "PLAYS",
        "paymentType": "CREDIT_CARD",
        "billingAccountId": "7",
        "budget": {
            "type": "DAILY",
            "amountMicros": "5000000",
            "scheduledAmountMicros": "3000000",
            "scheduledEffectiveTime": "2026-12-02T08:00:00Z"
        },
        "schedule": {
            "startTime": "2027-01-01T00:00:00Z",
            "endTime": "2027-01-08T00:00:00Z",
            "durationInDays": 7
        },
        "status": "ACTIVE",
        "autoReloadAdCreditEnabled": true,
        "creativeAssetIds": ["111", "222"],
        "targeting": {"audienceType": "ALL_PLAYERS", "devices": ["PHONE"]},
        "video": {"source": "IMAGE_ONLY", "previewVideoAssetId": "999"},
        "deliveryStatus": "IN_REVIEW",
        "deliveryStatusReasons": ["SCHEDULED"],
        "createTime": "2026-12-01T00:00:00Z",
        "updateTime": "2026-12-01T00:00:00Z"
    })
}

// ----------------------------------------------------------------- both kinds

#[test]
fn both_match_the_pinned_spec() {
    let spec = Spec::embedded().unwrap();
    assert_eq!(validate(&campaign(), &spec), []);
    assert_eq!(validate(&creative(), &spec), []);
}

#[test]
fn they_are_built_in_after_the_group_event_kind_with_the_creatives_first() {
    let all = builtin().unwrap();
    let at = |kind: &str| all.iter().position(|d| d.kind == kind).unwrap();
    // A campaign names creatives, so the creatives are applied first in one run.
    assert_eq!(at("adCreative"), at("groupEvent") + 1);
    assert_eq!(at("adCampaign"), at("adCreative") + 1);
    assert_eq!(all[at("adCampaign")], campaign());
    assert_eq!(all[at("adCreative")], creative());
    assert_eq!(
        builtin_definition("adCampaign").unwrap().unwrap(),
        campaign()
    );
    assert_eq!(
        builtin_definition("adCreative").unwrap().unwrap(),
        creative()
    );
}

#[test]
fn nothing_is_marked_probed_or_verified_and_nothing_is_replaced_or_read_anonymously() {
    for d in [campaign(), creative()] {
        for (name, property) in &d.properties {
            assert_eq!(property.verified, Verified::Documented, "{}.{name}", d.kind);
            assert!(!property.recreate, "{}.{name}", d.kind);
        }
        assert!(d.read.iter().all(|(_, s)| !s.anonymous && !s.optional));
        assert!(d.list.as_ref().is_some_and(|l| !l.anonymous));
    }
}

// ------------------------------------------------------------------ campaign

#[test]
fn a_campaign_has_the_shape_the_file_says() {
    let d = campaign();
    assert_eq!(d.kind, "adCampaign");
    assert_eq!(d.section.as_deref(), Some("adCampaigns"));
    assert_eq!(d.parent.as_deref(), Some("experience"));
    // Roblox hands out the ID, so the label is the project's choice, made from the name.
    assert!(!d.id_is_label());
    assert!(!d.singleton && d.context.is_empty() && d.order.is_none());
    let label = d.label.as_ref().unwrap();
    assert!(label.fixed.is_empty());
    assert_eq!(
        label.from,
        Some(ReadRef {
            source: "item".to_owned(),
            pointer: "/name".to_owned()
        })
    );

    let list = d.list.as_ref().unwrap();
    assert_eq!(list.op, CAMPAIGN_LIST);
    assert_eq!(list.items, "/campaigns");
    assert_eq!(list.id, "/id");
    assert!(list.filters.is_empty() && list.except.is_empty());
    let page = list.page.as_ref().unwrap();
    assert_eq!(
        (page.param.as_str(), page.next.as_str()),
        ("pageToken", "/nextPageToken")
    );
    // The list is of this experience's campaigns, by one repeated parameter and not a comma list.
    let params = resolve_params(&list.params, &context()).unwrap();
    assert_eq!(
        Value::Object(params),
        json!({"targetUniverseIds": "100", "maxPageSize": 100})
    );

    let reads: Vec<(&str, &str)> = d
        .read
        .iter()
        .map(|(n, s)| (n.as_str(), s.op.as_str()))
        .collect();
    assert_eq!(reads, [("campaign", CAMPAIGN_READ)]);
    let params = resolve_params(&d.source("campaign").unwrap().params, &context()).unwrap();
    assert_eq!(Value::Object(params), json!({"id": "555"}));
}

#[test]
fn a_campaign_is_created_by_one_call_that_spends_money_with_a_key_and_the_experience() {
    let d = campaign();
    let create = d.create.as_ref().unwrap();
    assert_eq!(create.op, CAMPAIGN_CREATE);
    assert_eq!(create.body, BodyKind::Json);
    assert_eq!(create.id.as_deref(), Some("/id"));
    assert!(create.spends_money);
    assert!(!create.costs_robux);
    assert!(create.params.is_empty());
    let fixed: Vec<(&str, &ParamValue, bool)> = create
        .fixed
        .iter()
        .map(|(pointer, f)| (pointer.as_str(), &f.value, f.integer))
        .collect();
    // The spec types the experience as text, so it is sent as text.
    assert_eq!(
        fixed,
        [
            ("/targetUniverseId", &ParamValue::ExperienceId, false),
            ("/idempotencyKey", &ParamValue::Idempotency, false)
        ]
    );
    // No update call spends money by its target, and a call that does is one of its properties'.
    assert!(d.update.iter().all(|(_, t)| !t.spends_money));
}

/// Round 14, fix 1. This was `a_campaign_is_updated_by_patch_in_four_calls_the_status_first_and_the_budget_next`:
/// the resume was written by the status call, so a resume went first. It has a call of its own now,
/// which goes after every other.
#[test]
fn a_campaign_is_updated_by_patch_in_five_calls_the_status_first_and_the_resume_after_all() {
    let d = campaign();
    let updates: Vec<(&str, &str, BodyKind, bool)> = d
        .update
        .iter()
        .map(|(n, t)| (n.as_str(), t.op.as_str(), t.body, t.mask.is_some()))
        .collect();
    // The calls go out in the order the targets are written under `update` (`update_targets`
    // sorts by it), so the status, written first, is sent ahead of every other call of the
    // campaign: a pause is not held up by one of them being refused or held. The budget and the
    // automatic reload of credit come straight after it (round 13, fix 6): a person cuts them to
    // stop spending, and a schedule change that Roblox refuses (it allows one only before the
    // campaign starts) used to refuse the cut in the same call, on every run, while the campaign
    // spent. What costs nothing comes next, and the schedule and the creatives after it. The resume
    // is written last, and says it goes after every other call all the same: `after-all`.
    assert_eq!(
        updates,
        [
            ("status", CAMPAIGN_UPDATE, BodyKind::Json, false),
            ("budget", CAMPAIGN_UPDATE, BodyKind::Json, false),
            ("main", CAMPAIGN_UPDATE, BodyKind::Json, false),
            ("money", CAMPAIGN_UPDATE, BodyKind::Json, false),
            ("resume", CAMPAIGN_UPDATE, BodyKind::Json, false)
        ]
    );
    for (_, target) in &d.update {
        assert!(!target.whole && target.fixed.is_empty() && target.wait.is_none());
    }
    // Only the resume goes after the others, and it says what going first would do.
    let after_all: Vec<(&str, &str)> = d
        .update
        .iter()
        .filter_map(|(n, t)| t.after_all.as_deref().map(|why| (n.as_str(), why)))
        .collect();
    assert_eq!(
        after_all,
        [("resume", "resuming first would spend on the old values")]
    );
}

/// Round 16, fix 1: a campaign cannot be created paused, so its pause is an update after the create,
/// and the pause is the one call that goes out even when the save of the new campaign's ID failed.
/// Nothing that commits money does (the definition could not load if one did).
#[test]
fn only_the_pause_goes_out_when_the_save_of_a_new_campaigns_id_failed() {
    let d = campaign();
    let unsaved: Vec<&str> = d
        .update
        .iter()
        .filter(|(_, target)| target.even_if_unsaved)
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(unsaved, ["status"]);
    // The properties it takes: the status when it is `paused`, and nothing else.
    assert!(goes_out_unsaved(&d, "status", &json!("paused")));
    assert!(!goes_out_unsaved(&d, "status", &json!("active")));
    for (name, value) in [
        ("name", json!("Autumn Sale")),
        ("budget.amountMicros", json!("3000000")),
        ("schedule.durationInDays", json!(14)),
        ("creativeAssetIds", json!(["111"])),
        ("autoReloadAdCreditEnabled", json!(true)),
        ("video.source", json!("imageOnly")),
    ] {
        assert!(!goes_out_unsaved(&d, name, &value), "{name}");
    }
    // And it commits no money: the call is not `spends-money`, and nothing marked `money` is
    // written to it by a value that money names.
    let status = d.property("status").unwrap();
    assert!(!status.commits_money(&json!("paused")));
    // A property that is not there is not sent.
    assert!(!goes_out_unsaved(&d, "noSuchProperty", &json!(1)));
}

/// Round 14, fix 1: the value of the status chooses the call. A pause is written by `status`, a
/// resume by `resume`, each at `/status` of its body, and nothing else writes the status.
#[test]
fn the_status_chooses_between_a_pause_and_a_resume_by_its_value() {
    let d = campaign();
    let status = d.property("status").unwrap();
    assert!(status.write.is_empty());
    let chosen: Vec<(Value, &str, &str)> = status
        .write_when
        .iter()
        .map(|(key, to)| (key.clone(), to.target.as_str(), to.pointer.as_str()))
        .collect();
    assert_eq!(
        chosen,
        [
            (json!("paused"), "status", "/status"),
            (json!("active"), "resume", "/status")
        ]
    );
    assert_eq!(status.write_targets(), ["status", "resume"]);
    // What commits money is the value the list names, whichever call it chooses.
    assert_eq!(status.money, Money::To(vec!["active".to_owned()]));
    // The definition satisfies the contract with all of it.
    assert_eq!(validate(&d, &Spec::embedded().unwrap()), []);
}

#[test]
fn removing_a_campaign_cancels_it_by_a_patch_that_says_so_and_warns_that_it_is_permanent() {
    let d = campaign();
    let RemoveDef::Call(remove) = &d.remove else {
        panic!("removal is a call, found {:?}", d.remove);
    };
    assert_eq!(remove.op, CAMPAIGN_UPDATE);
    assert_eq!(remove.body, BodyKind::Json);
    assert!(!remove.spends_money && !remove.costs_robux);
    let call = plan_remove(&d, &context()).unwrap().unwrap();
    assert_eq!(call.target, "remove");
    assert_eq!(call.params["id"], json!("555"));
    // Only the status goes: Roblox refuses a request that names a field it cannot change.
    assert_eq!(json_body(&call), &json!({"status": "CANCELLED"}));
    assert!(!call.spends_money);
    let caution = remove.caution.as_deref().unwrap();
    assert!(caution.starts_with("Roblox's document says"), "{caution}");
    assert!(caution.contains("permanent"), "{caution}");
    assert!(caution.contains("cannot be undone"), "{caution}");
}

#[test]
fn a_campaigns_properties_are_these_in_this_order() {
    let d = campaign();
    assert_eq!(
        names(&d),
        [
            "name",
            "objective",
            "paymentType",
            "billingAccountId",
            "budget.type",
            "budget.amountMicros",
            "schedule.startTime",
            "schedule.durationInDays",
            "status",
            "autoReloadAdCreditEnabled",
            "creativeAssetIds",
            "targeting",
            "video.source",
            "deliveryStatus"
        ]
    );
    let kind = |name: &str| coverage_type(d.property(name).unwrap());
    assert_eq!(kind("name"), "string");
    assert_eq!(kind("objective"), "enum");
    assert_eq!(kind("budget.amountMicros"), "string");
    assert_eq!(kind("schedule.startTime"), "time");
    assert_eq!(kind("schedule.durationInDays"), "integer");
    assert_eq!(kind("autoReloadAdCreditEnabled"), "boolean");
    assert_eq!(kind("creativeAssetIds"), "json");
    assert_eq!(kind("targeting"), "json");
}

fn coverage_type(property: &PropertyDef) -> &'static str {
    match property.kind {
        PropertyKind::String => "string",
        PropertyKind::Integer => "integer",
        PropertyKind::Boolean => "boolean",
        PropertyKind::Time => "time",
        PropertyKind::Json => "json",
        PropertyKind::Enum { .. } => "enum",
        _ => "other",
    }
}

/// Round 12, fix 1. This was `only_the_budget_the_automatic_reload_and_a_resume_commit_money`,
/// which pinned the rule that a change to the schedule or to the creatives needs no flag. It does:
/// a start moved earlier, a campaign made to run with no end and an ad added all make a campaign
/// spend sooner or more.
#[test]
fn the_budget_the_reload_the_schedule_the_creatives_and_a_resume_commit_money() {
    let d = campaign();
    // `money: true`: a change to any of them, whichever way it goes.
    assert_eq!(
        those(&d, |p| p.money == Money::Always),
        [
            "budget.amountMicros",
            "schedule.startTime",
            "schedule.durationInDays",
            "autoReloadAdCreditEnabled",
            "creativeAssetIds"
        ]
    );
    // The status is the other, only when it is set to `active`: that runs or resumes the campaign
    // and raises its spend, and pausing it saves money (round 11, fix 5).
    assert_eq!(
        d.property("status").unwrap().money,
        Money::To(vec!["active".to_owned()])
    );
    assert_eq!(
        those(&d, |p| p.money.is_marked()),
        [
            "budget.amountMicros",
            "schedule.startTime",
            "schedule.durationInDays",
            "status",
            "autoReloadAdCreditEnabled",
            "creativeAssetIds"
        ]
    );
    // What commits money is written by update calls of its own, and nothing else is: the budget and
    // the automatic reload by `budget`, the schedule and the creatives by `money`. Each is still
    // `money: true`, so a call that carries one is held unless `--allow-spending` is given.
    assert_eq!(
        those(&d, |p| writes_to(p, "budget")),
        ["budget.amountMicros", "autoReloadAdCreditEnabled"]
    );
    assert_eq!(
        those(&d, |p| writes_to(p, "money")),
        [
            "schedule.startTime",
            "schedule.durationInDays",
            "creativeAssetIds"
        ]
    );
    for (name, call) in [
        ("budget.amountMicros", "budget"),
        ("autoReloadAdCreditEnabled", "budget"),
        ("schedule.startTime", "money"),
        ("schedule.durationInDays", "money"),
        ("creativeAssetIds", "money"),
    ] {
        let p = d.property(name).unwrap();
        assert_eq!(p.write.len(), 2, "{name}");
        assert!(
            writes_to(p, "create") && writes_to(p, call) && !writes_to(p, "main"),
            "{name}"
        );
        assert!(
            p.money == Money::Always,
            "{name} stays money: a change to it is held without the flag"
        );
    }
    // What costs nothing is the name and the video setting, and they go through `main` alone.
    assert_eq!(
        those(&d, |p| writes_to(p, "main")),
        ["name", "video.source"]
    );
    assert!(
        those(&d, |p| writes_to(p, "main") && p.money.is_marked()).is_empty(),
        "nothing that commits money is in the call that is not held"
    );
}

#[test]
fn what_is_fixed_when_a_campaign_is_created_is_written_to_the_create_alone() {
    let d = campaign();
    for name in [
        "objective",
        "paymentType",
        "billingAccountId",
        "budget.type",
        "targeting",
    ] {
        let p = d.property(name).unwrap();
        assert_eq!(p.write_targets(), ["create"], "{name}");
        assert!(!p.read.is_empty(), "{name}");
    }
    // A status is not taken by a create, and is written by an update of its own: a pause by one, a
    // resume by another.
    assert_eq!(
        d.property("status").unwrap().write_targets(),
        ["status", "resume"]
    );
    // What an update can change without committing money goes through `main`...
    for name in ["name", "video.source"] {
        let p = d.property(name).unwrap();
        assert!(writes_to(p, "create") && writes_to(p, "main"), "{name}");
    }
    // ...and the rest through `budget` and `money`, which are held unless `--allow-spending` is
    // given.
    for name in ["budget.amountMicros", "autoReloadAdCreditEnabled"] {
        let p = d.property(name).unwrap();
        assert!(writes_to(p, "create") && writes_to(p, "budget"), "{name}");
    }
    for name in [
        "schedule.startTime",
        "schedule.durationInDays",
        "creativeAssetIds",
    ] {
        let p = d.property(name).unwrap();
        assert!(writes_to(p, "create") && writes_to(p, "money"), "{name}");
    }
}

#[test]
fn the_creatives_are_add_only_and_the_budget_is_scheduled() {
    let d = campaign();
    assert_eq!(those(&d, |p| p.add_only), ["creativeAssetIds"]);
    assert!(d.property("creativeAssetIds").unwrap().default.is_none());
    assert_eq!(
        those(&d, |p| p.scheduled.is_some()),
        ["budget.amountMicros"]
    );
    let budget = d.property("budget.amountMicros").unwrap();
    assert_eq!(
        budget.scheduled,
        Some(ReadRef {
            source: "campaign".to_owned(),
            pointer: "/budget/scheduledAmountMicros".to_owned()
        })
    );
    assert_eq!(
        budget.scheduled_at,
        Some(ReadRef {
            source: "campaign".to_owned(),
            pointer: "/budget/scheduledEffectiveTime".to_owned()
        })
    );
}

/// Round 12, fix 6: Roblox types an asset ID as decimal text in the request that adds one and in the
/// campaign that holds them, and YAML reads an unquoted `111` as a number.
#[test]
fn the_creative_ids_are_a_list_of_text_that_a_whole_number_is_turned_into() {
    let d = campaign();
    assert_eq!(those(&d, |p| p.text_elements), ["creativeAssetIds"]);
    let creatives = d.property("creativeAssetIds").unwrap();
    let normalize = |value: Value| normalize_desired("creativeAssetIds", creatives, &value);
    assert_eq!(normalize(json!([111])), Ok(json!(["111"])));
    assert_eq!(
        normalize(json!([111, "222", 3.0])),
        Ok(json!(["111", "222", "3"]))
    );
    assert_eq!(normalize(json!([])), Ok(json!([])));
    for refused in [json!([1.5]), json!([{}]), json!([true]), json!([null])] {
        let message = normalize(refused.clone()).unwrap_err();
        assert!(
            message.starts_with("element 0: expected text or a whole number"),
            "{refused}: {message}"
        );
    }
    // A list of text is a list: a bare ID is not one.
    assert!(normalize(json!("111")).is_err());
    // What Roblox returns is read as text too, so that a number there equals the text here.
    let mut body = campaign_body();
    body["creativeAssetIds"] = json!([111, "222"]);
    let mut sources = Sources::new();
    sources.insert("campaign", body);
    let mut warnings = Warnings::new();
    let read = observe(&d, &sources, "adCampaigns.summer", &mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        read.iter()
            .find(|(n, _)| n == "creativeAssetIds")
            .unwrap()
            .1,
        Observed::Known(json!(["111", "222"]))
    );
}

/// Round 12, fix 2: a campaign is never deleted, and a retried cancel succeeds, so a 404 to a cancel
/// is not the campaign being gone. The creative's archive keeps the behaviour every kind has.
#[test]
fn a_cancel_answered_404_is_not_taken_as_the_campaign_being_gone() {
    let d = campaign();
    let RemoveDef::Call(remove) = &d.remove else {
        panic!("removal is a call, found {:?}", d.remove);
    };
    let sentence = remove.not_found_is_not_gone.as_deref().unwrap();
    assert!(sentence.starts_with("Roblox's document says"), "{sentence}");
    assert!(sentence.contains("a retried cancel succeeds"), "{sentence}");
    assert!(sentence.contains("can't manage it"), "{sentence}");
    assert!(sentence.contains("was not cancelled"), "{sentence}");
    // Nothing else in either kind says so.
    let RemoveDef::Call(archive) = &creative().remove else {
        panic!("removal is a call");
    };
    assert_eq!(archive.not_found_is_not_gone, None);
    assert!(
        d.update
            .iter()
            .all(|(_, target)| target.not_found_is_not_gone.is_none())
    );
    assert!(d.create.as_ref().unwrap().not_found_is_not_gone.is_none());
}

#[test]
fn the_delivery_status_is_reported_and_never_written() {
    let d = campaign();
    assert_eq!(those(&d, |p| p.read_only), ["deliveryStatus"]);
    assert!(
        d.property("deliveryStatus")
            .unwrap()
            .write_targets()
            .is_empty()
    );
}

#[test]
fn the_status_can_be_set_to_run_or_pause_and_reads_cancelled_without_being_able_to_write_it() {
    let d = campaign();
    let PropertyKind::Enum { values } = &d.property("status").unwrap().kind else {
        panic!("status is an enum");
    };
    let table: Vec<(&str, &str, bool)> = values
        .iter()
        .map(|v| (v.name.as_str(), v.wire.as_str(), v.read_only))
        .collect();
    assert_eq!(
        table,
        [
            ("active", "ACTIVE", false),
            ("paused", "PAUSED", false),
            ("cancelled", "CANCELLED", true)
        ]
    );
    let status = d.property("status").unwrap();
    assert_eq!(
        normalize_desired("status", status, &json!("paused")),
        Ok(json!("paused"))
    );
    assert_eq!(
        normalize_desired("status", status, &json!("cancelled")),
        Err("cancelled is set by Roblox and cannot be written".to_owned())
    );
}

#[test]
fn the_objective_reads_every_value_roblox_reports_and_writes_the_three_it_takes() {
    let d = campaign();
    let objective = d.property("objective").unwrap();
    let PropertyKind::Enum { values } = &objective.kind else {
        panic!("objective is an enum");
    };
    let writable: Vec<&str> = values
        .iter()
        .filter(|v| !v.read_only)
        .map(|v| v.wire.as_str())
        .collect();
    assert_eq!(writable, ["PLAYS", "ENGAGEMENT", "ROBUX_SPEND"]);
    let read_only: Vec<&str> = values
        .iter()
        .filter(|v| v.read_only)
        .map(|v| v.wire.as_str())
        .collect();
    assert_eq!(
        read_only,
        ["AWARENESS", "REACH", "VIDEO_VIEWS", "HIGH_VALUE_ACTION"]
    );
    assert!(normalize_desired("objective", objective, &json!("awareness")).is_err());
    assert_eq!(
        normalize_desired("objective", objective, &json!("robuxSpend")),
        Ok(json!("robuxSpend"))
    );
}

#[test]
fn what_the_spec_and_its_prose_disagree_on_or_leave_open_carries_a_doubt() {
    let d = campaign();
    assert_eq!(
        those(&d, |p| p.doubt.is_some()),
        [
            "schedule.startTime",
            "schedule.durationInDays",
            "status",
            "targeting",
            "video.source"
        ]
    );
    for name in ["schedule.startTime", "schedule.durationInDays"] {
        let doubt = d.property(name).unwrap().doubt.as_deref().unwrap();
        assert!(
            doubt.contains("before the campaign starts"),
            "{name}: {doubt}"
        );
    }
    let targeting = d.property("targeting").unwrap().doubt.as_deref().unwrap();
    assert!(targeting.contains("update schema lists"), "{targeting}");
    assert!(targeting.contains("fixed after creation"), "{targeting}");
    let status = d.property("status").unwrap().doubt.as_deref().unwrap();
    assert!(status.contains("created paused"), "{status}");
}

#[test]
fn the_budget_the_reload_and_the_resuming_say_what_else_a_change_does() {
    let d = campaign();
    assert_eq!(
        those(&d, |p| p.caution.is_some()),
        ["budget.amountMicros", "status", "autoReloadAdCreditEnabled"]
    );
    let budget = d
        .property("budget.amountMicros")
        .unwrap()
        .caution
        .as_deref()
        .unwrap();
    assert!(budget.contains("next midnight"), "{budget}");
    let reload = d
        .property("autoReloadAdCreditEnabled")
        .unwrap()
        .caution
        .as_deref()
        .unwrap();
    assert!(reload.contains("reloaded automatically"), "{reload}");
    // Setting a status of ACTIVE spends: the guard on spending holds it, the caution is shown with
    // it, and pausing is not held.
    let status = d.property("status").unwrap().caution.as_deref().unwrap();
    assert!(status.contains("ACTIVE"), "{status}");
    assert!(status.contains("resumes the campaign"), "{status}");
    let property = d.property("status").unwrap();
    assert!(property.commits_money(&json!("active")));
    assert!(!property.commits_money(&json!("paused")));
}

#[test]
fn a_campaign_reads_as_the_project_would_write_it() {
    let d = campaign();
    let mut sources = Sources::new();
    sources.insert("campaign", campaign_body());
    let mut warnings = Warnings::new();
    let read = observe(&d, &sources, "adCampaigns.summer", &mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    let found = |name: &str| {
        read.iter()
            .find(|(n, _)| n == name)
            .map(|(_, o)| o.clone())
            .unwrap()
    };
    let known = |value: Value| Observed::Known(value);
    assert_eq!(found("name"), known(json!("Summer Sale")));
    assert_eq!(found("objective"), known(json!("plays")));
    assert_eq!(found("paymentType"), known(json!("creditCard")));
    assert_eq!(found("billingAccountId"), known(json!("7")));
    assert_eq!(found("budget.type"), known(json!("daily")));
    assert_eq!(found("budget.amountMicros"), known(json!("5000000")));
    assert_eq!(
        found("schedule.startTime"),
        known(json!("2027-01-01T00:00:00Z"))
    );
    assert_eq!(found("schedule.durationInDays"), known(json!(7)));
    assert_eq!(found("status"), known(json!("active")));
    assert_eq!(found("autoReloadAdCreditEnabled"), known(json!(true)));
    assert_eq!(found("creativeAssetIds"), known(json!(["111", "222"])));
    assert_eq!(
        found("targeting"),
        known(json!({"audienceType": "ALL_PLAYERS", "devices": ["PHONE"]}))
    );
    assert_eq!(found("video.source"), known(json!("imageOnly")));
    assert_eq!(found("deliveryStatus"), known(json!("inReview")));
    // Every value a campaign can read as is a name; a cancelled one reads as such.
    let mut cancelled = campaign_body();
    cancelled["status"] = json!("CANCELLED");
    let mut sources = Sources::new();
    sources.insert("campaign", cancelled);
    let read = observe(&d, &sources, "adCampaigns.summer", &mut warnings);
    assert_eq!(
        read.iter().find(|(n, _)| n == "status").unwrap().1,
        known(json!("cancelled"))
    );
}

#[test]
fn a_campaign_made_before_the_video_setting_existed_reads_it_as_not_set() {
    let d = campaign();
    let mut body = campaign_body();
    body.as_object_mut().unwrap().remove("video");
    let mut sources = Sources::new();
    sources.insert("campaign", body);
    let mut warnings = Warnings::new();
    let read = observe(&d, &sources, "adCampaigns.summer", &mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        read.iter().find(|(n, _)| n == "video.source").unwrap().1,
        Observed::Absent
    );
}

#[test]
fn a_create_is_one_call_with_every_value_the_project_gives_and_a_place_for_the_key() {
    let d = campaign();
    let (call, left) = plan_create(
        &d,
        &desired(&[
            ("name", json!("Summer Sale")),
            ("objective", json!("plays")),
            ("paymentType", json!("creditCard")),
            ("budget.type", json!("daily")),
            ("budget.amountMicros", json!("5000000")),
            ("schedule.startTime", json!("2027-01-01T00:00:00Z")),
            ("schedule.durationInDays", json!(7)),
            ("status", json!("paused")),
            ("autoReloadAdCreditEnabled", json!(true)),
            ("creativeAssetIds", json!(["111"])),
            ("targeting", json!({"devices": ["PHONE"]})),
            ("video.source", json!("previewVideo")),
        ]),
        &context(),
    )
    .unwrap();
    // The status is the one value a create cannot take: an update writes it afterwards.
    assert_eq!(left, ["status"]);
    assert!(call.spends_money);
    assert_eq!(call.idempotency.as_deref(), Some("/idempotencyKey"));
    assert_eq!(
        json_body(&call),
        &json!({
            "targetUniverseId": "100",
            "idempotencyKey": null,
            "name": "Summer Sale",
            "objective": "PLAYS",
            "paymentType": "CREDIT_CARD",
            "budget": {"type": "DAILY", "amountMicros": "5000000"},
            "schedule": {"startTime": "2027-01-01T00:00:00Z", "durationInDays": 7},
            "autoReloadAdCreditEnabled": true,
            "creativeAssetIds": ["111"],
            "targeting": {"devices": ["PHONE"]},
            "video": {"source": "PREVIEW_VIDEO"}
        })
    );
}

#[test]
fn a_create_without_what_roblox_requires_is_skipped_by_the_plan_not_sent() {
    let d = campaign();
    let (call, _) =
        plan_create(&d, &desired(&[("name", json!("Summer Sale"))]), &context()).unwrap();
    let missing: BTreeSet<String> = missing_required(&call, &Spec::embedded().unwrap())
        .into_iter()
        .map(|m| m.pointer)
        .collect();
    for field in [
        "/objective",
        "/paymentType",
        "/budget",
        "/schedule",
        "/creativeAssetIds",
    ] {
        assert!(missing.contains(field), "{field} in {missing:?}");
    }
    // The experience and the key are the definition's own.
    assert!(!missing.contains("/targetUniverseId"));
}

#[test]
fn an_update_sends_the_status_first_the_budget_next_then_what_costs_nothing_then_the_rest() {
    let d = campaign();
    let (calls, left) = plan_update(
        &d,
        &desired(&[
            ("name", json!("Autumn Sale")),
            ("budget.amountMicros", json!("7000000")),
            ("autoReloadAdCreditEnabled", json!(true)),
            ("schedule.durationInDays", json!(14)),
            ("creativeAssetIds", json!(["222"])),
            ("status", json!("paused")),
        ]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    let shown: Vec<(&str, bool, Value)> = calls
        .iter()
        .map(|c| (c.target.as_str(), c.spends_money, json_body(c).clone()))
        .collect();
    // The status alone and first, then the budget and the reload alone, which a person changes to
    // stop spending, then the name, which costs nothing, then the schedule and the creatives.
    // Everything but the status and the name commits money, which a run without `--allow-spending`
    // holds, each call as one.
    assert_eq!(
        shown,
        [
            ("status", false, json!({"status": "PAUSED"})),
            (
                "budget",
                true,
                json!({"budget": {"amountMicros": "7000000"}, "autoReloadAdCreditEnabled": true})
            ),
            ("main", false, json!({"name": "Autumn Sale"})),
            (
                "money",
                true,
                json!({"schedule": {"durationInDays": 14}, "creativeAssetIds": ["222"]})
            ),
        ]
    );
    assert!(calls.iter().all(|c| c.params["id"] == json!("555")));
    assert!(calls.iter().all(|c| c.op == CAMPAIGN_UPDATE));
}

#[test]
fn a_budget_alone_is_one_call_that_spends_money_and_carries_nothing_else() {
    let d = campaign();
    let (calls, left) = plan_update(
        &d,
        &desired(&[("budget.amountMicros", json!("3000000"))]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].target, "budget");
    assert!(calls[0].spends_money);
    assert_eq!(
        json_body(&calls[0]),
        &json!({"budget": {"amountMicros": "3000000"}})
    );
}

/// Round 14, fix 1. This was `a_resume_is_a_call_of_its_own_that_spends_and_a_pause_is_one_that_does_not`,
/// which pinned the resume before the rename. It is still a call of its own, held on its own, and
/// it goes after the rename now.
#[test]
fn a_resume_is_a_call_of_its_own_that_spends_and_goes_last_and_a_pause_is_one_that_does_not() {
    let d = campaign();
    let (calls, left) = plan_update(
        &d,
        &desired(&[("name", json!("Autumn Sale")), ("status", json!("active"))]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    let shown: Vec<(&str, bool, Value)> = calls
        .iter()
        .map(|c| (c.target.as_str(), c.spends_money, json_body(c).clone()))
        .collect();
    // The resume is held on its own: the rename beside it is not held with it, and goes first.
    assert_eq!(
        shown,
        [
            ("main", false, json!({"name": "Autumn Sale"})),
            ("resume", true, json!({"status": "ACTIVE"})),
        ]
    );
    // A pause beside the same rename goes first, and is not held.
    let (calls, left) = plan_update(
        &d,
        &desired(&[("name", json!("Autumn Sale")), ("status", json!("paused"))]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    let shown: Vec<(&str, bool, Value)> = calls
        .iter()
        .map(|c| (c.target.as_str(), c.spends_money, json_body(c).clone()))
        .collect();
    assert_eq!(
        shown,
        [
            ("status", false, json!({"status": "PAUSED"})),
            ("main", false, json!({"name": "Autumn Sale"})),
        ]
    );
    // Every kind of change at once: the pause is first, and so would a resume be last.
    let everything = |status: &str| {
        let (calls, _) = plan_update(
            &d,
            &desired(&[
                ("creativeAssetIds", json!(["222"])),
                ("schedule.durationInDays", json!(14)),
                ("name", json!("Autumn Sale")),
                ("autoReloadAdCreditEnabled", json!(true)),
                ("budget.amountMicros", json!("3000000")),
                ("status", json!(status)),
            ]),
            &context(),
        )
        .unwrap();
        calls
            .iter()
            .map(|c| c.target.clone())
            .collect::<Vec<String>>()
    };
    assert_eq!(everything("paused"), ["status", "budget", "main", "money"]);
    assert_eq!(everything("active"), ["budget", "main", "money", "resume"]);
}

// ------------------------------------------------------------------ creative

#[test]
fn a_creative_has_the_shape_the_file_says() {
    let d = creative();
    assert_eq!(d.kind, "adCreative");
    assert_eq!(d.section.as_deref(), Some("adCreatives"));
    assert_eq!(d.parent.as_deref(), Some("experience"));
    // The asset's ID is the label, as written.
    assert!(d.id_is_label());
    assert_eq!(d.example_label.as_deref(), Some("1234567890"));
    assert!(d.read.is_empty() && d.update.is_empty() && d.context.is_empty());
    let list = d.list.as_ref().unwrap();
    assert_eq!(list.op, CREATIVE_LIST);
    assert_eq!(list.items, "/creatives");
    // The ID that paths take is the asset's, not the registration's UUID.
    assert_eq!(list.id, "/assetId");
    let page = list.page.as_ref().unwrap();
    assert_eq!(
        (page.param.as_str(), page.next.as_str()),
        ("pageToken", "/nextPageToken")
    );
    let params = resolve_params(&list.params, &context()).unwrap();
    assert_eq!(
        Value::Object(params),
        json!({"universeId": "100", "isArchived": false, "maxPageSize": 500})
    );
}

#[test]
fn a_creative_is_registered_with_its_asset_and_the_experience_and_spends_nothing() {
    let d = creative();
    let create = d.create.as_ref().unwrap();
    assert_eq!(create.op, CREATIVE_CREATE);
    assert_eq!(create.body, BodyKind::Json);
    assert!(create.id.is_none() && !create.spends_money && !create.costs_robux);
    let (call, left) = plan_create(&d, &[], &context()).unwrap();
    assert!(left.is_empty());
    // The asset is the label, which is the ID here, and both go as the text the spec says.
    assert_eq!(
        json_body(&call),
        &json!({"assetId": "555", "universeId": "100"})
    );
    assert!(!call.spends_money && call.idempotency.is_none());
}

#[test]
fn removing_a_creative_archives_it_with_the_flag_alone_and_warns_of_a_conflict() {
    let d = creative();
    let RemoveDef::Call(remove) = &d.remove else {
        panic!("removal is a call, found {:?}", d.remove);
    };
    assert_eq!(remove.op, CREATIVE_UPDATE);
    assert_eq!(remove.body, BodyKind::Json);
    let call = plan_remove(&d, &context()).unwrap().unwrap();
    assert_eq!(call.params["id"], json!("555"));
    // Roblox refuses `isArchived` beside any other field, so nothing else goes.
    assert_eq!(json_body(&call), &json!({"isArchived": true}));
    let caution = remove.caution.as_deref().unwrap();
    assert!(caution.starts_with("Roblox's document says"), "{caution}");
    assert!(caution.contains("409"), "{caution}");
    assert!(caution.contains("enabled ad"), "{caution}");
}

#[test]
fn a_creative_reports_what_roblox_says_of_it_and_nothing_can_be_set() {
    let d = creative();
    assert_eq!(
        names(&d),
        ["assetName", "moderationStatus", "width", "height", "source"]
    );
    assert!(d.properties.iter().all(|(_, p)| p.read_only));
    assert!(
        d.properties
            .iter()
            .all(|(_, p)| p.write_targets().is_empty())
    );
    assert!(
        d.properties
            .iter()
            .all(|(_, p)| p.read.iter().all(|r| r.source == "item"))
    );
    let body = json!({
        "id": "0b1f4f8e-1c1e-4c8e-9a53-6f0a1f2b3c4d",
        "assetId": "1234567890",
        "assetName": "Summer banner",
        "assetType": "IMAGE",
        "isArchived": false,
        "moderationStatus": "PENDING_REVIEW",
        "source": "IN_HOUSE_GEN_AI",
        "universeId": "100",
        "width": 1280,
        "height": 720
    });
    let mut sources = Sources::new();
    sources.insert("item", body);
    let mut warnings = Warnings::new();
    let read = observe(&d, &sources, "adCreatives.1234567890", &mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        read,
        [
            (
                "assetName".to_owned(),
                Observed::Known(json!("Summer banner"))
            ),
            (
                "moderationStatus".to_owned(),
                Observed::Known(json!("pendingReview"))
            ),
            ("width".to_owned(), Observed::Known(json!(1280))),
            ("height".to_owned(), Observed::Known(json!(720))),
            ("source".to_owned(), Observed::Known(json!("inHouseGenAi"))),
        ]
    );
}

#[test]
fn a_creative_whose_size_roblox_does_not_know_leaves_it_out_without_a_warning() {
    let d = creative();
    let mut sources = Sources::new();
    sources.insert(
        "item",
        json!({
            "assetId": "1234567890",
            "assetName": "Summer banner",
            "moderationStatus": "APPROVED",
            "source": "UPLOAD"
        }),
    );
    let mut warnings = Warnings::new();
    let read = observe(&d, &sources, "adCreatives.1234567890", &mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    for name in ["width", "height"] {
        assert_eq!(
            read.iter().find(|(n, _)| n == name).unwrap().1,
            Observed::Absent
        );
    }
}
