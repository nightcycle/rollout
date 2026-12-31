//! Import and a started create whose label is not the one import picks (round 15, fix 2; the
//! twelfth review's finding 3, its `c1`).
//!
//! An earlier run with `--allow-spending` created `adCampaigns.summer`, and its answer was lost: the
//! entry is pending, and Roblox has the campaign as 555, "Summer Sale". Import lists it and labels it
//! from its name, `summerSale`, which is not the pending address. Round 13 looked only at the address
//! an item would take, so it bound `adCampaigns.summerSale` to 555, put it in `rollout.yml` and said
//! nothing of the entry. The plan then said to adopt the item as `adCampaigns.summer`, and a person
//! who did had two labels for one campaign: taking out the one import added cancelled the campaign
//! the other still wanted, and a cancel is permanent.
//!
//! Nothing here calls Roblox: every client is over a `RoutedTransport` with a `FakeClock`.

use std::path::Path;

use rbx_web::http::Method;
use rbx_web::http::testing::RoutedTransport;
use rollout_resources::Definition;
use rollout_state::{MemoryStore, RollbackOptions, State, StateStore, bind_binding};
use serde_json::{Value, json};

use crate::import::{ImportInput, ImportOptions, ImportResult, apply_to_state, import};
use crate::plan::{Action, Plan, PlanInput};
use crate::testing::{RoutedClient, definition, routed_client};

const CAMPAIGNS: &str = "ads-management/v1/campaigns";

/// Campaign `id` as Roblox reads it: running, $5 a day, no end date.
fn live(id: &str) -> Value {
    json!({
        "id": id,
        "name": "Summer Sale",
        "objective": "PLAYS",
        "paymentType": "CREDIT_CARD",
        "billingAccountId": "7",
        "budget": {"type": "DAILY", "amountMicros": "5000000"},
        "schedule": {"startTime": "2026-11-01T00:00:00Z", "durationInDays": 0},
        "status": "ACTIVE",
        "autoReloadAdCreditEnabled": false,
        "creativeAssetIds": ["111"],
        "targeting": {"audienceType": "ALL_PLAYERS", "devices": ["PHONE"]},
        "video": {"source": "IMAGE_ONLY"},
        "deliveryStatus": "NOT_SERVING"
    })
}

/// The project's campaign, as `live` has it.
fn summer() -> Value {
    json!({
        "name": "Summer Sale",
        "objective": "plays",
        "paymentType": "creditCard",
        "billingAccountId": "7",
        "budget": {"type": "daily", "amountMicros": "5000000"},
        "schedule": {"startTime": "2026-11-01T00:00:00Z", "durationInDays": 0},
        "status": "active",
        "autoReloadAdCreditEnabled": false,
        "creativeAssetIds": ["111"],
        "targeting": {"audienceType": "ALL_PLAYERS", "devices": ["PHONE"]},
        "video": {"source": "imageOnly"}
    })
}

/// Roblox as it is: one campaign, 555, "Summer Sale".
fn roblox() -> (RoutedClient, RoutedTransport) {
    let (client, transport) = routed_client();
    transport.route_json(
        Method::Get,
        &format!("{CAMPAIGNS}?"),
        200,
        json!({"campaigns": [{"id": "555", "name": "Summer Sale"}]}),
    );
    transport.route_json(Method::Get, &format!("{CAMPAIGNS}/555"), 200, live("555"));
    (client, transport)
}

async fn imported(definitions: &[Definition], state: &State) -> ImportResult {
    let (client, _) = roblox();
    import(
        &client,
        &ImportInput {
            definitions,
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
            state,
            options: ImportOptions {
                download_files: false,
                overwrite_files: false,
            },
        },
    )
    .await
    .unwrap()
}

