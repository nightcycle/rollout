//! Makes Roblox match the project: plans, then creates, updates and removes what differs, reads
//! each change back, and records in state what Roblox cannot report.
//!
//! See `docs/02-architecture.md` and the "Writes" section of `docs/13-resource-definitions.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use rbx_web::client::{
    CallBody, CallOptions, CallOutcome, Client, ClientError, FormFile, content_type_for,
};
use rbx_web::http::{Clock, Transport};
use rbx_web::lenient::{Presence, Reader, Warning, Warnings};
use rollout_resources::{
    ContextValues, Definition, Difference, Done, FreshValue, Observed, ParamContext, PropertyKind,
    ReadRef, RemoveDef, Sources, Through, WaitCall, WriteBody, WriteCall, carry_held_text, compare,
    create_carries_nothing, create_params_unset, create_property_values, filters_the_project_sets,
    finish_then, fresh_reads, goes_out_unsaved, item_property_params, listing_uses_context,
    member_of, missing_required, observe_property, observe_scheduled, plan_create, plan_order,
    plan_remove, plan_update_target, property_unavailable, property_value, reading_uses_context,
    reads_item, reported_failure, resolve_params, scope_values, sealed_variable, sent_with,
    sources_needed, then_reads, through_member, unlisted_values, update_targets_in, value_eq,
    writing_uses_context,
};
use rollout_state::{
    FileBinding, SeenLock, SendLimit, State, StateStore, StoreError, UNREAD_FILE_IDENTITY,
    acquire_lock_over, release_lock, renew_lock_by, rfc3339_utc,
};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::companions::{Known, together, unread_names};
use crate::plan::{
    Action, LiveFile, LockSeen, Note, OrderPlan, Plan, PlanInput, PlannedUpload, ResourcePlan,
    Skipped, Verdict, guarded_properties, hold_of_change, judge_guard, judge_removal, name_list,
    plan_for_apply, scheduled_text, target_holds, update_targets_for,
};
use crate::reader::{
    ContextCache, ContextRead, EngineError, ItemRead, LIST_LACKS_ITEM, ListRead, LiveItem,
    ReadContext, list_items, list_read, read_fresh, read_sources, read_sources_status,
    unread_reason,
};
use crate::seal::{Sealing, not_set_reason, seal};

const PURCHASE_REASON: &str = "creating this can cost Robux; pass --allow-purchases";
const SPENDING_REASON: &str = "this spends money; pass --allow-spending";
/// Why a call that commits money is not sent when the save of a new item's ID failed, whatever the
/// flag says: what spends waits for the save, and the definition says only what does not may go out.
const UNSAVED_SPENDING_REASON: &str = "this spends money, so it waits for the save";
const PUBLISH_REASON: &str = "needs --publish";
const CANNOT_WRITE_REASON: &str = "this property cannot be written";
const UNCONFIRMED_REASON: &str = "written, but the live value did not change";
const NO_IDENTITY_REASON: &str = "uploaded, but its new identity could not be read";
/// The `name` of a skip that concerns the whole resource, not one property.
const RESOURCE_CREATE: &str = "(create)";
const RESOURCE_REMOVE: &str = "(remove)";
/// What a value is, in a warning: the kind of JSON.
fn describe_json(value: &Value) -> String {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
    .to_owned()
}

/// How long to wait before each progress call on an operation: 1, 2, 4 and 8 seconds, then every
/// 15, until `WAIT_LIMIT` of waiting has passed in total ("Waiting for an operation" in
/// `docs/13`).
const WAIT_STEPS: [u64; 4] = [1, 2, 4, 8];
const WAIT_EVERY: u64 = 15;
const WAIT_LIMIT: u64 = 5 * 60;
/// The `name` of a skip that concerns the whole run.
const RUN_LOCK: &str = "(apply)";
/// What apply says when the stored state is not the one the plan was made from.
/// What apply says of a plan that does not record what it saw of the state lock.
pub const NOT_PROTECTED_MESSAGE: &str = "this plan was not made under the engine's protection: it does not record whether another run held the state lock while it was made, so it may be out of date. Nothing was sent. Make the plan with plan_for_apply, or run rollout apply.";
pub const STALE_PLAN_MESSAGE: &str = "state changed after this plan was made (someone else applied). Nothing was sent. Run rollout apply again.";
/// Why a removal made by setting values stays unconfirmed when the list does not settle it.
const REMOVAL_NOT_CONFIRMED: &str =
    "the list could not be read in full, so the removal is not confirmed";
const LOCK_LOST: &str =
    "the state lock was lost, so another run may be writing; apply stopped before its next write";
/// What a run says when a renewal of its lock failed with an error, and not with the answer that the
/// lock is not its own. A renewal is a conditional update that is sent again after a failure that may
/// have been carried out; when the retries are spent, or the read that would tell cannot be made,
/// nobody can say whether the lock was renewed ("A lock for the runs that write" in `docs/06`). That
/// is no sign that another run holds it, so the run does not say so, and it releases the record at
/// its end (which does nothing when the record is not its own).
const RENEWAL_NOT_KNOWN: &str = "the state lock could not be renewed, and whether the renewal was made is not known, so apply stopped before its next write";
/// What apply says of the calls a definition marks `even-if-unsaved`, which are sent when the save of
/// a new item's ID failed: `Before it stopped, apply sent <this> of <address> (ID <id>): ...`.
const CANNOT_WAIT_FOR_THE_SAVE: &str = "what the definition says cannot wait for the save";
/// What a run says of the resources it does not begin after a save of the state whose outcome is not
/// known: the first failure says what the save said, and what to check.
const SAVE_NOT_KNOWN_STOP: &str = "an earlier save of the state may or may not have been made, so apply stopped before its next write. Check rollout state show, then run rollout plan.";
/// What a run says when a renewal of its lock came back after the lease it renewed had ended: the
/// run still owns the record it renewed, and releases it, but another run may have looked at the
/// lock in the gap, seen it expired, and planned. This is for a resource of which nothing was sent
/// ("Nothing was sent" is true of it). A resource that had been written to says another thing
/// ([`RENEWED_LATE_AFTER_WRITES`]), and one whose write is in flight a third
/// ([`renewed_late_after`]).
const RENEWED_LATE: &str = "the lease ended while the lock was being renewed; another run may have planned in the gap. Nothing was sent. Run rollout plan.";
/// As [`RENEWED_LATE`], for a resource that an earlier call of this run had already written to,
/// whose outcome is known and is in its report: only what comes after is not sent or saved.
const RENEWED_LATE_AFTER_WRITES: &str = "the lease ended while the lock was being renewed; another run may have planned in the gap. Calls for this resource were sent before that, and what they wrote is listed with it; nothing more was sent or saved. Run rollout plan.";
/// Why the calls that cannot wait for the save of a new item's ID were not sent, when a renewal of the
/// lock landed late at that save: the lock is lost then, and a lost lock sends nothing.
const RENEWED_LATE_NOTHING_MORE: &str =
    "the lease ended while the lock was being renewed, so nothing more was sent";
/// What a run says when a call ran out of the time its lease allowed, and the lease itself still
/// holds: nothing more is sent to Roblox, but the state is still saved.
const OUT_OF_TIME: &str = "the time allowed for the call ran out (the lock's lease is too near its end for another attempt), so apply stopped before its next write; the lock was not lost";
/// What is taken off the lease, on the client's clock, for the whole seconds `ApplyOptions::now`
/// and the lock's expiry are in: `now` is the wall clock cut to the second, so the real time was
/// up to a second later, and the lease up to a second shorter than it reads.
const WALL_ROUNDING: Duration = Duration::from_secs(1);
/// What a run says of a call that came back after its lease had ended: whatever it returned, a
/// run that held no lock may have been planned around.
const LEASE_ENDED_IN_FLIGHT: &str = "the lease ended while this call was in flight; another run may have planned without seeing it. Run rollout plan.";

/// What apply may do beyond the ordinary.
pub struct ApplyOptions<'a> {
    /// Permit calls marked `costs-robux`.
    pub allow_purchases: bool,
    /// Permit calls that commit money: a create marked `spends-money`, and any call that carries a
    /// property marked `money`. A guard of its own, apart from `allow_purchases`.
    pub allow_spending: bool,
    /// Permit `raw` uploads, which is how a place file is published. When false, a change that
    /// needs one is skipped with a reason.
    pub publish: bool,
    /// Recorded in state on every save.
    pub written_by: &'a str,
    pub written_at: &'a str,
    /// Lock owner, the current Unix time in seconds, and how long the lock lasts.
    pub lock_owner: &'a str,
    pub now: u64,
    pub lock_seconds: u64,
}

/// What `apply` needs.
pub struct ApplyInput<'a> {
    pub definitions: &'a [Definition],
    pub sections: &'a Map<String, Value>,
    pub universe: &'a str,
    pub project_dir: &'a Path,
    /// The tables other environments of the project name, each with the environment: see
    /// [`crate::plan::PlanInput::other_tables`].
    pub other_tables: &'a [(String, String)],
    /// The addresses of the entries whose table in another environment cannot be told ([`crate::OtherTables::unknown`]): while there are any, a removal and a replacement's deletion in a table another environment might name are held.
    pub unknown_tables: &'a [String],
    pub options: ApplyOptions<'a>,
}

/// Why a call's sealed values could not be made.
enum Unsealable {
    /// The variable has nothing in it: the call is not made.
    Skip { property: String, reason: String },
    /// The value could not be sealed, or the key could not be read.
    Fail(String),
}

/// What a failed call that carried a sealed value adds: Roblox may have refused the key, which
/// changes now and then.
fn rotated_key_hint(definition: &Definition, call: &WriteCall) -> &'static str {
    if call.properties.iter().any(|name| {
        definition
            .property(name)
            .is_some_and(|p| matches!(p.kind, PropertyKind::Sealed { .. }))
    }) {
        "; if Roblox refused the public key, run rollout plan again"
    } else {
        ""
    }
}

/// What happened to one resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Unchanged,
    Created,
    /// The item was created anew and the old one removed.
    Replaced,
    Updated,
    Removed,
    /// A finished item that Roblox keeps was taken out of the project: nothing was sent, and the label is
    /// forgotten ("An item that is finished" in `docs/13`).
    Forgotten,
    Skipped,
    Failed,
}

impl Outcome {
    fn name(self) -> &'static str {
        match self {
            Outcome::Unchanged => "unchanged",
            Outcome::Created => "created",
            Outcome::Replaced => "replaced",
            Outcome::Updated => "updated",
            Outcome::Removed => "removed",
            Outcome::Forgotten => "forgotten",
            Outcome::Skipped => "skipped",
            Outcome::Failed => "failed",
        }
    }
}

/// The result for one resource.
#[derive(Debug, Clone, PartialEq)]
pub struct ResourceResult {
    pub address: String,
    pub kind: String,
    pub id: Option<String>,
    pub outcome: Outcome,
    /// Properties written successfully, in the order written.
    pub written: Vec<String>,
    /// Written, but the value read back afterwards did not match.
    pub unconfirmed: Vec<Skipped>,
    /// Not attempted, with the reason.
    pub skipped: Vec<Skipped>,
    /// Changes the plan offered that apply did not write because of a hold it found itself, one the plan had not shown
    /// ("A change held at apply fails the run" in `docs/13`). Each is also in `skipped`. Any of them fails the run.
    pub held: Vec<Skipped>,
    /// Written, and said to be so by something other than the value read back: a change that
    /// Roblox applies later, whose pending value is what was written.
    pub notes: Vec<Note>,
    /// Why it failed, when the outcome is `Failed`.
    pub error: Option<String>,
}

/// What the answer to a removal says of the item ("A removal whose answer says whether it was made" in `docs/13`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RemovalAnswer {
    /// `true`, or the kind has no `confirmed-by`: the call is the evidence.
    Made,
    /// `false`.
    Refused,
    /// No flag for the item: the answer says neither.
    Silent,
}

/// What happened when the order of a section's items was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrderOutcome {
    /// The call was made, and Roblox's list shows the items in that order.
    Written,
    /// The call was made, but the list read afterwards could not confirm it. The text says why.
    Unconfirmed(String),
    /// The call was made and failed, or could not be built. The text says why.
    Failed(String),
    /// The call was not made. The text says why.
    Skipped(String),
}

impl OrderOutcome {
    fn name(&self) -> &'static str {
        match self {
            OrderOutcome::Written => "written",
            OrderOutcome::Unconfirmed(_) => "unconfirmed",
            OrderOutcome::Failed(_) => "failed",
            OrderOutcome::Skipped(_) => "skipped",
        }
    }

    /// The reason, for every outcome but `Written`.
    pub fn reason(&self) -> Option<&str> {
        match self {
            OrderOutcome::Written => None,
            OrderOutcome::Unconfirmed(reason)
            | OrderOutcome::Failed(reason)
            | OrderOutcome::Skipped(reason) => Some(reason),
        }
    }
}

/// The result of writing the order of one section's items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderResult {
    /// The section key, such as `thumbnails`.
    pub section: String,
    pub kind: String,
    pub outcome: OrderOutcome,
}

/// The result of an apply.
#[derive(Debug, Clone, PartialEq)]
pub struct ApplyReport {
    pub resources: Vec<ResourceResult>,
    /// One for each order the plan called for, in plan order.
    pub orders: Vec<OrderResult>,
    pub warnings: Warnings,
    pub state_saves: u32,
}

impl ApplyReport {
    /// True when no resource failed, no order write failed, and no change the plan offered was held by apply
    /// ([`ResourceResult::held`]). Other skips and unconfirmed values do not make it false.
    pub fn succeeded(&self) -> bool {
        self.resources
            .iter()
            .all(|r| r.outcome != Outcome::Failed && r.held.is_empty())
            && self
                .orders
                .iter()
                .all(|o| !matches!(o.outcome, OrderOutcome::Failed(_)))
    }

    /// A stable shape another program can read.
    pub fn to_json(&self) -> Value {
        let reasons = |items: &[Skipped]| -> Vec<Value> {
            items
                .iter()
                .map(|s| json!({"name": s.name, "reason": s.reason}))
                .collect()
        };
        let resources: Vec<Value> = self
            .resources
            .iter()
            .map(|r| {
                json!({
                    "address": r.address,
                    "kind": r.kind,
                    "id": r.id,
                    "outcome": r.outcome.name(),
                    "written": r.written,
                    "unconfirmed": reasons(&r.unconfirmed),
                    "skipped": reasons(&r.skipped),
                    "held": reasons(&r.held),
                    "notes": r.notes.iter().map(|n| json!({"name": n.name, "text": n.text})).collect::<Vec<_>>(),
                    "error": r.error,
                })
            })
            .collect();
        let orders: Vec<Value> = self
            .orders
            .iter()
            .map(|o| {
                json!({
                    "section": o.section,
                    "kind": o.kind,
                    "outcome": o.outcome.name(),
                    "reason": o.outcome.reason(),
                })
            })
            .collect();
        let warnings: Vec<String> = self.warnings.iter().map(|w| w.to_string()).collect();
        json!({
            "succeeded": self.succeeded(),
            "resources": resources,
            "orders": orders,
            "warnings": warnings,
            "stateSaves": self.state_saves,
        })
    }
}

fn unchanged(rp: &ResourcePlan) -> ResourceResult {
    ResourceResult {
        address: rp.address.clone(),
        kind: rp.kind.clone(),
        id: rp.id.clone(),
        outcome: Outcome::Unchanged,
        written: Vec::new(),
        unconfirmed: Vec::new(),
        skipped: rp.skipped.clone(),
        held: Vec::new(),
        notes: Vec::new(),
        error: None,
    }
}

/// The result for a resource the plan has nothing to do for: unchanged, unless something that
/// commits money was left unjudged because its live value could not be read
/// (`ResourcePlan::unjudged`). Nothing was sent for that, and it is not passed over: the resource
/// fails, with the reason, so that the run does.
fn nothing_to_do(rp: &ResourcePlan) -> ResourceResult {
    let mut result = unchanged(rp);
    if let Some(message) = rp.unjudged_message() {
        result.outcome = Outcome::Failed;
        result.error = Some(message);
    }
    result
}

/// The results for `planned.resources[from..]` of a run that must stop because its lock is lost:
/// the first resource that had a change fails, and every one after it is skipped, so nothing more
/// is written. `reason` says why the run stops.
fn stop_run(planned: &Plan, from: usize, out: &mut Vec<ResourceResult>, reason: &str) {
    let mut first = true;
    for rp in planned.resources.iter().skip(from) {
        let mut result = nothing_to_do(rp);
        if rp.action != Action::None {
            if first {
                first = false;
                result.outcome = Outcome::Failed;
                result.error = Some(reason.to_owned());
            } else {
                result.outcome = Outcome::Skipped;
                result.skipped.push(Skipped {
                    name: RUN_LOCK.to_owned(),
                    reason: reason.to_owned(),
                });
            }
        }
        out.push(result);
    }
}

/// Makes Roblox match the project: plans, then carries the plan out with `apply_plan`.
///
/// `state` is the state as read; `version` is the store's version for it, or `None` if there was
/// none. Both are updated in place as apply saves.
pub async fn apply<T: Transport, C: Clock, S: StateStore>(
    client: &Client<T, C>,
    input: &ApplyInput<'_>,
    state: &mut State,
    version: &mut Option<String>,
    store: &S,
) -> Result<ApplyReport, EngineError> {
    Box::pin(apply_with(
        client,
        input,
        state,
        version,
        store,
        &Sealing::none(),
    ))
    .await
}

/// As `apply`, with the environment sealed values are taken from and the `--rewrite` arguments.
pub async fn apply_with<T: Transport, C: Clock, S: StateStore>(
    client: &Client<T, C>,
    input: &ApplyInput<'_>,
    state: &mut State,
    version: &mut Option<String>,
    store: &S,
    sealing: &Sealing<'_>,
) -> Result<ApplyReport, EngineError> {
    // The lock is read before Roblox is, and a run that holds it is refused here: the plan could
    // be out of date before it is read.
    let planned = Box::pin(plan_for_apply(
        client,
        &PlanInput {
            definitions: input.definitions,
            sections: input.sections,
            state,
            universe: input.universe,
            project_dir: input.project_dir,
            other_tables: input.other_tables,
            unknown_tables: input.unknown_tables,
        },
        store,
        sealing,
    ))
    .await?;
    Box::pin(apply_plan_with(
        client, input, &planned, state, version, store, sealing,
    ))
    .await
}

/// Carries out a plan that was already made, so a caller can show it and ask before anything is
/// written. `planned` must come from `plan` over the same definitions, sections, universe and
/// state as `input` and `state` here.
///
/// Apply never retries a write itself, and it sends nothing the plan did not call for.
///
/// The lock is held for as long as the run lasts: when less than half of its length remains,
/// apply renews it before the next resource, write or wait. If the lock has been taken by someone
/// else, apply stops before its next write and does not release it.
///
/// The lease is measured on two clocks, and it has ended when either says so. One is the client's
/// ([`Client::clock_now`]), which is monotonic and is the clock the sender holds every request to,
/// counted from the moment this function starts: `options.now` must be the wall clock, cut to the
/// second, read immediately before the call. The other is the wall clock
/// (`Client::wall_secs`), read at each check and compared with the lock's `expires_at`: a
/// monotonic clock stops while the machine sleeps, and the wall clock then shows the time that
/// passed. A wall clock set forward ends the lease early, which is safe; one set back cannot
/// extend it, because the monotonic clock still counts. A wall clock that cannot be read counts
/// as a lease that has ended. Every request carries both limits, and the sender checks both
/// before each dispatch.
pub async fn apply_plan<T: Transport, C: Clock, S: StateStore>(
    client: &Client<T, C>,
    input: &ApplyInput<'_>,
    planned: &Plan,
    state: &mut State,
    version: &mut Option<String>,
    store: &S,
) -> Result<ApplyReport, EngineError> {
    Box::pin(apply_plan_with(
        client,
        input,
        planned,
        state,
        version,
        store,
        &Sealing::none(),
    ))
    .await
}

/// As `apply_plan`, with the environment sealed values are taken from. The value of a variable is
/// read only when the call that sends it is built ("A sealed value" in `docs/13`).
pub async fn apply_plan_with<T: Transport, C: Clock, S: StateStore>(
    client: &Client<T, C>,
    input: &ApplyInput<'_>,
    planned: &Plan,
    state: &mut State,
    version: &mut Option<String>,
    store: &S,
    sealing: &Sealing<'_>,
) -> Result<ApplyReport, EngineError> {
    if !planned.has_changes() && !planned.records_identities() {
        return Ok(ApplyReport {
            resources: planned.resources.iter().map(nothing_to_do).collect(),
            orders: Vec::new(),
            warnings: planned.warnings.clone(),
            state_saves: 0,
        });
    }

    refuse_unprotected_plan(planned)?;

    let options = &input.options;
    // A lease cannot be measured without the wall clock: with the clock unreadable it has ended
    // before it began, so nothing is sent.
    if client.wall_secs().is_none() {
        return Err(EngineError::State {
            message: "the system clock cannot be read, so the lock's lease cannot be measured; nothing was sent".to_owned(),
        });
    }
    // The lease is counted from here, before the lock is asked for, so that nothing that takes
    // time after this (the lock, the check of the state, any read) is left out of it.
    let locked_at = client.clock_now();
    // A plan that saw the lock expired is carried out only over that same record: if it was
    // renewed, released or taken by another run since, a run may have written without the plan
    // seeing it (the holder's clock and this one may differ).
    let over = match &planned.lock {
        Some(LockSeen::Expired { owner, expires_at }) => Some(SeenLock {
            owner,
            expires_at: *expires_at,
        }),
        _ => None,
    };
    match acquire_lock_over(
        store,
        options.lock_owner,
        options.now,
        options.lock_seconds,
        None,
        over,
    )
    .await
    {
        Ok(_) => {}
        Err(StoreError::Locked { holder }) => {
            return Err(EngineError::Locked {
                holder: holder.owner,
                expires_at: holder.expires_at,
            });
        }
        Err(StoreError::LockMoved { owner, expires_at }) => {
            return Err(EngineError::State {
                message: format!(
                    "the state lock changed after this plan was made (it was {owner}'s, expired at {}). Nothing was sent. Run again.",
                    rfc3339_utc(expires_at)
                ),
            });
        }
        Err(other) => {
            return Err(EngineError::State {
                message: format!("could not take the state lock: {other}"),
            });
        }
    }

    // The plan was made from the state as it was read before the lock. Someone may have applied
    // and saved since, and this plan would then create what they already created. Nothing has
    // been sent yet, so this is the last moment it costs nothing.
    if let Err(error) = check_state_unmoved(store, version.as_deref()).await {
        let _ = release_lock(store, options.lock_owner).await;
        return Err(error);
    }

    let mut applier = Applier {
        client,
        input,
        sealing,
        store,
        state,
        version,
        saves: 0,
        moved: false,
        warnings: planned.warnings.clone(),
        // The context values the plan read stand for the whole run.
        caches: planned
            .contexts
            .iter()
            .map(|(kind, values)| (kind.clone(), ContextCache::seeded(values.clone())))
            .collect(),
        table_reads: BTreeMap::new(),
        deleted: BTreeSet::new(),
        kept_forgets: Vec::new(),
        planned_resources: planned.resources.clone(),
        judged_configs: BTreeSet::new(),
        published: Vec::new(),
        planned_members: BTreeMap::new(),
        asked_entries: BTreeMap::new(),
        carried_from: BTreeMap::new(),
        changed: BTreeSet::new(),
        locked_at,
        lease_end: lease_end(
            locked_at,
            options.now,
            options.now.saturating_add(options.lock_seconds),
        ),
        expires_at: options.now.saturating_add(options.lock_seconds),
        lock_lost: false,
        renewed_late: false,
        renewal_unknown: false,
        late_create_id: None,
        reported_failure: None,
        out_of_time: false,
        unknown_save: None,
        hand: Hand {
            address: String::new(),
            replaces: None,
            writes_before: client.writes_dispatched(),
        },
        unsaved_creates: Vec::new(),
        expected: Vec::new(),
        pending_added: Vec::new(),
        unknown_outcome: BTreeSet::new(),
        pending_dirty: false,
        created: BTreeSet::new(),
    };
    // A list made for each value is made for the values the plan was: the project's, and those of the
    // IDs state holds, which the plan's resources carry ("A list made for each value" in `docs/13`).
    for definition in input.definitions {
        // The versions the plan's reads showed: a read just before a write that shows a lower one is unreadable.
        applier
            .caches
            .entry(definition.kind.clone())
            .or_default()
            .set_versions(crate::reader::VersionLog::seeded_for(
                &definition.kind,
                &planned.versions,
            ));
        if let Some(scope) = plan_scope(definition, planned) {
            applier
                .caches
                .entry(definition.kind.clone())
                .or_default()
                .set_scope(scope);
        }
    }
    let result = applier.run(planned).await;
    let Applier {
        mut warnings,
        saves,
        lock_lost,
        renewed_late,
        renewal_unknown,
        out_of_time,
        ..
    } = applier;
    if out_of_time && !lock_lost {
        warnings.push(lock_warning(
            "a call ran out of the time its lease allowed, so apply stopped sending writes; the lock was held to the end and is released",
        ));
    }

    // A lock someone else holds is not this run's to release. A lock whose renewal landed late is
    // still this run's record, so it is released (as every release is, only if it is still the
    // record this run wrote). So is one whose renewal cannot be confirmed: the record may be this
    // run's own, renewed, and the release leaves it alone when it is not.
    if lock_lost && !renewed_late && !renewal_unknown {
        warnings.push(lock_warning(
            "the lock was lost during the run; it was left as it is",
        ));
    } else {
        match release_lock(store, options.lock_owner).await {
            Ok(true) => {}
            Ok(false) => warnings.push(lock_warning("the lock was no longer held by this run")),
            Err(error) => warnings.push(lock_warning(&format!(
                "could not release the lock: {error}"
            ))),
        }
    }

    let (resources, orders) = result?;
    Ok(ApplyReport {
        resources,
        orders,
        warnings,
        state_saves: saves,
    })
}

/// Fails for a plan that was not made under the engine's protection: one that does not say what
/// it saw of the state lock, or was made while another run held it. Such a plan may not show what
/// that run changed, and the lock cannot make it so afterwards.
fn refuse_unprotected_plan(planned: &Plan) -> Result<(), EngineError> {
    let message = match &planned.lock {
        Some(LockSeen::Free | LockSeen::Expired { .. }) => return Ok(()),
        None => NOT_PROTECTED_MESSAGE.to_owned(),
        Some(LockSeen::Held { owner, expires_at }) => format!(
            "this plan was made while another run held the state lock (owner {owner}, until {expires_at}), so it may not show what that run changed. Nothing was sent. Run rollout plan again."
        ),
        Some(LockSeen::Damaged) => "this plan was made while the state lock record was damaged, so it may not show what another run changed. Nothing was sent. Run rollout plan again.".to_owned(),
        Some(LockSeen::Unreadable(reason)) => format!(
            "this plan was made while the state lock could not be read ({reason}), so it may not show what another run changed. Nothing was sent. Run rollout plan again."
        ),
    };
    Err(EngineError::State { message })
}

/// Fails when the stored state is not the version the plan's state was read at.
async fn check_state_unmoved<S: StateStore>(
    store: &S,
    expected: Option<&str>,
) -> Result<(), EngineError> {
    match store.read().await {
        Ok(stored) => {
            let found = stored.as_ref().map(|v| v.version.as_str());
            if found == expected {
                Ok(())
            } else {
                Err(EngineError::State {
                    message: STALE_PLAN_MESSAGE.to_owned(),
                })
            }
        }
        Err(error) => Err(EngineError::State {
            message: format!("could not read the state to check it before writing: {error}"),
        }),
    }
}

/// The latest moment, on the client's clock, that a lease ending at Unix second `expires_at` can
/// still be used. The run began at `locked_at` on that clock, when the wall clock, cut to the
/// second, read `now`. The wall clock was up to a second later than `now` (it was cut down), and
/// in the other direction the clock is not read again, so the lease's length from `locked_at` is
/// at most `expires_at - now`, less the second that rounding can hide. Precision is kept (the
/// result is a `Duration`), and every approximation is made against the run: the time returned is
/// never later than the lease's real end.
pub(crate) fn lease_end(locked_at: Duration, now: u64, expires_at: u64) -> Duration {
    let length = Duration::from_secs(expires_at.saturating_sub(now));
    locked_at
        .saturating_add(length)
        .saturating_sub(WALL_ROUNDING)
}

/// The call that makes a new item, for what a run says of a create that was started: the address,
/// and the ID of the item it replaces when it is a replacement.
#[derive(Debug, Clone, Copy)]
struct Making<'a> {
    address: &'a str,
    /// The item being replaced, which the address is still bound to.
    replaces: Option<&'a str>,
}

/// What a run says when a renewal of its lock landed late while it was waiting to learn what became
/// of a write it had sent. `op` is the call; `operation` is the operation Roblox started for it
/// when it started one (an upload does). `create` says what the call makes when it is the one that
/// makes a new item: its pending entry stays, and a person settles it once they have looked on
/// Roblox. For a replacement the address is bound to the old item still, so `rollout state bind`
/// takes `--force` to adopt the new one, and the old ID again to keep the old one and clear the
/// entry. The wording of the operation follows the wait that gives up after five minutes
/// (`operation <id> had not finished ...`).
fn renewed_late_after(op: &str, operation: Option<&str>, create: Option<Making<'_>>) -> String {
    let mut text = format!(
        "the lease ended while the lock was being renewed, after {op} was sent; whether it was carried out is not known"
    );
    if let Some(operation) = operation {
        text.push_str(&format!(", operation {operation}"));
    }
    text.push('.');
    match create {
        None => {}
        Some(Making {
            address,
            replaces: None,
        }) => text.push_str(&format!(
            " It is kept as a create that was started: check on Roblox, then rollout state bind {address} <id> if it is there, or rollout state unbind {address} if it is not."
        )),
        Some(Making {
            address,
            replaces: Some(old),
        }) => text.push_str(&format!(
            " It is kept as a replacement that was started, and {address} is still bound to {old}, the item it would replace: check on Roblox, then rollout state bind {address} <id> --force if the new item is there ({old} then stays on Roblox, unmanaged), or rollout state bind {address} {old} if it is not, which keeps {old} and clears the entry."
        )),
    }
    text.push_str(" Run rollout plan.");
    text
}

/// What a create says when the operation it waited for finished with a failure: Roblox has said that
/// nothing was made, so the create is not kept as started and the next plan offers it again.
fn failed_create_note(address: &str) -> String {
    format!(
        " Roblox said the create failed, so nothing was made: {address} is not kept as a create that was started, and the next plan offers it again."
    )
}

/// What a create says when the operation it waited for finished with an error that leaves its outcome open
/// (`unknown-when`): Roblox may have made the item, so the create is kept as one that was started and the next plan
/// does not offer it again.
fn open_create_note(address: &str, kind: &str) -> String {
    format!(
        " {address} is kept as a create that was started, and the next plan does not offer it again: look on Roblox for the {kind}, then rollout state bind {address} <id> if it is there, or rollout state unbind {address} if it is not."
    )
}

/// What a run says of a save of the state that failed and may have been made all the same: an attempt
/// of the request may have been carried out before the failure, so nobody can say. `serial` is the
/// serial the save carried, which `rollout state show` shows if it was made. When the entry holds a
/// state that is not the one this run sent (`another_state_stored`), the serial says nothing, since
/// another writer's save may have made it, and what the state binds is what to look at. It has no
/// full stop at its end, as the messages that follow `could not save the state: ` have none.
fn save_not_known(serial: u64, another_state_stored: bool) -> String {
    if another_state_stored {
        "Whether the state was saved is not known: the state stored now is not the one this run sent, so its serial does not say whether this save was made. Check what rollout state show says is bound. Apply goes no further: run rollout plan once you have looked".to_owned()
    } else {
        format!(
            "Whether the state was saved is not known: an attempt of the request may have been carried out although it failed. Check rollout state show: if it shows serial {serial} or later, the save was made, and if not, it was not. Apply goes no further: run rollout plan once you have looked"
        )
    }
}

/// The values of `left` (what the create of a new item could not carry, and the project sets) that
/// the definition marks to be sent even when the ID of the new item could not be saved.
fn wanted_unsaved(definition: &Definition, left: &[(String, Value)]) -> Vec<(String, Value)> {
    left.iter()
        .filter(|(name, value)| goes_out_unsaved(definition, name, value))
        .cloned()
        .collect()
}

/// What a run says of the calls that cannot wait for the save of a new item's ID when one could not
/// be sent, whatever the reason: `item` is the address and the ID, and `why` says why.
fn could_not_send(item: &str, why: &str) -> String {
    format!(
        "Apply could not send {CANNOT_WAIT_FOR_THE_SAVE} of {item}: {}.",
        why.trim_end_matches('.')
    )
}

/// What a run says of the calls a definition marks `even-if-unsaved` when a renewal of its lock
/// landed late at the save of a new item's ID (`left` is what the create could not carry). The lock is
/// lost then, and a lost lock sends nothing, so none of them was sent: the sentence names them, in the
/// words every other lost lock at this save uses ([`could_not_send`]). `None` when the definition has
/// no call of the kind for the item, which then says what it said.
fn unsent_after_a_late_renewal(
    definition: &Definition,
    address: &str,
    id: &str,
    left: &[(String, Value)],
) -> Option<String> {
    let wanted = wanted_unsaved(definition, left);
    if wanted.is_empty() {
        return None;
    }
    let names: Vec<String> = wanted
        .iter()
        .map(|(name, value)| format!("{name} {}", show_value(value, false)))
        .collect();
    Some(could_not_send(
        &format!("{address} (ID {id})"),
        &format!("{} ({RENEWED_LATE_NOTHING_MORE})", names.join(", ")),
    ))
}

