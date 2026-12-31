//! Round 13: a create or a replacement an earlier run started, and what a plan and an apply say and
//! do while it is unsettled. These came from the eleventh review (findings 8 and 11, and its minor
//! points): the advice for an entry whose label left the project, a replacement in a section that
//! waits, a replacement that was started and whose label is gone, and the advice that has to name
//! `--force` where an address is bound to the item being replaced.
//!
//! Every client is over a `RoutedTransport` with a `FakeClock`, and every store is a memory store:
//! nothing here can open a connection. Each test that reads a file uses a directory of its own,
//! cleared before use.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{
    HttpRequest, HttpResponse, Method, RetryPolicy, Sender, Transport, TransportError,
};
use rollout_resources::Definition;
use rollout_state::{
    BindError, FileBinding, MemoryStore, RollbackOptions, State, StateStore, bind_binding,
};
use serde_json::{Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, apply, apply_plan};
use crate::plan::{Action, Plan, PlanInput, ResourcePlan};
use crate::testing::{COOKIE, KEY, RoutedClient, definition, plan, routed_client};

fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-settle-tests")
        .join(format!(
            "{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn options() -> ApplyOptions<'static> {
    ApplyOptions {
        allow_purchases: false,
        allow_spending: false,
        publish: false,
        written_by: "settle",
        written_at: "2026-12-02T00:00:00Z",
        lock_owner: "settle",
        now: 1000,
        lock_seconds: 600,
    }
}

async fn plan_of(
    client: &RoutedClient,
    definitions: &[Definition],
    project: &Value,
    state: &State,
    project_dir: &std::path::Path,
) -> Plan {
    plan(
        client,
        &PlanInput {
            definitions,
            sections: project.as_object().unwrap(),
            state,
            universe: "100",
            project_dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap()
}

fn find<'a>(plan: &'a Plan, address: &str) -> &'a ResourcePlan {
    plan.resources
        .iter()
        .find(|r| r.address == address)
        .unwrap_or_else(|| panic!("no {address} in {:?}", plan.resources))
}

/// What a plan says of the entry for `passes.vip` whose label is no longer in the project, when
/// nothing is bound at the address: what to do in each case, in the order that is safe to follow.
const CASES: &str = "If Roblox has the item and rollout.yml names it under another label now: rollout state bind passes.<that label> <id>, then rollout state unbind passes.vip, in that order. If Roblox has it and the project should not: rollout state bind passes.vip <id>, and the next apply removes it as it removes anything taken out of rollout.yml. If Roblox does not have it: rollout state unbind passes.vip.";

/// As [`CASES`], for the new item of a replacement that was started.
const CASES_FOR_THE_NEW_ITEM: &str = "If Roblox has the new item and rollout.yml names it under another label now: rollout state bind passes.<that label> <id>, then rollout state unbind passes.vip, in that order. If Roblox has it and the project should not: rollout state bind passes.vip <id>, and the next apply removes it as it removes anything taken out of rollout.yml. If Roblox does not have it: rollout state unbind passes.vip.";

// ---------------------------------------------------------------- the advice for a gone label

#[tokio::test]
async fn the_entry_of_a_label_that_left_the_project_says_what_to_do_in_each_case_in_order() {
    // `vip` became `vipPass` while its create was unsettled. The plan used to say only `rollout
    // state bind passes.vip <id> if Roblox has it`, which makes the next apply remove the pass and
    // create another for `vipPass` (the eleventh review's finding 8).
    let (client, transport) = routed_client();
    let mut state = State::new();
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    let definitions = [definition("pass")];
    let project = json!({"passes": {"vipPass": {"name": "VIP"}}});
    let planned = plan_of(&client, &definitions, &project, &state, &dir("gone")).await;
    assert_eq!(planned.unsettled.len(), 1);
    assert_eq!(planned.unsettled[0].address, "passes.vip");
    assert_eq!(
        planned.unsettled[0].reason,
        format!(
            "a create was started by an earlier run and not settled; its label is no longer in rollout.yml. Settle it. {CASES}"
        )
    );
    // The first case's commands come before the others, and the bind before the unbind.
    let reason = &planned.unsettled[0].reason;
    let bind_new = reason
        .find("rollout state bind passes.<that label> <id>")
        .unwrap();
    let unbind_old = reason.find("then rollout state unbind passes.vip").unwrap();
    let bind_old = reason.find("rollout state bind passes.vip <id>").unwrap();
    assert!(bind_new < unbind_old && unbind_old < bind_old, "{reason}");
    // Nothing was read: a create that is held and an entry that is named need no request.
    assert!(transport.requests().is_empty());
}

#[tokio::test]
async fn the_advice_for_a_label_in_the_project_is_what_it_was() {
    // A label that is still in the project is the one to bind, as before: only an entry whose label
    // left it has anything to say about another label.
    let (client, _transport) = routed_client();
    let mut state = State::new();
    state.add_pending("passes.bare", "2026-12-01T10:00:00Z");
    let definitions = [definition("pass")];
    let project = json!({"passes": {"bare": {}}});
    let planned = plan_of(&client, &definitions, &project, &state, &dir("kept")).await;
    assert_eq!(
        planned.unsettled[0].reason,
        "a create was started by an earlier run and not settled; the plan makes no create for it now, but the item may exist on Roblox. Settle it: rollout state bind passes.bare <id> if Roblox has it, or rollout state unbind passes.bare if not."
    );
}

// ------------------------------- a replacement that was started, whose label then left the project

#[tokio::test]
async fn a_started_replacement_whose_label_left_the_project_says_the_old_item_is_removed_first() {
    // `passes.vip` is bound to 555, and an earlier run started a replacement of it: the new item may
    // exist. The label was then taken out of the project. The plan removes 555, as it removes
    // anything taken out of rollout.yml, and used to go on advising to bind to it (the eleventh
    // review's minor point).
    let (client, _transport) = routed_client();
    let mut state = State::new();
    state.bind("passes.vip", "555");
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    let definitions = [definition("pass")];
    let planned = plan_of(
        &client,
        &definitions,
        &json!({}),
        &state,
        &dir("replaced-gone"),
    )
    .await;
    let removal = find(&planned, "passes.vip");
    assert_eq!(removal.action, Action::Remove);
    assert_eq!(removal.id.as_deref(), Some("555"));
    assert_eq!(planned.unsettled.len(), 1);
    assert_eq!(
        planned.unsettled[0].reason,
        format!(
            "a replacement was started by an earlier run and not settled, and its label is no longer in rollout.yml. This plan removes the old item 555, as it removes anything taken out of rollout.yml, and passes.vip is not bound after that. The new item may exist on Roblox. Settle it once the apply has done that, not before: binding passes.vip to another ID now would leave 555 on Roblox, unmanaged, and not removed. {CASES_FOR_THE_NEW_ITEM}"
        )
    );
}

#[tokio::test]
async fn after_the_run_removes_the_old_item_the_advice_for_a_gone_label_is_true() {
    // The run removes pass 555 and forgets the binding; the entry stays. Then the entry's advice is
    // the one for a label that is gone, and its second case works with no `--force`: the address is
    // not bound any more.
    let (client, transport) = routed_client();
    let mut state = State::new();
    state.bind("passes.vip", "555");
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    let definitions = [definition("pass")];
    let project = json!({});
    // Taking a pass out of the project takes it off sale.
    transport.route_json(
        Method::Patch,
        "game-passes/v1/universes/100/game-passes/555",
        200,
        json!({}),
    );
    transport.route_json(
        Method::Get,
        "game-passes/555/creator",
        200,
        json!({"gamePassId": 555, "name": "VIP", "description": "", "isForSale": false}),
    );
    let store = MemoryStore::new();
    let mut version = Some(store.write(&state, None).await.unwrap());
    let report = apply(
        &client,
        &ApplyInput {
            definitions: &definitions,
            sections: project.as_object().unwrap(),
            universe: "100",
            project_dir: &dir("replaced-removed"),
            other_tables: &[],
            unknown_tables: &[],
            options: options(),
        },
        &mut state,
        &mut version,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(report.resources[0].outcome, Outcome::Removed, "{report:?}");
    assert!(state.resource("passes.vip").is_none());
    assert!(state.is_pending("passes.vip"));

    // The plan now says what it says of any entry whose label is gone.
    let planned = plan_of(
        &client,
        &definitions,
        &project,
        &state,
        &dir("replaced-after"),
    )
    .await;
    assert_eq!(
        planned.unsettled[0].reason,
        format!(
            "a create was started by an earlier run and not settled; its label is no longer in rollout.yml. Settle it. {CASES}"
        )
    );

    // The new item exists (777) and the project should not have it: binding it asks for no
    // `--force`, and the next plan removes it.
    let person = RollbackOptions {
        lock_owner: "person",
        now: 2000,
        lock_seconds: 600,
        written_by: "person",
        written_at: "2026-12-02T00:10:00Z",
    };
    let bound = bind_binding(&store, "passes.vip", "777", &person).await;
    assert!(bound.is_ok(), "{bound:?}");
    let stored = store.read().await.unwrap().unwrap().value;
    assert!(stored.pending.is_empty());
    let planned = plan_of(
        &client,
        &definitions,
        &project,
        &stored,
        &dir("replaced-bound"),
    )
    .await;
    let removal = find(&planned, "passes.vip");
    assert_eq!(
        (removal.action, removal.id.as_deref()),
        (Action::Remove, Some("777"))
    );
}

// ------------------------------------- a replacement in a section that waits (the eleventh finding 11)

/// The experience's thumbnails: 10 ("Hero") and 20 ("Banner"), as Roblox lists them, and the calls a
/// replacement and a removal make. The thumbnail fixture replaces; no built-in kind does.
fn thumbnails(transport: &RoutedTransport) {
    transport.route_json(
        Method::Get,
        "source-language/games/100",
        200,
        json!({"languageCode": "en"}),
    );
    transport.route_json(
        Method::Get,
        "game-thumbnails/games/100/images",
        200,
        json!({"data": [{"languageCode": "en", "mediaAssets": [
            {"mediaAssetId": 10, "mediaAssetAltText": "Hero"},
            {"mediaAssetId": 20, "mediaAssetAltText": "Banner"}
        ]}]}),
    );
    transport.route_json(
        Method::Post,
        "language-codes/en/image",
        200,
        json!({"mediaAssetId": 30}),
    );
    // The alt text of the new image, and the order of the section after anything in it changes.
    transport.route_json(Method::Post, "language-codes/en/alt-text", 200, json!({}));
    transport.route_json(
        Method::Post,
        "language-codes/en/images/order",
        200,
        json!({}),
    );
    transport.route_json(Method::Delete, "language-codes/en/images/", 200, json!({}));
}

/// The state of the eleventh review's `p3`: `banner` is bound to 20 with a file recorded for its
/// image, and an earlier run started creating `hero`, whose label the person then took out.
fn banner_bound_and_hero_pending(hero_bound: bool) -> State {
    let mut state = State::new();
    if hero_bound {
        state.bind("thumbnails.hero", "10");
    }
    state.bind("thumbnails.banner", "20");
    assert!(state.bind_file(
        "thumbnails.banner",
        "image",
        FileBinding::new("banner-hash", "20", false)
    ));
    state.add_pending("thumbnails.hero", "2026-12-01T10:00:00Z");
    state
}

fn banner_with_a_new_image(project_dir: &std::path::Path) -> Value {
    std::fs::write(project_dir.join("hero-v2.png"), b"hero version two").unwrap();
    json!({"thumbnails": {"banner": {"image": "hero-v2.png", "altText": "Banner"}}})
}

/// The reason a create or a replacement in a section that waits is not made.
const NOT_CREATED: &str = "not created while thumbnails.hero, a create an earlier run started, is unsettled: it may be this item under another label";

#[tokio::test]
async fn a_replacement_in_a_section_that_waits_is_held_as_a_create_is() {
    // A replacement makes a new item from the project's values, as a create does, so while an entry
    // whose label left the project is unsettled it is not made either. The image's file is not the
    // one recorded, and the thumbnail fixture makes a changed image again, so the plan used to
    // replace `banner`.
    let (client, transport) = routed_client();
    thumbnails(&transport);
    let project_dir = dir("p3-plan");
    let project = banner_with_a_new_image(&project_dir);
    let state = banner_bound_and_hero_pending(true);
    let definitions = [definition("thumbnail")];
    let planned = plan_of(&client, &definitions, &project, &state, &project_dir).await;
    let banner = find(&planned, "thumbnails.banner");
    assert_eq!(banner.action, Action::None, "{banner:?}");
    assert!(banner.changes.is_empty(), "{banner:?}");
    assert_eq!(banner.id.as_deref(), Some("20"));
    assert_eq!(banner.skipped.len(), 1, "{banner:?}");
    assert_eq!(banner.skipped[0].name, "(create)");
    assert_eq!(banner.skipped[0].reason, NOT_CREATED);
    // It is a skip, and is not mistaken for the entry that needs settling.
    assert!(!banner.is_held_for_pending_create());
    assert_eq!(planned.pending_creates(), ["thumbnails.hero"]);
    // `hero` is bound to 10 and its label is gone, so it is removed: the replacement of `banner`
    // is the only thing held.
    assert_eq!(find(&planned, "thumbnails.hero").action, Action::Remove);
}

#[tokio::test]
async fn a_held_replacement_sends_no_create_and_does_not_remove_its_old_item() {
    let (client, transport) = routed_client();
    thumbnails(&transport);
    let project_dir = dir("p3-apply");
    let project = banner_with_a_new_image(&project_dir);
    let mut state = banner_bound_and_hero_pending(true);
    let store = MemoryStore::new();
    let mut version = Some(store.write(&state, None).await.unwrap());
    let definitions = [definition("thumbnail")];
    let report = apply(
        &client,
        &ApplyInput {
            definitions: &definitions,
            sections: project.as_object().unwrap(),
            universe: "100",
            project_dir: &project_dir,
            other_tables: &[],
            unknown_tables: &[],
            options: options(),
        },
        &mut state,
        &mut version,
        &store,
    )
    .await
    .unwrap();
    let writes: Vec<String> = writes_of(&transport);
    // No new image and no alt text for one, and `banner`'s old image (20) is not taken down; the
    // only removal is `hero`'s old item (10), whose label is gone. The order that follows that
    // removal is the section's own (an order is written after anything created, replaced or
    // removed in it), and is not a create.
    let deletes: Vec<&String> = writes.iter().filter(|w| w.starts_with("DELETE")).collect();
    assert_eq!(deletes.len(), 1, "{writes:?}");
    assert!(deletes[0].ends_with("/images/10"), "{writes:?}");
    let creates: Vec<&String> = writes
        .iter()
        .filter(|w| w.starts_with("POST") && !w.ends_with("/images/order"))
        .collect();
    assert!(creates.is_empty(), "{writes:?}");
    let banner = report
        .resources
        .iter()
        .find(|r| r.address == "thumbnails.banner")
        .unwrap();
    assert_eq!(banner.outcome, Outcome::Unchanged, "{banner:?}");
    assert_eq!(banner.skipped[0].reason, NOT_CREATED);
    assert_eq!(state.resource("thumbnails.banner").unwrap().id, "20");
    assert!(state.resource("thumbnails.hero").is_none());
    assert!(state.is_pending("thumbnails.hero"));
}

#[tokio::test]
async fn with_nothing_else_to_do_a_held_replacement_sends_no_write_at_all() {
    // `hero` was never bound (a create that was started and not recorded), so the only thing the
    // plan has is the replacement of `banner`, and it is held: no create and no removal is sent.
    let (client, transport) = routed_client();
    thumbnails(&transport);
    let project_dir = dir("p3-nothing");
    let project = banner_with_a_new_image(&project_dir);
    let mut state = banner_bound_and_hero_pending(false);
    let store = MemoryStore::new();
    let mut version = Some(store.write(&state, None).await.unwrap());
    let definitions = [definition("thumbnail")];
    let report = apply(
        &client,
        &ApplyInput {
            definitions: &definitions,
            sections: project.as_object().unwrap(),
            universe: "100",
            project_dir: &project_dir,
            other_tables: &[],
            unknown_tables: &[],
            options: options(),
        },
        &mut state,
        &mut version,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(writes_of(&transport), Vec::<String>::new());
    assert_eq!(report.state_saves, 0);
    assert_eq!(report.resources[0].skipped[0].reason, NOT_CREATED);
    assert!(state.is_pending("thumbnails.hero"));
}

fn writes_of(transport: &RoutedTransport) -> Vec<String> {
    transport
        .requests()
        .into_iter()
        .filter(|r| r.method != Method::Get)
        .map(|r| format!("{} {}", r.method, r.url))
        .collect()
}

// -------------------------------- advice that names `state bind` where an address is bound

/// A transport over routes whose every POST takes `by` on the shared clock.
#[derive(Clone)]
struct PostTakes {
    inner: RoutedTransport,
    clock: FakeClock,
    by: Duration,
}

impl Transport for PostTakes {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let response = self.inner.send(request).await;
        if request.method == Method::Post {
            self.clock.advance(self.by);
        }
        response
    }
}

fn timing_client<T: Transport>(
    transport: T,
    clock: FakeClock,
) -> rbx_web::client::Client<T, FakeClock> {
    rbx_web::client::Client::new(
        Arc::new(rbx_web::spec::Spec::embedded().unwrap()),
        Sender::new(transport, clock, RetryPolicy::default()),
        rbx_web::client::Credentials {
            api_key: Some(rbx_web::client::Secret::new(KEY)),
            cookie: Some(rbx_web::client::Secret::new(COOKIE)),
            ..rollout_web::no_credentials()
        },
    )
}

const IN_FLIGHT: &str = "the lease ended while this call was in flight; another run may have planned without seeing it. Run rollout plan.";

#[tokio::test]
async fn a_replacement_whose_create_returned_late_names_force_and_the_old_item_for_its_id() {
    // The new image's POST takes 700 seconds (the lease is 600) and is answered with 30. The ID is
    // not trusted, and the message says how to adopt it. `thumbnails.banner` is bound to 20, the item
    // being replaced, so `rollout state bind thumbnails.banner 30` is refused: it needs `--force`.
    let transport = RoutedTransport::new();
    thumbnails(&transport);
    let project_dir = dir("late-replacement");
    let project = banner_with_a_new_image(&project_dir);
    let mut state = State::new();
    state.bind("thumbnails.banner", "20");
    assert!(state.bind_file(
        "thumbnails.banner",
        "image",
        FileBinding::new("banner-hash", "20", false)
    ));
    let definitions = [definition("thumbnail")];
    let planner = client_over(&transport);
    let planned = plan_of(&planner, &definitions, &project, &state, &project_dir).await;
    assert_eq!(find(&planned, "thumbnails.banner").action, Action::Replace);
    let clock = FakeClock::new();
    let slow = timing_client(
        PostTakes {
            inner: transport.clone(),
            clock: clock.clone(),
            by: Duration::from_secs(700),
        },
        clock,
    );
    let store = MemoryStore::new();
    let report: ApplyReport = apply_plan(
        &slow,
        &ApplyInput {
            definitions: &definitions,
            sections: project.as_object().unwrap(),
            universe: "100",
            project_dir: &project_dir,
            other_tables: &[],
            unknown_tables: &[],
            options: options(),
        },
        &planned,
        &mut state,
        &mut None,
        &store,
    )
    .await
    .unwrap();
    let banner = &report.resources[0];
    assert_eq!(banner.outcome, Outcome::Failed, "{report:?}");
    assert_eq!(
        banner.error.as_deref(),
        Some(
            format!(
                "{IN_FLIGHT} Roblox answered with the ID 30; if the item is there, adopt it with rollout state bind thumbnails.banner 30 --force: thumbnails.banner is bound to 20, the item it would replace, and 20 then stays on Roblox, unmanaged. If it is not, rollout state bind thumbnails.banner 20 keeps the old item and clears the entry."
            )
            .as_str()
        ),
        "{report:?}"
    );
    // What the message says is true of `bind`: refused without `--force`, and the one that keeps the
    // old item settles the entry.
    let stored = store.read().await.unwrap().unwrap().value;
    assert!(
        stored.is_pending("thumbnails.banner"),
        "{:?}",
        stored.pending
    );
    let person = RollbackOptions {
        lock_owner: "person",
        now: 2000,
        lock_seconds: 600,
        written_by: "person",
        written_at: "2026-12-02T00:10:00Z",
    };
    let refused = bind_binding(&store, "thumbnails.banner", "30", &person).await;
    assert!(
        matches!(refused, Err(BindError::AlreadyBound { .. })),
        "{refused:?}"
    );
    let kept = bind_binding(&store, "thumbnails.banner", "20", &person)
        .await
        .unwrap();
    assert!(kept.cleared_pending);
}

#[tokio::test]
async fn a_create_whose_create_returned_late_says_what_it_always_said_for_its_id() {
    // An address that is not bound has nothing to replace: `bind <address> <id>` is all there is.
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Post,
        "game-passes/v1/universes/100/game-passes",
        200,
        json!({"gamePassId": 11}),
    );
    let definitions = [definition("pass")];
    let project = json!({"passes": {"vip": {"name": "VIP"}}});
    let mut state = State::new();
    let planner = client_over(&transport);
    let planned = plan_of(
        &planner,
        &definitions,
        &project,
        &state,
        &dir("late-create"),
    )
    .await;
    let clock = FakeClock::new();
    let slow = timing_client(
        PostTakes {
            inner: transport.clone(),
            clock: clock.clone(),
            by: Duration::from_secs(700),
        },
        clock,
    );
    let report = apply_plan(
        &slow,
        &ApplyInput {
            definitions: &definitions,
            sections: project.as_object().unwrap(),
            universe: "100",
            project_dir: &dir("late-create-run"),
            other_tables: &[],
            unknown_tables: &[],
            options: options(),
        },
        &planned,
        &mut state,
        &mut None,
        &MemoryStore::new(),
    )
    .await
    .unwrap();
    assert_eq!(
        report.resources[0].error.as_deref(),
        Some(
            format!(
                "{IN_FLIGHT} Roblox answered with the ID 11; if the item is there, adopt it with rollout state bind passes.vip 11."
            )
            .as_str()
        )
    );
}

/// A client over `transport`, for the plan: the one the apply uses is over a slower transport and
/// has a clock of its own.
fn client_over(transport: &RoutedTransport) -> RoutedClient {
    timing_client(transport.clone(), FakeClock::new())
}
