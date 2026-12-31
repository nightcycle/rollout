//! `rollout apply`: show one plan, confirm it, then execute that same plan.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Args;
use rbx_web::client::Credentials;
use rbx_web::http::{Clock, Transport};
use rollout_engine::{
    ApplyInput, ApplyOptions, ApplyReport, EngineError, OrderOutcome, Outcome, PlanInput, Sealing,
};
use serde_json::{Value, json};

use crate::context::{Loaded, load_context, no_environment_message};
use crate::import::rfc3339_utc;
use crate::plan::{
    add_cautions, add_doubts, add_project_notes, add_sent_with_doubts, add_spending,
    engine_message, error_code, notes_of, plan_json, print_text_noting, undocumented_properties,
};
use rbx_web_cli::api::print_warnings;

#[derive(Debug, Args)]
pub struct ApplyArgs {
    /// The project directory, which holds rollout.yml.
    #[arg(long, value_name = "DIR", default_value = ".")]
    project: PathBuf,
    /// The environment to apply. Defaults to the one matching the git branch.
    #[arg(long, value_name = "NAME")]
    env: Option<String>,
    /// Assert the selected environment's universe ID, as with import.
    #[arg(long, value_name = "ID")]
    universe: Option<String>,
    /// Apply without asking for confirmation.
    #[arg(long)]
    yes: bool,
    /// Include changed place files.
    #[arg(long)]
    publish: bool,
    /// Permit creates marked as potentially costing Robux.
    #[arg(long)]
    allow_purchases: bool,
    /// Permit creates and changes that commit money, such as an ad campaign's budget, or resuming
    /// a campaign. Separate from --allow-purchases, which is for Robux.
    #[arg(long)]
    allow_spending: bool,
    /// Print one JSON object on stdout. Requires --yes.
    #[arg(long)]
    json: bool,
    /// Send a sealed value again, as <section>.<label>.<property>, such as secrets.DISCORD.value.
    /// May be repeated.
    #[arg(long, value_name = "ADDRESS.PROPERTY")]
    rewrite: Vec<String>,
}

/// What `rollout apply` says, after `error: `, of a lock another run holds when it looks at the lock
/// before reading Roblox. `rollout import` says the same.
pub(crate) fn another_apply_is_running(
    env: &str,
    holder: &str,
    expires_at: u64,
    now: u64,
) -> String {
    format!(
        "another apply is running on {env} (owner {holder}, {}). Wait for it to finish and run again.",
        crate::state::lock_ends(expires_at, now, "until")
    )
}