/// Whether a save of the state that failed may have been made all the same. An attempt of the
/// request may have been carried out before it failed ([`StoreError::SaveUnknown`]), or it was
/// carried out and answered with a body that cannot be read ([`StoreError::Corrupt`], which a data
/// store says when the answer has no usable etag): the state stored may be the one that was sent, and
/// the version this run holds is not the stored one. `rollout import` takes both for an outcome that
/// is not known. A local folder says `Corrupt` too, for a write it refused before it made it: the run
/// then stops as if it did not know, which is safe, and `rollout state show` says what is stored.
fn save_outcome_not_known(error: &StoreError) -> bool {
    matches!(
        error,
        StoreError::SaveUnknown { .. } | StoreError::Corrupt(_)
    )
}

fn lock_warning(found: &str) -> Warning {
    Warning {
        context: "state lock".to_owned(),
        pointer: String::new(),
        expected: "the lock to be released".to_owned(),
        found: found.to_owned(),
    }
}

/// What the store said when a renewal of the lock failed and nobody can say whether it was made.
fn renewal_warning(error: &StoreError) -> Warning {
    Warning {
        context: "state lock".to_owned(),
        pointer: String::new(),
        expected: "the lock to be renewed".to_owned(),
        found: format!("the renewal failed, and whether it was made is not known: {error}"),
    }
}

/// Whether a request may be dispatched now, and under what limits.
enum Dispatch {
    Go(CallOptions),
    /// The lease has ended.
    Lost,
    /// The lease holds, with less left than one request can last.
    TooShort,
}

/// A file a write call uploaded, waiting for its identity to be confirmed and recorded.
struct PendingFile {
    property: String,
    hash: String,
    /// From the write call's response, when the call has an `identity` pointer.
    identity: Option<String>,
    /// What the plan read of the file's identity on Roblox before the upload. A read-back that
    /// gives the same one is no evidence that the upload took, and with none read there is nothing
    /// to tell the new file's identity from.
    live: LiveFile,
}

/// What is known of a write call that failed: whether the request left, and if so whether what it
/// asked for can have happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    /// The request was never sent.
    NotSent,
    /// Roblox answered that it refused the request (a 4xx): nothing was made.
    Refused,
    /// The operation the request started finished with a failure: Roblox has said nothing was made.
    Failed,
    /// The request may have reached Roblox and its outcome is not known: a transport error, a
    /// timeout, a 5xx, a failure reported after the call was accepted.
    Unknown,
    /// The operation the request started finished with a failure whose type the definition says leaves the outcome
    /// open (`unknown-when`): Roblox said it failed, and what it did is not known. Treated as [`Fate::Unknown`],
    /// and said so.
    Open,
}

/// What one write call came to.
enum Sent {
    /// The response, the files the call uploaded, and the identity its `identity` pointer found.
    Made(CallOutcome, Vec<PendingFile>, Option<String>),
    NotMade(String),
    /// The message, the HTTP status when the server answered, and what became of the request.
    Failed(String, Option<u16>, Fate),
}

/// The resource now in hand, and a mark from which what was sent for it can be counted, so that
/// what the run says when its lock is lost is true of that resource ([`Applier::lost_message`]).
struct Hand {
    /// The resource's address, which a person settles by hand if its create was started.
    address: String,
    /// The ID of the item the resource replaces, when it is a replacement: the address is bound to
    /// it still, so settling a create that was started takes `--force`, or the old ID again.
    replaces: Option<String>,
    /// What [`Client::writes_dispatched`] read when the resource came into hand: the writes the
    /// client has dispatched since are the resource's, whatever became of them.
    writes_before: usize,
}

/// An item this run created, whose binding no saved state records yet.
struct Unsaved {
    address: String,
    id: String,
    /// The ID of the item this one replaces, when the create was a replacement: that item is bound
    /// in the saved state still, and has not been removed, so adopting this one replaces its
    /// binding and leaves it on Roblox.
    replaces: Option<String>,
}

impl Unsaved {
    /// What a create of `rp` made, with the ID Roblox gave it.
    fn of(rp: &ResourcePlan, id: &str) -> Self {
        Self {
            address: rp.address.clone(),
            id: id.to_owned(),
            replaces: if rp.action == Action::Replace {
                rp.id.clone()
            } else {
                None
            },
        }
    }
}

/// Why a save of state did not happen.
enum SaveStop {
    /// A renewal of the lock landed after the lease it renewed had ended: nothing more is sent or
    /// saved, and the resource in hand is what fails, with the report of the run kept.
    RenewedLate,
    /// Any other reason, as the error the run ends with.
    Error(EngineError),
}

/// Bookkeeping for one resource while its calls run.
#[derive(Default)]
struct Work {
    /// Every hold apply found itself for a change, as a hold ([`hold`]): the property it holds and the reason. A hold is
    /// told from another skip by being recorded here, not by what its message says.
    holds: Vec<(String, String)>,
    /// A hold of the whole property the judgement just before the call is about: nothing of it is sent, whatever the plan
    /// held of its keys.
    whole_held: bool,
    /// The values the resource's writes were asked to make.
    values: Vec<(String, Value)>,
    /// Every value the project sets for the resource, so a file the call did not carry can still
    /// be found.
    desired: Vec<(String, Value)>,
    pending: Vec<PendingFile>,
    /// The file properties whose live identity the plan read and found equal to the one state
    /// holds: the only ones whose stored identity a call that did not upload them may bring up to
    /// date.
    current: Vec<String>,
    /// Calls that succeeded, creating included.
    made: usize,
    created: bool,
    unbound: bool,
    /// The removal was a forget: the item is finished, Roblox keeps it, and nothing was sent.
    forgotten: bool,
    failed: bool,
    /// Something was not attempted.
    blocked: bool,
    /// The run lost its lock to a renewal that landed late while saving this resource's state, and
    /// the failure has been recorded: nothing more of the resource is done.
    stopped: bool,
    /// State changed since the last save.
    unsaved: bool,
    /// The item is being removed by setting values, so a read of its kind's list that no longer
    /// has it is the evidence that it is gone.
    removal: bool,
    /// What the plan read for each changed property before anything was written; `None` when the
    /// property was not set on Roblox.
    before: Vec<(String, Option<Value>)>,
    /// The properties marked `money` that the project sets and whose live value could not be read
    /// (`ResourcePlan::unjudged`). They are not changes, and nothing is sent for them, but a call
    /// that goes after every other call waits for them too.
    unjudged: Vec<String>,
    /// The properties whose value in the project is what Roblox has queued and not yet applied, as
    /// the plan found them (`ResourcePlan::queued_by_roblox`), each with the time it takes effect.
    /// They are not changes either, and a call that goes after every other call waits for them,
    /// whether this run or an earlier one made them.
    queued: Vec<(String, Option<String>)>,
    /// A read of the kind's list has just shown the item, so a removal of it need not read it again (a
    /// replacement reads both rows before it removes the old one).
    shown: bool,
    /// What a call's answer listed as failed, for a call whose kind's read can say what was made ("A failure
    /// inside a success" in `docs/13`): the read that confirms the writes then decides, property by property.
    reported: Option<String>,
    /// The properties of the item whose change the project asks for and that are not made before the calls begin:
    /// the plan skipped them, or a guard held them just before. A call that waits for the item's other changes
    /// (`after-changes`) waits for these too ("A move that waits for the item's other changes" in `docs/13`).
    held_before: Vec<String>,
    /// The item is written in part ("A write that is refused while another item runs" in `docs/13`): the kind's call
    /// for a blocked item replaces the whole one, and carries only the entries that change.
    partial: bool,
    /// Roblox already holds what the project asks for the item (something else published it), so nothing was sent and
    /// that is no failure and no skip ("A publish with nothing to publish" in `docs/13`).
    already: bool,
    /// What the approved plan held of the item (`blocked-by`), and what the judgement just before the call holds: a plan that
    /// held something and a judgement that does not say the same sends nothing for the item.
    planned_held: Vec<String>,
    now_held: Vec<String>,
    /// A property held in part whose whole call is made (a winner's key kept as Roblox has it), with the value that call
    /// sends for it: what a companion of another change takes along, instead of the project's value.
    safe: Vec<(String, Value)>,
}

/// What reading an item's table before a removal says of the item, for a kind whose ID is made of pieces.
enum Shown {
    /// The list shows the ID.
    Yes,
    /// The list, read in full, does not show it.
    No,
    /// The list could not be read, or not in full: nothing says whether the item is there.
    Unknown(String),
}

impl Work {
    /// What the property was before the writes: `Some(None)` when it was not set, and `None` when
    /// nothing says.
    fn before_write(&self, name: &str) -> Option<Option<Value>> {
        match self.before.iter().find(|(n, _)| n == name) {
            Some((_, from)) => Some(from.clone()),
            None if self.created => Some(None),
            None => None,
        }
    }
}

struct Applier<'a, 'i, T: Transport, C: Clock, S: StateStore> {
    client: &'a Client<T, C>,
    input: &'a ApplyInput<'i>,
    /// Where a sealed value's variable is looked up, only when its call is built.
    sealing: &'a Sealing<'a>,
    store: &'a S,
    state: &'a mut State,
    version: &'a mut Option<String>,
    saves: u32,
    /// A save has been made in this run, so the stored version is no longer the plan's.
    moved: bool,
    warnings: Warnings,
    /// Each kind's context values: the ones the plan read, or else read before the first write
    /// ("Context values" in `docs/13`).
    caches: BTreeMap<String, ContextCache>,
    /// The kind and ID of every item a `remove` call took off Roblox, so a later order write
    /// does not send it.
    deleted: BTreeSet<(String, String)>,
    /// The experiments whose forget is held because the project's configs would undo their winner, each with the reason (set
    /// by the judgement of the configs, which comes before the removals).
    kept_forgets: Vec<(String, String)>,
    /// What the plan held for every resource, for judging the configs a finished experiment's forget waits for.
    planned_resources: Vec<ResourcePlan>,
    /// The configs whose judgement just before their write surveyed the experiments (the forget of a finished experiment
    /// needs every config read and judged in this run: these were).
    judged_configs: BTreeSet<String>,
    /// The entries a completion made in this run published to a config's map, as `translate.publishes` names them: the
    /// guard before every config write keeps them ("A write that is refused while another item runs" in `docs/13`).
    published: Vec<crate::blocked::Made>,
    /// How many members the plan read in the blocked property of each config item, by address: a read just before a
    /// call that answers empty where the plan read members is held ("The guard before every config write" in `docs/13`).
    planned_members: BTreeMap<String, usize>,
    /// The project's map of the blocked property of each config item, by address (`None` when it sets none): a whole call
    /// that would take a kept winner's key away is held unless the project leaves the key out.
    asked_entries: BTreeMap<String, Option<Map<String, Value>>>,
    /// The read each whole config call's carried values were shaped from, by address (`carry_fresh`'s): the last read before
    /// the call must equal it, or the call is held.
    carried_from: BTreeMap<String, Sources>,
    /// The kinds that had an item created or taken off Roblox in this run.
    changed: BTreeSet<String>,
    /// The client's clock just before the lock was asked for: the lease is counted from here.
    locked_at: Duration,
    /// The latest moment, on the client's clock, that a request may still be dispatched: the end
    /// of the lease as the lock record stands, less what rounding to whole seconds could hide.
    lease_end: Duration,
    /// The lock's expiry as the lock record stands, in Unix seconds: the lease on the wall clock.
    expires_at: u64,
    /// The lock is lost: the lease ran out by the clock, or a renewal found the lock gone or
    /// someone else's, or came back after the lease it asked for, or the lease it renewed, had
    /// ended, or failed so that nobody can say whether it was made. Nothing more is written, to
    /// Roblox or to state.
    lock_lost: bool,
    /// The lock is lost because a renewal landed after the lease it renewed had ended. Unlike
    /// any other lost lock, the record in the store is then this run's own (the renewal replaced
    /// it), so the run releases it.
    renewed_late: bool,
    /// The lock is lost because a renewal failed with an error: nobody can say whether it was made
    /// ([`RENEWAL_NOT_KNOWN`]). The record in the store may be this run's own, renewed, and it holds
    /// every other job off until it expires, so the run releases it at its end, as it does after a
    /// renewal that landed late. At most one of this and `renewed_late` is set: the renewal that
    /// first lost the lock sets it, and a lost lock is not renewed again.
    renewal_unknown: bool,
    /// The ID a create's answer carried when the answer came back after the lease had ended: it is
    /// not trusted and not bound, but whoever adopts the item is told it, by the create's message.
    late_create_id: Option<String>,
    /// What the last call's answer listed as failed, when the call was sent tolerating it
    /// ([`Applier::send_tolerating`]): the sentence that says so. Taken by the caller right after the call.
    reported_failure: Option<String>,
    /// A call ran out of the time the lease allowed (`SendError::TooLate`), and the lease itself
    /// had not ended. Nothing more is sent to Roblox, but the lock is still held, so state is
    /// still saved and the lock released.
    out_of_time: bool,
    /// A save of the state failed and may have been made all the same ([`StoreError::SaveUnknown`],
    /// or an answer that cannot be read, [`save_outcome_not_known`]):
    /// the version this run holds may be stale by its own doing, so a second save would be refused
    /// and blamed on someone else. The run stops as it does for a lost lock: nothing more is begun,
    /// sent or saved, and the lock, which is still this run's, is released. What the resources it
    /// does not begin are told.
    unknown_save: Option<String>,
    /// The resource now in hand, and what has been sent for it.
    hand: Hand,
    /// Each item created in this run whose binding no save has stored yet.
    unsaved_creates: Vec<Unsaved>,
    /// What the plan saw of the local files of the resource now being written.
    expected: Vec<PlannedUpload>,
    /// The addresses this run wrote into the state's pending creates before its first create.
    pending_added: Vec<String>,
    /// Of those, the ones whose create may have happened: they stay pending.
    unknown_outcome: BTreeSet<String>,
    /// An entry of the pending creates was removed and no save has stored that yet.
    pending_dirty: bool,
    /// The tables this run has listed in full for a removal, by kind and table, each as it was read: the next
    /// removal in the table asks this and not Roblox ("What a removal reads" in `docs/13`). Any write
    /// empties it (a create, an update, a removal that failed), except a removal that succeeded, which only takes
    /// its own entry out: that does not change whether another entry is listed.
    table_reads: BTreeMap<(String, String), ListRead>,
    /// The addresses of the items whose create succeeded in this run.
    created: BTreeSet<String>,
}

impl<T: Transport, C: Clock, S: StateStore> Applier<'_, '_, T, C, S> {
    /// Make sure the run still holds its lock, renewing it when less than half its length is left.
    /// False when the lock is lost: its time has run out by the clock, or a renewal found it gone
    /// or someone else's, or came back after the lease it asked for had already run out, or failed
    /// so that nobody can say whether it was made. The run must then write nothing more.
    ///
    /// A lease that has run out is not renewed: another run may have taken the lock and written,
    /// and nothing here can know it did not.
    async fn keep_lock(&mut self) -> bool {
        if self.lock_lost {
            return false;
        }
        let options = &self.input.options;
        let now = self.client.clock_now();
        let end = self.deadline(now);
        if now >= end {
            self.lock_lost = true;
            return false;
        }
        let remaining = end.saturating_sub(now);
        // Less than half the lease, or no more than one request can last: renew. A request sent
        // with less than its own limit left could outlive the lease.
        if remaining.saturating_mul(2) >= Duration::from_secs(options.lock_seconds)
            && remaining > self.client.request_limit()
        {
            return true;
        }
        // The lock record is in whole Unix seconds: the wall clock the run began at, and the whole
        // seconds that have passed on the client's clock since, or the wall clock as it reads
        // now when that is later. A wall clock set back cannot take the lock's expiry back.
        let counted = options
            .now
            .saturating_add(now.saturating_sub(self.locked_at).as_secs());
        let Some(read) = self.wall_now() else {
            self.lock_lost = true;
            return false;
        };
        let wall = read.max(counted);
        let expires_at = wall.saturating_add(options.lock_seconds);
        // The renewal is held to the lease it renews, as any dispatch is: a store that sends
        // requests sends none, and retries none, at or after its end, on either clock. A renewal
        // that cannot be sent in time fails, and the lock is counted lost.
        let limit = self.store_limit(now);
        match renew_lock_by(
            self.store,
            options.lock_owner,
            wall,
            options.lock_seconds,
            &limit,
        )
        .await
        {
            Ok(true) => {
                let after = self.client.clock_now();
                // The renewal landed (it replaced this run's own record), but it may have taken
                // longer than the lease it renews. Judged by the clocks as they are now, and by the
                // lease as it stood before the renewal, that lease may be over: another run may
                // then have read the lock in the gap, seen it expired, and planned, and what this
                // run has done since is not in its plan. Nothing more is sent or saved. The record
                // is this run's own, so it is released at the end.
                if after >= self.deadline(after) {
                    self.lock_lost = true;
                    self.renewed_late = true;
                    return false;
                }
                let end = lease_end(now, wall, expires_at);
                self.expires_at = expires_at;
                // The renewal counts from the time it was asked for, and it may have taken
                // longer than the lease it asked for: judged by the clocks as they are now, that
                // lease may be over, and another run may already hold the lock.
                if after >= end.min(self.wall_deadline(after)) {
                    self.lock_lost = true;
                    return false;
                }
                self.lease_end = self.lease_end.max(end);
                true
            }
            // The store says that the lock is not this run's: another run holds it, it was taken
            // over, or it is gone.
            Ok(false) => {
                self.lock_lost = true;
                false
            }
            // The renewal failed, and the store cannot say whether it was carried out: the update
            // may have been made before it failed, and the read that would tell did not answer.
            // That is not the answer that the lock is another run's. The run stops sending all the
            // same, and says what is true: it does not know.
            Err(error) => {
                self.lock_lost = true;
                self.renewal_unknown = true;
                self.warnings.push(renewal_warning(&error));
                false
            }
        }
    }

    /// The address of the same section that state binds to `id` already, when there is one (the
    /// first of them by address). Another section's binding is not in the way: a pass and a
    /// campaign with the same number are two different items.
    fn bound_elsewhere(&self, address: &str, id: &str) -> Option<String> {
        let section = |address: &str| {
            address
                .split_once('.')
                .map_or(address.to_owned(), |(s, _)| s.to_owned())
        };
        let wanted = section(address);
        self.state
            .resources
            .iter()
            .find(|(other, bound)| {
                other.as_str() != address && section(other) == wanted && bound.id == id
            })
            .map(|(other, _)| other.clone())
    }

    /// What a run says when its lock is lost and the call or the save in hand was not sent: the
    /// renewal that landed late has a message of its own, because the lease had ended while it was
    /// in flight, and the message says what is true of the resource in hand. "Nothing was sent"
    /// is said only when nothing of it was; when an earlier call of the resource was sent, that
    /// call's outcome is known and is in the resource's report, and the message says so. A renewal
    /// that failed, so that nobody can say whether it was made, is no loss of the lock to another
    /// run, and does not say so ([`RENEWAL_NOT_KNOWN`]).
    fn lost_message(&self) -> String {
        if self.renewal_unknown {
            RENEWAL_NOT_KNOWN.to_owned()
        } else if !self.renewed_late {
            LOCK_LOST.to_owned()
        } else if !self.hand_was_written_to() {
            RENEWED_LATE.to_owned()
        } else {
            RENEWED_LATE_AFTER_WRITES.to_owned()
        }
    }

    /// Put the resource at `address` in hand: nothing of it has been sent yet. `replaces` is the ID
    /// of the item it replaces, when it is a replacement. An order, and the end of a run, have no
    /// resource, and put the empty address in hand.
    fn take_in_hand(&mut self, address: &str, replaces: Option<&str>) {
        self.hand = Hand {
            address: address.to_owned(),
            replaces: replaces.map(str::to_owned),
            writes_before: self.client.writes_dispatched(),
        };
    }

    /// Whether a write has been dispatched for the resource in hand. The client counts the
    /// requests it puts on the wire, so a call that was not made (no credential for it, a body that
    /// could not be built, a time that ran out before it left) is not among them.
    fn hand_was_written_to(&self) -> bool {
        self.client.writes_dispatched() > self.hand.writes_before
    }

    /// What a run says when its lock is lost while it waits for the operation `operation` that the
    /// write `call` started: the write was sent, so a renewal that landed late cannot say that
    /// nothing was. Any other loss of the lock says what [`Applier::lost_message`] says.
    fn lost_while_waiting(&self, call: &WriteCall, operation: &str) -> String {
        if !self.renewed_late {
            return self.lost_message();
        }
        // Only the call that makes a new item leaves a create to be settled by hand.
        let create = (call.id_pointer.is_some() || call.new_id.is_some()).then_some(Making {
            address: self.hand.address.as_str(),
            replaces: self.hand.replaces.as_deref(),
        });
        renewed_late_after(&call.op, Some(operation), create)
    }

    /// The limit a call to the state store carries: the end of the lease as it stands, on both
    /// clocks, with the second the clocks' rounding can hide taken off, as for any dispatch. The
    /// store sends no request, and retries none, at or after it.
    fn store_limit(&self, now: Duration) -> SendLimit {
        SendLimit {
            monotonic: Some(self.deadline(now)),
            wall: Some(self.expires_at.saturating_sub(WALL_ROUNDING.as_secs())),
        }
    }

    /// The wall clock, in Unix seconds, read through the client; `None` when it cannot be read.
    fn wall_now(&self) -> Option<u64> {
        self.client.wall_secs()
    }

    /// The end of the lease on the client's clock, judged on both clocks: the monotonic end, or the
    /// moment the wall clock will reach the lock's expiry less the second rounding can hide,
    /// counted from `now`, whichever is earlier.
    fn deadline(&self, now: Duration) -> Duration {
        self.lease_end.min(self.wall_deadline(now))
    }

    /// When the wall clock will have reached the lock's expiry, less the rounding second, counted
    /// on the client's clock from `now`. A wall clock that cannot be read ends the lease: the
    /// deadline is then no later than any moment.
    fn wall_deadline(&self, now: Duration) -> Duration {
        match self.wall_now() {
            Some(wall) => now.saturating_add(Duration::from_secs(
                self.expires_at
                    .saturating_sub(WALL_ROUNDING.as_secs())
                    .saturating_sub(wall),
            )),
            None => Duration::ZERO,
        }
    }

    /// The time on the client's clock by which a request sent after the last `keep_lock` may still
    /// be dispatched: the end of the lease on both clocks. `None`, with the lock counted as lost,
    /// when the lease is over.
    ///
    /// It is a fixed time on the clock the sender checks, so the time that passes before the
    /// request is sent does not move it. Every write carries it, so the sender, which retries and
    /// waits on its own, does not dispatch a request after the lease ran out ("Locks" in
    /// `docs/06`).
    ///
    /// Nothing is dispatched that could outlive the lease: the time is the end of the lease less
    /// the longest one request can last ([`Client::request_limit`]), on both clocks, so that by the
    /// end of the lease a request has ended or been given up on this side. The sender holds every
    /// retry to the same time.
    fn dispatch_by(&mut self) -> Dispatch {
        if self.lock_lost {
            return Dispatch::Lost;
        }
        let now = self.client.clock_now();
        let end = self.deadline(now);
        if now >= end {
            self.lock_lost = true;
            return Dispatch::Lost;
        }
        let limit = self.client.request_limit();
        let latest = end.saturating_sub(limit);
        if now >= latest {
            // The lease holds, and holds too little for a request: nothing is sent, and the lock
            // is not lost.
            self.out_of_time = true;
            return Dispatch::TooShort;
        }
        let whole_limit = limit.as_secs() + u64::from(limit.subsec_nanos() > 0);
        Dispatch::Go(CallOptions {
            dispatch_by: Some(latest),
            // The sender checks the wall clock too, down to the dispatch: a suspended machine
            // moves the wall clock and hardly the monotonic one.
            dispatch_by_wall: Some(
                self.expires_at
                    .saturating_sub(WALL_ROUNDING.as_secs())
                    .saturating_sub(whole_limit),
            ),
            ..CallOptions::default()
        })
    }

    /// Whether the lease has ended, on either clock, as of now. A call that returns after that
    /// has a result that cannot be trusted: another run may have planned without seeing it. The
    /// lock is then counted as lost, so nothing more is sent or saved.
    fn lease_ended(&mut self) -> bool {
        let now = self.client.clock_now();
        if now >= self.deadline(now) {
            self.lock_lost = true;
        }
        self.lock_lost
    }

    /// A call came back with `SendError::TooLate`: say what that means. The sender refuses an
    /// attempt that could not be dispatched before the lease's end; the lease itself ends later,
    /// so it may still be good. True when it has in fact ended (the lock is then lost, and
    /// nothing is saved); false when it holds, and the run only stops sending writes.
    fn too_late(&mut self) -> bool {
        let now = self.client.clock_now();
        if now >= self.deadline(now) {
            self.lock_lost = true;
        }
        self.out_of_time = true;
        self.lock_lost
    }

    /// The context values of this resource's kind, read once for the kind.
    async fn context_for(&mut self, definition: &Definition, rp: &ResourcePlan) -> ContextRead {
        let id = if definition.singleton {
            rp.id.as_deref()
        } else {
            None
        };
        self.context_for_kind(definition, id).await
    }

    /// As `context_for`, for a call that belongs to the kind and not to one resource. `id` is the
    /// resource's ID for a singleton and `None` for a kind with a list.
    async fn context_for_kind(&mut self, definition: &Definition, id: Option<&str>) -> ContextRead {
        if definition.context.is_empty() {
            let cache = self.caches.entry(definition.kind.clone()).or_default();
            return cache.without_context();
        }
        let universe = self.input.universe;
        let read_context = ReadContext {
            experience_id: universe,
            parent_id: parent_id(definition, universe),
        };
        let cache = self.caches.entry(definition.kind.clone()).or_default();
        cache
            .get(
                self.client,
                definition,
                id,
                &read_context,
                &mut self.warnings,
            )
            .await
            .clone()
    }

    /// Read, before anything is written, the context values the plan did not carry and the run
    /// will need, so that a write that changes the property one is read from (the source
    /// language) cannot change what the calls after it are addressed by.
    async fn read_contexts(&mut self, planned: &Plan) {
        let input = self.input;
        for rp in planned
            .resources
            .iter()
            .filter(|r| r.action != Action::None)
        {
            if let Some(definition) = input.definitions.iter().find(|d| d.kind == rp.kind)
                && needs_context(definition, rp)
            {
                // The values the plan read stay as they were; only the ones that failed are read
                // again, once, before anything is written.
                let id = if definition.singleton {
                    rp.id.as_deref()
                } else {
                    None
                };
                self.retry_context(definition, id).await;
                Box::pin(self.context_for(definition, rp)).await;
            }
        }
        for order in planned.orders.iter().filter(|o| o.is_change()) {
            if let Some(definition) = input.definitions.iter().find(|d| d.kind == order.kind) {
                self.retry_context(definition, None).await;
                self.context_for_kind(definition, None).await;
            }
        }
    }

    /// Read again the context values of a kind that the plan could not read.
    async fn retry_context(&mut self, definition: &Definition, id: Option<&str>) {
        if definition.context.is_empty() {
            return;
        }
        let read_context = ReadContext {
            experience_id: self.input.universe,
            parent_id: parent_id(definition, self.input.universe),
        };
        let cache = self.caches.entry(definition.kind.clone()).or_default();
        cache
            .retry_failed(
                self.client,
                definition,
                id,
                &read_context,
                &mut self.warnings,
            )
            .await;
    }

    /// Write every address the plan will create into the state's pending creates, and save, before
    /// the first create is sent. False when the lock ran out first: nothing was written.
    ///
    /// An item named by the project (`id: label`) needs no entry: its label is its ID, and Roblox
    /// says whether it exists, so a run that died before recording it creates nothing twice.
    async fn record_pending(&mut self, planned: &Plan) -> Result<bool, EngineError> {
        let input = self.input;
        let creating: Vec<(&ResourcePlan, &Definition)> = planned
            .resources
            .iter()
            .filter(|rp| matches!(rp.action, Action::Create | Action::Replace))
            .filter_map(|rp| {
                input
                    .definitions
                    .iter()
                    .find(|d| d.kind == rp.kind)
                    .filter(|d| !d.id_is_label() && d.create.is_some())
                    .map(|d| (rp, d))
            })
            .collect();
        if creating.is_empty() {
            return Ok(true);
        }
        if !self.keep_lock().await {
            return Ok(false);
        }
        let at = input.options.written_at;
        for (rp, definition) in creating {
            // What settling the create by hand carries over: the file the create sends, and for a kind
            // that keeps the old item until the new one is approved, the item a replacement leaves.
            let files = rp
                .uploads
                .iter()
                .map(|upload| (upload.property.clone(), upload.sha256.clone()))
                .collect();
            let replaces = (rp.action == Action::Replace
                && definition
                    .create
                    .as_ref()
                    .is_some_and(|create| create.replace_after_listed))
            .then(|| rp.id.clone())
            .flatten();
            self.state.add_pending_for(&rp.address, at, files, replaces);
            self.pending_added.push(rp.address.clone());
        }
        match self.save().await {
            Ok(()) => Ok(true),
            // A renewal that landed late. Nothing has been sent, so the run stops as it does when
            // the lock is lost just before: no resource is begun.
            Err(SaveStop::RenewedLate) => Ok(false),
            Err(SaveStop::Error(error)) => Err(error),
        }
    }

    /// A create for `address` is over. When nothing was made, its pending entry goes at the next
    /// save; when it may have been made, the entry stays.
    fn settle_pending(&mut self, address: &str, may_have_happened: bool) {
        if may_have_happened {
            self.unknown_outcome.insert(address.to_owned());
        } else if self.state.clear_pending(address) {
            self.pending_dirty = true;
        }
    }

    /// At the end of a run: an entry of an address this run wrote down and did not attempt, or
    /// attempted with nothing made, is removed, and one save stores that. A failure to save is a
    /// warning: the entry stays and the next plan says so.
    async fn finish_pending(&mut self) {
        for address in std::mem::take(&mut self.pending_added) {
            if !self.unknown_outcome.contains(&address) && self.state.clear_pending(&address) {
                self.pending_dirty = true;
            }
        }
        if !self.pending_dirty {
            return;
        }
        let why = match self.save().await {
            Ok(()) => return,
            Err(SaveStop::RenewedLate) => {
                // No resource is in hand at the end of a run: this is a save, and nothing of it
                // was sent.
                self.take_in_hand("", None);
                self.lost_message()
            }
            Err(SaveStop::Error(error)) => error.to_string(),
        };
        self.warnings.push(Warning {
            context: "state".to_owned(),
            pointer: String::new(),
            expected: "the pending creates that made nothing to be cleared".to_owned(),
            found: format!("could not save that: {why}"),
        });
    }

    /// A file record that `rollout state bind` made has the hash of the file and no identity ([`UNREAD_FILE_IDENTITY`]),
    /// and a plan takes the file as the item's own until a run has read the item. This is that read: for each resource
    /// the run did not replace, the identity the plan read for the file is recorded in its place, so that the next
    /// plan compares the file as it does any other (a record is never left unread for good).
    async fn record_unread_identities(&mut self, planned: &Plan) {
        let mut recorded = false;
        for rp in &planned.resources {
            if !matches!(rp.action, Action::None | Action::Update) {
                continue;
            }
            for upload in &rp.uploads {
                let LiveFile::Identity(identity) = &upload.live else {
                    continue;
                };
                let Some(binding) = self
                    .state
                    .resource(&rp.address)
                    .and_then(|bound| bound.files.get(&upload.property))
                    .cloned()
                else {
                    continue;
                };
                if binding.remote_id != UNREAD_FILE_IDENTITY || binding.sha256 != upload.sha256 {
                    continue;
                }
                let fresh = FileBinding::new(&binding.sha256, identity, binding.lossy);
                if self.state.bind_file(&rp.address, &upload.property, fresh) {
                    recorded = true;
                }
            }
        }
        if !recorded {
            return;
        }
        let why = match self.save().await {
            Ok(()) => return,
            Err(SaveStop::RenewedLate) => {
                self.take_in_hand("", None);
                self.lost_message()
            }
            Err(SaveStop::Error(error)) => error.to_string(),
        };
        self.warnings.push(Warning {
            context: "state".to_owned(),
            pointer: String::new(),
            expected: "the identities Roblox shows for the files recorded without one to be saved"
                .to_owned(),
            found: format!("could not save that: {why}"),
        });
    }

    async fn run(
        &mut self,
        planned: &Plan,
    ) -> Result<(Vec<ResourceResult>, Vec<OrderResult>), EngineError> {
        let mut out: Vec<ResourceResult> = Vec::with_capacity(planned.resources.len());
        let mut orders: Vec<OrderResult> = Vec::new();
        let mut written = vec![false; planned.orders.len()];
        self.read_contexts(planned).await;
        if !self.record_pending(planned).await? {
            stop_run(planned, 0, &mut out, &self.lost_message());
            return Ok((out, orders));
        }
        for (index, rp) in planned.resources.iter().enumerate() {
            // This resource is the one in hand, and nothing of it has been sent yet: a lock lost
            // before its first call says so, whatever the resource before it had sent.
            // A replacement leaves its address bound to the old item until the new one is saved.
            let replaces = (rp.action == Action::Replace)
                .then_some(rp.id.as_deref())
                .flatten();
            self.take_in_hand(&rp.address, replaces);
            if rp.action == Action::None {
                out.push(nothing_to_do(rp));
            } else if let Some(why) = self.unknown_save.clone() {
                // The save before this resource's first write may or may not have been made, and
                // the run goes no further: this resource and every one after it are left alone.
                stop_run(planned, index, &mut out, &why);
                return Ok((out, orders));
            } else if !self.keep_lock().await {
                // Stop here: this resource and every one after it are left alone.
                stop_run(planned, index, &mut out, &self.lost_message());
                return Ok((out, orders));
            } else if self.out_of_time {
                // A call ran out of time and the lock is still held: nothing more is sent, but
                // what is known to be safe is saved.
                stop_run(planned, index, &mut out, OUT_OF_TIME);
                self.finish_pending().await;
                return Ok((out, orders));
            } else {
                out.push(Box::pin(self.resource(rp)).await?);
            }
            // A kind's order is written once everything else of the kind is done, its removals
            // included. They are not next to its other resources: every removal comes after every
            // other change, so the kind's last resource is the one with none of its kind after it.
            let last = !planned
                .resources
                .iter()
                .skip(index + 1)
                .any(|next| next.kind == rp.kind);
            if last {
                self.write_orders(planned, Some(&rp.kind), &mut written, &mut orders)
                    .await;
            }
        }
        // An order whose kind has no resource in the plan.
        self.write_orders(planned, None, &mut written, &mut orders)
            .await;
        self.finish_pending().await;
        self.record_unread_identities(planned).await;
        Ok((out, orders))
    }