async fn planned(definitions: &[Definition], project: &Value, state: &State) -> Plan {
    let (client, _) = roblox();
    crate::testing::plan(
        &client,
        &PlanInput {
            definitions,
            sections: project.as_object().unwrap(),
            state,
            universe: "100",
            project_dir: Path::new("unused"),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap()
}

fn person() -> RollbackOptions<'static> {
    RollbackOptions {
        lock_owner: "person",
        now: 900,
        lock_seconds: 600,
        written_by: "person",
        written_at: "t",
    }
}

#[tokio::test]
async fn c1_import_leaves_a_started_creates_campaign_alone_under_whatever_label_it_would_get() {
    let definitions = [definition("adCampaign")];
    let mut state = State::new();
    state.add_pending("adCampaigns.summer", "2026-12-01T10:00:00Z");

    let result = imported(&definitions, &state).await;

    // Nothing is bound, in any label, and the project gets no label for the campaign.
    assert!(result.bindings.is_empty(), "{:?}", result.bindings);
    assert!(
        result.sections.get("adCampaigns").is_none(),
        "{:?}",
        result.sections
    );
    // It says so, once, for the section: which entry holds it, and which item was left out.
    assert_eq!(result.skipped.len(), 1, "{:?}", result.skipped);
    assert_eq!(result.skipped[0].address, "adCampaigns");
    assert_eq!(result.skipped[0].property, None);
    assert_eq!(
        result.skipped[0].reason,
        "no new item imported while adCampaigns.summer, a create an earlier run started, is unsettled: the item it made may be among the items left out: 555 (\"Summer Sale\"). Settle it as rollout plan says, then import again."
    );
    // What is recorded is what was there: the entry is still pending, and nothing is bound.
    let mut after = state.clone();
    apply_to_state(&mut after, &result);
    assert!(after.is_pending("adCampaigns.summer"));
    assert!(after.resources.is_empty(), "{:?}", after.resources);

    // The project the person has is the one they wrote: import adds no `summerSale` beside `summer`.
    let mut project_sections = serde_json::Map::new();
    project_sections.insert("adCampaigns".to_owned(), json!({"summer": summer()}));
    let added = crate::import::merge_into_sections_for(
        &definitions,
        &mut project_sections,
        &result.sections,
    );
    assert!(added.is_empty(), "{added:?}");
    let labels: Vec<&String> = project_sections["adCampaigns"]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    assert_eq!(labels, ["summer"]);

    // The plan that follows holds the create of `summer`, and creates nothing.
    let project = Value::Object(project_sections);
    let plan = planned(&definitions, &project, &after).await;
    assert!(
        plan.resources
            .iter()
            .all(|resource| resource.action != Action::Create),
        "{:?}",
        plan.resources
            .iter()
            .map(|r| (&r.address, r.action))
            .collect::<Vec<_>>()
    );
    assert_eq!(plan.pending_creates(), ["adCampaigns.summer"]);
}

#[tokio::test]
async fn c1_once_the_entry_is_settled_the_next_import_binds_the_campaign_as_before() {
    let definitions = [definition("adCampaign")];
    let store = MemoryStore::new();
    let mut state = State::new();
    state.add_pending("adCampaigns.summer", "2026-12-01T10:00:00Z");
    store.write(&state, None).await.unwrap();

    // The person looks on Roblox, finds the campaign, and adopts it under the label the project has.
    bind_binding(&store, "adCampaigns.summer", "555", &person())
        .await
        .unwrap();
    let settled = store.read().await.unwrap().unwrap().value;
    assert!(settled.pending.is_empty());

    let result = imported(&definitions, &settled).await;

    let bindings: Vec<(&str, &str)> = result
        .bindings
        .iter()
        .map(|binding| (binding.address.as_str(), binding.id.as_str()))
        .collect();
    assert_eq!(bindings, [("adCampaigns.summer", "555")]);
    assert!(result.skipped.is_empty(), "{:?}", result.skipped);
    assert!(
        result.sections["adCampaigns"]
            .as_object()
            .unwrap()
            .contains_key("summer")
    );
    // And a campaign that is new, with the entry settled, is bound under a label of its own.
    let empty = imported(&definitions, &State::new()).await;
    assert_eq!(empty.bindings.len(), 1);
    assert_eq!(empty.bindings[0].address, "adCampaigns.summerSale");
}