pub(crate) fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run<T: Transport, C: Clock>(
    args: ApplyArgs,
    env: &dyn Fn(&str) -> Option<String>,
    credentials: Credentials,
    transport: T,
    clock: C,
    reader: &mut dyn BufRead,
    input_is_terminal: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
    now: &dyn Fn() -> u64,
) -> i32 {
    if args.json && !args.yes {
        let _ = writeln!(err, "error: --json needs --yes");
        return crate::EXIT_USAGE;
    }
    if crate::bad_universe(args.universe.as_deref(), err) {
        return crate::EXIT_USAGE;
    }
    if crate::plan::bad_rewrite(&args.rewrite, err) {
        return crate::EXIT_USAGE;
    }
    let mut context = match Box::pin(load_context(
        &args.project,
        args.env.as_deref(),
        env,
        credentials,
        transport,
        clock,
        err,
    ))
    .await
    {
        Ok(Loaded::Ready(context)) => context,
        Ok(Loaded::NoEnvironment {
            branch,
            environments,
        }) => {
            let human: &mut dyn Write = if args.json { err } else { out };
            let _ = writeln!(human, "{}", no_environment_message(&branch, &environments));
            if args.json {
                print_json(Value::Null, None, false, out);
            }
            return 0;
        }
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            return 1;
        }
    };

    if let Some(universe) = &args.universe
        && *universe != context.environment.universe
    {
        let _ = writeln!(
            err,
            "error: --universe {universe} does not match universe {} of environment `{}` in rollout.yml",
            context.environment.universe, context.environment.name
        );
        return 1;
    }

    // The state was read above. The engine reads the lock now, before anything is read from
    // Roblox: a lock another run holds means that run may be writing, and a plan made now could be
    // out of date before it is read. It records what it saw in the plan, and apply checks it.
    let sealing = Sealing {
        env,
        rewrite: &args.rewrite,
    };
    let planned = match Box::pin(rollout_engine::plan_for_apply(
        &context.client,
        &PlanInput {
            definitions: &context.definitions,
            sections: &context.sections,
            state: &context.state,
            universe: &context.environment.universe,
            project_dir: &context.dir,
            other_tables: &context.other_tables,
            unknown_tables: &context.unknown_tables,
        },
        &context.store,
        &sealing,
    ))
    .await
    {
        Ok(planned) => planned,
        Err(EngineError::Locked { holder, expires_at }) => {
            let _ = writeln!(
                err,
                "error: {}",
                another_apply_is_running(&context.environment.name, &holder, expires_at, now())
            );
            return 1;
        }
        Err(EngineError::LockDamaged) => {
            let _ = writeln!(
                err,
                "error: {}",
                crate::state::lock_damaged_message(&context.environment.name)
            );
            return 1;
        }
        Err(error) => {
            let _ = writeln!(
                err,
                "error: {}",
                engine_message(&error, &context.origins, &context.environment, &context.dir)
            );
            return error_code(&error);
        }
    };
    let environment = &context.environment.name;
    let undocumented = undocumented_properties(&context.definitions, context.client.spec());
    let mut plan_value = plan_json(&planned, environment, &undocumented);
    add_doubts(&mut plan_value, &planned, &context.definitions);
    add_cautions(&mut plan_value, &planned, &context.definitions);
    add_sent_with_doubts(&mut plan_value, &planned, &context.definitions);
    add_spending(&mut plan_value, &planned, &context.definitions);
    let notes = notes_of(&context.notes, &planned);
    add_project_notes(&mut plan_value, &notes);
    print_text_noting(
        &planned,
        environment,
        &context.definitions,
        &undocumented,
        &notes,
        if args.json { err } else { out },
    );
    print_warnings(&planned.warnings, err);
    // A create that an earlier run started and never recorded is held back by the plan: there is
    // nothing to apply for it, and it is not settled. A job that ends green over it is a job
    // nobody looks at, so a run that finds any ends in failure, whatever else it does.
    let waiting = planned.pending_creates().len();
    // A change that commits money and could not be judged was not sent, and is not passed over
    // either: a plan with nothing to apply still ends in failure for it.
    let unjudged = planned.unjudged_resources();
    // A plan with no change can still have state to write: a file record that `rollout state bind` made has no identity,
    // and the first run that reads the item records it. Nothing on Roblox is changed, so nothing is asked.
    let only_identities = !planned.has_changes() && planned.records_identities();
    if !planned.has_changes() && !only_identities {
        // With nothing to apply the run exits 1 for a create that waits and for a change that
        // commits money that could not be judged, and for nothing else.
        let fails = waiting > 0 || unjudged > 0;
        if args.json {
            // Nothing is applied, so there is no report to speak of; when the run exits 1, `apply`
            // is a report that says so (nothing in it, `succeeded` false) instead of `null`,
            // whatever the reason, so that the field agrees with the exit code. With nothing to
            // fail for the run exits 0 and `apply` is `null`.
            let nothing = fails.then(|| ApplyReport {
                resources: Vec::new(),
                orders: Vec::new(),
                warnings: rbx_web::lenient::Warnings::new(),
                state_saves: 0,
            });
            print_json(plan_value, nothing.as_ref(), fails, out);
        }
        say_creates_wait(waiting, if args.json { err } else { out });
        say_unjudged(unjudged, if args.json { err } else { out });
        return i32::from(fails);
    }

    if only_identities {
        let _ = writeln!(
            out,
            "Nothing on Roblox changes. Recording in state the identity Roblox shows for each file that was recorded without one."
        );
    }
    if !args.yes && !input_is_terminal && !only_identities {
        let _ = writeln!(
            out,
            "Not applying: there is no terminal to ask. Run again with --yes to apply this plan without asking."
        );
        return 1;
    }
    if !args.yes && !only_identities {
        if write!(
            out,
            "Apply these changes to {environment} (universe {})? Type \"yes\" to continue: ",
            context.environment.universe
        )
        .and_then(|()| out.flush())
        .is_err()
        {
            let _ = writeln!(err, "error: could not print the confirmation prompt");
            return 1;
        }
        let mut answer = String::new();
        if let Err(error) = reader.read_line(&mut answer) {
            let _ = writeln!(err, "error: could not read confirmation: {error}");
            return 1;
        }
        if answer.trim() != "yes" {
            let _ = writeln!(out, "Cancelled. Nothing was changed.");
            return 1;
        }
    }

    // Wall time starts after confirmation, so waiting at the prompt does not age the lock.
    let now = now();
    let written_by = format!("rollout {}", env!("CARGO_PKG_VERSION"));
    let written_at = rfc3339_utc(now);
    let lock_owner = rollout_state::new_lock_owner(now);
    let input = ApplyInput {
        definitions: &context.definitions,
        sections: &context.sections,
        universe: &context.environment.universe,
        project_dir: &context.dir,
        other_tables: &context.other_tables,
        unknown_tables: &context.unknown_tables,
        options: ApplyOptions {
            allow_purchases: args.allow_purchases,
            allow_spending: args.allow_spending,
            publish: args.publish,
            written_by: &written_by,
            written_at: &written_at,
            lock_owner: &lock_owner,
            now,
            lock_seconds: 600,
        },
    };
    let result = Box::pin(rollout_engine::apply_plan_with(
        &context.client,
        &input,
        &planned,
        &mut context.state,
        &mut context.state_version,
        &context.store,
        &sealing,
    ))
    .await;
    // What the store found out about its own saves that the person should hear, as import and the
    // `state` commands say it: a save that was sent more than once and looked as if it had failed
    // was found to have been made. It is said before the report, on standard error, whatever the
    // run came to.
    for note in context.store.take_notes() {
        let _ = writeln!(err, "note: {note}");
    }
    match result {
        Ok(report) => {
            if args.json {
                print_report(&report, err);
                print_warnings(&report.warnings, err);
                print_summary(&report, err);
                say_creates_wait(waiting, err);
                print_json(plan_value, Some(&report), waiting > 0, out);
            } else {
                print_report(&report, out);
                print_warnings(&report.warnings, err);
                print_summary(&report, out);
                say_creates_wait(waiting, out);
            }
            i32::from(!report.succeeded() || waiting > 0)
        }
        Err(error) => {
            match &error {
                EngineError::Locked { holder, expires_at } => {
                    let _ = writeln!(
                        err,
                        "error: {}",
                        crate::state::lock_held_message(environment, holder, *expires_at, now)
                    );
                }
                EngineError::State { message } => {
                    let _ = writeln!(err, "error: {message}");
                }
                other => {
                    let _ = writeln!(
                        err,
                        "error: {}",
                        engine_message(other, &context.origins, &context.environment, &context.dir)
                    );
                }
            }
            // Only a run that sent a request that is not a GET can have changed anything: a stale
            // plan or a lock someone else holds is refused before anything is sent, and the line
            // would be untrue.
            if context.client.writes_dispatched() > 0 {
                let _ = writeln!(
                    err,
                    "Some changes may have been made before this error. Run rollout plan to see where things stand."
                );
            }
            if args.json {
                print_json(plan_value, None, waiting > 0, out);
            }
            1
        }
    }
}