    /// Write the orders of `kind` (every order not yet written, when `None`).
    async fn write_orders(
        &mut self,
        planned: &Plan,
        kind: Option<&str>,
        written: &mut [bool],
        orders: &mut Vec<OrderResult>,
    ) {
        for (index, order) in planned.orders.iter().enumerate() {
            if written[index] || !order.is_change() || kind.is_some_and(|k| k != order.kind) {
                continue;
            }
            written[index] = true;
            if let Some(result) = self.write_order(order).await {
                orders.push(result);
            }
        }
    }

    async fn save(&mut self) -> Result<(), SaveStop> {
        // After a save whose outcome is not known nothing more is saved: the version this run holds
        // may be the one its own attempt made stale.
        if let Some(why) = &self.unknown_save {
            return Err(SaveStop::Error(EngineError::State {
                message: why.clone(),
            }));
        }
        // A save is a write like any other: it is made only under a lease that has not run out.
        if !self.keep_lock().await {
            // A renewal that landed late is reported through the resource in hand, so that the
            // run's report is kept. Any other loss of the lock ends the run with this error.
            return Err(if self.renewed_late {
                SaveStop::RenewedLate
            } else {
                SaveStop::Error(EngineError::State {
                    message: format!("{}{}", self.lost_message(), self.orphans()),
                })
            });
        }
        let options = &self.input.options;
        self.state.stamp(options.written_by, options.written_at);
        // A store that sends requests sends none, and retries none, past the end of the lease.
        let limit = self.store_limit(self.client.clock_now());
        match self
            .store
            .write_by(&*self.state, self.version.as_deref(), &limit)
            .await
        {
            Ok(new_version) => {
                *self.version = Some(new_version);
                self.saves += 1;
                self.moved = true;
                self.unsaved_creates.clear();
                self.pending_dirty = false;
                Ok(())
            }
            Err(StoreError::Conflict { .. }) => Err(SaveStop::Error(EngineError::State {
                message: format!(
                    "the state changed while apply was running; someone else saved it{}",
                    self.orphans()
                ),
            })),
            // An attempt of the save may have been carried out although it failed, or it was carried
            // out and its answer cannot be read. Nobody can say whether the state was saved, and the
            // run goes no further.
            Err(other) if save_outcome_not_known(&other) => {
                let another_state_stored = matches!(
                    other,
                    StoreError::SaveUnknown {
                        another_state_stored: true,
                        ..
                    }
                );
                self.unknown_save = Some(SAVE_NOT_KNOWN_STOP.to_owned());
                Err(SaveStop::Error(EngineError::State {
                    message: format!(
                        "could not save the state: {}. {}{}",
                        other.to_string().trim_end_matches('.'),
                        save_not_known(self.state.serial, another_state_stored),
                        self.orphans_when(true)
                    ),
                }))
            }
            Err(other) => Err(SaveStop::Error(EngineError::State {
                message: format!("could not save the state: {other}{}", self.orphans()),
            })),
        }
    }

    /// Save the state of the resource in hand. When a renewal of the lock lands late while it is
    /// saved, the run is not lost with an error: the resource fails, with a message that is true of
    /// it, and the resources done before it are reported as they are in any other failed run.
    /// `created` is the create call whose answer has just been bound, when the save is to record
    /// the ID that answer gave. `Ok(false)` says the resource failed that way (`work.stopped`), and
    /// nothing more of it is to be done.
    async fn save_resource(
        &mut self,
        result: &mut ResourceResult,
        work: &mut Work,
        created: Option<&WriteCall>,
    ) -> Result<bool, EngineError> {
        // Whether the lock was lost before this save began decides what the save says, and not
        // whether the resource has failed: a resource can fail for any reason (Roblox refused a
        // call), and then this save is where the lease is found to have ended, which nothing else
        // has said. A failure that was the lost lock says so already.
        let lost_before = self.lock_lost;
        match self.save().await {
            Ok(()) => Ok(true),
            Err(SaveStop::Error(error)) => Err(error),
            Err(SaveStop::RenewedLate) => {
                if !lost_before || result.error.is_none() {
                    let message = match created {
                        Some(call) => self.renewed_late_after_create(call),
                        None => self.lost_message(),
                    };
                    add_error(result, work, message);
                }
                work.stopped = true;
                Ok(false)
            }
        }
    }

    /// What a run says when a renewal landed late at the save of a create's answer: the create was
    /// sent and answered, and the ID is in the answer but in no saved state. Each item created in
    /// this run and not saved is listed with the command that adopts it, as for any failed save.
    fn renewed_late_after_create(&self, call: &WriteCall) -> String {
        format!(
            "the lease ended while the lock was being renewed, after {} was sent and answered; another run may have planned in the gap{}. Run rollout plan.",
            call.op,
            self.orphans()
        )
    }