/// The last line of an apply that found `count` creates an earlier run started and never recorded
/// (`Plan::pending_creates`): the plan above lists each with what to do about it. Nothing is said
/// for none.
fn say_creates_wait(count: usize, out: &mut dyn Write) {
    if count > 0 {
        let _ = writeln!(
            out,
            "{count} create(s) started by an earlier run need settling: see above."
        );
    }
}

/// The last line of an apply that found `count` resources with a change that commits money whose
/// live value could not be read (`Plan::unjudged_resources`): the plan above names each. Nothing is
/// said for none.
fn say_unjudged(count: usize, out: &mut dyn Write) {
    if count > 0 {
        let _ = writeln!(
            out,
            "{count} resource(s) with a change that commits money could not be judged: see above. Nothing was sent for them, and the run fails."
        );
    }
}

/// The one JSON object `--json` prints. `fails` is whether the run exits 1 for something the report
/// does not say: creates an earlier run started and never recorded that the plan found
/// (`Plan::pending_creates`), which fail the run even when every change it made went through, and, for
/// a run that applied nothing, a change that commits money that could not be judged. So
/// `apply.succeeded` is true only when the run exits 0, which is when the report has no failed
/// resource or order write and nothing waits to be settled. A run that applied nothing and exits 0
/// has no report: `apply` is `null`, and so it is when the run stopped on an error before it had one
/// (the exit code is 1, and the error is on standard error). A run that applied nothing and exits 1 is
/// given an empty report, so that `apply.succeeded` is there, false, as the exit code is 1.
fn print_json(plan: Value, report: Option<&ApplyReport>, fails: bool, out: &mut dyn Write) {
    let mut apply = report.map(ApplyReport::to_json);
    if fails && let Some(object) = apply.as_mut().and_then(Value::as_object_mut) {
        object.insert("succeeded".to_owned(), json!(false));
    }
    let value = json!({"plan": plan, "apply": apply});
    let _ = writeln!(out, "{value}");
}

pub(crate) fn print_report(report: &ApplyReport, out: &mut dyn Write) {
    for resource in &report.resources {
        let outcome = match resource.outcome {
            Outcome::Unchanged => continue,
            Outcome::Created => "created",
            Outcome::Replaced => "replaced",
            Outcome::Updated => "updated",
            Outcome::Removed => "removed",
            Outcome::Forgotten => "forgotten",
            Outcome::Skipped => "skipped",
            Outcome::Failed => "failed",
        };
        let id = match (resource.outcome, &resource.id) {
            (Outcome::Created | Outcome::Replaced, Some(id)) => format!(" (id {id})"),
            _ => String::new(),
        };
        let _ = writeln!(out, "{}: {outcome}{id}", resource.address);
        if !resource.written.is_empty() {
            let _ = writeln!(out, "    wrote: {}", resource.written.join(", "));
        }
        for property in &resource.unconfirmed {
            let _ = writeln!(
                out,
                "    unconfirmed: {} - {}",
                property.name, property.reason
            );
        }
        for property in &resource.skipped {
            let _ = writeln!(out, "    skipped: {} - {}", property.name, property.reason);
        }
        for note in &resource.notes {
            let _ = writeln!(out, "    note: {} - {}", note.name, note.text);
        }
        if let Some(error) = &resource.error {
            let _ = writeln!(out, "    error: {error}");
        }
    }
    for order in &report.orders {
        let section = &order.section;
        match &order.outcome {
            OrderOutcome::Written => {
                let _ = writeln!(out, "{section}: order written");
            }
            OrderOutcome::Unconfirmed(reason) => {
                let _ = writeln!(out, "{section}: order unconfirmed - {reason}");
            }
            OrderOutcome::Failed(reason) => {
                let _ = writeln!(out, "{section}: order failed");
                let _ = writeln!(out, "    error: {reason}");
            }
            OrderOutcome::Skipped(reason) => {
                let _ = writeln!(out, "{section}: order skipped - {reason}");
            }
        }
    }
}

pub(crate) fn print_summary(report: &ApplyReport, out: &mut dyn Write) {
    let count = |outcome| {
        report
            .resources
            .iter()
            .filter(|r| r.outcome == outcome)
            .count()
    };
    // A forgotten item is counted as removed, since it left the project and state; the count of those that were
    // only forgotten follows in brackets, so a reader does not take them for items discarded on Roblox.
    let forgotten = count(Outcome::Forgotten);
    let removed = count(Outcome::Removed) + forgotten;
    let removed = if forgotten > 0 {
        format!("{removed} removed ({forgotten} only forgotten)")
    } else {
        format!("{removed} removed")
    };
    // A change the plan offered that apply held, and so did not write, is counted only when there is one: it fails the run.
    let held_count: usize = report.resources.iter().map(|r| r.held.len()).sum();
    let held = if held_count > 0 {
        format!(", {held_count} held")
    } else {
        String::new()
    };
    let _ = writeln!(
        out,
        "Apply complete: {} created, {} replaced, {} updated, {}, {} skipped, {} failed{held}.",
        count(Outcome::Created),
        count(Outcome::Replaced),
        count(Outcome::Updated),
        removed,
        count(Outcome::Skipped),
        count(Outcome::Failed)
    );
    if report.resources.iter().any(|r| !r.unconfirmed.is_empty())
        || report
            .orders
            .iter()
            .any(|o| matches!(o.outcome, OrderOutcome::Unconfirmed(_)))
    {
        let _ = writeln!(
            out,
            "Some values could not be confirmed. Run rollout plan to see what differs."
        );
    }
    // The last line: how many changes were held, and what to do.
    if held_count > 0 {
        let _ = writeln!(
            out,
            "{held_count} change(s) the plan offered were held when apply read Roblox again, and nothing was sent for them: see above. The run fails; run rollout apply again."
        );
    }
}