    /// The save of the ID a create answered with failed (`error` says how), and the run has the ID
    /// and holds the lock still, as far as it knows. The run stops with `error` all the same, but
    /// first it sends the calls the definition marks `even-if-unsaved` to the new item
    /// ("A call that is sent when the ID of a new item could not be saved" in `docs/13`): Roblox
    /// cannot create a campaign paused, so its pause is an update after the create, and a run that
    /// stopped between the two left the campaign running, with the entry that holds the address
    /// keeping every later run from pausing it.
    ///
    /// Only those calls go out, and each goes as any call of a run does, so a lost lock, a lease
    /// that has ended, a missing flag and Roblox's refusal send nothing, and say so. The error the
    /// run ends with says what was sent and what was not, and is the error it had without them when
    /// the definition has no such call for the item. The pending entry stays, as it does for any
    /// create whose ID was not saved: nothing here saves.
    #[allow(clippy::too_many_arguments)]
    async fn stop_at_unsaved_create(
        &mut self,
        definition: &Definition,
        rp: &ResourcePlan,
        id: &str,
        ctx: &ContextRead,
        left: &[(String, Value)],
        error: EngineError,
    ) -> EngineError {
        let EngineError::State { message } = error else {
            return error;
        };
        let wanted = wanted_unsaved(definition, left);
        if wanted.is_empty() {
            return EngineError::State { message };
        }
        // What the calls came to, apart from the resource's own report: this run ends in an error,
        // which is all that is said of them.
        let mut sent = ResourceResult {
            address: rp.address.clone(),
            kind: rp.kind.clone(),
            id: Some(id.to_owned()),
            outcome: Outcome::Unchanged,
            written: Vec::new(),
            unconfirmed: Vec::new(),
            skipped: Vec::new(),
            held: Vec::new(),
            notes: Vec::new(),
            error: None,
        };
        // The item is one this run has just created, so a `$property.<name>` in a call takes the
        // project's value, which it was created with: Roblox's list may not show it yet, or may show
        // it somewhere else ("A property's value in a parameter" in `docs/13`).
        let mut work = Work {
            desired: rp.desired.clone(),
            created: true,
            ..Work::default()
        };
        let known = Known {
            desired: &rp.desired,
            ..Known::default()
        };
        Box::pin(self.update_calls(
            definition, id, ctx, &wanted, known, true, &mut sent, &mut work,
        ))
        .await;
        let shown = |names: &[String]| -> String {
            names
                .iter()
                .map(|name| match wanted.iter().find(|(n, _)| n == name) {
                    Some((_, value)) => format!("{name} {}", show_value(value, false)),
                    None => name.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let item = format!("{} (ID {id})", rp.address);
        let mut said: Vec<String> = Vec::new();
        if !sent.written.is_empty() {
            said.push(format!(
                "Before it stopped, apply sent {CANNOT_WAIT_FOR_THE_SAVE} of {item}: {}.",
                shown(&sent.written)
            ));
        }
        if !sent.skipped.is_empty() {
            let held: Vec<String> = sent
                .skipped
                .iter()
                .map(|s| {
                    format!(
                        "{} ({})",
                        shown(std::slice::from_ref(&s.name)),
                        s.reason.trim_end_matches('.')
                    )
                })
                .collect();
            said.push(format!(
                "Apply did not send {CANNOT_WAIT_FOR_THE_SAVE} of {item}: {}.",
                held.join("; ")
            ));
        }
        if let Some(why) = &sent.error {
            said.push(could_not_send(&item, why));
        }
        if said.is_empty() {
            return EngineError::State { message };
        }
        EngineError::State {
            message: format!("{}. {}", message.trim_end_matches('.'), said.join(" ")),
        }
    }

    /// What to add to a save error: each item this run created that no saved state names, with
    /// the command that adopts it. A replacement says that the old item was not removed, in the
    /// words a replacement that failed afterwards uses, and its command carries `--force`: the
    /// address is bound to the old item still, and `state bind` refuses to replace a binding
    /// without it.
    fn orphans(&self) -> String {
        self.orphans_when(false)
    }

    /// As [`Applier::orphans`]. With `not_known`, the save that failed may have been made, so the
    /// items are not said to be missing from the saved state, only to be looked for in it.
    fn orphans_when(&self, not_known: bool) -> String {
        if self.unsaved_creates.is_empty() {
            return String::new();
        }
        let items: Vec<String> = self
            .unsaved_creates
            .iter()
            .map(|Unsaved { address, id, replaces }| match (replaces, not_known) {
                (None, false) => format!("{address} is ID {id} (rollout state bind {address} {id})"),
                (None, true) => format!(
                    "{address} is ID {id} (if rollout state show does not list it, rollout state bind {address} {id})"
                ),
                (Some(old), false) => format!(
                    "{address} is ID {id}, and the old item {old} was not removed (rollout state bind {address} {id} --force)"
                ),
                (Some(old), true) => format!(
                    "{address} is ID {id}, and the old item {old} was not removed (if rollout state show does not list it, rollout state bind {address} {id} --force)"
                ),
            })
            .collect();
        let force = if self
            .unsaved_creates
            .iter()
            .any(|item| item.replaces.is_some())
        {
            " (with --force for a replacement)"
        } else {
            ""
        };
        if not_known {
            return format!(
                ". These items were created in this run, and whether the saved state names them is not known: {}. Adopt each that is missing with rollout state bind <address> <id>{force}, or it will be created again",
                items.join("; ")
            );
        }
        format!(
            ". These items were created in this run and are not in the saved state: {}. Adopt each with rollout state bind <address> <id>{force}, or it will be created again",
            items.join("; ")
        )
    }

    async fn resource(&mut self, rp: &ResourcePlan) -> Result<ResourceResult, EngineError> {
        let mut result = unchanged(rp);
        let mut work = Work {
            desired: rp.desired.clone(),
            before: rp
                .changes
                .iter()
                .map(|c| (c.name.clone(), c.from.clone()))
                .collect(),
            unjudged: rp.unjudged.iter().map(|s| s.name.clone()).collect(),
            held_before: rp.skipped.iter().map(|s| s.name.clone()).collect(),
            ..Work::default()
        };
        let input = self.input;
        // The files this resource may upload, as the plan saw them. A create or a replacement
        // makes a new item, which has no file of its own to tell the upload from.
        let new_item = matches!(rp.action, Action::Create | Action::Replace);
        self.expected = rp
            .uploads
            .iter()
            .map(|upload| PlannedUpload {
                live: if new_item {
                    LiveFile::Absent
                } else {
                    upload.live.clone()
                },
                ..upload.clone()
            })
            .collect();
        if rp.action == Action::Update
            && let Some(definition) = input.definitions.iter().find(|d| d.kind == rp.kind)
        {
            // A file the project sets that is neither a change nor skipped was read by the plan
            // and found to be what state says it is.
            work.current = rp
                .desired
                .iter()
                .map(|(name, _)| name)
                .filter(|name| {
                    definition
                        .property(name)
                        .is_some_and(|p| matches!(p.kind, PropertyKind::File { .. }))
                        && !rp.changes.iter().any(|c| c.name == **name)
                        && !rp.skipped.iter().any(|s| s.name == **name)
                })
                .cloned()
                .collect();
        }
        let Some(definition) = input.definitions.iter().find(|d| d.kind == rp.kind) else {
            fail(
                &mut result,
                &mut work,
                format!("no definition for the kind `{}`", rp.kind),
            );
            result.outcome = Outcome::Failed;
            return Ok(result);
        };

        work.queued = rp.queued_by_roblox(definition);

        // An ID with another number of pieces than the kind's would be taken apart into the pieces of
        // another item: nothing is sent for it (the plan holds such an item, and this is the check under it).
        if matches!(rp.action, Action::Update | Action::Remove | Action::Replace)
            && let Some(problem) = rp
                .id
                .as_deref()
                .and_then(|id| rollout_resources::id_pieces_problem(definition, id))
        {
            fail(
                &mut result,
                &mut work,
                format!("{problem}: nothing was sent for it"),
            );
            result.outcome = Outcome::Failed;
            return Ok(result);
        }

        let ctx = if needs_context(definition, rp) {
            Box::pin(self.context_for(definition, rp)).await
        } else if definition
            .list
            .as_ref()
            .is_some_and(|list| list.scope.is_some())
        {
            // A list made for each value is made for the values the plan was, whatever else the calls
            // of this resource need: the read that confirms a write lists them again.
            self.caches
                .get(&definition.kind)
                .map_or_else(ContextRead::default, ContextCache::without_context)
        } else {
            // Nothing of the kind's context is needed, but every read of the kind is judged by the versions its reads
            // have shown.
            ContextRead {
                versions: self
                    .caches
                    .get(&definition.kind)
                    .map(ContextCache::version_log)
                    .unwrap_or_default(),
                ..ContextRead::default()
            }
        };
        let ctx = &ctx;

        if let Some(blocked) = definition.blocked_by.as_ref() {
            self.asked_entries.insert(
                rp.address.clone(),
                rp.desired
                    .iter()
                    .find(|(name, _)| *name == blocked.property)
                    .and_then(|(_, value)| value.as_object().cloned()),
            );
        }

        match rp.action {
            Action::None => {}
            Action::Create => {
                Box::pin(self.create(definition, rp, ctx, &mut result, &mut work)).await?;
            }
            Action::Replace => {
                // What the plan said of the item the replacement removes (a thumbnail the active
                // configuration shows) is said again in the result.
                result.notes.extend(
                    rp.notes
                        .iter()
                        .filter(|note| note.name == crate::plan::REPLACE_NOTE)
                        .cloned(),
                );
                Box::pin(self.replace(definition, rp, ctx, &mut result, &mut work)).await?;
            }
            Action::Update => {
                // The state is read afresh, and again by the kind's guard, so an item that left the state a
                // write needs between the plan and this call is not written ("A write that waits for the
                // item's state" in `docs/13`).
                // A kind that makes this read also takes the values it sends for what the project leaves out from
                // it, not from the plan's read, which may be old by now.
                let guard = match rp.id.as_deref() {
                    Some(id) if !rp.changes.is_empty() => {
                        let carried = whole_carried(definition, rp);
                        let more: Vec<&str> = rp
                            .live
                            .iter()
                            .map(|(name, _)| name.as_str())
                            .chain(carried.iter().map(String::as_str))
                            .collect();
                        Box::pin(self.guard_read(definition, id, ctx, (&more, false))).await
                    }
                    _ => None,
                };
                // An item that is gone holds every change; one the kind's guard holds, only the changes whose
                // calls have no guard of their own ("A guard of one call" in `docs/13`): those are judged
                // by theirs, just before the call.
                let gone = match &guard {
                    Some((Verdict::Gone(why), _)) => {
                        Some(format!("Roblox no longer has it ({why})"))
                    }
                    // A read that could not be read says nothing of the item, so no change is made on its strength: a call
                    // with a guard of its own would be judged by a read of its own, but the changes the plan offered were
                    // judged by this one.
                    Some((_, sources)) => crate::plan::identifying_source(definition)
                        .and_then(|source| sources.failure(source))
                        .map(|why| {
                            format!(
                                "Roblox's read of it just before the call could not be read ({why}), so rollout cannot tell what Roblox has; nothing was sent; run again"
                            )
                        }),
                    None => None,
                };
                let kind_hold = match &guard {
                    Some((Verdict::Hold { reason, .. }, _)) => Some(reason.clone()),
                    _ => None,
                };
                let mut held_changes: Vec<(String, String)> = Vec::new();
                let guard_holds_from = work.holds.len();
                for change in &rp.changes {
                    let reason = gone.clone().or_else(|| {
                        hold_of_change(
                            definition,
                            &update_targets_for(definition, change),
                            kind_hold.as_deref(),
                            &[],
                        )
                    });
                    if let Some(reason) = reason {
                        if !work.held_before.contains(&change.name) {
                            work.held_before.push(change.name.clone());
                        }
                        work.holds.push((change.name.clone(), reason.clone()));
                        held_changes.push((change.name.clone(), reason));
                    }
                }
                // A change the plan offered that this read just before the call keeps from being written (the item is
                // gone, the kind's guard holds it, or the read could not be read) fails the run, as a config's held change
                // does ("A change held at apply fails the run" in `docs/13`), unless the plan showed that very hold.
                if guard.is_some() {
                    record_held(rp, &work, guard_holds_from, &mut result);
                }
                let held = !held_changes.is_empty();
                match rp.id.as_deref() {
                    Some(_) if rp.changes.is_empty() => {}
                    Some(_) if held && held_changes.len() == rp.changes.len() => {
                        for (name, reason) in &held_changes {
                            skip(&mut result, &mut work, name, reason.clone());
                        }
                    }
                    Some(id) => {
                        for (name, reason) in &held_changes {
                            skip(&mut result, &mut work, name, reason.clone());
                        }
                        let mut values: Vec<(String, Value)> = rp
                            .changes
                            .iter()
                            .filter(|c| !held_changes.iter().any(|(name, _)| *name == c.name))
                            .map(|c| (c.name.clone(), c.to.clone()))
                            .collect();
                        // A kind that Roblox refuses to overwrite while another item runs is judged again just before
                        // the call, from a fresh read: the whole call, or the partial one with its holds.
                        let holds_from = work.holds.len();
                        if let Some(blocked) = definition.blocked_by.as_ref() {
                            self.planned_members
                                .insert(rp.address.clone(), planned_members(rp, &blocked.property));
                        }
                        Box::pin(self.judge_blocked(
                            definition,
                            (rp, id, ctx),
                            &mut values,
                            &mut result,
                            &mut work,
                        ))
                        .await;
                        let mut unread = unread_names(definition, &rp.skipped, &rp.desired);
                        let mut live = match &guard {
                            Some((_, sources)) => {
                                self.fresh_live(definition, rp, sources, &mut unread)
                            }
                            None => rp.live.clone(),
                        };
                        // What a whole call carries beside the entries, when the project leaves them out, is what Roblox has just
                        // before the call, not what the plan read (a completion may have published into it since).
                        let carry_held = Box::pin(self.carry_fresh(
                            definition,
                            (rp, id, ctx),
                            (&values, &work.safe, work.partial),
                            (&mut live, &mut unread),
                        ))
                        .await;
                        // A value carried that the two reads did not agree on, or that read empty where the plan read
                        // members, holds the whole call: nothing is sent for the item.
                        if let Some(reason) = &carry_held {
                            for (name, _) in &values {
                                hold(&mut result, &mut work, name, reason.clone());
                            }
                        }
                        let held: Vec<(String, Value)> = rp
                            .changes
                            .iter()
                            .filter_map(|c| c.from.clone().map(|from| (c.name.clone(), from)))
                            .collect();
                        let safe = work.safe.clone();
                        let known = Known {
                            desired: &rp.desired,
                            live: &live,
                            unread: &unread,
                            address: &rp.address,
                            held: &held,
                            safe: &safe,
                        };
                        if carry_held.is_none() {
                            Box::pin(self.update_calls(
                                definition,
                                id,
                                ctx,
                                &values,
                                known,
                                false,
                                &mut result,
                                &mut work,
                            ))
                            .await;
                        }
                        self.record_publications(definition, rp, &result);
                        // A change a hold found now kept from being written fails the run, for every kind and not only a
                        // config kind (round 58; "A change held at apply fails the run" in `docs/13`).
                        record_held(rp, &work, holds_from, &mut result);
                        // An item named by the project is bound once a write for it has
                        // succeeded, so that taking it out of the project is noticed later. One
                        // that no call reached is not rollout's yet.
                        if definition.id_is_label()
                            && work.made > 0
                            && self.state.resource(&rp.address).is_none()
                        {
                            self.state.bind(&rp.address, id);
                            work.unsaved = true;
                        }
                    }
                    None => fail(&mut result, &mut work, "the plan has no ID".to_owned()),
                }
            }
            Action::Remove => {
                // What the plan said under the removal (a thumbnail the active configuration shows) is
                // said again in the result.
                result.notes.extend(rp.notes.iter().cloned());
                let verdict = match rp.id.as_deref() {
                    Some(id) if !matches!(definition.remove, RemoveDef::None) => self
                        .guard_read(definition, id, ctx, (&[], true))
                        .await
                        .map(|(verdict, _)| verdict),
                    _ => None,
                };
                if let Some(Verdict::Hold { reason, .. }) = verdict {
                    // The plan offered this removal, and the read just before it keeps it from being made (the draft is
                    // not at rest, or the read could not be read): the run fails ("A change held at apply fails the run"
                    // in `docs/13`).
                    hold_removal(rp, &mut result, &mut work, reason);
                } else if let (Some(Verdict::Forget(_) | Verdict::Gone(_)), Some(held)) = (
                    &verdict,
                    self.kept_forgets
                        .iter()
                        .find(|(id, _)| Some(id.as_str()) == rp.id.as_deref())
                        .map(|(_, reason)| reason.clone()),
                ) {
                    // The project's configs were held for the winner this experiment rolled out: forgetting it must not
                    // carry the rollback through. The plan offered the forget, so the hold fails the run.
                    hold_removal(rp, &mut result, &mut work, held);
                } else if let (Some(Verdict::Forget(_) | Verdict::Gone(_)), Some(id)) =
                    (&verdict, rp.id.as_deref())
                    && let Some(unread) = Box::pin(self.forget_unjudged(definition, id)).await
                {
                    // A config of the project that was not read and judged in this run (it could not be read, was doubted, or
                    // was believed absent) may undo the winner this experiment rolled out: the forget the plan offered is
                    // held, and the run fails ("A finished experiment is forgotten once its configs are judged" in `docs/13`).
                    // A read before the forget that answers 404 is judged the same way (round 58): one wrong 404 must not
                    // skip the judgement.
                    hold_removal(rp, &mut result, &mut work, unread);
                } else if let (Some(Verdict::Forget(_)), Some(id)) = (&verdict, rp.id.as_deref()) {
                    // The experiment is finished and Roblox keeps it: nothing is sent, the label is forgotten, and
                    // there is no warning, since nothing went wrong ("An item that is finished" in `docs/13`).
                    self.deleted
                        .insert((definition.kind.clone(), id.to_owned()));
                    self.changed.insert(definition.kind.clone());
                    work.forgotten = true;
                } else if let (Some(Verdict::Gone(why)), Some(id)) = (verdict, rp.id.as_deref()) {
                    // The read says Roblox no longer has it (404, or a value `gone-when` names), and the judgement above
                    // holds nothing: there is nothing to remove, so no call is made and the label is forgotten, with a
                    // warning in case the read was wrong.
                    self.deleted
                        .insert((definition.kind.clone(), id.to_owned()));
                    self.changed.insert(definition.kind.clone());
                    self.warnings.push(Warning {
                        context: result.address.clone(),
                        pointer: String::new(),
                        expected: "the resource to be there to remove".to_owned(),
                        found: format!("it was already gone ({why})"),
                    });
                } else {
                    match (&definition.remove, rp.id.as_deref()) {
                (RemoveDef::Set(values), Some(id)) => {
                    work.removal = true;
                    // The values that remove the item are the project's values for the calls
                    // that write them: what one is sent with is found among them.
                    let known = Known {
                        desired: values,
                        ..Known::default()
                    };
                    Box::pin(self.update_calls(
                        definition,
                        id,
                        ctx,
                        values,
                        known,
                        false,
                        &mut result,
                        &mut work,
                    ))
                    .await;
                }
                (RemoveDef::Call(_), Some(id)) => {
                    Box::pin(self.remove_call(definition, id, ctx, &mut result, &mut work, true))
                        .await;
                }
                // Roblox has no call to remove it, or a call it is known to refuse: the item is
                // only forgotten, and still there.
                (RemoveDef::None, _) => self.warnings.push(Warning {
                    context: rp.address.clone(),
                    pointer: String::new(),
                    expected: "the item to be removed".to_owned(),
                    found: format!(
                        "rollout cannot remove a {}: it is forgotten here, and Roblox still has it",
                        definition.kind
                    ),
                }),
                _ => {}
                }
                }
            }
        }

        // A hold the plan made and the judgement just before the call makes again is said once.
        let mut said: Vec<(String, String)> = Vec::new();
        result.skipped.retain(|s| {
            let key = (s.name.clone(), s.reason.clone());
            let new = !said.contains(&key);
            said.push(key);
            new
        });

        if work.stopped {
            // The lock was lost to a renewal that landed late while this resource's state was
            // being saved. The failure is recorded; nothing more is read, sent or saved for it.
            result.outcome = Outcome::Failed;
            return Ok(result);
        }

        if let Some(id) = result.id.clone() {
            self.finish_files(definition, &mut result, &mut work);
            Box::pin(self.confirm(definition, &id, ctx, &mut result, &mut work)).await;
            self.judge_reported(&mut result, &mut work);
        }

        // A change that commits money and could not be judged was not written, and is not passed
        // over: the resource fails for it, whatever else it did, so that the run does.
        if let Some(message) = rp.unjudged_message() {
            fail_also(&mut result, &mut work, message);
        }

        // A removal by setting values is evidenced by reading them back: while they are not as
        // set, or could not be read, the item stays in state and the next plan offers the removal
        // again. A removal by a call has its response for evidence.
        let removal_unconfirmed =
            matches!(definition.remove, RemoveDef::Set(_)) && !result.unconfirmed.is_empty();
        if rp.action == Action::Remove && !work.failed && !work.blocked && !removal_unconfirmed {
            self.state.unbind(&rp.address);
            work.unbound = true;
            work.unsaved = true;
        }
        if work.unsaved && !Box::pin(self.save_resource(&mut result, &mut work, None)).await? {
            // The lock was lost at the save: what the resource's calls did is in its report, and
            // the state they changed was not saved.
            result.outcome = Outcome::Failed;
            return Ok(result);
        }

        result.outcome = if work.failed {
            Outcome::Failed
        } else if work.unbound && work.forgotten {
            Outcome::Forgotten
        } else if work.unbound {
            Outcome::Removed
        } else if work.created && rp.action == Action::Replace {
            Outcome::Replaced
        } else if work.created {
            Outcome::Created
        } else if work.made > 0 {
            Outcome::Updated
        } else if work.already && !work.blocked {
            Outcome::Unchanged
        } else {
            Outcome::Skipped
        };
        Ok(result)
    }

    /// What a call's answer listed as failed, once the read that confirms the writes has been made
    /// ("A failure inside a success" in `docs/13`). The read decides: when every property the call
    /// carried is shown written, the list is only said in a note; when some are not, the resource fails,
    /// and says which, while the ones that are shown stay confirmed.
    fn judge_reported(&self, result: &mut ResourceResult, work: &mut Work) {
        let Some(said) = work.reported.take() else {
            return;
        };
        if result.unconfirmed.is_empty() {
            result.notes.push(Note {
                name: "(answer)".to_owned(),
                text: format!("{said}, but reading it back shows every value written"),
            });
            return;
        }
        let names: Vec<&str> = result.unconfirmed.iter().map(|u| u.name.as_str()).collect();
        let made = if work.created {
            "the item was made and is bound; "
        } else {
            ""
        };
        fail_also(
            result,
            work,
            format!(
                "{said}; {made}reading it back does not show {} written",
                names.join(", ")
            ),
        );
    }

    /// The values a call is built from, with each sealed value's `{ env: NAME }` replaced by the
    /// variable's value sealed to the public key and encoded in base64. The variable is read here,
    /// now, and the plaintext lives only until it has been sealed: what comes back, and what the
    /// plan and state hold, never has it.
    fn seal_values(
        &self,
        definition: &Definition,
        values: &[(String, Value)],
        context: &ParamContext<'_>,
    ) -> Result<Vec<(String, Value)>, Unsealable> {
        let mut out = Vec::with_capacity(values.len());
        for (name, value) in values {
            let Some(PropertyKind::Sealed { seal: key }) =
                definition.property(name).map(|p| &p.kind)
            else {
                out.push((name.clone(), value.clone()));
                continue;
            };
            let Some(variable) = sealed_variable(value) else {
                return Err(Unsealable::Fail(format!(
                    "{name}: expected the environment variable that holds the value: value: {{ env: NAME }}"
                )));
            };
            let Some(secret) = self.sealing.secret(variable) else {
                return Err(Unsealable::Skip {
                    property: name.clone(),
                    reason: not_set_reason(variable),
                });
            };
            let public_key = resolve_params(&[("seal".to_owned(), key.clone())], context)
                .map_err(|message| Unsealable::Fail(format!("{name}: {message}")))?
                .remove("seal")
                .and_then(|key| key.as_str().map(str::to_owned))
                .ok_or_else(|| {
                    Unsealable::Fail(format!("{name}: the public key to seal to has no text"))
                })?;
            let sealed = seal(&public_key, &secret)
                .map_err(|error| Unsealable::Fail(format!("{name}: {error}")))?;
            out.push((name.clone(), Value::String(sealed)));
        }
        Ok(out)
    }

    /// Create an item, and settle its pending create: when the item's ID was bound, the entry went
    /// with that save; when nothing was made, it goes at the next save; when the create may have
    /// been made (no answer, a 5xx), it stays, and a plan will not create the address again.
    async fn create(
        &mut self,
        definition: &Definition,
        rp: &ResourcePlan,
        ctx: &ContextRead,
        result: &mut ResourceResult,
        work: &mut Work,
    ) -> Result<(), EngineError> {
        Box::pin(self.create_item(definition, rp, ctx, result, work)).await?;
        if !work.created {
            let unknown = self.unknown_outcome.contains(&rp.address);
            self.settle_pending(&rp.address, unknown);
        }
        Ok(())
    }

    async fn create_item(
        &mut self,
        definition: &Definition,
        rp: &ResourcePlan,
        ctx: &ContextRead,
        result: &mut ResourceResult,
        work: &mut Work,
    ) -> Result<(), EngineError> {
        if definition.create.is_none() {
            skip(
                result,
                work,
                RESOURCE_CREATE,
                crate::plan::cannot_create(definition, &rp.address),
            );
            return Ok(());
        }
        // A replacement is made from every value the project sets, not only the ones that changed.
        let desired: Vec<(String, Value)> = if rp.action == Action::Replace {
            rp.desired.clone()
        } else {
            rp.changes
                .iter()
                .map(|c| (c.name.clone(), c.to.clone()))
                .collect()
        };
        // A property listed under `sent-with` goes in the create call too, with the project's
        // value, and so does whatever it lists in turn. A new item has no live value to take.
        let mut desired = desired;
        let mut next = 0;
        while let Some((name, _)) = desired.get(next).cloned() {
            next += 1;
            for listed in sent_with(definition, &name, true) {
                if desired.iter().any(|(n, _)| *n == listed) {
                    continue;
                }
                match rp.desired.iter().find(|(n, _)| *n == listed) {
                    Some((_, value)) => desired.push((listed, value.clone())),
                    None => {
                        skip(
                            result,
                            work,
                            RESOURCE_CREATE,
                            format!(
                                "`{listed}` is sent with `{name}`, and the project does not set it"
                            ),
                        );
                        return Ok(());
                    }
                }
            }
        }
        work.values = desired.clone();
        // What the create names in its parameters is the project's to set: a call cannot be made
        // without it.
        if let Some(missing) = create_params_unset(definition, &desired).into_iter().next() {
            skip(
                result,
                work,
                RESOURCE_CREATE,
                crate::plan::missing_for_create_reason(definition, &rp.address, &missing),
            );
            return Ok(());
        }
        // A value the kind's list would leave out is never sent: the plan holds such a create, and
        // this is the net under it ("A create the list would not show" in `docs/13`).
        if filters_the_project_sets(definition, &desired) {
            let held = match unlisted_values(definition, &desired, &ctx.values) {
                Ok(found) => found
                    .first()
                    .map(|unlisted| unlisted.reason(&definition.kind, &rp.address)),
                Err(reason) => Some(format!(
                    "could not tell whether the list would show it: {reason}"
                )),
            };
            if let Some(reason) = held {
                skip(result, work, RESOURCE_CREATE, reason);
                return Ok(());
            }
        }
        // An item named by the project has its ID before it exists: its label.
        let named_id = if definition.id_is_label() {
            rp.id.as_deref()
        } else {
            None
        };
        // The values the create's parameters take from the project, beside the kind's context.
        let mut call_context: ContextValues = ctx.values.clone();
        call_context.extend(create_property_values(definition, &desired));
        let context = ParamContext {
            id: named_id,
            experience_id: Some(self.input.universe),
            parent_id: parent_id(definition, self.input.universe),
            value: None,
            context: &call_context,
            fresh: &[],
        };
        // A create with nothing to carry is not made: the item is addressed by its label, and
        // what the project sets is written through the update targets.
        if create_carries_nothing(definition, &desired) {
            let Some(new_id) = named_id.map(str::to_owned) else {
                let message =
                    "the plan named no ID for the new resource, so it could not be recorded"
                        .to_owned();
                fail(result, work, message);
                return Ok(());
            };
            // The item is recorded only once a call for it has succeeded: nothing here creates
            // it, so the update calls that stand in for the create are the evidence.
            let before = result.id.replace(new_id.clone());
            if !desired.is_empty() {
                let known = Known {
                    desired: &rp.desired,
                    ..Known::default()
                };
                Box::pin(self.update_calls(
                    definition, &new_id, ctx, &desired, known, false, result, work,
                ))
                .await;
            }
            if work.made > 0 {
                self.state.bind(&rp.address, &new_id);
                self.unsaved_creates.push(Unsaved::of(rp, &new_id));
                self.changed.insert(definition.kind.clone());
                self.created.insert(rp.address.clone());
                work.created = true;
                Box::pin(self.save_resource(result, work, None)).await?;
            } else {
                result.id = before;
            }
            return Ok(());
        }
        let to_send = match self.seal_values(definition, &desired, &context) {
            Ok(values) => values,
            Err(Unsealable::Skip { reason, .. }) => {
                skip(result, work, RESOURCE_CREATE, reason);
                return Ok(());
            }
            Err(Unsealable::Fail(message)) => {
                fail(result, work, message);
                return Ok(());
            }
        };
        let (mut call, left) = match plan_create(definition, &to_send, &context) {
            Ok(found) => found,
            Err(message) => {
                fail(result, work, message);
                return Ok(());
            }
        };
        drop(to_send);
        // A create that carries `$idempotency` gets a key made from the request: the same create
        // sent again is one item at Roblox's end, and a changed one is another.
        if let Err(message) = crate::idempotency::fill(&mut call, self.input.universe, &rp.address)
        {
            fail(result, work, message);
            return Ok(());
        }
        // The guard every write of the config passes, a create included ("A write that is refused while another item
        // runs" in `docs/13`).
        #[cfg(test)]
        seam::tamper(&mut call);
        // A create of a kind whose 404 is believed only when a second call agrees (`absent-only-if`, a config) is sent only
        // when a read just before it answers 404 and the second call agrees again: the plan's 404 may have been wrong, and
        // the create's whole overwrite would publish the project's values over what is there ("An item that is never gone"
        // in `docs/13`).
        if crate::plan::identifying_source(definition)
            .and_then(|source| definition.source(source))
            .is_some_and(|source| source.absent_only_if.is_some())
            && let Some(label) = named_id
            && let Some(reason) =
                Box::pin(self.unconfirmed_absence(definition, (label, &rp.address), ctx)).await
        {
            result.held.push(Skipped {
                name: RESOURCE_CREATE.to_owned(),
                reason: reason.clone(),
            });
            hold(result, work, RESOURCE_CREATE, reason);
            return Ok(());
        }
        if let Some(label) = named_id {
            match Box::pin(self.guard_write(definition, (label, &rp.address), ctx, (&call, true)))
                .await
            {
                crate::blocked::Guarded::Clear => {}
                crate::blocked::Guarded::Held(reason) => {
                    // The plan offered this create, and the guard holds it now: the run fails.
                    result.held.push(Skipped {
                        name: RESOURCE_CREATE.to_owned(),
                        reason: reason.clone(),
                    });
                    hold(result, work, RESOURCE_CREATE, reason);
                    return Ok(());
                }
                crate::blocked::Guarded::Breaks(message) => {
                    fail(result, work, message);
                    return Ok(());
                }
            }
        }
        // An answer that lists failures is judged by what the list shows when the entry's ID is the one
        // its values give and the kind can read each property back ("A failure inside a success" in
        // `docs/13`): the entry may have been made with only some of what was sent.
        let tolerate =
            call.new_id.is_some() && definition.list.is_some() && reads_back(definition, &call);
        let (outcome, files, identity) = match Box::pin(self.send_tolerating(&call, tolerate)).await
        {
            Sent::Made(outcome, files, identity) => (outcome, files, identity),
            Sent::NotMade(reason) => {
                skip(result, work, RESOURCE_CREATE, reason);
                return Ok(());
            }
            Sent::Failed(message, _, fate) => {
                // A request that may have reached Roblox may have made the item.
                if matches!(fate, Fate::Unknown | Fate::Open) {
                    self.unknown_outcome.insert(rp.address.clone());
                }
                // A create that came back after the lease ended is not trusted, but the ID in its
                // answer is what whoever adopts the item would otherwise have to find.
                // For a replacement the address is bound to the old item, which `bind` replaces
                // only with `--force`; the old ID again keeps it and clears the entry.
                let replaces = (rp.action == Action::Replace)
                    .then_some(rp.id.as_deref())
                    .flatten();
                // What the answer said the ID is; failing that, the ID the project's values give the item,
                // when the create makes one that way.
                let answered = self.late_create_id.take();
                let (known, how) = match (answered, &call.new_id) {
                    (Some(id), _) => (Some(id), "Roblox answered with the ID"),
                    (None, Some(made)) => (Some(made.clone()), "The item would have the ID"),
                    (None, None) => (None, ""),
                };
                // An operation that finished with a failure made nothing: no ID to adopt, and no mark.
                let (adopt, said) = if fate == Fate::Failed {
                    (String::new(), failed_create_note(&rp.address))
                } else {
                    let hint = adoption_hint(&rp.address, replaces, known.as_deref(), how);
                    // An operation that failed with an error that leaves the outcome open may have made the
                    // item, and the answer has no ID to adopt it by: say what a person does.
                    let said = if fate == Fate::Open && hint.is_empty() {
                        open_create_note(&rp.address, &definition.kind)
                    } else {
                        String::new()
                    };
                    (hint, said)
                };
                fail(
                    result,
                    work,
                    format!(
                        "{message}{adopt}{said}{}",
                        rotated_key_hint(definition, &call)
                    ),
                );
                return Ok(());
            }
        };
        let reported = self.reported_failure.take();
        let new_id = if definition.id_is_label() {
            named_id.map(str::to_owned)
        } else if let Some(made) = &call.new_id {
            // The ID the project's values give the item: what the list will call it, whatever the
            // answer holds.
            Some(made.clone())
        } else {
            match (&call.id_pointer, &outcome.json) {
                (Some(pointer), Some(body)) => {
                    Reader::new(body, call.op.clone(), &mut self.warnings)
                        .id(pointer)
                        .known()
                }
                _ => None,
            }
        };
        let Some(new_id) = new_id else {
            // The create was made and its ID is not known: the entry stays, for a person to adopt
            // the item.
            self.unknown_outcome.insert(rp.address.clone());
            let message = if definition.id_is_label() {
                format!(
                    "{}: the create call succeeded, but the plan named no ID for the new resource, so it could not be recorded",
                    call.op
                )
            } else {
                // With `finished-in`, the response is the finished operation's own member: say what it held.
                let finished = match (&call.wait, &outcome.json) {
                    (Some(wait), Some(json)) if matches!(wait.done, Done::Member(_)) => {
                        reported_failure(json, "").map_or_else(String::new, |held| {
                            format!(" (the finished operation said {held})")
                        })
                    }
                    _ => String::new(),
                };
                format!(
                    "{}: the create call succeeded, but its response has no usable ID at `{}`, so the new resource could not be recorded{finished}",
                    call.op,
                    call.id_pointer.as_deref().unwrap_or("(none)")
                )
            };
            fail(result, work, message);
            return Ok(());
        };

        // An item that another label of the section is bound to is already managed, and a second
        // label for it would make taking either out of the project remove what the other still
        // wants (`state bind` refuses it too). Roblox answers with such an item when a create it
        // has seen is sent again: a campaign's key gives back the campaign made the first time.
        // Nothing is bound, and the entry stays, so that a person settles it. The label leaves the
        // project before the record is cleared, in both options, as `state bind`'s advice has it:
        // with the record cleared and the label still there, an apply between the two commands
        // creates it again.
        if let Some(other) = self.bound_elsewhere(&rp.address, &new_id) {
            self.unknown_outcome.insert(rp.address.clone());
            fail(
                result,
                work,
                format!(
                    "Roblox answered the create of {address} with the ID {new_id}, which {other} is bound to already: the item is already managed under {other}, so nothing was bound to {address}. The create stays recorded as started, so that nothing makes {address} again until it is settled: if {address} is a copy of {other}, take it out of rollout.yml and clear the record with rollout state unbind {address}; if it is the label the item should have, take {address} out of rollout.yml first, clear the record with rollout state unbind {address}, run rollout state mv {other} {address}, and rename {other} to {address} in rollout.yml.",
                    address = rp.address
                ),
            );
            return Ok(());
        }

        // The answer listed failures: the entry is bound when the list shows it, whatever was refused, and
        // only an entry the list does not show is a failed create.
        if let Some(said) = reported {
            let read_context = ReadContext {
                experience_id: self.input.universe,
                parent_id: parent_id(definition, self.input.universe),
            };
            let own = ctx.for_item(definition, &new_id);
            let shown = match list_read(
                self.client,
                definition,
                &read_context,
                &own,
                &mut self.warnings,
            )
            .await
            {
                Ok(read) => read.items.iter().any(|item| item.id == new_id),
                Err(_) => false,
            };
            if !shown {
                self.unknown_outcome.insert(rp.address.clone());
                let replaces = (rp.action == Action::Replace)
                    .then_some(rp.id.as_deref())
                    .flatten();
                let adopt = adoption_hint(
                    &rp.address,
                    replaces,
                    Some(&new_id),
                    "The item would have the ID",
                );
                fail(
                    result,
                    work,
                    format!(
                        "{said}, and the table's list does not show the entry.{adopt}{}",
                        rotated_key_hint(definition, &call)
                    ),
                );
                return Ok(());
            }
            work.reported = Some(said);
        }

        // Bind and save before anything else can fail, so the new resource is never orphaned.
        self.state.bind(&rp.address, &new_id);
        self.unsaved_creates.push(Unsaved::of(rp, &new_id));
        self.changed.insert(definition.kind.clone());
        self.created.insert(rp.address.clone());
        result.id = Some(new_id.clone());
        work.created = true;
        work.made += 1;
        // What the create could not carry, and the project sets: written by the calls after it.
        let left_values: Vec<(String, Value)> = desired
            .iter()
            .filter(|(name, _)| left.contains(name))
            .cloned()
            .collect();
        match Box::pin(self.save_resource(result, work, Some(&call))).await {
            Ok(true) => {}
            // The lock was lost at the save. The create was made and answered, and its ID is in
            // the message, not in any saved state: nothing more of the resource is done. A lost
            // lock sends nothing, the calls that cannot wait for the save included, and the message
            // says so, as it does for any other lost lock at this save.
            Ok(false) => {
                if let Some(said) =
                    unsent_after_a_late_renewal(definition, &rp.address, &new_id, &left_values)
                    && let Some(error) = result.error.take()
                {
                    result.error = Some(format!("{}. {said}", error.trim_end_matches('.')));
                }
                return Ok(());
            }
            // The ID could not be saved, and the run holds it. It stops, but first it sends the
            // calls the definition says go out even then: a campaign cannot be created paused, and
            // the entry that holds the address would keep every later run from pausing it.
            Err(error) => {
                return Err(self
                    .stop_at_unsaved_create(definition, rp, &new_id, ctx, &left_values, error)
                    .await);
            }
        }

        // The follow-up call, if the target has one. The resource is recorded already; when the
        // follow-up does not complete, the properties are not counted as written.
        match self
            .follow_up(definition, &new_id, ctx, &call, &outcome)
            .await
        {
            Ok(Some(note)) => result.notes.push(note),
            Ok(None) => {}
            Err(message) => {
                fail(result, work, message);
                return Ok(());
            }
        }
        note_written(result, &call);
        self.refresh_identities(definition, &call, (&files, identity), result, work);
        work.pending.extend(files);

        if !left_values.is_empty() {
            // The values the create already carried count as the project's for the companions of
            // what is left: an overwrite that follows must carry everything.
            let known = Known {
                desired: &rp.desired,
                ..Known::default()
            };
            Box::pin(self.update_calls(
                definition,
                &new_id,
                ctx,
                &left_values,
                known,
                false,
                result,
                work,
            ))
            .await;
        }
        Ok(())
    }

    /// Keep the old entry of a replacement that is left half done, and say so. For an entry in a table
    /// (`tabled`) the old entry is recorded under an address of its own, which says which entry the
    /// replacement made, so that the next plan has something to finish: it removes the old entry once the
    /// table lists the new one, and says which is left until then. `because` is why, and whether it is that
    /// the create's answer listed a failure (`refused`): the record then waits as well until the new entry
    /// holds what the project sets, since what it lacks may be what Roblox refused.
    fn keep_old_entry(
        &mut self,
        tabled: bool,
        (rp, new_id, old_id): (&ResourcePlan, &str, &str),
        (because, refused): (&str, bool),
        result: &mut ResourceResult,
        work: &mut Work,
    ) {
        let address = &rp.address;
        if !tabled {
            fail(
                result,
                work,
                format!(
                    "the replacement is not finished: the new item (ID {new_id}) is recorded and {address} is bound to it, and the old item (ID {old_id}) was kept, because {because}."
                ),
            );
            return;
        }
        let leftover = crate::leftover::leftover_address(self.state, address, new_id, refused);
        self.state.bind(&leftover, old_id);
        work.unsaved = true;
        let waits = if refused {
            "once the table lists the new entry and the new entry holds what the project sets (the plan for the label bound to it has no change and no skip), so a run whose update is refused again keeps the old entry"
        } else {
            "once the table lists the new entry, whatever the new entry holds"
        };
        fail(
            result,
            work,
            format!(
                "the replacement is not finished: the new entry (ID {new_id}) is recorded and {address} is bound to it, and the old entry (ID {old_id}) was kept and not removed, because {because}. The old entry is recorded as {leftover}: the next plan removes it {waits}, and says which entry is left until then. To keep the old entry instead, forget the record with rollout state unbind {leftover}: the entry then stays on Roblox, unmanaged."
            ),
        );
    }

    /// Keep the old item of a replacement whose new item is not yet one the experience can show
    /// (`replace-after-listed`, `approved-when`), and say so. The old item is recorded in state under an
    /// address of its own ([`crate::leftover`]), so that the next plan removes it once the list shows the
    /// new item, approved, and says which is left until then. `fails` is whether this ends the resource in
    /// failure: an item still in review is waited for, which is not one, and a list that does not show
    /// the new item, or an item Roblox refused, is.
    fn keep_old_item(
        &mut self,
        (rp, new_id, old_id, old_files): (
            &ResourcePlan,
            &str,
            &str,
            &BTreeMap<String, FileBinding>,
        ),
        because: &str,
        fails: bool,
        result: &mut ResourceResult,
        work: &mut Work,
    ) {
        let address = &rp.address;
        let leftover = crate::leftover::leftover_address(self.state, address, new_id, false);
        self.state.bind(&leftover, old_id);
        // The old item keeps the file records the label had for it, so that the way out that binds the label
        // back to it puts them back, and nothing is uploaded a second time.
        for (property, binding) in old_files {
            self.state.bind_file(&leftover, property, binding.clone());
        }
        work.unsaved = true;
        let text = format!(
            "the replacement is not finished: the new item (ID {new_id}) is recorded and {address} is bound to it, and the old item (ID {old_id}) was kept and not removed, because {because}. The old item is recorded as {leftover}: the next plan removes it once the list shows {new_id} approved, and says which item is left until then. To keep the old item instead, bind {address} back to it with rollout state bind {address} {old_id} --force: it gets the file record it had, so nothing is uploaded again (point the project at the file it was made from first, or the next plan replaces it again), and {new_id} is recorded for removal; or forget the record with rollout state unbind {leftover}, and the old item then stays on Roblox, unmanaged."
        );
        if fails {
            fail(result, work, text);
        } else {
            result.notes.push(Note {
                name: "(replacement)".to_owned(),
                text,
            });
        }
    }

    /// For a kind that keeps the old item of a replacement until the new one is approved
    /// (`replace-after-listed`): record the old item, with the file records the label had for it, under
    /// the address of a record, so that the next plan judges it and removes it once the new item is
    /// approved, and say so in a sentence for the caller to add to its message. `None` for another kind,
    /// for an answer that made no new item, and for an old item that another address of the section is
    /// bound to: none of those is recorded for removal.
    fn keep_old_after_unfinished_write(
        &mut self,
        definition: &Definition,
        (rp, new_id, old_id, old_files): (
            &ResourcePlan,
            &str,
            &str,
            &BTreeMap<String, FileBinding>,
        ),
        work: &mut Work,
    ) -> Option<String> {
        let address = &rp.address;
        if !definition
            .create
            .as_ref()
            .is_some_and(|create| create.replace_after_listed)
            || new_id == old_id
            || self.other_binder(address, old_id).is_some()
        {
            return None;
        }
        let leftover = crate::leftover::leftover_address(self.state, address, new_id, false);
        self.state.bind(&leftover, old_id);
        for (property, binding) in old_files {
            self.state.bind_file(&leftover, property, binding.clone());
        }
        work.unsaved = true;
        Some(format!(
            " The old item is recorded as {leftover}: the next plan removes it once the list shows {new_id} approved, so a later run asks again. To keep the old item instead, bind {address} back to it with rollout state bind {address} {old_id} --force (it gets the file record it had, and {new_id} is recorded for removal), or forget the record with rollout state unbind {leftover}: the item then stays on Roblox, unmanaged."
        ))
    }

    /// Replace an item: create the new one, which binds its ID in state at once, and only then
    /// remove the old one, by whatever the definition's `remove` says.
    async fn replace(
        &mut self,
        definition: &Definition,
        rp: &ResourcePlan,
        ctx: &ContextRead,
        result: &mut ResourceResult,
        work: &mut Work,
    ) -> Result<(), EngineError> {
        let Some(old_id) = rp.id.clone() else {
            fail(result, work, "the plan has no ID".to_owned());
            return Ok(());
        };
        // What state records of the old item's files, before the new item takes the label.
        let old_files = self
            .state
            .resource(&rp.address)
            .map(|bound| bound.files.clone())
            .unwrap_or_default();
        Box::pin(self.create(definition, rp, ctx, result, work)).await?;
        if !work.created {
            // Nothing was made, so the old binding and the old item stand.
            return Ok(());
        }
        if work.stopped {
            // The new item was made, and the lock was lost before its ID was saved: the item is
            // not recorded, so nothing is said of its replacing the old one, which stands.
            return Ok(());
        }
        let new_id = result.id.clone().unwrap_or_default();
        if work.failed {
            let reason = result.error.take().unwrap_or_default();
            let mut message = format!(
                "the new item (ID {new_id}) is recorded, but writing it failed, so the old item {old_id} was not removed: {reason}"
            );
            // A kind that keeps the old item until the new one is approved records it, as the other
            // paths that keep it do: nothing else would say that it is left.
            if let Some(kept) = self.keep_old_after_unfinished_write(
                definition,
                (rp, &new_id, &old_id, &old_files),
                work,
            ) {
                if !message.ends_with('.') {
                    message.push('.');
                }
                message.push_str(&kept);
            }
            result.error = Some(message);
            return Ok(());
        }
        if work.blocked {
            // A write that was not made protects the old item exactly as one that failed does.
            let unwritten: Vec<String> = result
                .skipped
                .iter()
                .map(|s| format!("{} ({})", s.name, s.reason))
                .collect();
            let mut message = format!(
                "the replacement is incomplete: the new item (ID {new_id}) is recorded, but not everything was written to it, so the old item {old_id} was not removed. Not written: {}",
                unwritten.join("; ")
            );
            if let Some(kept) = self.keep_old_after_unfinished_write(
                definition,
                (rp, &new_id, &old_id, &old_files),
                work,
            ) {
                if !message.ends_with('.') {
                    message.push('.');
                }
                message.push_str(&kept);
            }
            fail(result, work, message);
            return Ok(());
        }
        // For an entry made of pieces, the old one is removed only once the table lists the new one and the
        // old one as two rows: a create that Roblox took for an upsert, or matched more loosely than rollout
        // compares keys, would otherwise be written and then deleted. And it is kept whenever the answer to
        // the create (or to a call that completed the new entry) listed a failure, whatever the list shows:
        // the new entry may lack what the project sets, and the old one is the only copy of what it had
        // ("A failure inside a success" in `docs/13`).
        let tabled = matches!(&definition.remove, RemoveDef::Call(_))
            && definition
                .list
                .as_ref()
                .is_some_and(|list| list.pieces && list.scope.is_some());
        if let Some(said) = work.reported.clone() {
            let because = format!(
                "the answer to the create listed a failure ({said}), so the new entry may lack part of what the project sets, and the old entry may be the only place that part is kept"
            );
            self.keep_old_entry(
                tabled,
                (rp, &new_id, &old_id),
                (&because, true),
                result,
                work,
            );
            // A kind without a table that keeps the old item until the new one is approved records it
            // too: `keep_old_entry` only says it was kept.
            if !tabled
                && let Some(kept) = self.keep_old_after_unfinished_write(
                    definition,
                    (rp, &new_id, &old_id, &old_files),
                    work,
                )
                && let Some(error) = result.error.as_mut()
            {
                error.push_str(&kept);
            }
            return Ok(());
        }
        let mut shown = false;
        if tabled {
            if let Err(why) = self
                .both_rows_shown(definition, &new_id, &old_id, ctx)
                .await
            {
                self.keep_old_entry(tabled, (rp, &new_id, &old_id), (&why, false), result, work);
                return Ok(());
            }
            shown = true;
        } else if definition
            .create
            .as_ref()
            .is_some_and(|create| create.replace_after_listed)
        {
            // The old item is removed only once the kind's list shows the new one: a new item that
            // is not listed may be one Roblox has not made live, or has refused, and the old one is
            // then the only one the experience has. It is kept, and left for a person to remove.
            // It is kept, and recorded in state, so that the next plan removes it once the list shows
            // the new one (and Roblox's review has approved it, for a kind that says so).
            //
            // An answer with the ID of the old item made nothing to replace it with, and an item that
            // another address of the section is bound to is not the old item of this one: neither is
            // recorded for removal, and neither is removed. The label stays bound, with the file
            // that was sent.
            let address = &rp.address;
            if new_id == old_id {
                result.notes.push(Note {
                    name: "(replacement)".to_owned(),
                    text: format!(
                        "Roblox answered the upload with the ID {address} was bound to ({old_id}), so it made no new item and there is no old one to remove: {address} stays bound to {old_id}, with the file that was sent recorded for it, and nothing is recorded for removal"
                    ),
                });
                return Ok(());
            }
            if let Some(holder) = self.other_binder(address, &old_id) {
                result.notes.push(Note {
                    name: "(replacement)".to_owned(),
                    text: format!(
                        "the old item {old_id} is not removed: {holder} is bound to it too, so it is not the old item of {address} alone. {address} is bound to the new item {new_id}"
                    ),
                });
                return Ok(());
            }
            match self
                .new_item_listed(definition, &new_id, &old_id, ctx)
                .await
            {
                Ok(crate::leftover::Review::Approved) => {}
                Ok(crate::leftover::Review::Pending(status)) => {
                    let because = format!(
                        "Roblox's list shows the new item as {status}, and it is not approved yet"
                    );
                    self.keep_old_item(
                        (rp, &new_id, &old_id, &old_files),
                        &because,
                        false,
                        result,
                        work,
                    );
                    return Ok(());
                }
                Ok(crate::leftover::Review::Refused(status)) => {
                    let because = format!(
                        "Roblox's list shows the new item as {status}, so the experience would be left with an image Roblox refused. Change the image to make another replacement: the old item is removed once the item {address} is bound to is approved",
                        address = rp.address
                    );
                    self.keep_old_item(
                        (rp, &new_id, &old_id, &old_files),
                        &because,
                        true,
                        result,
                        work,
                    );
                    return Ok(());
                }
                Err(why) => {
                    self.keep_old_item(
                        (rp, &new_id, &old_id, &old_files),
                        &why,
                        true,
                        result,
                        work,
                    );
                    return Ok(());
                }
            }
        }
        // The removal reports into its own record, so its failure can say which item it was.
        let mut gone = unchanged(rp);
        gone.id = Some(old_id.clone());
        let mut gone_work = Work {
            shown,
            ..Work::default()
        };
        match &definition.remove {
            RemoveDef::None => {}
            RemoveDef::Call(_) => {
                // The label stands for the new item now, so the old one is not "still bound".
                Box::pin(self.remove_call(
                    definition,
                    &old_id,
                    ctx,
                    &mut gone,
                    &mut gone_work,
                    false,
                ))
                .await;
            }
            RemoveDef::Set(values) => {
                let known = Known {
                    desired: values,
                    ..Known::default()
                };
                Box::pin(self.update_calls(
                    definition,
                    &old_id,
                    ctx,
                    values,
                    known,
                    false,
                    &mut gone,
                    &mut gone_work,
                ))
                .await;
                // Removing by setting values is evidenced by reading them back, as it is for an
                // item that is only removed.
                if !gone_work.failed && !gone_work.blocked {
                    Box::pin(self.confirm(definition, &old_id, ctx, &mut gone, &mut gone_work))
                        .await;
                }
            }
        }
        if gone_work.failed || gone_work.blocked || !gone.unconfirmed.is_empty() {
            let why = match (&gone.error, gone.skipped.first(), gone.unconfirmed.first()) {
                (Some(error), _, _) => error.clone(),
                (None, Some(skipped), _) => skipped.reason.clone(),
                (None, None, Some(unconfirmed)) => format!(
                    "the values that remove it were written, but reading them back did not show them set ({}: {})",
                    unconfirmed.name, unconfirmed.reason
                ),
                (None, None, None) => "it was not attempted".to_owned(),
            };
            let mut message = format!(
                "the new item (ID {new_id}) is recorded, but the old item {old_id} could not be removed: {why}"
            );
            // A kind that keeps the old item of a replacement until the new one is approved records
            // it, as it does when the new one is still in review: a later plan removes it.
            if definition
                .create
                .as_ref()
                .is_some_and(|create| create.replace_after_listed)
                && self.other_binder(&rp.address, &old_id).is_none()
            {
                let leftover =
                    crate::leftover::leftover_address(self.state, &rp.address, &new_id, false);
                self.state.bind(&leftover, &old_id);
                for (property, binding) in &old_files {
                    self.state.bind_file(&leftover, property, binding.clone());
                }
                work.unsaved = true;
                message.push_str(&format!(
                    ". The old item is recorded as {leftover}: the next plan removes it, so a later run asks again. To keep the old item instead, bind {address} back to it with rollout state bind {address} {old_id} --force (it gets the file record it had, and {new_id} is recorded for removal), or forget the record with rollout state unbind {leftover}: the item then stays on Roblox, unmanaged",
                    address = rp.address
                ));
            }
            fail(result, work, message);
        }
        Ok(())
    }

    /// The address of the section of `address`, other than `address` and a record of a half-done
    /// replacement, that state binds to `id`, when there is one: the item is that address's as much
    /// as `address`'s.
    fn other_binder(&self, address: &str, id: &str) -> Option<String> {
        let section = address.split_once('.')?.0;
        self.state
            .resources
            .iter()
            .find(|(other, bound)| {
                other.as_str() != address
                    && bound.id == id
                    && other.split_once('.').is_some_and(|(s, _)| s == section)
                    && crate::leftover::leftover_of(other).is_none()
            })
            .map(|(other, _)| other.clone())
    }

    /// What Roblox has now for the property `name` of the item: `Some(None)` when it has none, `None` when it could not
    /// be read.
    async fn entries_now(
        &mut self,
        definition: &Definition,
        (rp, id, ctx): (&ResourcePlan, &str, &ContextRead),
        name: &str,
    ) -> Option<Option<Map<String, Value>>> {
        let sources = Box::pin(self.read_again(definition, id, ctx, &[name])).await;
        let live = match definition.property(name) {
            Some(property) => {
                observe_property(name, property, &sources, &rp.address, &mut self.warnings)
            }
            None => Observed::Unknown,
        };
        match live {
            Observed::Known(Value::Object(map)) => Some(Some(map)),
            Observed::Known(Value::Null) | Observed::Absent => Some(None),
            _ => None,
        }
    }

    /// The entries a completion this run made published, as `translate.publishes` of its call names them: the guard before
    /// every write of the config keeps them ("A write that is refused while another item runs" in `docs/13`). Only what a
    /// call that was made published.
    fn record_publications(
        &mut self,
        definition: &Definition,
        rp: &ResourcePlan,
        result: &ResourceResult,
    ) {
        for change in &rp.changes {
            if !result.written.contains(&change.name) {
                continue;
            }
            for found in crate::plan::publications(
                definition,
                (&change.name, &change.to),
                (&rp.desired, &rp.live),
            ) {
                self.published.push(crate::blocked::Made {
                    kind: found.publishes.kind,
                    label: found.publishes.label,
                    property: found.publishes.property,
                    key: found.key,
                    value: found.value,
                    by: rp.address.clone(),
                });
            }
        }
    }

    /// What a whole call carries beside what changes, when the project leaves it out of what it manages (the entries of a
    /// config managed for its rules only, the rules of one managed for its entries only), is what Roblox has just before
    /// the call, read now in two reads: the plan's read may be old (a completion in this apply has published into the map
    /// since, a person added a rule while the prompt waited), and one answer may be wrong (seen live on 2026-12-04: a 200
    /// with no entries and no rules). A carried value is sent only when the two reads agree and it is not empty where the
    /// plan read members; one with no members, whatever the plan read, is sent only when a third read, made
    /// `confirm-empty-after` seconds later, shows it too (or shows members, which are then what is carried). A property
    /// that cannot be read, or reads `null` or absent with no default, is left unread, which holds the call.
    /// `Some(reason)` is a hold of the whole call: nothing is sent.
    async fn carry_fresh(
        &mut self,
        definition: &Definition,
        (rp, id, ctx): (&ResourcePlan, &str, &ContextRead),
        (values, safe, partial): (&[(String, Value)], &Live, bool),
        (live, unread): (&mut Live, &mut Vec<String>),
    ) -> Option<String> {
        self.carried_from.remove(&rp.address);
        if partial {
            return None;
        }
        // The kind whose whole calls carry what the project leaves out: the one that refuses an overwrite while another
        // item runs, every repository of it. The property it keeps keys of is a map.
        let blocked = definition.blocked_by.as_ref()?;
        let named = |list: &[(String, Value)], name: &str| list.iter().any(|(n, _)| n == name);
        let mut carried: Vec<String> = Vec::new();
        for (name, _) in values {
            for companion in crate::companions::whole_companions(definition, name) {
                let readable = definition.property(&companion).is_some_and(|property| {
                    !property.read.is_empty() && !matches!(property.kind, PropertyKind::File { .. })
                });
                if readable
                    && !carried.contains(&companion)
                    && !named(values, &companion)
                    && !named(safe, &companion)
                    && !named(&rp.desired, &companion)
                {
                    carried.push(companion);
                }
            }
        }
        if carried.is_empty() {
            return None;
        }
        let names: Vec<&str> = carried.iter().map(String::as_str).collect();
        let first = Box::pin(self.read_again(definition, id, ctx, &names)).await;
        let second = Box::pin(self.read_again(definition, id, ctx, &names)).await;
        let mut hold: Option<String> = None;
        // The carried values that read with no members: confirmed by a later read before they are sent.
        let mut to_confirm: Vec<String> = Vec::new();
        for name in &carried {
            let observe = |sources: &Sources, warnings: &mut Warnings| match definition
                .property(name)
            {
                Some(property) => observe_property(name, property, sources, &rp.address, warnings),
                None => Observed::Unknown,
            };
            let observed = observe(&first, &mut self.warnings);
            // The second read's warnings repeat the first's.
            let again = observe(&second, &mut Warnings::new());
            live.retain(|(have, _)| have != name);
            unread.retain(|have| have != name);
            // Nothing and `null` are the same answer.
            let none = |observed: &Observed| match observed {
                Observed::Known(Value::Null) | Observed::Absent => Some(true),
                Observed::Known(_) => Some(false),
                Observed::Unknown => None,
            };
            let (Some(here), Some(there)) = (none(&observed), none(&again)) else {
                unread.push(name.clone());
                continue;
            };
            let same = match (&observed, &again) {
                (Observed::Known(a), Observed::Known(b)) if !here && !there => a == b,
                _ => here == there,
            };
            if !same {
                hold.get_or_insert_with(|| {
                    format!(
                        "held: Roblox's answers for {name} differ between two reads just before the call to {}; nothing was sent for it; run again.",
                        rp.address
                    )
                });
                continue;
            }
            let value = match observed {
                // A value Roblox has none of and the definition has no default for is not sent as absent.
                Observed::Known(Value::Null) | Observed::Absent => {
                    unread.push(name.clone());
                    continue;
                }
                Observed::Known(value) => value,
                Observed::Unknown => continue,
            };
            // The map the guard keeps keys of must be a map.
            if *name == blocked.property && !matches!(value, Value::Object(_)) {
                unread.push(name.clone());
                continue;
            }
            let members = |value: &Value| match value {
                Value::Object(map) => map.len(),
                Value::Array(list) => list.len(),
                _ => 1,
            };
            if members(&value) == 0
                && let Some(planned) = rp
                    .live
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, planned)| members(planned))
                    .filter(|planned| *planned > 0)
            {
                hold.get_or_insert_with(|| {
                    format!(
                        "held: {name} read empty just before the call to {} where the plan read {planned} member{}; nothing was sent for it; if it was emptied on Roblox, run again and the next plan, which reads it empty too, lets it go.",
                        rp.address,
                        if planned == 1 { "" } else { "s" }
                    )
                });
                continue;
            }
            // A value with no members is sent only when a read made after a wait gives it too.
            if members(&value) == 0 {
                to_confirm.push(name.clone());
                continue;
            }
            live.push((name.clone(), value));
        }
        // The read the carried values were shaped from: the first, or the one made after the wait when there was one.
        let mut basis = first.clone();
        // Nothing is sent when the call is held, so there is nothing to wait for.
        if hold.is_none() && !to_confirm.is_empty() {
            let seconds = blocked.confirm_empty_after;
            self.client.sleep(Duration::from_secs(seconds)).await;
            let names: Vec<&str> = to_confirm.iter().map(String::as_str).collect();
            let later = Box::pin(self.read_again(definition, id, ctx, &names)).await;
            // What was carried from the earlier reads must not have changed during the wait.
            let moved = changed_between(
                definition,
                &blocked.property,
                (&first, &later),
                (&rp.address, &to_confirm),
            );
            if !moved.is_empty() {
                hold.get_or_insert_with(|| {
                    crate::blocked::changed_since_read_reason(blocked, id, &moved)
                });
            }
            basis = later.clone();
            for name in &to_confirm {
                let observed = match definition.property(name) {
                    Some(property) => {
                        observe_property(name, property, &later, &rp.address, &mut Warnings::new())
                    }
                    None => Observed::Unknown,
                };
                match observed {
                    // The later read gives the empty value too, or shows members the earlier ones did not: what it shows
                    // is what Roblox has. The map the guard keeps keys of must be a map.
                    Observed::Known(value)
                        if !value.is_null()
                            && (*name != blocked.property || matches!(value, Value::Object(_))) =>
                    {
                        live.push((name.clone(), value));
                    }
                    _ => {
                        hold.get_or_insert_with(|| {
                            format!(
                                "held: {name} read empty just before the call to {} and was not confirmed {seconds} seconds later; nothing was sent for it; run again.",
                                rp.address
                            )
                        });
                    }
                }
            }
        }
        if hold.is_none() {
            self.carried_from.insert(rp.address.clone(), basis);
        }
        hold
    }

    /// A read just before the create of an item of a kind whose 404 is believed only when a second call agrees: `None` when
    /// it answers 404 and the second call agrees (Roblox does not have the item, so the create goes), else the reason the
    /// create is held. A read that shows the item says Roblox has it now; a 404 the second call contradicts or that could
    /// not be checked, or a read that cannot be read, says rollout cannot tell.
    async fn unconfirmed_absence(
        &mut self,
        definition: &Definition,
        (id, address): (&str, &str),
        ctx: &ContextRead,
    ) -> Option<String> {
        let source = crate::plan::identifying_source(definition)?;
        let Some(property) = definition
            .properties
            .iter()
            .find(|(_, property)| property.read.iter().any(|read| read.source == source))
            .map(|(name, _)| name.as_str())
        else {
            return Some(format!(
                "held: {address} could not be read just before its create, so rollout cannot tell whether Roblox has it; nothing was sent for it; run again."
            ));
        };
        let kept = std::mem::take(&mut self.warnings);
        let (sources, _, statuses) =
            Box::pin(self.read_again_status(definition, id, ctx, &[property])).await;
        self.warnings = kept;
        if statuses
            .iter()
            .any(|(name, status)| name == source && *status == 404)
        {
            return None;
        }
        if let Some(doubt) = sources.absence_doubt(source) {
            return Some(format!(
                "held: {}. Nothing was sent for it.",
                crate::plan::absent_doubt_reason(address, doubt)
            ));
        }
        Some(if sources.get(source).is_some() {
            roblox_has_now(address)
        } else {
            format!(
                "held: {address} could not be read just before its create ({}), so rollout cannot tell whether Roblox has it; nothing was sent for it; run again.",
                sources.failure(source).unwrap_or("the read gave no answer")
            )
        })
    }

    /// Why the forget of the finished experiment `id` is held, when it is: a config of the project that `blocked-by` of
    /// another kind names this kind for, and whose judgement just before its write did not survey the experiments in this
    /// run, is read and judged now (the plan's resources say which configs the project has). `None` when every one was read
    /// and judged and none would undo the winner the experiment rolled out ("A finished experiment is forgotten once its
    /// configs are judged" in `docs/13`).
    async fn forget_unjudged(&mut self, definition: &Definition, id: &str) -> Option<String> {
        for config in self.input.definitions {
            let Some(blocked) = config
                .blocked_by
                .as_ref()
                .filter(|blocked| blocked.kind == definition.kind && blocked.kept.is_some())
            else {
                continue;
            };
            let configs: Vec<&ResourcePlan> = self
                .planned_resources
                .iter()
                .filter(|r| {
                    r.kind == config.kind
                        && r.action != Action::Remove
                        && !self.judged_configs.contains(&r.address)
                        && r.id
                            .as_deref()
                            .is_some_and(|label| crate::blocked::applies(config, label).is_some())
                })
                .collect();
            let ids = [id.to_owned()];
            let held = crate::blocked::judge_forgets(
                self.client,
                self.input.definitions,
                (config, blocked),
                (self.input.universe, &*self.state),
                (&ids, &configs, &[]),
                &mut self.warnings,
            )
            .await;
            if let Some((_, reason)) = held.into_iter().next() {
                return Some(reason);
            }
        }
        None
    }

    /// The guard every write of the config passes, just before it is sent and after every other judgement ("A write that is
    /// refused while another item runs" in `docs/13`): one fresh read of the map, the experiments surveyed again, and for
    /// each key a running experiment uses, a kept winner holds or a completion made in this run published, the value the
    /// body sends must be Roblox's. A body that is no change to the map, or a call that does not carry the map, passes.
    /// `new_item`: the item is being created, so a read that answers 404 is an empty map.
    async fn guard_write(
        &mut self,
        definition: &Definition,
        (id, address): (&str, &str),
        ctx: &ContextRead,
        (call, new_item): (&WriteCall, bool),
    ) -> crate::blocked::Guarded {
        use crate::blocked::Guarded;
        let Some(blocked) = crate::blocked::applies(definition, id) else {
            return Guarded::Clear;
        };
        let Some(reference) = definition
            .property(&blocked.property)
            .and_then(|property| property.write.iter().find(|r| r.target == call.target))
        else {
            return Guarded::Clear;
        };
        let WriteBody::Json(body) = &call.body else {
            return Guarded::Clear;
        };
        let sent = body.pointer(&reference.pointer).cloned();
        let whole = call.target == "create"
            || definition
                .update
                .iter()
                .any(|(name, target)| *name == call.target && target.whole);
        // The experiments are surveyed first, so that every wait the survey makes falls before the read of the config below:
        // the read that follows is the last one before the call.
        // What uses and holds keys now.
        let held = crate::blocked::held_ids(self.input.definitions, blocked, self.state);
        let surveyed = crate::blocked::survey(
            self.client,
            self.input.definitions,
            blocked,
            (self.input.universe, &held),
            &mut Warnings::new(),
        )
        .await;
        let (blockers, winners, unknown) = match surveyed {
            Ok(list) => {
                let unknown = list.cannot_tell(&|_| None).map(|(ids, why)| {
                    format!(
                        "rollout could not tell whether {} rolled out a winner: {why}",
                        ids.join(" and ")
                    )
                });
                (list.blockers, list.kept, unknown)
            }
            Err(why) if !held.is_empty() => (
                Vec::new(),
                Vec::new(),
                Some(format!(
                    "the experiments could not be read ({why}), and rollout's state holds experiments whose winner may be on Roblox"
                )),
            ),
            Err(_) => (Vec::new(), Vec::new(), None),
        };
        // The map as Roblox has it now.
        let kept = std::mem::take(&mut self.warnings);
        let (sources, _, statuses) =
            Box::pin(self.read_again_status(definition, id, ctx, &[blocked.property.as_str()]))
                .await;
        let observed = match definition.property(&blocked.property) {
            Some(property) => observe_property(
                &blocked.property,
                property,
                &sources,
                address,
                &mut Warnings::new(),
            ),
            None => Observed::Unknown,
        };
        self.warnings = kept;
        // A create's read that shows the config is there (the read before the create answered 404): Roblox has it now.
        if new_item
            && !statuses.iter().any(|(_, status)| *status == 404)
            && !matches!(observed, Observed::Unknown)
        {
            return Guarded::Held(roblox_has_now(address));
        }
        // A read that answers empty where the plan read members is not trusted to protect or to judge (one such answer was
        // seen live): nothing is sent, and a later run, whose plan reads it as it is, goes on.
        let planned = self.planned_members.get(address).copied().unwrap_or(0);
        let answered_empty = match &observed {
            Observed::Known(Value::Object(map)) => map.is_empty(),
            Observed::Known(Value::Null) | Observed::Absent => true,
            _ => false,
        };
        if answered_empty && planned > 0 {
            return Guarded::Held(emptied_message(
                &blocked.property,
                "the guard's read",
                address,
                planned,
            ));
        }
        let fresh = match observed {
            Observed::Known(Value::Object(map)) => map,
            Observed::Known(Value::Null) | Observed::Absent => Map::new(),
            _ if new_item && statuses.iter().any(|(_, status)| *status == 404) => Map::new(),
            _ => {
                return Guarded::Held(format!(
                    "held: {} of {id} could not be read just before the write, so rollout cannot tell which keys it must leave as Roblox has them; nothing was sent for {id}; run again.",
                    blocked.property
                ));
            }
        };
        // The last read of the config before the call must equal the read the call's carried values were shaped from
        // (`carry_fresh`'s): a change made on Roblox since (during the survey, a retry, a confirmation) is not in the
        // body, and the overwrite would take it away ("The guard before every config write" in `docs/13`).
        let basis = self.carried_from.get(address).cloned();
        if !new_item && let Some(basis) = &basis {
            let moved = changed_between(
                definition,
                &blocked.property,
                (basis, &sources),
                (address, &[]),
            );
            if !moved.is_empty() {
                return crate::blocked::Guarded::Held(crate::blocked::changed_since_read_reason(
                    blocked, id, &moved,
                ));
            }
        }
        let made: Vec<&crate::blocked::Made> = self
            .published
            .iter()
            .filter(|made| {
                made.kind == definition.kind
                    && made.label == id
                    && made.property == blocked.property
            })
            .collect();
        let protected = crate::blocked::protections((&blockers, &winners, &made), &fresh);
        // The keys protected for a reason that is known come first: a body that breaks one of them fails the item.
        let judged = crate::blocked::guard_entries(&protected, &fresh, (sent.as_ref(), whole), id);
        if judged != crate::blocked::Guarded::Clear {
            return judged;
        }
        // The body itself against the same read: a value in it that did not come from the project is what an earlier read
        // showed (a key held for a kept winner from the judgement's read, a key the read lacked, the entries a rules-only
        // project carries), and it must be what the last read shows.
        let asked = self.asked_entries.get(address).cloned().flatten();
        if whole {
            let moved =
                crate::blocked::body_differs_from_read(sent.as_ref(), asked.as_ref(), &fresh);
            if !moved.is_empty() {
                return crate::blocked::Guarded::Held(crate::blocked::changed_since_read_reason(
                    blocked,
                    id,
                    &entries_keys(&blocked.property, &moved),
                ));
            }
        }
        // A key a finished experiment's winner was published at that this read lacks, and the body sets: not judged as
        // free (round 52). Nothing is sent, and a later run whose read has the key goes on.
        let unseen = crate::blocked::unseen_winner_keys(&winners, &fresh, sent.as_ref());
        if !unseen.is_empty() {
            return crate::blocked::Guarded::Held(
                unseen
                    .iter()
                    .map(|(key, here, asked)| {
                        crate::blocked::unseen_key_reason(
                            blocked,
                            &blocked.property,
                            (key, here, asked),
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
        // A whole call that leaves out the key a finished experiment's winner was published at, which this read lacks, takes it
        // away unless the project asks for that by leaving the key out of its entries: held, nothing is sent ("The guard
        // before every config write" in `docs/13`).
        if whole {
            let lost =
                crate::blocked::lost_winner_keys(&winners, &fresh, sent.as_ref(), asked.as_ref());
            if !lost.is_empty() {
                // A key missing from one read is not yet gone: the map is read once more after the wait. A key missing at both
                // reads is gone on Roblox (a person removed it), and a call that leaves it out takes nothing away, so it
                // goes. A later read that shows a key, or that cannot be read, holds the whole call: it is not reshaped.
                // A project that sets the key (with a value that is not the winner's: the plan holds it, round 52) is held
                // whole as before: the call would send its other entries without the key, which the project asked to keep.
                if asked.is_some() {
                    return crate::blocked::Guarded::Held(
                        lost.iter()
                            .map(|(key, here)| {
                                crate::blocked::lost_key_reason(
                                    blocked,
                                    &blocked.property,
                                    (key, here),
                                    "The project sets a value for it, so rollout does not send the project's other entries without it while Roblox lacks it.",
                                )
                            })
                            .collect::<Vec<_>>()
                            .join(" "),
                    );
                }
                let seconds = blocked.confirm_empty_after;
                self.client.sleep(Duration::from_secs(seconds)).await;
                let kept = std::mem::take(&mut self.warnings);
                let (later, _, _) = Box::pin(self.read_again_status(
                    definition,
                    id,
                    ctx,
                    &[blocked.property.as_str()],
                ))
                .await;
                self.warnings = kept;
                let observed = match definition.property(&blocked.property) {
                    Some(property) => observe_property(
                        &blocked.property,
                        property,
                        &later,
                        address,
                        &mut Warnings::new(),
                    ),
                    None => Observed::Unknown,
                };
                let again = match observed {
                    Observed::Known(Value::Object(map)) => Ok(map),
                    Observed::Known(Value::Null) | Observed::Absent => Ok(Map::new()),
                    _ => Err(crate::plan::identifying_source(definition)
                        .and_then(|source| later.failure(source))
                        .unwrap_or("the read gave no usable answer")
                        .to_owned()),
                };
                let mut later_moved: Vec<String> = Vec::new();
                let why = match again {
                    Ok(map) => {
                        later_moved = crate::blocked::body_differs_from_read(
                            sent.as_ref(),
                            asked.as_ref(),
                            &map,
                        );
                        let still = crate::blocked::lost_winner_keys(
                            &winners,
                            &map,
                            sent.as_ref(),
                            asked.as_ref(),
                        );
                        let shown: Vec<&str> = lost
                            .iter()
                            .filter(|(key, _)| !still.iter().any(|(kept, _)| kept == key))
                            .map(|(key, _)| key.as_str())
                            .collect();
                        (!shown.is_empty()).then(|| {
                            format!("Rollout read the config again {seconds} seconds later, and that read shows {}, so Roblox's answers do not agree on whether it is gone.", shown.join(" and "))
                        })
                    }
                    Err(why) => Some(format!(
                        "Rollout read the config again {seconds} seconds later, and that read could not be read ({why})."
                    )),
                };
                if let Some(why) = why {
                    return crate::blocked::Guarded::Held(
                        lost.iter()
                            .map(|(key, here)| {
                                crate::blocked::lost_key_reason(
                                    blocked,
                                    &blocked.property,
                                    (key, here),
                                    &why,
                                )
                            })
                            .collect::<Vec<_>>()
                            .join(" "),
                    );
                }
                // The wait made this read the last one: it must equal the read the body was shaped from (`carry_fresh`'s,
                // or, for a body with nothing carried, the read made before the wait). A change made on Roblox since is
                // not in the body, and the overwrite would take it away: held, nothing is sent, and a later run sends the
                // call from reads that agree.
                let moved = changed_between(
                    definition,
                    &blocked.property,
                    (basis.as_ref().unwrap_or(&sources), &later),
                    (address, &[]),
                );
                if !moved.is_empty() || !later_moved.is_empty() {
                    let mut moved = moved;
                    moved.extend(entries_keys(&blocked.property, &later_moved));
                    return crate::blocked::Guarded::Held(
                        crate::blocked::changed_since_read_reason(blocked, id, &moved),
                    );
                }
            }
        }
        // The keys protected only because the guard's own survey failed or could not judge (every key, as the body must
        // equal what Roblox has): a body that breaks one of those is held, as the judgement before the call holds, and not
        // failed: Roblox did not answer, and nothing is wrong with the body that a later run will not settle.
        let Some(why) = unknown else {
            return crate::blocked::Guarded::Clear;
        };
        let extra: Vec<crate::blocked::Protection> =
            crate::blocked::everything_protected(&fresh, sent.as_ref(), &why)
                .into_iter()
                .filter(|each| !protected.iter().any(|have| have.key == each.key))
                .collect();
        let broken = crate::blocked::broken_keys(&extra, &fresh, (sent.as_ref(), whole));
        if broken.is_empty() {
            return crate::blocked::Guarded::Clear;
        }
        crate::blocked::Guarded::Held(format!(
            "held: {why}, so rollout cannot tell which keys it must leave as Roblox has them, and the write to {id} would have sent {}; nothing was sent for {id}; run again when Roblox answers.",
            broken.join("; and ")
        ))
    }

    /// A finished experiment's winner cannot be judged (`ids` and `why`): a change to the entries is held, with whatever
    /// goes in the whole call beside them, and so is the forget of each experiment the state holds (`held`). Nothing is
    /// sent for them. `true` when the entries change and so are held; `false` when the project asks nothing of them, and
    /// the update goes on.
    async fn hold_unjudged_now(
        &mut self,
        definition: &Definition,
        (rp, id, ctx): (&ResourcePlan, &str, &ContextRead),
        (ids, why): (&[String], &str),
        desired: Option<&Map<String, Value>>,
        values: &mut Vec<(String, Value)>,
        (result, work): (&mut ResourceResult, &mut Work),
    ) -> bool {
        let Some(blocked) = crate::blocked::applies(definition, id) else {
            return false;
        };
        // The forget of each experiment that cannot be judged is held, whether or not the entries change here (the plan
        // holds it the same way).
        for held_id in ids {
            if !self.kept_forgets.iter().any(|(have, _)| have == held_id) {
                self.kept_forgets.push((
                    held_id.clone(),
                    crate::blocked::unjudged_forget_reason(blocked, held_id, why),
                ));
            }
        }
        let Some(desired) = desired else {
            return false;
        };
        let live =
            Box::pin(self.entries_now(definition, (rp, id, ctx), blocked.property.as_str())).await;
        let changes = match &live {
            Some(live) => !crate::blocked::shape(desired, live.as_ref(), (&[], &[]))
                .sets
                .is_empty(),
            None => true,
        };
        if !changes {
            return false;
        }
        let companions = crate::companions::whole_companions(definition, &blocked.property);
        let mut kept: Vec<(String, Value)> = Vec::new();
        for (name, value) in values.drain(..) {
            if name == blocked.property || companions.contains(&name) {
                let reason = crate::blocked::unjudged_reason(blocked, &name, (ids, why));
                hold(result, work, &name, reason);
            } else {
                kept.push((name, value));
            }
        }
        if !result.skipped.iter().any(|s| s.name == blocked.property) {
            let reason = crate::blocked::unjudged_reason(blocked, &blocked.property, (ids, why));
            hold(result, work, &blocked.property, reason);
        }
        *values = kept;
        work.whole_held = true;
        true
    }

    /// Judge, just before an update's calls, whether the item is one Roblox refuses to overwrite while another item
    /// runs (`blocked-by`: the experiments Roblox lists as running now, read afresh), and shape `values` for it: with
    /// nothing blocking, the whole call with the project's entries as they are (a key that would undo the winner of a
    /// finished experiment excepted); with something blocking, the partial call with only the entries that change
    /// against what Roblox has now, each change to a key a running experiment uses held, and every property the
    /// partial call does not carry held.
    ///
    /// What the plan held is compared with what is held now: if the plan held any part of the item and the two
    /// differ, nothing is sent for it, and the item fails with what changed ("A plan's hold that changed by apply" in
    /// `docs/13`).
    async fn judge_blocked(
        &mut self,
        definition: &Definition,
        (rp, id, ctx): (&ResourcePlan, &str, &ContextRead),
        values: &mut Vec<(String, Value)>,
        result: &mut ResourceResult,
        work: &mut Work,
    ) {
        let Some(blocked) = crate::blocked::applies(definition, id) else {
            return;
        };
        let held_entries = rp.skipped.iter().any(|s| s.name == blocked.property);
        if values.is_empty() && !held_entries {
            return;
        }
        let before = work.holds.len();
        Box::pin(self.judge_blocked_now(definition, (rp, id, ctx), values, result, work)).await;
        // The holds the plan showed are the notes that say a write is held; the holds the judgement finds now are the ones
        // it made as holds. Neither is told by what its message says.
        let planned: Vec<String> = rp
            .notes
            .iter()
            .filter(|note| note.name == crate::plan::HELD_WRITE_NOTE)
            .map(|note| note.text.clone())
            .collect();
        let now: Vec<String> = work.holds[before..]
            .iter()
            .map(|(_, reason)| reason.clone())
            .collect();
        work.now_held.clone_from(&now);
        work.planned_held.clone_from(&planned);
        // A map the judgement could not judge, or read empty, is held whole: nothing of it is sent, so no key the plan
        // held can go, and the keys the plan held are not "no longer held" for want of a read.
        if work.whole_held {
            return;
        }
        if let Some(message) = crate::blocked::changed_since_plan(&planned, &now) {
            values.clear();
            work.values.clear();
            work.already = false;
            fail(result, work, message);
        }
    }

    async fn judge_blocked_now(
        &mut self,
        definition: &Definition,
        (rp, id, ctx): (&ResourcePlan, &str, &ContextRead),
        values: &mut Vec<(String, Value)>,
        result: &mut ResourceResult,
        work: &mut Work,
    ) {
        let Some(blocked) = crate::blocked::applies(definition, id) else {
            return;
        };
        let held_entries = rp.skipped.iter().any(|s| s.name == blocked.property);
        let desired = rp
            .desired
            .iter()
            .find(|(name, _)| *name == blocked.property)
            .and_then(|(_, value)| value.as_object().cloned());
        let held = crate::blocked::held_ids(self.input.definitions, blocked, self.state);
        let found = crate::blocked::survey(
            self.client,
            self.input.definitions,
            blocked,
            (self.input.universe, &held),
            &mut self.warnings,
        )
        .await;
        // The forget of a finished experiment is judged by this: the config is read and judged in this run.
        self.judged_configs.insert(rp.address.clone());
        let (blockers, winners, closed) = match found {
            Ok(survey) => {
                let closed = survey.cannot_tell(&|id| {
                    crate::blocked::address_of(self.input.definitions, blocked, self.state, id)
                });
                (survey.blockers, survey.kept, closed)
            }
            // With experiments of this kind in the state, a winner that was rolled out cannot be ruled out: nothing is
            // sent for a change to the entries, which Roblox would otherwise accept and undo it.
            Err(why) if !held.is_empty() => (Vec::new(), Vec::new(), Some((held.clone(), why))),
            Err(why) => {
                self.warnings.push(Warning {
                    context: rp.address.clone(),
                    pointer: String::new(),
                    expected: "the experiments that are running to be readable".to_owned(),
                    found: format!(
                        "{why}: the update is made as if none were running, and Roblox refuses it if one is"
                    ),
                });
                (Vec::new(), Vec::new(), None)
            }
        };
        if let Some((ids, why)) = closed
            && Box::pin(self.hold_unjudged_now(
                definition,
                (rp, id, ctx),
                (&ids, &why),
                desired.as_ref(),
                values,
                (result, work),
            ))
            .await
        {
            return;
        }
        if blockers.is_empty() {
            // The whole call carries the project's entries as they are (without the ones it names `null`), whatever the
            // plan said of them.
            if let Some(desired) = &desired {
                let whole = Value::Object(crate::blocked::whole_map(desired));
                match values
                    .iter_mut()
                    .find(|(name, _)| *name == blocked.property)
                {
                    Some(slot) => slot.1 = whole,
                    None if held_entries => values.push((blocked.property.clone(), whole)),
                    None => {}
                }
            }
            // A key that would undo the winner of a finished experiment stays as Roblox has it.
            let mut kept_held = false;
            if let (Some(desired), false) = (&desired, winners.is_empty()) {
                let live = Box::pin(self.entries_now(
                    definition,
                    (rp, id, ctx),
                    blocked.property.as_str(),
                ))
                .await;
                let planned = self.planned_members.get(&rp.address).copied().unwrap_or(0);
                let emptied = planned > 0
                    && live
                        .as_ref()
                        .is_some_and(|map| map.as_ref().is_none_or(Map::is_empty));
                let live = if emptied { None } else { live };
                let Some(live) = live else {
                    // What Roblox has cannot be read, so which key a winner holds cannot be seen.
                    let ids: Vec<String> = winners.iter().map(|w| w.id.clone()).collect();
                    let why = if emptied {
                        format!(
                            "{} read empty just before the update where the plan read {planned} member{}; if it was emptied on Roblox, run again",
                            blocked.property,
                            if planned == 1 { "" } else { "s" }
                        )
                    } else {
                        format!(
                            "{} could not be read just before the update",
                            blocked.property
                        )
                    };
                    Box::pin(self.hold_unjudged_now(
                        definition,
                        (rp, id, ctx),
                        (&ids, &why),
                        Some(desired),
                        values,
                        (result, work),
                    ))
                    .await;
                    return;
                };
                let shaped = crate::blocked::shape(desired, live.as_ref(), (&[], &winners));
                kept_held = !shaped.kept_held.is_empty() || !shaped.unseen.is_empty();
                for (key, undoing, asked) in &shaped.kept_held {
                    let reason = crate::blocked::kept_key_reason(
                        blocked,
                        &blocked.property,
                        (key, undoing, asked),
                    );
                    hold(result, work, &blocked.property, reason);
                    for winner in undoing {
                        self.kept_forgets.push((
                            winner.id.clone(),
                            crate::blocked::kept_forget_reason(blocked, winner, asked),
                        ));
                    }
                }
                // A key the read lacks that a winner was published at is not judged as free: held, and the forget of the
                // experiment is not.
                for (key, here, asked) in &shaped.unseen {
                    let reason = crate::blocked::unseen_key_reason(
                        blocked,
                        &blocked.property,
                        (key, here, asked),
                    );
                    hold(result, work, &blocked.property, reason);
                }
                if kept_held {
                    // Whatever else goes in the whole call takes this map too, never the project's.
                    work.safe.push((
                        blocked.property.clone(),
                        Value::Object(shaped.whole.clone()),
                    ));
                    if shaped.sets.is_empty() {
                        values.retain(|(name, _)| *name != blocked.property);
                    } else if let Some(slot) = values
                        .iter_mut()
                        .find(|(name, _)| *name == blocked.property)
                    {
                        slot.1 = Value::Object(shaped.whole);
                    }
                }
            }
            // Something else may have published what the project asks since the plan (a completion that rolled out the
            // winner does): then there is nothing to send, and a publish of it would be refused as empty.
            if !values.is_empty() && !held_entries && !kept_held {
                let names: Vec<&str> = values.iter().map(|(name, _)| name.as_str()).collect();
                let sources = Box::pin(self.read_again(definition, id, ctx, &names)).await;
                let all_there = values.iter().all(|(name, value)| {
                    definition.property(name).is_some_and(|property| {
                        matches!(
                            observe_property(
                                name,
                                property,
                                &sources,
                                &rp.address,
                                &mut Warnings::new(),
                            ),
                            Observed::Known(live) if value_eq(&live, value)
                        )
                    })
                });
                // A read that finds no member where the plan read some is not trusted to say the change is already there
                // (one such answer was seen live, and two in a row make a change the plan offered look done): the item is
                // held, nothing is sent, and a config really emptied on Roblox is planned as no change by the next run.
                let emptied = values.iter().find_map(|(name, _)| {
                    let planned = planned_members(rp, name);
                    let property = definition.property(name)?;
                    let none = match observe_property(
                        name,
                        property,
                        &sources,
                        &rp.address,
                        &mut Warnings::new(),
                    ) {
                        Observed::Known(Value::Object(map)) => map.is_empty(),
                        Observed::Known(Value::Array(list)) => list.is_empty(),
                        Observed::Known(Value::Null) | Observed::Absent => true,
                        _ => false,
                    };
                    (planned > 0 && none).then(|| (name.clone(), planned))
                });
                if all_there && let Some((name, planned)) = emptied {
                    let reason =
                        emptied_message(&name, "the read before the update", &rp.address, planned);
                    for (held_name, _) in std::mem::take(values) {
                        hold(result, work, &held_name, reason.clone());
                    }
                    work.whole_held = true;
                } else if all_there {
                    values.clear();
                    work.already = true;
                    result.notes.push(Note {
                        name: blocked.property.clone(),
                        text: ALREADY_AS_ASKED.to_owned(),
                    });
                }
            }
            return;
        }
        // What Roblox has now, and what the partial call carries.
        let planned_before = self.planned_members.get(&rp.address).copied().unwrap_or(0);
        let sources =
            Box::pin(self.read_again(definition, id, ctx, &[blocked.property.as_str()])).await;
        let live = match definition.property(&blocked.property) {
            Some(property) => observe_property(
                &blocked.property,
                property,
                &sources,
                &rp.address,
                &mut self.warnings,
            ),
            None => Observed::Unknown,
        };
        let live: Result<Option<Map<String, Value>>, String> = match live {
            Observed::Known(Value::Object(map)) if map.is_empty() && planned_before > 0 => {
                Err(emptied_message(
                    &blocked.property,
                    "the judgement's read",
                    &rp.address,
                    planned_before,
                ))
            }
            Observed::Known(Value::Null) | Observed::Absent if planned_before > 0 => {
                Err(emptied_message(
                    &blocked.property,
                    "the judgement's read",
                    &rp.address,
                    planned_before,
                ))
            }
            Observed::Known(Value::Object(map)) => Ok(Some(map)),
            Observed::Known(Value::Null) | Observed::Absent => Ok(None),
            _ => Err(format!(
                "held: {} could not be read just before the update, so rollout cannot tell which entries change while a running experiment forbids the overwrite. {}",
                blocked.property, blocked.text
            )),
        };
        let mut kept: Vec<(String, Value)> = Vec::new();
        for (name, value) in values.drain(..) {
            if name == blocked.property {
                continue;
            }
            let carried = update_targets_in(definition, &[(name.clone(), value.clone())], true)
                .is_ok_and(|(targets, _)| !targets.is_empty());
            if carried {
                kept.push((name, value));
            } else {
                let reason = crate::blocked::held_property_reason(blocked, &name, &blockers);
                hold(result, work, &name, reason);
            }
        }
        *values = kept;
        work.partial = true;
        let Some(desired) = desired else {
            return;
        };
        match live {
            Err(reason) => {
                // The map could not be judged: nothing of it is sent, whatever keys the plan held.
                work.whole_held = true;
                // The config was not judged against the winners of the finished experiments: the forget of each is held with
                // it, as the whole call's judgement holds them (round 58; `hold_unjudged_now`).
                for winner in &winners {
                    if !self.kept_forgets.iter().any(|(have, _)| *have == winner.id) {
                        self.kept_forgets.push((
                            winner.id.clone(),
                            crate::blocked::unjudged_forget_reason(blocked, &winner.id, &reason),
                        ));
                    }
                }
                hold(result, work, &blocked.property, reason);
            }
            Ok(live) => {
                let shaped = crate::blocked::shape(&desired, live.as_ref(), (&blockers, &winners));
                for (key, users) in &shaped.held {
                    let reason =
                        crate::blocked::held_key_reason(blocked, &blocked.property, key, users);
                    hold(result, work, &blocked.property, reason);
                }
                for (key, undoing, asked) in &shaped.kept_held {
                    let reason = crate::blocked::kept_key_reason(
                        blocked,
                        &blocked.property,
                        (key, undoing, asked),
                    );
                    hold(result, work, &blocked.property, reason);
                    for winner in undoing {
                        self.kept_forgets.push((
                            winner.id.clone(),
                            crate::blocked::kept_forget_reason(blocked, winner, asked),
                        ));
                    }
                }
                for (key, here, asked) in &shaped.unseen {
                    let reason = crate::blocked::unseen_key_reason(
                        blocked,
                        &blocked.property,
                        (key, here, asked),
                    );
                    hold(result, work, &blocked.property, reason);
                }
                if !shaped.sets.is_empty() {
                    result.notes.push(Note {
                        name: blocked.property.clone(),
                        text: crate::blocked::partial_note(blocked, &blockers, &shaped.sets),
                    });
                    work.values
                        .push((blocked.property.clone(), shaped.expected));
                    values.push((blocked.property.clone(), Value::Object(shaped.sets)));
                } else if shaped.held.is_empty()
                    && shaped.kept_held.is_empty()
                    && shaped.unseen.is_empty()
                    && values.is_empty()
                {
                    // Nothing differs from what Roblox has now.
                    work.already = true;
                    result.notes.push(Note {
                        name: blocked.property.clone(),
                        text: ALREADY_AS_ASKED.to_owned(),
                    });
                }
            }
        }
    }

    /// Write these properties to an existing resource through its update targets.
    ///
    /// Each property goes with the ones that must be written with it, and those with theirs
    /// ("Properties written together" and `sent-with` in `docs/13`), whoever asked for it: a
    /// change, a property left over from a create, a value that removes an item. `known` says
    /// where their values come from. A property whose companions cannot be found is skipped, and
    /// the rest are written.
    ///
    /// The calls go in the order `update_targets` gives, and a call that fails ends them. A call
    /// whose target is marked `after-all` goes after every other and is made only if each of them
    /// was: when a change was not made (refused, held for want of a flag or a credential, or
    /// stopped by a failure), or a property that commits money could not be judged (it is not a
    /// change, and nothing is sent for it), the call is held, and says which, so that it never
    /// takes effect beside values it was to change with ("A call that goes last" in `docs/13`).
    ///
    /// With `unsaved_only`, only the calls the definition marks `even-if-unsaved` are made: this is
    /// what a run does for a new item whose ID it could not save ("A call that is sent when the ID
    /// of a new item could not be saved" in `docs/13`), and nothing else goes out.
    #[allow(clippy::too_many_arguments)]
    async fn update_calls(
        &mut self,
        definition: &Definition,
        id: &str,
        ctx: &ContextRead,
        wanted: &[(String, Value)],
        known: Known<'_>,
        unsaved_only: bool,
        result: &mut ResourceResult,
        work: &mut Work,
    ) {
        // The properties whose change was not made, in the order that was found out.
        let mut unmade: Vec<String> = Vec::new();
        // The properties that commit money whose live value could not be read: not changes, and
        // never made, so a call that goes last waits for them as for a change that was not made.
        let unjudged = work.unjudged.clone();
        let mut values: Vec<(String, Value)> = Vec::new();
        for (name, value) in wanted {
            // A partial call carries what it writes and nothing along with it: the whole call's companions are not
            // sent, and the rules it does not carry were held before the calls began.
            if work.partial {
                if !values.iter().any(|(have, _)| have == name) {
                    values.push((name.clone(), value.clone()));
                }
                continue;
            }
            match together(definition, name, value, known) {
                Ok(group) => {
                    for (n, v) in group {
                        if !values.iter().any(|(have, _)| *have == n) {
                            values.push((n, v));
                        }
                    }
                }
                Err(refused) => {
                    // The plan offered this change, so a refusal found now (a carried value that could not be read)
                    // is a hold apply found itself.
                    hold(result, work, name, refused.reason);
                    note_unmade(&mut unmade, std::slice::from_ref(name));
                }
            }
        }
        for (n, v) in &values {
            if !work.values.iter().any(|(have, _)| have == n) {
                work.values.push((n.clone(), v.clone()));
            }
        }
        let values = &values[..];
        if values.is_empty() {
            return;
        }
        let (mut targets, mut left) = match update_targets_in(definition, values, work.partial) {
            Ok(found) => found,
            Err(message) => {
                fail(result, work, message);
                return;
            }
        };
        if unsaved_only {
            // What no marked call carries waits for the save, and is not said to have been left.
            targets.retain(|name| {
                definition
                    .update
                    .iter()
                    .any(|(n, target)| n == name && target.even_if_unsaved)
            });
            left.clear();
            if targets.is_empty() {
                return;
            }
        }
        // Build every call once with stand-in fresh values, so a call that cannot be built stops
        // the resource before anything is written. The real values are read call by call below.
        let mut stand_ins: Vec<FreshValue> = Vec::new();
        for name in &targets {
            for read in fresh_reads(definition, name) {
                if !stand_ins
                    .iter()
                    .any(|f| f.source == read.source && f.pointer == read.pointer)
                {
                    stand_ins.push(FreshValue {
                        source: read.source,
                        pointer: read.pointer,
                        value: Ok(Value::String("0".to_owned())),
                    });
                }
            }
        }
        // What a call names of the item with `$property.<name>`: for an item this run created, the
        // project's value, which it was created with; for any other, what Roblox has now, read
        // afresh ("A property's value in a parameter" in `docs/13`).
        let mut named: Vec<String> = Vec::new();
        for name in &targets {
            for property in item_property_params(definition, name) {
                if !named.contains(&property) {
                    named.push(property);
                }
            }
        }
        let mut call_context: ContextValues = ctx.values.clone();
        if work.created {
            for name in &named {
                call_context.push(match known.desired.iter().find(|(n, _)| n == name) {
                    Some((n, value)) => property_value(definition, n, value),
                    None => property_unavailable(name, "the project does not set it"),
                });
            }
        } else {
            let (values, _) = Box::pin(self.item_properties(definition, id, ctx, &named)).await;
            call_context.extend(values);
        }
        let probe = ParamContext {
            id: Some(id),
            experience_id: Some(self.input.universe),
            parent_id: parent_id(definition, self.input.universe),
            value: None,
            context: &call_context,
            fresh: &stand_ins,
        };
        // What each call carries, as far as the probe could tell: a call that is held before it is
        // built is reported by its properties, and so is one that a stop keeps from being made.
        let mut carries: Vec<(String, Vec<String>)> = Vec::new();
        // The calls that commit money: without the flag they are held for it, and say so first.
        let mut spending: Vec<&str> = Vec::new();
        for name in &targets {
            match plan_update_target(definition, values, name, &probe) {
                Ok(call) => {
                    if call.spends_money {
                        spending.push(name);
                    }
                    carries.push((name.clone(), call.properties));
                }
                Err(message) => {
                    fail(result, work, message);
                    return;
                }
            }
        }
        for name in left {
            skip(result, work, &name, CANNOT_WRITE_REASON.to_owned());
            note_unmade(&mut unmade, std::slice::from_ref(&name));
        }
        let calls = Calls {
            definition,
            targets: &targets,
            carries: &carries,
        };
        for (at, name) in targets.iter().enumerate() {
            // The partial call merges into the draft that is there, and the publish after it publishes all of it: the
            // draft is read just before, and a draft that holds changes that are not published holds the call. The
            // hash the call quotes comes from the same read.
            let mut draft_fresh: Vec<FreshValue> = Vec::new();
            // With no draft, the fields of the call that quote it are left out; with one, the published config the
            // draft was compared with is kept, to check the draft after the call (the publish publishes all of it).
            let mut omit_without_draft: Vec<String> = Vec::new();
            let mut published_before: Option<Value> = None;
            let mut no_draft_before = false;
            let draft_source = definition
                .blocked_by
                .as_ref()
                .filter(|blocked| work.partial && blocked.partial == *name)
                .map(|blocked| blocked.draft_source.clone());
            if let (Some(blocked), Some(_)) = (definition.blocked_by.as_ref(), &draft_source) {
                let reads = fresh_reads(definition, name);
                let sets = values
                    .iter()
                    .find(|(n, _)| *n == blocked.property)
                    .and_then(|(_, value)| value.as_object().cloned())
                    .unwrap_or_default();
                let draft = crate::blocked::read_draft(
                    self.client,
                    definition,
                    blocked,
                    (id, self.input.universe),
                    (&reads, &ctx.values),
                    &sets,
                    &mut self.warnings,
                )
                .await;
                if let Some(reason) = crate::blocked::draft_reason(blocked, id, &draft) {
                    // A plan that held part of the item and a judgement that now holds something else (a draft that was
                    // not there): what the person approved is not what holds now.
                    let mut now = work.now_held.clone();
                    now.push(reason.clone());
                    if let Some(message) =
                        crate::blocked::changed_since_plan(&work.planned_held, &now)
                    {
                        fail(result, work, message);
                        calls.stopped_at(at, &mut unmade, &unjudged, result, work);
                        return;
                    }
                    for property in calls.carried_by(name) {
                        hold(result, work, property, reason.clone());
                    }
                    work.blocked = true;
                    note_unmade(&mut unmade, calls.carried_by(name));
                    continue;
                }
                draft_fresh = draft.fresh;
                if draft.absent {
                    omit_without_draft.clone_from(&blocked.draft_omit_when_absent);
                }
                no_draft_before = draft.absent || draft.own;
                if draft.own {
                    result.notes.push(Note {
                        name: blocked.property.clone(),
                        text: crate::blocked::own_draft_note(id),
                    });
                }
                published_before = draft.published;
            }
            // A call that has a guard of its own is judged by what Roblox says of the item now, read just before
            // the call, after the calls before it were made and waited for: a start for a draft that is still
            // one, a completion for one still running ("A guard of one call" in `docs/13`). It holds for a new
            // item as well, whose state is read after the create. A call whose guard is not met is held, with
            // the reason, and nothing is sent for it.
            if let Some(reason) = Box::pin(self.call_guard(definition, id, ctx, name)).await {
                // The plan offered this call (a start, a completion), and the read just before it keeps it from being
                // made: the run fails, as every change a hold found at apply keeps from being written does ("A change
                // held at apply fails the run" in `docs/13`).
                for property in calls.carried_by(name) {
                    // Only a change counts, not an input the call carries beside it (`completeWith`, `input-for`).
                    let input = definition
                        .property(property)
                        .is_some_and(|def| def.input_for.is_some());
                    if !input
                        && values.iter().any(|(name, _)| name == property)
                        && !result.held.iter().any(|held| held.name == *property)
                    {
                        result.held.push(Skipped {
                            name: property.clone(),
                            reason: reason.clone(),
                        });
                    }
                    hold(result, work, property, reason.clone());
                }
                work.blocked = true;
                note_unmade(&mut unmade, calls.carried_by(name));
                continue;
            }
            // A call that goes after every other is made only if each of them was. A move that waits for the
            // item's other changes (`after-changes`) waits for the ones held before the calls began as well,
            // and the item fails for it: the project asked for the move, and it was not made.
            let strict = calls.strict(name);
            if calls.waits(name).is_some()
                && !(unmade.is_empty()
                    && unjudged.is_empty()
                    && (!strict || work.held_before.is_empty()))
            {
                let mut not_made = if strict {
                    work.held_before.clone()
                } else {
                    Vec::new()
                };
                note_unmade(&mut not_made, &unmade);
                calls.hold(
                    std::slice::from_ref(name),
                    &not_made,
                    &unjudged,
                    result,
                    work,
                );
                if strict {
                    calls.fail_the_move(name, &not_made, &unjudged, result, work);
                }
                note_unmade(&mut unmade, calls.carried_by(name));
                continue;
            }
            // And only if what they made is in effect: Roblox may queue a change for later (it
            // applies a cut of a running campaign's budget at the next midnight), and the call would
            // then take effect on the values the change was to replace. The item is read afresh, and
            // a change that is queued, or is not there, or cannot be read back, holds the call. So
            // does a value that Roblox has queued, which the plan found when it read the item and
            // made no change for (an earlier run's cut, or a person's): it is no change of this
            // run, and no read is made for it. A call that is held for want of the flag says so
            // first, as it always did.
            let held_for_the_flag =
                spending.contains(&name.as_str()) && !self.input.options.allow_spending;
            if calls.waits(name).is_some() && !held_for_the_flag {
                let mut not_in_effect = self
                    .changes_not_in_effect(definition, id, ctx, result, work)
                    .await;
                for (property, when) in &work.queued {
                    if !result.written.contains(property) {
                        not_in_effect.push(queued_clause(property, when.as_deref()));
                    }
                }
                if !not_in_effect.is_empty() {
                    calls.hold_until_in_effect(
                        std::slice::from_ref(name),
                        &not_in_effect,
                        result,
                        work,
                    );
                    note_unmade(&mut unmade, calls.carried_by(name));
                    continue;
                }
            }
            // What the call quotes from the item is read now, not taken from the plan.
            let reads: Vec<ReadRef> = fresh_reads(definition, name)
                .into_iter()
                .filter(|read| draft_source.as_deref() != Some(read.source.as_str()))
                .collect();
            let mut fresh = Box::pin(self.fresh(definition, id, ctx, &reads)).await;
            fresh.extend(draft_fresh);
            let context = ParamContext {
                id: Some(id),
                experience_id: Some(self.input.universe),
                parent_id: parent_id(definition, self.input.universe),
                value: None,
                context: &call_context,
                fresh: &fresh,
            };
            let to_send = match self.seal_values(definition, values, &context) {
                Ok(mut sealed) => {
                    // A deletion in a map kept as a list is sent with the text the plan read.
                    carry_held_text(definition, &mut sealed, known.held);
                    sealed
                }
                Err(Unsealable::Skip { property, reason }) => {
                    skip(result, work, &property, reason);
                    work.blocked = true;
                    note_unmade(&mut unmade, calls.carried_by(name));
                    continue;
                }
                Err(Unsealable::Fail(message)) => {
                    fail(result, work, message);
                    calls.stopped_at(at, &mut unmade, &unjudged, result, work);
                    return;
                }
            };
            let mut call = match plan_update_target(definition, &to_send, name, &context) {
                Ok(call) => call,
                Err(message) => {
                    fail(result, work, message);
                    calls.stopped_at(at, &mut unmade, &unjudged, result, work);
                    return;
                }
            };
            // The partial call's changes, for the check of the draft after it.
            let sent_in_part: Option<Map<String, Value>> = definition
                .blocked_by
                .as_ref()
                .filter(|_| draft_source.is_some())
                .and_then(|blocked| to_send.iter().find(|(n, _)| *n == blocked.property))
                .and_then(|(_, value)| value.as_object().cloned());
            drop(to_send);
            if let WriteBody::Json(body) = &mut call.body {
                for pointer in &omit_without_draft {
                    remove_at(body, pointer);
                }
            }
            // A call sent for an item whose ID could not be saved commits no money, whatever the
            // flag: a definition marks only what does not, and one that is patched to say otherwise
            // (the contract check says it) is held here.
            if unsaved_only && call.spends_money {
                for property in &call.properties {
                    skip(result, work, property, UNSAVED_SPENDING_REASON.to_owned());
                }
                note_unmade(&mut unmade, &call.properties);
                continue;
            }
            // The guard every write of the config passes, last: one fresh read of the map, and no key a running
            // experiment uses, a kept winner holds or a completion of this run published goes with another value than
            // Roblox's ("A write that is refused while another item runs" in `docs/13`).
            #[cfg(test)]
            seam::tamper(&mut call);
            match Box::pin(self.guard_write(definition, (id, known.address), ctx, (&call, false)))
                .await
            {
                crate::blocked::Guarded::Clear => {}
                crate::blocked::Guarded::Held(reason) => {
                    for property in calls.carried_by(name) {
                        hold(result, work, property, reason.clone());
                    }
                    work.blocked = true;
                    note_unmade(&mut unmade, calls.carried_by(name));
                    continue;
                }
                crate::blocked::Guarded::Breaks(message) => {
                    fail(result, work, message);
                    calls.stopped_at(at, &mut unmade, &unjudged, result, work);
                    return;
                }
            }
            // A call whose answer lists failures is judged by the read that confirms it, when the kind
            // can read back each property the call carries.
            let tolerate = !work.removal && reads_back(definition, &call);
            match Box::pin(self.send_tolerating(&call, tolerate)).await {
                Sent::Made(outcome, files, identity) => {
                    if let Some(said) = self.reported_failure.take() {
                        work.reported = Some(match work.reported.take() {
                            Some(earlier) => format!("{earlier}; {said}"),
                            None => said,
                        });
                    }
                    // The partial call merges into whatever draft is there, and the publish publishes all of it: the
                    // draft is read again, and nothing is published unless it is the published config with rollout's
                    // changes and nothing else.
                    if let (Some(blocked), Some(published), Some(sets)) = (
                        definition.blocked_by.as_ref(),
                        &published_before,
                        &sent_in_part,
                    ) && draft_source.is_some()
                        && call.then.is_some()
                        && let Err(message) = crate::blocked::check_after_call(
                            self.client,
                            definition,
                            blocked,
                            (id, self.input.universe),
                            (published, sets),
                            no_draft_before,
                            &mut self.warnings,
                        )
                        .await
                    {
                        fail(result, work, message);
                        calls.stopped_at(at, &mut unmade, &unjudged, result, work);
                        return;
                    }
                    match Box::pin(self.follow_up(definition, id, ctx, &call, &outcome)).await {
                        Ok(Some(note)) => result.notes.push(note),
                        Ok(None) => {}
                        Err(message) => {
                            fail(result, work, message);
                            calls.stopped_at(at, &mut unmade, &unjudged, result, work);
                            return;
                        }
                    }
                    work.made += 1;
                    note_written(result, &call);
                    self.refresh_identities(definition, &call, (&files, identity), result, work);
                    work.pending.extend(files);
                }
                Sent::NotMade(reason) => {
                    for property in &call.properties {
                        skip(result, work, property, reason.clone());
                    }
                    work.blocked = true;
                    note_unmade(&mut unmade, &call.properties);
                }
                Sent::Failed(message, _, fate) => {
                    // A call that publishes an entry and was sent with an outcome that is not known may have
                    // published it: the guard holds the config for this run until its read shows the winner.
                    if matches!(fate, Fate::Unknown | Fate::Open) {
                        self.record_possible(definition, &call, values, &known);
                    }
                    fail(
                        result,
                        work,
                        format!("{message}{}", rotated_key_hint(definition, &call)),
                    );
                    calls.stopped_at(at, &mut unmade, &unjudged, result, work);
                    return;
                }
            }
        }
    }

    /// A call that was sent and whose outcome is not known (`Fate::Unknown` or `Fate::Open`) and that carries a value
    /// that publishes an entry (`translate.publishes`) is recorded as a publication, as a call that was made is: Roblox
    /// may have done it, and the guard keeps the key as Roblox has it until its read shows the winner's value. A call
    /// that Roblox said failed for certain records nothing.
    fn record_possible(
        &mut self,
        definition: &Definition,
        call: &WriteCall,
        values: &[(String, Value)],
        known: &Known<'_>,
    ) {
        let desired: crate::plan::Desired = known.desired.to_vec();
        for (name, to) in values {
            if !call.properties.contains(name) {
                continue;
            }
            for found in crate::plan::publications(definition, (name, to), (&desired, known.live)) {
                self.published.push(crate::blocked::Made {
                    kind: found.publishes.kind,
                    label: found.publishes.label,
                    property: found.publishes.property,
                    key: found.key,
                    value: found.value,
                    by: known.address.to_owned(),
                });
            }
        }
    }

    /// The changes this run has made to the item that Roblox may apply later (a property with
    /// `scheduled`), read afresh, and found not to be in effect: one clause for each ("A call that
    /// goes last" in `docs/13`). Empty when every one is, and when this run wrote none, which is
    /// the case for a resume alone, or beside a rename, and then nothing is read.
    ///
    /// A change is in effect when the read shows the value that was written. One that reads back as
    /// the old value with the written one queued is queued, and says until when; one that reads
    /// back as something else is not in effect; one that cannot be read back says why. A read that
    /// fails is the last of these for every change it was to show.
    async fn changes_not_in_effect(
        &mut self,
        definition: &Definition,
        id: &str,
        ctx: &ContextRead,
        result: &ResourceResult,
        work: &Work,
    ) -> Vec<String> {
        let names: Vec<&str> = result
            .written
            .iter()
            .map(String::as_str)
            .filter(|name| {
                definition
                    .property(name)
                    .is_some_and(|p| p.scheduled.is_some() && !p.read.is_empty())
            })
            .collect();
        if names.is_empty() {
            return Vec::new();
        }
        let sources = Box::pin(self.read_again(definition, id, ctx, &names)).await;
        let mut clauses = Vec::new();
        for name in names {
            let Some(property) = definition.property(name) else {
                continue;
            };
            let Some((_, wanted)) = work.values.iter().find(|(n, _)| n == name) else {
                continue;
            };
            let observed = observe_property(
                name,
                property,
                &sources,
                &result.address,
                &mut self.warnings,
            );
            match compare(property, wanted, &observed) {
                Difference::Same => {}
                Difference::Changed { from, .. } => {
                    let queued =
                        observe_scheduled(property, &sources, &result.address, &mut self.warnings)
                            .filter(|queued| {
                                compare(property, wanted, &Observed::Known(queued.value.clone()))
                                    == Difference::Same
                            });
                    clauses.push(match (queued, from) {
                        (Some(queued), _) => queued_clause(name, queued.at.as_deref()),
                        (None, Some(live)) => format!(
                            "the change to {name} is not in effect (Roblox has {}, not {})",
                            show_value(&live, false),
                            show_value(wanted, false)
                        ),
                        (None, None) => format!(
                            "the change to {name} is not in effect (Roblox has no value for it, not {})",
                            show_value(wanted, false)
                        ),
                    });
                }
                Difference::Unknown => clauses.push(format!(
                    "the change to {name} could not be read back ({})",
                    unknown_reason(definition, name, &sources)
                )),
            }
        }
        clauses
    }

    /// Read the item `id` again for these properties, as the read that confirms a write does: every
    /// source they need is called afresh, and the context values are the ones the run has.
    async fn read_again(
        &mut self,
        definition: &Definition,
        id: &str,
        ctx: &ContextRead,
        names: &[&str],
    ) -> Sources {
        Box::pin(self.read_again_showing(definition, id, ctx, names))
            .await
            .0
    }

    /// As [`Applier::read_again`], and whether the kind's list, read in full, shows the item gone:
    /// every row's ID could be read and none is the item's, filtered or not.
    async fn read_again_showing(
        &mut self,
        definition: &Definition,
        id: &str,
        ctx: &ContextRead,
        names: &[&str],
    ) -> (Sources, bool) {
        let (sources, gone, _) = Box::pin(self.read_again_status(definition, id, ctx, names)).await;
        (sources, gone)
    }

    /// As [`Applier::read_again_showing`], and the HTTP status of every source whose call Roblox answered with a
    /// failure, so that a 404 can be told from the rest.
    async fn read_again_status(
        &mut self,
        definition: &Definition,
        id: &str,
        ctx: &ContextRead,
        names: &[&str],
    ) -> (Sources, bool, Vec<(String, u16)>) {
        let needed = sources_needed(definition, Some(names));
        let context = ReadContext {
            experience_id: self.input.universe,
            parent_id: parent_id(definition, self.input.universe),
        };
        let mut gone = false;
        // Only the table the item is in, for a list made for each value.
        let own = ctx.for_item(definition, id);
        let item =
            if reads_item(definition, Some(names)) {
                let listed =
                    match list_read(self.client, definition, &context, &own, &mut self.warnings)
                        .await
                    {
                        Ok(read) => {
                            gone = read.shows_absent(id);
                            Ok(read.items)
                        }
                        Err(error) => Err(error.to_string()),
                    };
                ItemRead::from_list(&listed, id)
            } else {
                ItemRead::NotNeeded
            };
        let fresh = ContextRead {
            values: ctx.values.clone(),
            versions: ctx.versions.clone(),
            ..ContextRead::default()
        };
        let (mut sources, statuses) = read_sources_status(
            self.client,
            definition,
            id,
            &context,
            &fresh,
            item.value(),
            &needed,
            &mut self.warnings,
        )
        .await;
        item.note_failure(&mut sources);
        (sources, gone, statuses)
    }

    /// What a call on the item `id` names of it with `$property.<name>` ("A property's value in a
    /// parameter" in `docs/13`): each property's value, as a parameter takes it, read from Roblox
    /// afresh, or the reason there is none. The second value says the kind's list was read in full
    /// and no row of it is the item.
    async fn item_properties(
        &mut self,
        definition: &Definition,
        id: &str,
        ctx: &ContextRead,
        names: &[String],
    ) -> (ContextValues, bool) {
        if names.is_empty() {
            return (Vec::new(), false);
        }
        let wanted: Vec<&str> = names.iter().map(String::as_str).collect();
        let (sources, gone) = Box::pin(self.read_again_showing(definition, id, ctx, &wanted)).await;
        let place = format!("{} {id}", definition.kind);
        let mut out = Vec::with_capacity(names.len());
        for name in names {
            let Some(property) = definition.property(name) else {
                out.push(property_unavailable(name, "the kind has no such property"));
                continue;
            };
            out.push(
                match observe_property(name, property, &sources, &place, &mut self.warnings) {
                    Observed::Known(value) => property_value(definition, name, &value),
                    Observed::Absent => property_unavailable(name, "Roblox has no value for it"),
                    Observed::Unknown => {
                        property_unavailable(name, &unread_reason(property, &sources))
                    }
                },
            );
        }
        (out, gone)
    }

    /// The live values the plan read for the properties a call may carry along (`rp.live`), as the guard's read,
    /// just made, has them: a value Roblox changed since the plan is the one sent for what the project leaves
    /// out. A property the read no longer shows is left out (the call then uses its default, or none), and one
    /// that cannot be read is added to `unread`, so that a call that needs it is refused.
    fn fresh_live(
        &mut self,
        definition: &Definition,
        rp: &ResourcePlan,
        sources: &Sources,
        unread: &mut Vec<String>,
    ) -> Vec<(String, Value)> {
        let mut live = Vec::with_capacity(rp.live.len());
        for (name, planned) in &rp.live {
            let Some(property) = definition.property(name) else {
                live.push((name.clone(), planned.clone()));
                continue;
            };
            match observe_property(name, property, sources, &rp.address, &mut self.warnings) {
                Observed::Known(Value::Null) | Observed::Absent => {}
                Observed::Known(value) => live.push((name.clone(), value)),
                Observed::Unknown => {
                    if !unread.contains(name) {
                        unread.push(name.clone());
                    }
                    live.push((name.clone(), planned.clone()));
                }
            }
        }
        // What a `whole` call carries that the plan read as not there is read again too: Roblox may have it by
        // now, and the full replacement would clear it. A value the read cannot give is not guessed: it is added
        // to `unread`, which holds the call.
        for name in whole_carried(definition, rp) {
            let Some(property) = definition.property(&name) else {
                continue;
            };
            match observe_property(&name, property, sources, &rp.address, &mut self.warnings) {
                Observed::Known(Value::Null) | Observed::Absent => {}
                Observed::Known(value) => live.push((name, value)),
                Observed::Unknown => {
                    if !unread.contains(&name) {
                        unread.push(name);
                    }
                }
            }
        }
        live
    }

    /// Why the call to the update target `target` is held by the guard of its own, judged by what Roblox says of the
    /// item now ("A guard of one call" in `docs/13`): the properties its conditions name are read afresh, just before
    /// the call. `None` for a target with no guard of its own, and for one the item meets. What the read warns of is
    /// not kept.
    async fn call_guard(
        &mut self,
        definition: &Definition,
        id: &str,
        ctx: &ContextRead,
        target: &str,
    ) -> Option<String> {
        let names: Vec<&str> = definition
            .update
            .iter()
            .filter(|(n, _)| n == target)
            .flat_map(|(_, call)| &call.only_when)
            .map(|guard| guard.property.as_str())
            .collect();
        if names.is_empty() {
            return None;
        }
        let mut distinct: Vec<&str> = Vec::new();
        for name in names {
            if !distinct.contains(&name) {
                distinct.push(name);
            }
        }
        let kept = std::mem::take(&mut self.warnings);
        let (sources, _, _) =
            Box::pin(self.read_again_status(definition, id, ctx, &distinct)).await;
        let place = format!("{} {id}", definition.kind);
        let holds = target_holds(definition, &sources, &place, &mut self.warnings);
        self.warnings = kept;
        holds
            .into_iter()
            .find(|(held, _)| held == target)
            .map(|(_, reason)| reason)
    }

    /// What the kind's guard says of the item `id`, read afresh just before a call: whether `only-when` holds it
    /// or `gone-when` (or a 404) says it is not on Roblox ("A write that waits for the item's state" in
    /// `docs/13`), with the sources it read, which also hold the properties named in `more`, so that an update can
    /// take its values for what the project leaves out from the same read. `None` when the kind has no guard.
    async fn guard_read(
        &mut self,
        definition: &Definition,
        id: &str,
        ctx: &ContextRead,
        (more, removing): (&[&str], bool),
    ) -> Option<(Verdict, Sources)> {
        let mut names = guarded_properties(definition);
        if names.is_empty() {
            return None;
        }
        for name in more {
            if !names.contains(name) {
                names.push(name);
            }
        }
        // What the read warns of is kept, unless the item is not there: nothing went wrong then.
        let kept = std::mem::take(&mut self.warnings);
        let (sources, _, statuses) =
            Box::pin(self.read_again_status(definition, id, ctx, &names)).await;
        let place = format!("{} {id}", definition.kind);
        let verdict = if removing {
            judge_removal(definition, &sources, &statuses, &place, &mut self.warnings)
        } else {
            judge_guard(definition, &sources, &statuses, &place, &mut self.warnings)
        };
        let read = std::mem::replace(&mut self.warnings, kept);
        if !matches!(verdict, Verdict::Gone(_)) {
            self.warnings.extend(read);
        }
        Some((verdict, sources))
    }

    /// Read what a call's `$read` values name, afresh, for the item `id`.
    async fn fresh(
        &mut self,
        definition: &Definition,
        id: &str,
        ctx: &ContextRead,
        reads: &[ReadRef],
    ) -> Vec<FreshValue> {
        if reads.is_empty() {
            return Vec::new();
        }
        let read_context = ReadContext {
            experience_id: self.input.universe,
            parent_id: parent_id(definition, self.input.universe),
        };
        read_fresh(
            self.client,
            definition,
            id,
            &read_context,
            ctx,
            reads,
            &mut self.warnings,
        )
        .await
    }

    /// Make the call a write's target says to make straight after it, if it has one. `outcome` is
    /// the response of the write, after its `wait`. `Err` is the whole message for the resource: the
    /// first call was made, and the follow-up was not completed.
    async fn follow_up(
        &mut self,
        definition: &Definition,
        id: &str,
        ctx: &ContextRead,
        call: &WriteCall,
        outcome: &CallOutcome,
    ) -> Result<Option<Note>, String> {
        let Some(then) = &call.then else {
            return Ok(None);
        };
        let reads = then_reads(then);
        let fresh = Box::pin(self.fresh(definition, id, ctx, &reads)).await;
        let nothing = Value::Null;
        let response = outcome.json.as_ref().unwrap_or(&nothing);
        let reason = match finish_then(then, response, &fresh) {
            Ok(follow_up) => match self.send(&follow_up).await {
                Sent::Made(..) => return Ok(None),
                Sent::NotMade(reason) => reason,
                // The draft the write made holds no change from what is published: what was written is already
                // published, so the write is made, and the draft that is left is reset ("A publish with nothing to
                // publish" in `docs/13`).
                Sent::Failed(message, status, _)
                    if then.refused_with_nothing_to_publish(status, &message) =>
                {
                    return Ok(Some(self.nothing_to_publish(then, id, response).await));
                }
                Sent::Failed(message, _, _) => message,
            },
            Err(reason) => reason,
        };
        Err(format!(
            "{} succeeded, but its follow-up {} did not: {}. The change may be half done.",
            call.op,
            then.op,
            reason.trim_end_matches('.')
        ))
    }

    /// The note for a publish that Roblox refused for want of a change (what was written is already published), after
    /// the draft that is left behind is reset. A reset that fails is a warning: the write is made all the same.
    async fn nothing_to_publish(
        &mut self,
        then: &rollout_resources::ThenCall,
        id: &str,
        response: &Value,
    ) -> Note {
        let text = then
            .nothing_to_publish
            .as_ref()
            .map(|nothing| nothing.text.clone())
            .unwrap_or_default();
        let mut said = text;
        if let Some(built) = then.reset_call(response) {
            // The reset quotes the hash of the draft the call made, so that it deletes that draft and no other: a draft
            // someone made since fails the hash and is left alone.
            let (op, warning) = match built {
                Ok(reset) => {
                    let warning = match self.send(&reset).await {
                        Sent::Made(..) => {
                            said.push_str(" The draft that was left is reset.");
                            None
                        }
                        Sent::NotMade(reason) => Some(reason),
                        Sent::Failed(message, _, _) => Some(message),
                    };
                    (reset.op, warning)
                }
                Err(why) => (
                    then.op.clone(),
                    Some(format!("the reset was not sent: {why}")),
                ),
            };
            if let Some(why) = warning {
                said.push_str(" The draft that was left could not be reset.");
                self.warnings.push(Warning {
                    context: id.to_owned(),
                    pointer: String::new(),
                    expected: format!("the draft to be reset after {}", then.op),
                    found: format!(
                        "{op}: {}; the draft that is left holds no change from the published config, so reset it in the Creator Hub if it is in the way",
                        why.trim_end_matches('.')
                    ),
                });
            }
        }
        Note {
            name: "(publish)".to_owned(),
            text: said,
        }
    }

    /// Read the table the entry `id` is in, and say whether its list shows the entry.
    async fn entry_shown(&mut self, definition: &Definition, id: &str, ctx: &ContextRead) -> Shown {
        let context = ReadContext {
            experience_id: self.input.universe,
            parent_id: parent_id(definition, self.input.universe),
        };
        let own = ctx.for_item(definition, id);
        // The table was listed in full earlier in this run, and nothing was written since but removals of other
        // entries: the listing is still the one to trust.
        let key = definition
            .list
            .as_ref()
            .and_then(|list| list.scope_of_id(id))
            .map(|table| (definition.kind.clone(), table));
        let read = match key.as_ref().and_then(|key| self.table_reads.remove(key)) {
            Some(read) => read,
            None => {
                match list_read(self.client, definition, &context, &own, &mut self.warnings).await {
                    Ok(read) => read,
                    Err(error) => return Shown::Unknown(error.to_string()),
                }
            }
        };
        let shown = if read.items.iter().any(|item| item.id == id) {
            Shown::Yes
        } else if read.shows_absent(id) {
            Shown::No
        } else {
            Shown::Unknown("the list could not be read in full".to_owned())
        };
        if read.complete
            && let Some(key) = key
        {
            self.table_reads.insert(key, read);
        }
        shown
    }

    /// Read the tables of the new and the old entry of a replacement, and say why not, when the list does not
    /// show them as two rows.
    async fn both_rows_shown(
        &mut self,
        definition: &Definition,
        new_id: &str,
        old_id: &str,
        ctx: &ContextRead,
    ) -> Result<(), String> {
        let context = ReadContext {
            experience_id: self.input.universe,
            parent_id: parent_id(definition, self.input.universe),
        };
        let mut tables: Vec<String> = Vec::new();
        if let Some(list) = &definition.list {
            for id in [new_id, old_id] {
                if let Some(table) = list.scope_of_id(id)
                    && !tables.contains(&table)
                {
                    tables.push(table);
                }
            }
        }
        let mut own = ctx.clone();
        own.scope = Some(tables);
        let read = list_read(self.client, definition, &context, &own, &mut self.warnings)
            .await
            .map_err(|error| format!("the list could not be read ({error})"))?;
        if !read.complete {
            return Err("the list could not be read in full".to_owned());
        }
        let shows = |id: &str| read.items.iter().any(|item| item.id == id);
        match (shows(new_id), shows(old_id)) {
            (true, true) if new_id != old_id => Ok(()),
            (false, _) => Err("the list does not show the new entry".to_owned()),
            (true, false) => Err("the list shows the new entry and not the old one as a row of its own: Roblox may have matched the new key to the old entry's, and the create overwrote it".to_owned()),
            (true, true) => Err("the new entry has the ID of the old one".to_owned()),
        }
    }

    /// What the answer to a removal says of the item (`confirmed-by`): `true` is a removal made, `false` one Roblox
    /// did not make, and an answer with no flag for the item (an empty body, a body that is not a map, no member
    /// for the ID, a member that is not a boolean) says neither, with a warning: the list decides, as it does for
    /// `false`.
    fn refused_by_answer(
        &mut self,
        definition: &Definition,
        id: &str,
        answer: &CallOutcome,
        result: &ResourceResult,
    ) -> RemovalAnswer {
        let RemoveDef::Call(target) = &definition.remove else {
            return RemovalAnswer::Made;
        };
        let Some(pointer) = &target.confirmed_by else {
            return RemovalAnswer::Made;
        };
        let Some(json) = &answer.json else {
            self.warnings.push(Warning {
                context: result.address.clone(),
                pointer: pointer.replace("$id", id),
                expected: "boolean".to_owned(),
                found: "no answer body".to_owned(),
            });
            return RemovalAnswer::Silent;
        };
        match through_member(json, pointer, "$id", Some(id)) {
            Through::Found(Value::Bool(true)) => RemovalAnswer::Made,
            Through::Found(Value::Bool(false)) => RemovalAnswer::Refused,
            other => {
                let found = match other {
                    Through::Found(value) => describe_json(value),
                    Through::NotAnObject => "something that is not a map".to_owned(),
                    _ => "no such member".to_owned(),
                };
                self.warnings.push(Warning {
                    context: result.address.clone(),
                    pointer: pointer.replace("$id", id),
                    expected: "boolean".to_owned(),
                    found,
                });
                RemovalAnswer::Silent
            }
        }
    }

    /// Whether the kind's list was read in full and does not show the item.
    async fn list_lacks(&mut self, definition: &Definition, id: &str, ctx: &ContextRead) -> bool {
        let context = ReadContext {
            experience_id: self.input.universe,
            parent_id: parent_id(definition, self.input.universe),
        };
        match list_read(self.client, definition, &context, ctx, &mut self.warnings).await {
            Ok(read) => read.complete && !read.items.iter().any(|item| item.id == id),
            Err(_) => false,
        }
    }

    /// What the kind's list says of the item a replacement made, so that the old one may be removed
    /// (`replace-after-listed`, and `approved-when` for its review). `Err` says why it cannot be told.
    async fn new_item_listed(
        &mut self,
        definition: &Definition,
        new_id: &str,
        old_id: &str,
        ctx: &ContextRead,
    ) -> Result<crate::leftover::Review, String> {
        if new_id == old_id {
            return Err("the new item has the ID of the old one".to_owned());
        }
        let context = ReadContext {
            experience_id: self.input.universe,
            parent_id: parent_id(definition, self.input.universe),
        };
        let read = list_read(self.client, definition, &context, ctx, &mut self.warnings)
            .await
            .map_err(|error| format!("the list could not be read ({error})"))?;
        if !read.complete {
            return Err("the list could not be read in full".to_owned());
        }
        match read.items.iter().find(|item| item.id == new_id) {
            Some(item) => Ok(crate::leftover::review_of(definition, &item.item)),
            None => Err("the list does not show the new item".to_owned()),
        }
    }

    /// Remove a resource by calling the operation its definition names for that. `still_bound` says
    /// that the item is the one state binds the resource's address to, as it is for a removal; the
    /// old item of a replacement is not, its address stands for the new one.
    async fn remove_call(
        &mut self,
        definition: &Definition,
        id: &str,
        ctx: &ContextRead,
        result: &mut ResourceResult,
        work: &mut Work,
        still_bound: bool,
    ) {
        // What the definition says a 404 means, for a kind whose removal is never "gone" (Roblox
        // does not delete it).
        let not_gone = match &definition.remove {
            RemoveDef::Call(target) => target.not_found_is_not_gone.as_deref(),
            _ => None,
        };
        // For an entry whose ID is made of pieces, the removal is built from the pieces, so the table is
        // read first and the deletion is sent only for an ID the list shows. An ID the complete list does
        // not show is forgotten, as for any kind; a list that cannot say holds the removal.
        if !work.shown
            && matches!(&definition.remove, RemoveDef::Call(_))
            && definition
                .list
                .as_ref()
                .is_some_and(|list| list.pieces && list.scope.is_some())
        {
            match self.entry_shown(definition, id, ctx).await {
                Shown::Yes => {}
                Shown::No => {
                    self.deleted
                        .insert((definition.kind.clone(), id.to_owned()));
                    self.changed.insert(definition.kind.clone());
                    self.warnings.push(Warning {
                        context: result.address.clone(),
                        pointer: String::new(),
                        expected: "the resource to be there to remove".to_owned(),
                        found: format!("it was already gone ({LIST_LACKS_ITEM})"),
                    });
                    return;
                }
                Shown::Unknown(why) => {
                    fail(
                        result,
                        work,
                        format!(
                            "{id} was not removed: the table could not be read first ({why}), and a removal is sent only for an entry the table lists. If the table is gone for good, forget the entry with rollout state unbind {}.",
                            result.address
                        ),
                    );
                    return;
                }
            }
        }
        // What the call names of the item with `$property.<name>`, as Roblox has it now.
        let named = item_property_params(definition, "remove");
        let (values, gone) = Box::pin(self.item_properties(definition, id, ctx, &named)).await;
        if gone && not_gone.is_none() {
            // The call is addressed by what the item has, and Roblox's list does not have the item:
            // it is gone, as a 404 to the call would say. Said aloud, in case the list was wrong.
            self.deleted
                .insert((definition.kind.clone(), id.to_owned()));
            self.changed.insert(definition.kind.clone());
            self.warnings.push(Warning {
                context: result.address.clone(),
                pointer: String::new(),
                expected: "the resource to be there to remove".to_owned(),
                found: format!("it was already gone ({LIST_LACKS_ITEM})"),
            });
            return;
        }
        let mut call_context: ContextValues = ctx.values.clone();
        call_context.extend(values);
        let reads = fresh_reads(definition, "remove");
        let fresh = Box::pin(self.fresh(definition, id, ctx, &reads)).await;
        let context = ParamContext {
            id: Some(id),
            experience_id: Some(self.input.universe),
            parent_id: parent_id(definition, self.input.universe),
            value: None,
            context: &call_context,
            fresh: &fresh,
        };
        let call = match plan_remove(definition, &context) {
            Ok(Some(call)) => call,
            Ok(None) => return,
            Err(message) => {
                fail(result, work, message);
                return;
            }
        };
        // A removal that succeeds leaves the other entries of the tables listed as they were.
        let listed_before = std::mem::take(&mut self.table_reads);
        let sent = self.send(&call).await;
        // The answer says, for each ID it was asked about, whether it was removed.
        let said = match &sent {
            Sent::Made(answer, ..) => self.refused_by_answer(definition, id, answer, result),
            _ => RemovalAnswer::Made,
        };
        match sent {
            Sent::Made(..) if said != RemovalAnswer::Made => {
                self.table_reads = listed_before;
                if self.list_lacks(definition, id, ctx).await {
                    // Roblox says it did not remove it, and its list does not have it: it was gone
                    // before the call, as a 404 would say.
                    self.deleted
                        .insert((definition.kind.clone(), id.to_owned()));
                    self.changed.insert(definition.kind.clone());
                    self.warnings.push(Warning {
                        context: result.address.clone(),
                        pointer: String::new(),
                        expected: "the resource to be there to remove".to_owned(),
                        found: format!(
                            "Roblox {} for it, and {LIST_LACKS_ITEM}: it was already gone",
                            if said == RemovalAnswer::Refused {
                                "answered false"
                            } else {
                                "gave no flag"
                            }
                        ),
                    });
                } else {
                    let message = format!(
                        "{}: Roblox {}, and its list still shows it{}",
                        call.op,
                        if said == RemovalAnswer::Refused {
                            format!(
                                "answered that it did not remove {id} (`false` for it in the answer)"
                            )
                        } else {
                            format!(
                                "gave no flag for {id} (the answer does not say whether it removed it)"
                            )
                        },
                        if still_bound {
                            ", so state keeps the label bound: the next run asks again, and rollout state unbind forgets it without touching Roblox"
                        } else {
                            ""
                        }
                    );
                    fail(result, work, message);
                }
            }
            Sent::Made(..) => {
                self.table_reads = listed_before;
                for ((kind, _), read) in &mut self.table_reads {
                    if *kind == definition.kind {
                        read.items.retain(|item| item.id != id);
                        read.row_ids.retain(|row| row != id);
                    }
                }
                work.made += 1;
                self.deleted
                    .insert((definition.kind.clone(), id.to_owned()));
                self.changed.insert(definition.kind.clone());
            }
            Sent::NotMade(reason) => skip(result, work, RESOURCE_REMOVE, reason),
            // The removal was refused, and the item may still be there: a 404 is a caller that
            // cannot manage it, or an ID that is wrong, and not the item being gone ("Remove" in
            // `docs/13`). The resource fails, and state keeps it, so the next run asks again.
            Sent::Failed(message, Some(404), _) if not_gone.is_some() => {
                let sentence = not_gone.unwrap_or_default();
                fail(
                    result,
                    work,
                    not_gone_message(&message, sentence, &result.address, still_bound),
                );
            }
            // A removal whose answer says, for the ID, whether it was made (`confirmed-by`) has the
            // list decide a 404 as well as it decides `false`: the path names the experience, and
            // nothing in Roblox's document says a 404 is the thumbnail being gone.
            Sent::Failed(message, Some(404), _)
                if definition.list.is_some()
                    && matches!(&definition.remove, RemoveDef::Call(target) if target.confirmed_by.is_some()) =>
            {
                if self.list_lacks(definition, id, ctx).await {
                    self.deleted
                        .insert((definition.kind.clone(), id.to_owned()));
                    self.changed.insert(definition.kind.clone());
                    self.warnings.push(Warning {
                        context: result.address.clone(),
                        pointer: String::new(),
                        expected: "the resource to be there to remove".to_owned(),
                        found: format!(
                            "Roblox answered 404 for it ({message}), and {LIST_LACKS_ITEM}: it was already gone"
                        ),
                    });
                } else {
                    fail(
                        result,
                        work,
                        format!(
                            "{}: Roblox answered 404 for {id} ({message}), and its list still shows it{}",
                            call.op,
                            if still_bound {
                                ", so state keeps the label bound: the next run asks again, and rollout state unbind forgets it without touching Roblox"
                            } else {
                                ""
                            }
                        ),
                    );
                }
            }
            // Nothing is left to remove, so state may forget it. Said aloud, in case the
            // operation's address is what was wrong.
            Sent::Failed(message, Some(404), _) => {
                self.deleted
                    .insert((definition.kind.clone(), id.to_owned()));
                self.changed.insert(definition.kind.clone());
                self.warnings.push(Warning {
                    context: result.address.clone(),
                    pointer: String::new(),
                    expected: "the resource to be there to remove".to_owned(),
                    found: format!("it was already gone ({message})"),
                });
            }
            Sent::Failed(message, _, _) => fail(result, work, message),
        }
    }

    /// Write the order of one section's items, then list them again to confirm it.
    ///
    /// The list sent holds every managed item's current ID in project order, then the IDs of the
    /// live items the project does not manage, in their live order, so Roblox is given all of
    /// them. An item a `remove` call took off Roblox is left out. An order call changes nothing
    /// in state.
    ///
    /// `None` when nothing needed writing after all: the items already stood in the project's
    /// order, and no item of the kind was created, replaced or removed.
    async fn write_order(&mut self, order: &OrderPlan) -> Option<OrderResult> {
        if order.from == order.to && !self.changed.contains(&order.kind) {
            return None;
        }
        let outcome = self.write_order_outcome(order).await;
        Some(OrderResult {
            section: order.section.clone(),
            kind: order.kind.clone(),
            outcome,
        })
    }

    async fn write_order_outcome(&mut self, order: &OrderPlan) -> OrderOutcome {
        // An order is not a resource, and none is in hand: what a lost lock says of the order's
        // call is about that call.
        self.take_in_hand("", None);
        let input = self.input;
        let Some(definition) = input.definitions.iter().find(|d| d.kind == order.kind) else {
            return OrderOutcome::Failed(format!("no definition for the kind `{}`", order.kind));
        };
        let mut managed: Vec<String> = Vec::with_capacity(order.to.len());
        for label in &order.to {
            let address = format!("{}.{label}", order.section);
            // An item named by the project has its label for an ID, whatever state holds. It is
            // on Roblox only on evidence: the plan found it in the kind's list, or its create
            // succeeded in this run. An item whose creation was skipped or failed is not sent, and
            // an order that cannot name it is not written.
            if definition.id_is_label() {
                if order.live.contains(label) || self.created.contains(&address) {
                    managed.push(label.clone());
                    continue;
                }
                return OrderOutcome::Skipped(format!(
                    "`{address}` is not on Roblox (the plan did not find it, and it was not created in this run), so the order cannot be written"
                ));
            }
            match self.state.resource(&address) {
                Some(bound) => managed.push(bound.id.clone()),
                None => {
                    return OrderOutcome::Skipped(format!(
                        "`{address}` has no ID, so the order cannot be written"
                    ));
                }
            }
        }
        let mut ids = managed.clone();
        ids.extend(
            order
                .live
                .iter()
                .filter(|id| {
                    !managed.contains(id)
                        && !self.deleted.contains(&(order.kind.clone(), (*id).clone()))
                })
                .cloned(),
        );
        let ctx = self.context_for_kind(definition, None).await;
        let context = ParamContext {
            id: None,
            experience_id: Some(input.universe),
            parent_id: parent_id(definition, input.universe),
            value: None,
            context: &ctx.values,
            fresh: &[],
        };
        let call = match plan_order(definition, &ids, &context) {
            Ok(Some(call)) => call,
            Ok(None) => {
                return OrderOutcome::Failed(format!(
                    "the kind `{}` has no `order`",
                    definition.kind
                ));
            }
            Err(message) => return OrderOutcome::Failed(message),
        };
        match self.send(&call).await {
            Sent::Made(..) => {}
            Sent::NotMade(reason) => return OrderOutcome::Skipped(reason),
            Sent::Failed(message, _, _) => return OrderOutcome::Failed(message),
        }

        let read_context = ReadContext {
            experience_id: input.universe,
            parent_id: parent_id(definition, input.universe),
        };
        let listed = match list_items(
            self.client,
            definition,
            &read_context,
            &ctx,
            &mut self.warnings,
        )
        .await
        {
            Ok(items) => items,
            Err(error) => {
                return OrderOutcome::Unconfirmed(format!(
                    "the order was sent, but listing the items to confirm it failed: {error}"
                ));
            }
        };
        let seen: Vec<&str> = listed
            .iter()
            .map(|item| item.id.as_str())
            .filter(|id| managed.iter().any(|m| m == id))
            .collect();
        if seen.len() == managed.len() && seen.iter().zip(&managed).all(|(a, b)| *a == b) {
            return OrderOutcome::Written;
        }
        let labels: Vec<&str> = seen
            .iter()
            .filter_map(|id| {
                let index = managed.iter().position(|m| m == id)?;
                order.to.get(index).map(String::as_str)
            })
            .collect();
        OrderOutcome::Unconfirmed(format!(
            "written, but Roblox lists the items as: {}",
            labels.join(", ")
        ))
    }

    /// Make one write call, unless a rule says it must not be made.
    async fn send(&mut self, call: &WriteCall) -> Sent {
        Box::pin(self.send_tolerating(call, false)).await
    }

    /// As [`Applier::send`]. With `tolerate`, an answer that lists a failure ([`WriteCall::failed`]) is
    /// not a failed call: the call is `Made`, and the sentence that says what was listed is left in
    /// `reported_failure` for the caller, who decides what was made from the read that confirms it.
    async fn send_tolerating(&mut self, call: &WriteCall, tolerate: bool) -> Sent {
        self.late_create_id = None;
        self.reported_failure = None;
        // A write may change what a table lists, so a listing made before it is no longer the one to trust.
        self.table_reads.clear();
        // A file that goes in chunks ("A file sent in chunks" in `docs/13`). An update that also changes something the
        // chunked update cannot carry makes the ordinary update first, without the file.
        let chunking = self.chunking(call);
        let options = &self.input.options;
        if matches!(call.body, WriteBody::Raw { .. }) && !options.publish {
            return Sent::NotMade(PUBLISH_REASON.to_owned());
        }
        if call.costs_robux && !options.allow_purchases {
            return Sent::NotMade(PURCHASE_REASON.to_owned());
        }
        // A guard of its own, apart from the one on Robux: a call that commits money is made only
        // when the run was given `--allow-spending`.
        if call.spends_money && !options.allow_spending {
            return Sent::NotMade(SPENDING_REASON.to_owned());
        }
        // The net under the plan and the contract check: a call that lacks a field Roblox requires
        // is not made, so a bad body is found before anything is sent.
        let missing = missing_required(call, self.client.spec());
        if !missing.is_empty() {
            let fields: Vec<&str> = missing
                .iter()
                .map(|m| m.pointer.trim_start_matches('/'))
                .collect();
            return Sent::Failed(
                format!("not sent: Roblox requires {}", fields.join(", ")),
                None,
                Fate::NotSent,
            );
        }
        // A file that goes in chunks is read a piece at a time, so it is not read whole here: its size, hash and checksum
        // are taken by reading it through once, and it must still be the file the plan saw. This is done before anything is
        // sent, the ordinary update included: a file that cannot be sent leaves the other properties as they were.
        let facts = match &chunking {
            Some(chunking) => match self.chunk_facts(call, chunking) {
                Ok(facts) => Some(facts),
                Err(message) => return Sent::Failed(message, None, Fate::NotSent),
            },
            None => None,
        };
        // An update that also changes something the chunked update cannot carry makes the ordinary update first, without
        // the file. If anything after it fails, the message says what it wrote and what is known of the file.
        let mut written: Option<String> = None;
        if let Some(chunking) = &chunking
            && let Some(ordinary) = chunking.ordinary_first(call)
        {
            match Box::pin(self.send_tolerating(&ordinary, tolerate)).await {
                Sent::Made(..) => {}
                other => return other,
            }
            self.late_create_id = None;
            self.reported_failure = None;
            self.table_reads.clear();
            written = Some(chunking.ordinary_properties(call).join(", "));
        }
        let sent = Box::pin(self.send_checked(call, tolerate, chunking, facts)).await;
        let Some(written) = written else {
            return sent;
        };
        let already = format!("the ordinary update had already written {written}");
        match sent {
            Sent::Failed(message, status, fate) => {
                // A failure whose outcome is not known (the completion answered a 5xx, or the wait for its operation
                // failed) may have left the file on Roblox: the message does not say it was not uploaded. An operation
                // that reported a failure is Roblox's word that the upload failed, and is given as that.
                let file = match fate {
                    Fate::Unknown | Fate::Open => "whether the file was uploaded is not known",
                    Fate::Failed => "Roblox reported that the upload of the file failed",
                    Fate::NotSent | Fate::Refused => "the file was not uploaded",
                };
                Sent::Failed(format!("{message}; {already}, and {file}"), status, fate)
            }
            Sent::NotMade(reason) => Sent::NotMade(format!(
                "{reason}; {already}, and the file was not uploaded"
            )),
            made => made,
        }
    }

    /// The rest of [`Applier::send_tolerating`]: the lock, the save before the first write, and the call itself, once
    /// its guards are passed, and, for a file that goes in chunks, what reading it through found.
    async fn send_checked(
        &mut self,
        call: &WriteCall,
        tolerate: bool,
        chunking: Option<chunked::Chunking<'_>>,
        facts: Option<chunked::ChunkFacts>,
    ) -> Sent {
        if !self.keep_lock().await {
            return Sent::Failed(self.lost_message(), None, Fate::NotSent);
        }
        if self.out_of_time {
            return Sent::Failed(OUT_OF_TIME.to_owned(), None, Fate::NotSent);
        }
        let (body, hashes, in_chunks) = match (&chunking, facts) {
            (Some(chunking), Some(facts)) => (
                CallBody::None,
                vec![(chunking.part.property.clone(), facts.sha256.clone())],
                Some(facts),
            ),
            _ => match self.prepare(call) {
                Ok((body, hashes)) => (body, hashes, None),
                Err(message) => return Sent::Failed(message, None, Fate::NotSent),
            },
        };
        // The first write of a run is preceded by a save with the serial raised, so that every
        // other plan made from the version before it is refused, however far this run gets. A
        // run that sends no write saves nothing.
        if !self.moved
            && let Some(why) = &self.unknown_save
        {
            // The save before the first write may or may not have been made, and another would meet
            // the version this run's own attempt made: nothing more is sent.
            return Sent::Failed(why.clone(), None, Fate::NotSent);
        }
        if !self.moved
            && let Err(stop) = self.save().await
        {
            let message = match stop {
                // Nothing has been sent yet: this is the first write of the run.
                SaveStop::RenewedLate => self.lost_message(),
                SaveStop::Error(error) => error.to_string(),
            };
            return Sent::Failed(message, None, Fate::NotSent);
        }
        // Every write is held to the lease down to the request: see `dispatch_by`.
        let held = match self.dispatch_by() {
            Dispatch::Go(held) => held,
            Dispatch::Lost => {
                return Sent::Failed(self.lost_message(), None, Fate::NotSent);
            }
            Dispatch::TooShort => {
                return Sent::Failed(OUT_OF_TIME.to_owned(), None, Fate::NotSent);
            }
        };
        if let (Some(chunking), Some(facts)) = (&chunking, in_chunks) {
            return Box::pin(self.send_in_chunks(call, chunking, facts, hashes, tolerate)).await;
        }
        match self.client.call(&call.op, &call.params, body, &held).await {
            Ok(outcome) if self.lease_ended() => {
                // It was dispatched in time and came back too late: what it says is not trusted,
                // and what it did is not known. The ID it names, if a create's answer names one,
                // is kept for the message.
                self.note_late_create_id(call, &outcome);
                Sent::Failed(LEASE_ENDED_IN_FLIGHT.to_owned(), None, Fate::Unknown)
            }
            Ok(outcome) => {
                // With `wait`, what the write returned is only a receipt: the ID and the identity
                // are read from the response of the finished operation.
                let outcome = match &call.wait {
                    Some(wait) => match Box::pin(self.wait_for(call, wait, outcome)).await {
                        Ok(finished) if self.lease_ended() => {
                            self.note_late_create_id(call, &finished);
                            return Sent::Failed(
                                LEASE_ENDED_IN_FLIGHT.to_owned(),
                                None,
                                Fate::Unknown,
                            );
                        }
                        Ok(finished) => finished,
                        Err((message, fate)) => return Sent::Failed(message, None, fate),
                    },
                    None => outcome,
                };
                self.made(call, outcome, hashes, tolerate)
            }
            Err(error) => self.failure_of(error),
        }
    }

    /// A call that was made and, with its `wait`, finished: what it reported inside the success, the identity it gave,
    /// and the files it uploaded.
    fn made(
        &mut self,
        call: &WriteCall,
        outcome: CallOutcome,
        hashes: Vec<(String, String)>,
        tolerate: bool,
    ) -> Sent {
        // A call can answer 200 and say in its body that it failed.
        if let Some(pointer) = &call.failed
            && let Some(json) = &outcome.json
            && let Some(reason) = reported_failure(json, pointer)
        {
            let said = format!(
                "{} answered successfully but reported a failure: {reason}",
                call.op
            );
            if !tolerate {
                return Sent::Failed(said, None, Fate::Unknown);
            }
            self.reported_failure = Some(said);
        }
        let identity = match (&call.identity_pointer, &outcome.json) {
            (Some(pointer), Some(json)) => Reader::new(json, call.op.clone(), &mut self.warnings)
                .id(pointer)
                .known(),
            _ => None,
        };
        let files: Vec<PendingFile> = hashes
            .into_iter()
            .map(|(property, hash)| PendingFile {
                property,
                hash,
                identity: identity.clone(),
                live: LiveFile::Unread,
            })
            .collect();
        Sent::Made(outcome, files, identity)
    }

    /// What a call that failed came to.
    fn failure_of(&mut self, error: ClientError) -> Sent {
        match error {
            // Nothing was sent: no credential can make this call, which the plan said.
            ClientError::NeedsCredential { reason, .. } => Sent::NotMade(reason),
            // The lease ran out while the sender was retrying or waiting: what it sent before that
            // may have been acted on (a transport error, a 5xx), or was only refused, or nothing
            // was sent. Nothing more is sent by this run.
            error if error.ran_out_of_time().is_some() => {
                let fate = if error.ran_out_of_time() == Some(true) {
                    Fate::Unknown
                } else {
                    Fate::NotSent
                };
                let reason = if self.too_late() {
                    self.lost_message()
                } else {
                    OUT_OF_TIME.to_owned()
                };
                Sent::Failed(format!("{error}. {reason}"), None, fate)
            }
            error => {
                let (status, fate) = match &error {
                    // A 4xx is Roblox refusing the request; a request that timed out (408) says
                    // nothing of what became of it.
                    ClientError::Http { status, .. }
                        if (400..500).contains(status) && *status != 408 =>
                    {
                        (Some(*status), Fate::Refused)
                    }
                    ClientError::Http { status, .. } => (Some(*status), Fate::Unknown),
                    // The request was never built, so it was never sent.
                    ClientError::UnknownOperation { .. }
                    | ClientError::MissingParameter { .. }
                    | ClientError::DotSegment { .. }
                    | ClientError::Body { .. } => (None, Fate::NotSent),
                    _ => (None, Fate::Unknown),
                };
                Sent::Failed(error.to_string(), status, fate)
            }
        }
    }

    /// Keep the ID a create's answer carries at the create's `id` pointer (after its `wait`, when
    /// the call has one), for the message of a create whose answer came back too late to be trusted.
    /// The ID is not bound, and nothing is counted as created.
    fn note_late_create_id(&mut self, call: &WriteCall, outcome: &CallOutcome) {
        if let (Some(pointer), Some(body)) = (&call.id_pointer, &outcome.json) {
            self.late_create_id = Reader::new(body, call.op.clone(), &mut self.warnings)
                .id(pointer)
                .known();
        }
    }

    /// Wait for the operation a write started, and return the response of the finished operation.
    /// `Err` is why the write failed, and what became of it: [`Fate::Failed`] when the operation said
    /// so, and [`Fate::Unknown`] when a progress call failed for good or the operation had not
    /// finished in time.
    async fn wait_for(
        &mut self,
        call: &WriteCall,
        wait: &WaitCall,
        written: CallOutcome,
    ) -> Result<CallOutcome, (String, Fate)> {
        let mut finished = written;
        let mut operation: Option<String> = None;
        // A write whose own answer already says it is done needs no poll.
        if let Some(done) = self.finished(&finished, &call.op, wait, None) {
            finished = done;
        } else {
            let named = self
                .operation_named(&finished, &call.op, wait)
                .map_err(|message| (message, Fate::Unknown))?;
            finished = Box::pin(self.poll(call, wait, &named))
                .await
                .map_err(|message| (message, Fate::Unknown))?;
            operation = Some(named);
        }
        let reason = match (&wait.failed, &finished.json) {
            (Some(pointer), Some(json)) => {
                let mut reader = Reader::new(json, wait.op.clone(), &mut self.warnings);
                if reader.presence(pointer) == Presence::Present {
                    reader.value(pointer).known().map(text_of)
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(reason) = reason {
            // A failure whose type the definition says leaves the outcome open ("An operation whose failure
            // leaves the outcome open" in `docs/13`): Roblox said it failed, and the call may have taken effect all
            // the same, so nothing is said of it but what Roblox said.
            let open = wait.unknown_when.as_ref().and_then(|unknown| {
                let json = finished.json.as_ref()?;
                let found = json.pointer(&unknown.at).map(text_of)?;
                unknown.is.contains(&found).then_some(found)
            });
            if let Some(kind) = open {
                let named = operation.map_or_else(String::new, |id| format!(" {id}"));
                let mut message = format!(
                    "{}: operation{named} finished with an error ({reason}). Roblox's error type {kind} says nothing of whether the call was carried out, so its outcome is not known: it may have taken effect",
                    call.op
                );
                // A create is kept as one that was started, and says what a person does; any other call is judged
                // by the next plan, which reads the item.
                message.push_str(if call.target == "create" {
                    "."
                } else {
                    "; the next plan reads what happened."
                });
                return Err((message, Fate::Open));
            }
            let message = match operation {
                Some(id) => format!("{}: operation {id} failed: {reason}", call.op),
                None => format!("{}: the operation failed: {reason}", call.op),
            };
            return Err((message, Fate::Failed));
        }
        Ok(finished)
    }

    /// The ID of the operation a write started, read from its answer at the wait's `operation`
    /// pointer. With a `$only` segment the operation is the one member of an object, whatever its
    /// key (an upload of one file is answered with a map from the file's name to its operation).
    fn operation_named(
        &mut self,
        written: &CallOutcome,
        op: &str,
        wait: &WaitCall,
    ) -> Result<String, String> {
        let nothing = || {
            format!(
                "{op}: the response named no operation at `{}`, so there is nothing to wait for",
                wait.operation
            )
        };
        let Some(json) = &written.json else {
            return Err(nothing());
        };
        if !wait.operation.split('/').skip(1).any(|s| s == "$only") {
            return Reader::new(json, op.to_owned(), &mut self.warnings)
                .id(&wait.operation)
                .known()
                .ok_or_else(nothing);
        }
        match through_member(json, &wait.operation, "$only", None) {
            Through::Found(Value::String(text)) if !text.trim().is_empty() => Ok(text.clone()),
            Through::Found(Value::Number(number)) if number.is_u64() || number.is_i64() => {
                Ok(number.to_string())
            }
            Through::Members(count) if count > 1 => Err(format!(
                "{op}: the response named {count} operations at `{}` where one was expected, and rollout sent one file: it cannot tell which is the file's",
                wait.operation
            )),
            Through::NotAnObject => Err(format!(
                "{op}: `{}` in the response is not a map of operations, so there is nothing to wait for",
                wait.operation
            )),
            _ => Err(nothing()),
        }
    }

    /// The response to use once the operation is done, or `None` while it is not. With `done` it is
    /// the response itself, once it reads `true` at that pointer. With `finished-in` it is the
    /// operation's member of the map the wait names, which is there only once the operation has
    /// finished: the pointers of the target's `id`, `identity` and `failed` are read from it.
    fn finished(
        &mut self,
        outcome: &CallOutcome,
        context: &str,
        wait: &WaitCall,
        operation: Option<&str>,
    ) -> Option<CallOutcome> {
        let json = outcome.json.as_ref()?;
        match &wait.done {
            Done::Flag(pointer) => {
                let mut reader = Reader::new(json, context.to_owned(), &mut self.warnings);
                (reader.presence(pointer) == Presence::Present
                    && reader.boolean(pointer).known() == Some(true))
                .then(|| outcome.clone())
            }
            Done::Member(map) => {
                let operation = operation?;
                // A map that is there and is not an object is Roblox's answer changing shape: say
                // so, and go on waiting for what can be read.
                if let Some(found) = (!map.is_empty()).then(|| json.pointer(map)).flatten()
                    && !found.is_object()
                    && !found.is_null()
                {
                    self.warnings.push(Warning {
                        context: context.to_owned(),
                        pointer: map.clone(),
                        expected: "object".to_owned(),
                        found: describe_json(found),
                    });
                }
                let member = member_of(json, map, operation)?;
                let mut narrowed = outcome.clone();
                narrowed.json = Some(member.clone());
                Some(narrowed)
            }
        }
    }

    /// Ask the wait's operation until it is done: after 1 second, then 2, 4, 8, then every 15,
    /// sleeping through the client's clock, for at most five minutes of waiting in all. A progress
    /// call that fails in a way that could pass (429, 5xx, no answer) is asked again. `call` is the
    /// write that started the operation: it was sent, so a lock lost while waiting is said so of it.
    async fn poll(
        &mut self,
        call: &WriteCall,
        wait: &WaitCall,
        operation: &str,
    ) -> Result<CallOutcome, String> {
        let mut waited: u64 = 0;
        let mut step = 0;
        loop {
            let delay = WAIT_STEPS.get(step).copied().unwrap_or(WAIT_EVERY);
            if waited + delay > WAIT_LIMIT {
                // A removal that has not finished may yet have been made, and the label stays bound; a create
                // that has not finished may yet make an item that nothing is bound to.
                return Err(if call.target == "remove" {
                    format!(
                        "operation {operation} had not finished after {} minutes. The item may still be on Roblox: its label stays bound, and the next run asks again",
                        WAIT_LIMIT / 60
                    )
                } else {
                    format!(
                        "operation {operation} had not finished after {} minutes. The item may still appear on Roblox; if it does, `rollout state bind` can adopt it",
                        WAIT_LIMIT / 60
                    )
                });
            }
            if !self.keep_lock().await {
                return Err(self.lost_while_waiting(call, operation));
            }
            if self.out_of_time {
                return Err(OUT_OF_TIME.to_owned());
            }
            // A progress call is a request like the others: held to the lease.
            let held = match self.dispatch_by() {
                Dispatch::Go(held) => held,
                Dispatch::Lost => return Err(self.lost_message()),
                Dispatch::TooShort => return Err(OUT_OF_TIME.to_owned()),
            };
            self.client.sleep(Duration::from_secs(delay)).await;
            waited += delay;
            step += 1;
            let mut params = wait.params.clone();
            params.insert(wait.param.clone(), Value::String(operation.to_owned()));
            match self
                .client
                .call(&wait.op, &params, CallBody::None, &held)
                .await
            {
                Ok(outcome) => {
                    if let Some(done) = self.finished(&outcome, &wait.op, wait, Some(operation)) {
                        return Ok(done);
                    }
                }
                Err(error) if error.ran_out_of_time().is_some() => {
                    let reason = if self.too_late() {
                        self.lost_message()
                    } else {
                        OUT_OF_TIME.to_owned()
                    };
                    return Err(format!(
                        "waiting for operation {operation} failed: {error}. {reason}"
                    ));
                }
                Err(ClientError::Http { status, .. }) if status == 429 || status >= 500 => {}
                Err(ClientError::Transport { .. }) => {}
                Err(error) => {
                    return Err(format!("waiting for operation {operation} failed: {error}"));
                }
            }
        }
    }

    /// Build the body of a call, reading files from the project. Also returns the hash of each
    /// file read, with its property.
    ///
    /// A file is read once, and the bytes sent are the bytes hashed. They must be the bytes the
    /// plan saw: a file that has changed since is not sent, whoever changed it and however long
    /// the person reading the plan took.
    ///
    /// A file of a property that says which extensions it accepts (`content-types`) is sent with the type its
    /// extension has there, and one with another extension is not sent: the plan refuses it first, and this is the
    /// net under the plan. Any other file is sent with the type its extension usually has.
    fn prepare(&self, call: &WriteCall) -> Result<(CallBody, Vec<(String, String)>), String> {
        let dir = self.input.project_dir;
        let content_type = |property: &str, file_name: &str| -> Result<String, String> {
            match call.content_type_of(property, file_name) {
                Ok(Some(content_type)) => Ok(content_type),
                Ok(None) => Ok(content_type_for(file_name).to_owned()),
                Err(accepted) => Err(format!(
                    "not sent: {file_name} is not a file `{property}` accepts; Roblox accepts only {accepted}"
                )),
            }
        };
        match &call.body {
            WriteBody::None => Ok((CallBody::None, Vec::new())),
            WriteBody::Json(value) => Ok((CallBody::Json(value.clone()), Vec::new())),
            WriteBody::Multipart { fields, files } => {
                let mut parts = Vec::new();
                let mut hashes = Vec::new();
                for part in files {
                    let file_name = file_name_of(&part.path);
                    let content_type = content_type(&part.property, &file_name)?;
                    let data = read_file(dir, &part.path)?;
                    let hash = sha256_hex(&data);
                    self.matches_plan(&part.property, &part.path, &hash)?;
                    hashes.push((part.property.clone(), hash));
                    parts.push(FormFile {
                        field: part.field.clone(),
                        content_type,
                        file_name,
                        data,
                    });
                }
                Ok((
                    CallBody::Multipart {
                        fields: fields.clone(),
                        files: parts,
                    },
                    hashes,
                ))
            }
            WriteBody::Raw { property, path } => {
                let content_type = content_type(property, &file_name_of(path))?;
                let data = read_file(dir, path)?;
                let hash = sha256_hex(&data);
                self.matches_plan(property, path, &hash)?;
                Ok((
                    CallBody::Bytes { content_type, data },
                    vec![(property.clone(), hash)],
                ))
            }
        }
    }

    /// `Ok` when the plan saw this file with this hash.
    fn matches_plan(&self, property: &str, path: &str, hash: &str) -> Result<(), String> {
        match self.expected.iter().find(|u| u.property == property) {
            Some(planned) if planned.sha256 == hash => Ok(()),
            _ => Err(format!(
                "{path} changed after the plan was made; run rollout plan again"
            )),
        }
    }

    /// After a call to a target with an `identity`, bring the stored identity of each file written
    /// to that target up to date, also when the file was not part of the call: some identities
    /// move when anything about the item changes (an asset's revision). Only when the plan read
    /// the file's identity and found it equal to the stored one, and while the local file is
    /// still the one that was uploaded. Otherwise the binding is left alone, so the next plan
    /// still sees the file as it would have: the file could differ on Roblox, and a revision that
    /// followed some other change says nothing about it.
    fn refresh_identities(
        &mut self,
        definition: &Definition,
        call: &WriteCall,
        (uploaded, identity): (&[PendingFile], Option<String>),
        result: &mut ResourceResult,
        work: &mut Work,
    ) {
        if call.identity_pointer.is_none() {
            return;
        }
        let address = result.address.clone();
        for (name, property) in &definition.properties {
            if !matches!(property.kind, PropertyKind::File { .. })
                || !property.write.iter().any(|r| r.target == call.target)
                || uploaded.iter().any(|f| f.property == *name)
                || !work.current.contains(name)
            {
                continue;
            }
            let Some(binding) = self
                .state
                .resource(&address)
                .and_then(|r| r.files.get(name))
                .cloned()
            else {
                continue;
            };
            let Some((_, Value::String(path))) = work.desired.iter().find(|(n, _)| n == name)
            else {
                continue;
            };
            let unchanged = read_file(self.input.project_dir, path)
                .is_ok_and(|data| sha256_hex(&data) == binding.sha256);
            if !unchanged {
                continue;
            }
            let Some(identity) = &identity else {
                unconfirmed(
                    result,
                    name,
                    "the call gave no identity, so the file's recorded identity was not brought up to date"
                        .to_owned(),
                );
                continue;
            };
            if *identity != binding.remote_id {
                let fresh = FileBinding::new(&binding.sha256, identity, binding.lossy);
                if self.state.bind_file(&address, name, fresh) {
                    work.unsaved = true;
                }
            }
        }
    }

    /// Record the uploads whose identity the write call already gave. The rest wait for
    /// `confirm`.
    fn finish_files(
        &mut self,
        definition: &Definition,
        result: &mut ResourceResult,
        work: &mut Work,
    ) {
        let address = result.address.clone();
        let pending = std::mem::take(&mut work.pending);
        let mut waiting = Vec::new();
        for mut file in pending {
            // What Roblox had for the file before the upload is what the plan read live, not what
            // state remembers: state may be behind Roblox.
            file.live = self
                .expected
                .iter()
                .find(|u| u.property == file.property)
                .map_or(LiveFile::Unread, |u| u.live.clone());
            match file.identity {
                Some(_) => self.bind_file(&address, file, result, work),
                None if definition
                    .property(&file.property)
                    .is_some_and(|p| p.read_refs().next().is_some()) =>
                {
                    waiting.push(file);
                }
                None => unconfirmed(result, &file.property, NO_IDENTITY_REASON.to_owned()),
            }
        }
        work.pending = waiting;
    }

    fn bind_file(
        &mut self,
        address: &str,
        file: PendingFile,
        result: &mut ResourceResult,
        work: &mut Work,
    ) {
        let Some(identity) = file.identity else {
            unconfirmed(result, &file.property, NO_IDENTITY_REASON.to_owned());
            return;
        };
        // A singleton has no state entry until it has something to record. Give it one now.
        if self.state.resource(address).is_none()
            && let Some(id) = result.id.as_deref()
        {
            self.state.bind(address, id);
        }
        let binding = FileBinding::new(&file.hash, &identity, false);
        if self.state.bind_file(address, &file.property, binding) {
            work.unsaved = true;
        } else {
            unconfirmed(
                result,
                &file.property,
                "uploaded, but the resource has no ID, so the upload could not be recorded"
                    .to_owned(),
            );
        }
    }

    /// Read the resource back and compare it with what was written. Files that had no identity
    /// from their write call take it from this read.
    async fn confirm(
        &mut self,
        definition: &Definition,
        id: &str,
        ctx: &ContextRead,
        result: &mut ResourceResult,
        work: &mut Work,
    ) {
        let is_file = |name: &str| {
            definition
                .property(name)
                .is_some_and(|p| matches!(p.kind, PropertyKind::File { .. }))
        };
        // A sealed value has no read: there is nothing to confirm it with.
        let is_sealed = |name: &str| {
            definition
                .property(name)
                .is_some_and(|p| matches!(p.kind, PropertyKind::Sealed { .. }))
        };
        let mut names: Vec<&str> = result
            .written
            .iter()
            .map(String::as_str)
            .filter(|n| !is_file(n) && !is_sealed(n))
            .collect();
        names.extend(work.pending.iter().map(|f| f.property.as_str()));
        // An item named by the project that has a list is confirmed by the list, so a create
        // that wrote nothing that can be read back still has evidence. One list request is made for
        // each such item. A create that wrote properties is confirmed by reading them back, and
        // does not read the list again.
        let verify_listed = work.created && definition.id_is_label() && definition.list.is_some();
        if names.is_empty() {
            if verify_listed {
                let context = ReadContext {
                    experience_id: self.input.universe,
                    parent_id: parent_id(definition, self.input.universe),
                };
                let listed = list_items(self.client, definition, &context, ctx, &mut self.warnings)
                    .await
                    .map_err(|e| e.to_string());
                check_listed(result, &listed, id);
            }
            return;
        }
        let needed = sources_needed(definition, Some(&names));
        let context = ReadContext {
            experience_id: self.input.universe,
            parent_id: parent_id(definition, self.input.universe),
        };
        // A kind read from its list is listed again, to see what the write left behind: for a list made
        // for each value, the table the item is in.
        let own = ctx.for_item(definition, id);
        let item = if reads_item(definition, Some(&names)) {
            let read = list_read(self.client, definition, &context, &own, &mut self.warnings)
                .await
                .map_err(|e| e.to_string());
            // A removal made by setting values is confirmed when the list, as Roblox returned it,
            // shows the item gone: the list field was there, every row's ID could be read and none
            // is the item's, before any filter. Then there is nothing left to compare. A list that
            // could not be read, or was filtered or damaged, confirms nothing.
            if work.removal
                && let Ok(read) = &read
            {
                if read.shows_absent(id) {
                    return;
                }
                if !read.items.iter().any(|item| item.id == id) {
                    let named: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
                    for name in &named {
                        unconfirmed(result, name, REMOVAL_NOT_CONFIRMED.to_owned());
                    }
                    return;
                }
            }
            let listed = read.map(|read| read.items);
            ItemRead::from_list(&listed, id)
        } else {
            ItemRead::NotNeeded
        };
        // The read-back must see what the write left behind, so a source that was read for the
        // context is called again. The context values themselves are kept: they are read once.
        // No shared source is carried over either: the confirming read calls every one again.
        let fresh = ContextRead {
            values: ctx.values.clone(),
            versions: ctx.versions.clone(),
            ..ContextRead::default()
        };
        let mut sources = read_sources(
            self.client,
            definition,
            id,
            &context,
            &fresh,
            item.value(),
            &needed,
            &mut self.warnings,
        )
        .await;
        item.note_failure(&mut sources);

        let written = result.written.clone();
        for name in &written {
            let Some(property) = definition.property(name) else {
                continue;
            };
            if is_file(name) || is_sealed(name) {
                continue;
            }
            // A value for another property's call that Roblox does not read back (the variant a completion rolls
            // out) has nothing to be confirmed by: the call's own answer is its evidence.
            if property.input_for.is_some() && property.read.is_empty() {
                continue;
            }
            let Some((_, desired)) = work.values.iter().find(|(n, _)| n == name) else {
                continue;
            };
            let observed = observe_property(
                name,
                property,
                &sources,
                &result.address,
                &mut self.warnings,
            );
            match compare(property, desired, &observed) {
                Difference::Same => {}
                Difference::Changed { from, .. } => {
                    // The read does not show what was written, but shows it queued: Roblox applies
                    // this one later. That confirms the write, and the report says when.
                    if let Some(text) = scheduled_text(
                        property,
                        desired,
                        &sources,
                        &result.address,
                        &mut self.warnings,
                    ) {
                        result.notes.push(Note {
                            name: name.clone(),
                            text,
                        });
                        continue;
                    }
                    let reason = match (from, work.before_write(name)) {
                        // Roblox kept something other than what was written, and other than
                        // what it had: it stored the value in its own form.
                        (Some(stored), Some(before))
                            if !property.add_only
                                && !property.merge
                                && compare(
                                    property,
                                    before.as_ref().unwrap_or(&Value::Null),
                                    &observed,
                                ) != Difference::Same =>
                        {
                            format!(
                                "Roblox stored {}, not what was written; put that in rollout.yml to settle it",
                                show_value(&stored, false)
                            )
                        }
                        _ => UNCONFIRMED_REASON.to_owned(),
                    };
                    // A call whose answer listed failures: the read shows this one not written.
                    let reason = match &work.reported {
                        Some(said) => format!("not written; {said}"),
                        None => reason,
                    };
                    unconfirmed(result, name, reason);
                }
                Difference::Unknown => {
                    unconfirmed(result, name, unknown_reason(definition, name, &sources));
                }
            }
        }

        let waiting = std::mem::take(&mut work.pending);
        for mut file in waiting {
            let Some(property) = definition.property(&file.property) else {
                continue;
            };
            let observed = observe_property(
                &file.property,
                property,
                &sources,
                &result.address,
                &mut self.warnings,
            );
            match observed {
                Observed::Known(Value::String(identity)) if !identity.is_empty() => {
                    match &file.live {
                        // What the plan read before the upload is the only thing the read after
                        // it can be compared with. Without it, any identity could be the old
                        // file's.
                        LiveFile::Unread => unconfirmed(
                            result,
                            &file.property,
                            "uploaded, but the plan could not read the file's identity before the upload, so the identity read now cannot be told from the old file's; nothing was recorded"
                                .to_owned(),
                        ),
                        // The identity Roblox still reports is the one from before the upload:
                        // there is no evidence the new file reached it.
                        LiveFile::Identity(before) if *before == identity => unconfirmed(
                            result,
                            &file.property,
                            format!(
                                "uploaded, but Roblox still reports the previous file (identity {identity}), so the upload was not recorded"
                            ),
                        ),
                        LiveFile::Identity(_) | LiveFile::Absent => {
                            file.identity = Some(identity);
                            let address = result.address.clone();
                            self.bind_file(&address, file, result, work);
                        }
                    }
                }
                _ => unconfirmed(result, &file.property, NO_IDENTITY_REASON.to_owned()),
            }
        }
    }
}

/// Whether the calls for this resource use the kind's context values.
fn needs_context(definition: &Definition, rp: &ResourcePlan) -> bool {
    let mut names: Vec<&str> = rp.changes.iter().map(|c| c.name.as_str()).collect();
    if let (Action::Remove | Action::Replace, RemoveDef::Set(values)) =
        (rp.action, &definition.remove)
    {
        names.extend(values.iter().map(|(n, _)| n.as_str()));
    }
    writing_uses_context(
        definition,
        &names,
        matches!(rp.action, Action::Create | Action::Replace),
        matches!(rp.action, Action::Remove | Action::Replace),
    ) || reading_uses_context(definition, Some(&names))
        || (reads_item(definition, Some(&names)) && listing_uses_context(definition))
        // A create of an item named by the project is confirmed by its kind's list.
        || (matches!(rp.action, Action::Create | Action::Replace)
            && definition.id_is_label()
            && definition.list.is_some()
            && listing_uses_context(definition))
        // A call on an existing item that names a property of it reads the item from the list.
        || (listing_uses_context(definition)
            && match rp.action {
                Action::Update => {
                    !rp.changes.is_empty()
                        && definition
                            .update
                            .iter()
                            .any(|(name, _)| !item_property_params(definition, name).is_empty())
                }
                Action::Remove | Action::Replace => {
                    !item_property_params(definition, "remove").is_empty()
                }
                Action::None | Action::Create => false,
            })
}

/// A value as text for a message: a string by itself, anything else as JSON.
fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The values a kind's list is made for, when it is made for each value, as the plan made it: the
/// value each of the kind's resources has for the scope's property, and the scope of each ID they
/// carry (a resource that is removed carries the ID of the item it removes, and one that is replaced
/// that of the old item). `None` for a list that is made once.
fn plan_scope(definition: &Definition, planned: &Plan) -> Option<Vec<String>> {
    let list = definition.list.as_ref()?;
    let scope = list.scope.as_ref()?;
    let mine = || {
        planned
            .resources
            .iter()
            .filter(|rp| rp.kind == definition.kind)
    };
    let values = mine().filter_map(|rp| {
        rp.desired
            .iter()
            .find(|(name, _)| *name == scope.property)
            .map(|(_, value)| value)
    });
    let ids = mine().filter_map(|rp| rp.id.as_deref());
    Some(scope_values(list, values, ids))
}

fn parent_id<'u>(definition: &Definition, universe: &'u str) -> Option<&'u str> {
    match definition.parent.as_deref() {
        Some("experience") => Some(universe),
        _ => None,
    }
}

fn unknown_reason(definition: &Definition, name: &str, sources: &Sources) -> String {
    definition
        .property(name)
        .map(|p| unread_reason(p, sources))
        .unwrap_or_else(|| "the live value could not be read".to_owned())
}

/// What a create that failed tells a person who finds the item there: how to adopt it. `known` is the ID the
/// item would have, `how` says where that ID came from, and `replaces` is the item a replacement would remove.
fn adoption_hint(address: &str, replaces: Option<&str>, known: Option<&str>, how: &str) -> String {
    let Some(id) = known else {
        return String::new();
    };
    match replaces {
        None => format!(
            " {how} {id}; if the item is there, adopt it with rollout state bind {address} {id}."
        ),
        Some(old) => format!(
            " {how} {id}; if the item is there, adopt it with rollout state bind {address} {id} --force: {address} is bound to {old}, the item it would replace, and {old} then stays on Roblox, unmanaged. If it is not, rollout state bind {address} {old} keeps the old item and clears the entry."
        ),
    }
}

/// Whether an answer that lists failures is judged by the read that confirms the call ("A failure inside a
/// success" in `docs/13`): the target says `judged-by-read`, the call carries a property, and each one has a
/// read.
fn reads_back(definition: &Definition, call: &WriteCall) -> bool {
    call.judged_by_read
        && !call.properties.is_empty()
        && call.properties.iter().all(|name| {
            definition.property(name).is_some_and(|p| {
                !p.read.is_empty()
                    && !matches!(
                        p.kind,
                        PropertyKind::File { .. } | PropertyKind::Sealed { .. }
                    )
            })
        })
}

fn note_written(result: &mut ResourceResult, call: &WriteCall) {
    for property in &call.properties {
        if !result.written.contains(property) {
            result.written.push(property.clone());
        }
    }
}

/// The properties a `whole` update carries for the changes of `rp` that the project does not set and the plan did not
/// find a value for (it read them as not there): the call takes them from the read made just before it, in case
/// Roblox has them by now. A file and a sealed value are never taken from Roblox.
fn whole_carried(definition: &Definition, rp: &ResourcePlan) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for change in &rp.changes {
        for name in crate::companions::whole_companions(definition, &change.name) {
            let fixed = definition.property(&name).is_none_or(|property| {
                matches!(
                    property.kind,
                    PropertyKind::File { .. } | PropertyKind::Sealed { .. }
                )
            });
            if fixed
                || names.contains(&name)
                || rp.live.iter().any(|(n, _)| *n == name)
                || rp.desired.iter().any(|(n, _)| *n == name)
            {
                continue;
            }
            names.push(name);
        }
    }
    names
}

/// How many members the plan read in the property `name`: what a change to it started from, else the live value the plan
/// kept for a call to carry.
fn planned_members(rp: &ResourcePlan, name: &str) -> usize {
    let count = |value: &Value| match value {
        Value::Object(map) => map.len(),
        Value::Array(list) => list.len(),
        _ => 0,
    };
    rp.changes
        .iter()
        .find(|change| change.name == name)
        .and_then(|change| change.from.as_ref())
        .or_else(|| rp.live.iter().find(|(n, _)| n == name).map(|(_, v)| v))
        .map_or(0, count)
}

/// The hold for a create whose read just before it shows the item: the plan read 404, so Roblox has it since, or the
/// plan's answer was wrong ("An item that is never gone" in `docs/13`).
fn roblox_has_now(address: &str) -> String {
    format!(
        "held: Roblox has {address} now, though the plan read 404 for it; nothing was sent for it, as a create would publish the project's values over what is there; run rollout plan again."
    )
}

/// The hold for a read just before a call that answered empty where the plan read members.
fn emptied_message(property: &str, whose: &str, address: &str, planned: usize) -> String {
    format!(
        "held: {property} read empty just before the call to {address} ({whose}) where the plan read {planned} member{}; nothing was sent for it; if it was emptied on Roblox, run again and the next plan, which reads it empty too, lets it go.",
        if planned == 1 { "" } else { "s" }
    )
}

/// The live values a call may carry along, by property name.
type Live = Vec<(String, Value)>;

/// A skip that is a hold: apply found, itself and just before the call, something that keeps a change the plan offered
/// from being written, and a later run is expected to settle it. It is a skip, and it is recorded in `work.holds`, which
/// is what counts it ([`record_held`]).
fn hold(result: &mut ResourceResult, work: &mut Work, name: &str, reason: String) {
    work.holds.push((name.to_owned(), reason.clone()));
    skip(result, work, name, reason);
}

/// Mark as held, in the result, each change the plan offered (`rp.changes`) that a hold made after `from` kept from being
/// written, unless the plan showed that very hold (`rp.skipped`, and the notes that say a write is held): such a change was
/// approved as held. Each change is counted once.
fn record_held(rp: &ResourcePlan, work: &Work, from: usize, result: &mut ResourceResult) {
    for (name, reason) in &work.holds[from..] {
        let shown = rp.skipped.iter().any(|s| s.reason == *reason)
            || rp
                .notes
                .iter()
                .any(|n| n.name == crate::plan::HELD_WRITE_NOTE && n.text == *reason);
        if shown
            || !rp.changes.iter().any(|change| change.name == *name)
            || result.held.iter().any(|held| held.name == *name)
        {
            continue;
        }
        result.held.push(Skipped {
            name: name.clone(),
            reason: reason.clone(),
        });
    }
}

/// The removal the plan offered (the discard of a draft, or the forget of a finished experiment), kept from being made by
/// a hold found at apply: it is skipped, and it is counted as held, so that the run fails, unless the plan showed that very
/// hold (such a removal was approved as held).
fn hold_removal(rp: &ResourcePlan, result: &mut ResourceResult, work: &mut Work, reason: String) {
    let shown = rp.skipped.iter().any(|s| s.reason == reason)
        || rp
            .notes
            .iter()
            .any(|n| n.name == crate::plan::HELD_WRITE_NOTE && n.text == reason);
    if !shown && !result.held.iter().any(|held| held.name == RESOURCE_REMOVE) {
        result.held.push(Skipped {
            name: RESOURCE_REMOVE.to_owned(),
            reason: reason.clone(),
        });
    }
    hold(result, work, RESOURCE_REMOVE, reason);
}

/// The entries of the map `property`, named as `property.key`, for a message that says which keys of the body differ from the
/// last read.
fn entries_keys(property: &str, keys: &[String]) -> Vec<String> {
    keys.iter().map(|key| format!("{property}.{key}")).collect()
}

/// The properties of the item that are read from the same source as `property`, and read differently in the two reads: the
/// read a call was shaped from and a later one. A property that one read gives and the other does not counts as different,
/// and so does a version that moved. The properties in `except` are not compared.
fn changed_between(
    definition: &Definition,
    property: &str,
    (before, after): (&Sources, &Sources),
    (address, except): (&str, &[String]),
) -> Vec<String> {
    let Some(source) = definition
        .property(property)
        .and_then(|def| def.read.first())
        .map(|read| read.source.as_str())
    else {
        return Vec::new();
    };
    definition
        .properties
        .iter()
        .filter(|(name, def)| {
            !except.contains(name) && def.read.first().is_some_and(|read| read.source == source)
        })
        .filter(|(name, def)| {
            let seen = |sources: &Sources| {
                observe_property(name, def, sources, address, &mut Warnings::new())
            };
            seen(before) != seen(after)
        })
        .map(|(name, _)| name.clone())
        .collect()
}

fn skip(result: &mut ResourceResult, work: &mut Work, name: &str, reason: String) {
    work.blocked = true;
    result.skipped.push(Skipped {
        name: name.to_owned(),
        reason,
    });
}

/// Remember that these properties were not written, each once, in the order it was found out.
fn note_unmade(unmade: &mut Vec<String>, names: &[String]) {
    for name in names {
        if !unmade.contains(name) {
            unmade.push(name.clone());
        }
    }
}

/// What a held call says of a change that Roblox has queued and not applied: `the change to <p> is
/// queued until <time>`, or `is queued for later` when Roblox gave no time.
fn queued_clause(name: &str, at: Option<&str>) -> String {
    match at {
        Some(at) => format!("the change to {name} is queued until {at}"),
        None => format!("the change to {name} is queued for later"),
    }
}

/// Why a call that goes after every other call of its resource was held: which changes were not
/// made, which properties that commit money could not be judged, and what the definition says
/// that going before them would do (`after-all`). Each of the first two is named only when there is
/// one: `the change to a was not made, b could not be judged, and <why>`.
pub(crate) fn waiting_reason(unmade: &[String], unjudged: &[String], why: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !unmade.is_empty() {
        let (noun, verb) = if unmade.len() == 1 {
            ("change", "was")
        } else {
            ("changes", "were")
        };
        parts.push(format!(
            "the {noun} to {} {verb} not made",
            name_list(unmade)
        ));
    }
    if !unjudged.is_empty() {
        parts.push(format!("{} could not be judged", name_list(unjudged)));
    }
    parts.push(format!("and {why}"));
    parts.join(", ")
}

/// The calls of one update, as far as holding one back needs them: which targets are called, in the
/// order they are made, and which properties each carries.
struct Calls<'a> {
    definition: &'a Definition,
    targets: &'a [String],
    carries: &'a [(String, Vec<String>)],
}

impl Calls<'_> {
    /// What going before the other calls would do, when the call to `target` goes after all of
    /// them (`after-all`); `None` for a call that goes where its target is written.
    fn waits(&self, target: &str) -> Option<&str> {
        self.definition
            .update
            .iter()
            .find(|(name, _)| name == target)
            .and_then(|(_, found)| {
                found
                    .after_all
                    .as_deref()
                    .or(found.after_changes.as_deref())
            })
    }

    /// Whether the call to `target` is a move that waits for the item's other changes (`after-changes`): one that is
    /// held fails the item.
    fn strict(&self, target: &str) -> bool {
        self.definition
            .update
            .iter()
            .any(|(name, found)| name == target && found.after_changes.is_some())
    }

    /// The call to `target`, a move that waits for the item's other changes, was held for want of them: the item
    /// fails, and says which move was not sent and why.
    fn fail_the_move(
        &self,
        target: &str,
        unmade: &[String],
        unjudged: &[String],
        result: &mut ResourceResult,
        work: &mut Work,
    ) {
        let Some(why) = self.waits(target) else {
            return;
        };
        let carried = self.carried_by(target);
        let message = format!(
            "{} was not sent: {}",
            name_list(carried),
            waiting_reason(unmade, unjudged, why)
        );
        fail_also(result, work, message);
    }

    /// The properties the call to `target` carries.
    fn carried_by(&self, target: &str) -> &[String] {
        self.carries
            .iter()
            .find(|(name, _)| name == target)
            .map_or(&[], |(_, properties)| properties.as_slice())
    }

    /// Hold each of these calls that goes after every other, with the reason that `unmade` were
    /// not made and that `unjudged` could not be judged. Each property it carries is skipped, as a
    /// call that is not made always is.
    fn hold(
        &self,
        which: &[String],
        unmade: &[String],
        unjudged: &[String],
        result: &mut ResourceResult,
        work: &mut Work,
    ) {
        for target in which {
            let Some(why) = self.waits(target) else {
                continue;
            };
            let reason = waiting_reason(unmade, unjudged, why);
            for property in self.carried_by(target) {
                skip(result, work, property, reason.clone());
            }
        }
    }

    /// Hold each of these calls that goes after every other, with the reason that the changes the
    /// run made are not in effect (`clauses`, one for each), and what the definition says that going
    /// before they are would do. Each property it carries is skipped, as a call that is not made
    /// always is. A run made after they take effect makes the call: the plan finds the rest of the
    /// change to make, and nothing before it is left unmade.
    fn hold_until_in_effect(
        &self,
        which: &[String],
        clauses: &[String],
        result: &mut ResourceResult,
        work: &mut Work,
    ) {
        for target in which {
            let Some(why) = self.waits(target) else {
                continue;
            };
            let reason = format!(
                "{}, and {why}; a later run makes this call",
                clauses.join(", ")
            );
            for property in self.carried_by(target) {
                skip(result, work, property, reason.clone());
            }
        }
    }

    /// The call at `at` ended the calls of the resource (it failed, or could not be built): it
    /// was not made, and no call after it is, so each that goes after every other is held, and says
    /// so.
    fn stopped_at(
        &self,
        at: usize,
        unmade: &mut Vec<String>,
        unjudged: &[String],
        result: &mut ResourceResult,
        work: &mut Work,
    ) {
        if let Some(target) = self.targets.get(at) {
            note_unmade(unmade, self.carried_by(target));
        }
        if let Some(later) = self.targets.get(at + 1..) {
            self.hold(later, unmade, unjudged, result, work);
        }
    }
}

/// What a removal says when Roblox answers 404 and the definition says a 404 does not mean the item
/// is gone: what Roblox said, what the definition says the 404 means, and what is left to do. The
/// sentence is the definition's (`not-found-is-not-gone`), the rest is the same for every kind.
/// `still_bound`: state still binds the resource's address to the item, so there is a way to forget it.
fn not_gone_message(error: &str, sentence: &str, address: &str, still_bound: bool) -> String {
    let said = format!(
        "{}. {}.",
        error.trim_end_matches('.'),
        sentence.trim_end_matches('.')
    );
    if still_bound {
        format!(
            "{said} {address} is still bound in state, so the next run asks again; if the item is really not there, rollout state unbind {address} forgets it without touching Roblox"
        )
    } else {
        said
    }
}

/// Say, in `unconfirmed`, that the kind's list does not show a newly created item.
fn check_listed(result: &mut ResourceResult, listed: &Result<Vec<LiveItem>, String>, id: &str) {
    let reason = match listed {
        Ok(items) if items.iter().any(|i| i.id == id) => return,
        Ok(_) => "Roblox's list does not have it yet".to_owned(),
        Err(reason) => format!("could not read Roblox's list to confirm it: {reason}"),
    };
    unconfirmed(result, "(list)", reason);
}

fn unconfirmed(result: &mut ResourceResult, name: &str, reason: String) {
    result.unconfirmed.push(Skipped {
        name: name.to_owned(),
        reason,
    });
}

/// What apply says of an update that sends nothing because Roblox's published value already is what the project asks.
const ALREADY_AS_ASKED: &str = "already as the project asks: Roblox's published config holds the project's values, as read just before the update (something else published them, as a completion that rolled out the winner does), so nothing is sent";

/// Take the field at `pointer` out of a JSON body (a missing one is left as it is).
fn remove_at(body: &mut Value, pointer: &str) {
    let Some((parent, key)) = pointer.rsplit_once('/') else {
        return;
    };
    let key = key.replace("~1", "/").replace("~0", "~");
    if let Some(Value::Object(map)) = body.pointer_mut(parent) {
        map.remove(&key);
    }
}

fn fail(result: &mut ResourceResult, work: &mut Work, message: String) {
    work.failed = true;
    result.error = Some(message);
}

/// Fail the resource for one more reason, keeping the error it has already: that first, then this
/// reason after a semicolon. A resource with no error yet is simply failed.
fn fail_also(result: &mut ResourceResult, work: &mut Work, message: String) {
    work.failed = true;
    result.error = Some(match result.error.take() {
        Some(earlier) => format!("{}; {message}", earlier.trim_end_matches('.')),
        None => message,
    });
}

/// Fail the resource for one more reason, keeping the error it has already: the earlier error
/// first, then when and what else met it. A resource with no error yet is simply failed.
fn add_error(result: &mut ResourceResult, work: &mut Work, message: String) {
    work.failed = true;
    result.error = Some(match result.error.take() {
        Some(earlier) => format!(
            "{}. When its state was saved, {message}",
            earlier.trim_end_matches('.')
        ),
        None => message,
    });
}

fn read_file(dir: &Path, path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(dir.join(path)).map_err(|e| format!("{path}: could not read the file: {e}"))
}

fn file_name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path)
        .to_owned()
}

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

mod chunked;

#[cfg(test)]
mod tests;

/// How a value is shown, in a plan and in what apply reports. Strings are bare when they are
/// plain words or, for a file property (`is_file`), any path; everything else is compact JSON.
/// Lists show their items the same way, separated by `, `.
pub fn show_value(value: &Value, is_file: bool) -> String {
    match value {
        Value::String(text) if is_file && is_path(text) => text.clone(),
        Value::String(text) if is_plain_word(text) => text.clone(),
        Value::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(|item| show_value(item, false))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn is_path(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
}

/// A string that cannot be mistaken for a number, boolean or null, and has nothing in it that
/// needs quoting.
fn is_plain_word(text: &str) -> bool {
    is_path(text) && serde_json::from_str::<Value>(text).is_err()
}

/// What a test sets to hand the guard a wrong body: it is run on every call just before the guard, so a test shows that the
/// guard stops a call that the code before it shaped wrongly, without the code being broken.
#[cfg(test)]
pub(crate) mod seam {
    use std::cell::RefCell;

    use rollout_resources::WriteCall;

    type Tamper = Box<dyn Fn(&mut WriteCall)>;

    thread_local! {
        pub(crate) static TAMPER: RefCell<Option<Tamper>> = const { RefCell::new(None) };
    }

    pub(crate) fn tamper(call: &mut WriteCall) {
        TAMPER.with(|slot| {
            if let Some(change) = slot.borrow().as_ref() {
                change(call);
            }
        });
    }
}
