//! `rollout state`: inspect stored state, list revision history, remove
//! stale locks, roll back to an earlier revision, move a binding to a new label, and bind or
//! unbind a label by hand. Touches only the local state store; makes no network requests.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Args, Subcommand};
use rollout_engine::select_environment;
use rollout_state::{
    BindError, FileStore, MoveError, RollbackError, RollbackOptions, State, StateStore, StoreError,
};
use serde_json::{Value, json};

use crate::context::{load_project, open_state};
use crate::import::rfc3339_utc;

#[derive(Debug, Args)]
pub struct StateArgs {
    #[command(subcommand)]
    command: StateCommand,
}

#[derive(Debug, Subcommand)]
enum StateCommand {
    /// Print the stored state for an environment.
    Show(ShowArgs),
    /// List past state revisions, newest first.
    History(HistoryArgs),
    /// Remove the state lock for an environment.
    Unlock(UnlockArgs),
    /// Write an earlier state revision back as a new revision.
    Rollback(RollbackArgs),
    /// Record that a label was renamed, so its resource is kept and not removed and recreated.
    Mv(MvArgs),
    /// Record that a label stands for an existing Roblox item, so rollout manages it from then on.
    Bind(BindArgs),
    /// Forget a label's binding, without touching anything on Roblox.
    Unbind(UnbindArgs),
}

#[derive(Debug, Args)]
struct TargetArgs {
    /// The project directory, which holds rollout.yml.
    #[arg(long, value_name = "DIR", default_value = ".")]
    project: PathBuf,
    /// The environment whose state to inspect or unlock.
    #[arg(long, value_name = "NAME")]
    env: String,
}

#[derive(Debug, Args)]
struct ShowArgs {
    #[command(flatten)]
    target: TargetArgs,
    /// Show a past revision instead of the current state.
    #[arg(long, value_name = "VERSION")]
    revision: Option<String>,
    /// Print the state's own JSON on stdout.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct HistoryArgs {
    #[command(flatten)]
    target: TargetArgs,
    /// Print JSON on stdout.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct UnlockArgs {
    #[command(flatten)]
    target: TargetArgs,
    /// Remove the lock even if it has not expired.
    #[arg(long)]
    force: bool,
}

#[derive(Debug, Args)]
struct MvArgs {
    /// The address to move from, such as passes.vip.
    #[arg(value_name = "FROM")]
    from: String,
    /// The address to move to, in the same section, such as passes.founder.
    #[arg(value_name = "TO")]
    to: String,
    #[command(flatten)]
    target: TargetArgs,
}

#[derive(Debug, Args)]
struct BindArgs {
    /// The label to bind, such as assets.logo.
    #[arg(value_name = "ADDRESS")]
    address: String,
    /// The ID of the item on Roblox that the label stands for.
    #[arg(value_name = "ID")]
    id: String,
    #[command(flatten)]
    target: TargetArgs,
}

#[derive(Debug, Args)]
struct UnbindArgs {
    /// The label to forget, such as assets.logo.
    #[arg(value_name = "ADDRESS")]
    address: String,
    #[command(flatten)]
    target: TargetArgs,
}

#[derive(Debug, Args)]
struct RollbackArgs {
    /// The revision to restore, as printed by `rollout state history`.
    #[arg(value_name = "REVISION")]
    revision: String,
    #[command(flatten)]
    target: TargetArgs,
    /// Confirm the rollback and write the new state revision.
    #[arg(long)]
    yes: bool,
}

pub(crate) async fn run(args: StateArgs, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    run_at(args, now_unix_secs(), out, err).await
}

pub(crate) async fn run_at(
    args: StateArgs,
    now: u64,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let result = match args.command {
        StateCommand::Show(args) => run_show(args, out, err).await,
        StateCommand::History(args) => run_history(args, out, err).await,
        StateCommand::Unlock(args) => run_unlock(args, now, out, err).await,
        StateCommand::Rollback(args) => return run_rollback(args, now, out, err).await,
        StateCommand::Mv(args) => return run_mv(args, now, out, err).await,
        StateCommand::Bind(args) => return run_bind(args, now, out, err).await,
        StateCommand::Unbind(args) => return run_unbind(args, now, out, err).await,
    };
    match result {
        Ok(()) => 0,
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            1
        }
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

fn open_environment_store(
    dir: &Path,
    env: &str,
    err: &mut dyn Write,
) -> Result<(String, FileStore), String> {
    let project = load_project(dir)?;
    let environment = match select_environment(&project, Some(env), None) {
        Ok(Some(environment)) => environment,
        Ok(None) => return Err(format!("unknown environment `{env}`")),
        Err(error) => return Err(error.to_string()),
    };
    let store = open_state(dir, &environment.name, err);
    Ok((environment.name.clone(), store))
}

async fn run_show(args: ShowArgs, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), String> {
    let (env, store) = open_environment_store(&args.target.project, &args.target.env, err)?;
    let state = match &args.revision {
        Some(version) => match store
            .read_version(version)
            .await
            .map_err(|error| error.to_string())?
        {
            Some(state) => state,
            None => return Err(format!("unknown revision `{version}` for {env}")),
        },
        None => match store.read().await.map_err(|error| error.to_string())? {
            Some(versioned) => versioned.value,
            None => {
                if args.json {
                    let _ = writeln!(out, "null");
                } else {
                    let _ = writeln!(out, "no state for {env} yet");
                }
                return Ok(());
            }
        },
    };

    if args.json {
        let _ = write!(out, "{}", state.to_json_string());
    } else {
        print_state(&env, &state, out);
    }
    Ok(())
}

fn print_state(env: &str, state: &State, out: &mut dyn Write) {
    let _ = match (state.written_at.is_empty(), state.written_by.is_empty()) {
        (false, false) => writeln!(
            out,
            "state for {env}: serial {}, written {} by {}",
            state.serial, state.written_at, state.written_by
        ),
        (false, true) => writeln!(
            out,
            "state for {env}: serial {}, written {}",
            state.serial, state.written_at
        ),
        (true, false) => writeln!(
            out,
            "state for {env}: serial {}, written by {}",
            state.serial, state.written_by
        ),
        (true, true) => writeln!(out, "state for {env}: serial {}", state.serial),
    };

    if state.resources.is_empty() {
        return;
    }
    let _ = writeln!(out);
    for (address, resource) in &state.resources {
        let _ = writeln!(out, "{address}  ->  {}", resource.id);
        for (property, binding) in &resource.files {
            let note = if binding.lossy {
                "  (thumbnail copy)"
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "    {property}: {}  ->  {}{note}",
                short_hash(&binding.sha256),
                binding.remote_id
            );
        }
    }
}

fn short_hash(hash: &str) -> String {
    let mut chars = hash.chars();
    let prefix: String = chars.by_ref().take(6).collect();
    if chars.next().is_some() {
        format!("{prefix}\u{2026}")
    } else {
        prefix
    }
}

async fn run_history(
    args: HistoryArgs,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), String> {
    let (env, store) = open_environment_store(&args.target.project, &args.target.env, err)?;
    let revisions = store.history().await.map_err(|error| error.to_string())?;
    if args.json {
        let items: Vec<Value> = revisions
            .iter()
            .map(|revision| {
                json!({
                    "version": revision.version,
                    "serial": revision.serial,
                    "writtenAt": revision.written_at,
                    "writtenBy": revision.written_by,
                })
            })
            .collect();
        let text = serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".to_owned());
        let _ = writeln!(out, "{text}");
        return Ok(());
    }
    if revisions.is_empty() {
        let _ = writeln!(out, "no history for {env}");
        return Ok(());
    }
    for revision in &revisions {
        let mut line = format!("{}  serial {}", revision.version, revision.serial);
        if !revision.written_at.is_empty() {
            line.push_str("  ");
            line.push_str(&revision.written_at);
        }
        if !revision.written_by.is_empty() {
            line.push_str("  ");
            line.push_str(&revision.written_by);
        }
        let _ = writeln!(out, "{line}");
    }
    Ok(())
}

async fn run_unlock(
    args: UnlockArgs,
    now: u64,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), String> {
    let (env, store) = open_environment_store(&args.target.project, &args.target.env, err)?;
    let Some(lock) = store.read_lock().await.map_err(|error| error.to_string())? else {
        let _ = writeln!(out, "no lock on {env}");
        return Ok(());
    };
    let expires = rfc3339_utc(lock.expires_at);
    let note = match lock.note.as_deref() {
        Some(text) if !text.is_empty() => format!(" ({text})"),
        _ => String::new(),
    };
    if lock.expires_at <= now {
        store
            .delete_lock()
            .await
            .map_err(|error| error.to_string())?;
        let _ = writeln!(
            out,
            "removed expired lock on {env} (held by {}{note}, expired at {expires})",
            lock.owner
        );
        return Ok(());
    }
    if !args.force {
        return Err(format!(
            "state for {env} is locked by {}{note} until {expires}; pass --force if that run is really dead",
            lock.owner
        ));
    }
    store
        .delete_lock()
        .await
        .map_err(|error| error.to_string())?;
    let _ = writeln!(
        out,
        "removed lock on {env} (was held by {}{note} until {expires})",
        lock.owner
    );
    Ok(())
}

async fn run_rollback(
    args: RollbackArgs,
    now: u64,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let (env, store) = match open_environment_store(&args.target.project, &args.target.env, err) {
        Ok(opened) => opened,
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            return 1;
        }
    };

    let current = match store.read().await {
        Ok(current) => current,
        Err(error) => {
            let _ = writeln!(err, "error: {error}");
            return 1;
        }
    };

    let target = match store.read_version(&args.revision).await {
        Ok(Some(state)) => state,
        Ok(None) => {
            let _ = writeln!(
                err,
                "error: there is no revision {} for {env}",
                args.revision
            );
            return 1;
        }
        Err(error) => {
            let _ = writeln!(err, "error: {error}");
            return 1;
        }
    };

    let diffs = state_diff(current.as_ref().map(|v| &v.value), &target);
    if diffs.is_empty() {
        let _ = writeln!(
            out,
            "Revision {} already matches the current state. Nothing to do.",
            args.revision
        );
        return 0;
    }

    let _ = writeln!(
        out,
        "Roll back state for {env} to revision {} ({}):",
        args.revision,
        revision_summary(&target)
    );
    let _ = writeln!(out);
    for line in &diffs {
        let _ = writeln!(out, "{line}");
    }
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "This changes only rollout's record of which Roblox IDs its labels stand for. Nothing on Roblox is changed."
    );

    if !args.yes {
        let _ = writeln!(out, "Run again with --yes to roll back.");
        return 1;
    }

    let written_by = format!("rollout {}", env!("CARGO_PKG_VERSION"));
    let written_at = rfc3339_utc(now);
    let lock_owner = format!("rollout-{}-{now}", std::process::id());
    let options = RollbackOptions {
        lock_owner: &lock_owner,
        now,
        lock_seconds: 600,
        written_by: &written_by,
        written_at: &written_at,
    };

    match rollout_state::rollback(&store, &args.revision, &options).await {
        Ok(rolled) => {
            let _ = writeln!(
                out,
                "Rolled back. State for {env} is now version {} (serial {}).",
                rolled.version, rolled.state.serial
            );
            0
        }
        Err(RollbackError::AlreadyCurrent(_)) => {
            let _ = writeln!(
                out,
                "Revision {} already matches the current state. Nothing to do.",
                args.revision
            );
            0
        }
        Err(RollbackError::NoSuchRevision(_)) => {
            let _ = writeln!(
                err,
                "error: there is no revision {} for {env}",
                args.revision
            );
            1
        }
        Err(RollbackError::Store(StoreError::Locked { holder })) => {
            let _ = writeln!(
                err,
                "error: another apply holds the lock on {env} (owner {}, expires {}). If that run is dead, run rollout state unlock --env {env}.",
                holder.owner,
                rfc3339_utc(holder.expires_at)
            );
            1
        }
        Err(RollbackError::Store(StoreError::Conflict { .. })) => {
            let _ = writeln!(
                err,
                "error: the state changed while rolling back; nothing was written. Run rollout state history and try again."
            );
            1
        }
        Err(RollbackError::Store(other)) => {
            let _ = writeln!(err, "error: {other}");
            1
        }
    }
}

async fn run_mv(args: MvArgs, now: u64, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let (env, store) = match open_environment_store(&args.target.project, &args.target.env, err) {
        Ok(opened) => opened,
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            return 1;
        }
    };
    let written_by = format!("rollout {}", env!("CARGO_PKG_VERSION"));
    let written_at = rfc3339_utc(now);
    let lock_owner = format!("rollout-{}-{now}", std::process::id());
    let options = RollbackOptions {
        lock_owner: &lock_owner,
        now,
        lock_seconds: 600,
        written_by: &written_by,
        written_at: &written_at,
    };
    match rollout_state::move_binding(&store, &args.from, &args.to, &options).await {
        Ok(_) => {
            let _ = writeln!(
                out,
                "Moved {} to {} in state for {env}. Rename it in rollout.yml too, or the next plan will offer to create {} again.",
                args.from, args.to, args.from
            );
            0
        }
        Err(MoveError::Store(StoreError::Locked { holder })) => {
            let _ = writeln!(
                err,
                "error: another apply holds the lock on {env} (owner {}, expires {}). If that run is dead, run rollout state unlock --env {env}.",
                holder.owner,
                rfc3339_utc(holder.expires_at)
            );
            1
        }
        Err(MoveError::Store(StoreError::Conflict { .. })) => {
            let _ = writeln!(
                err,
                "error: the state changed while moving; nothing was written. Try again."
            );
            1
        }
        Err(other) => {
            let _ = writeln!(err, "error: {other}");
            1
        }
    }
}

/// What the options of a state change that is written now look like.
fn write_options<'a>(
    now: u64,
    written_by: &'a str,
    written_at: &'a str,
    lock_owner: &'a str,
) -> RollbackOptions<'a> {
    RollbackOptions {
        lock_owner,
        now,
        lock_seconds: 600,
        written_by,
        written_at,
    }
}

/// Say why a bind or an unbind did not happen. Always exit code 1.
fn report_bind_error(error: BindError, env: &str, err: &mut dyn Write) -> i32 {
    match error {
        BindError::Store(StoreError::Locked { holder }) => {
            let _ = writeln!(
                err,
                "error: another apply holds the lock on {env} (owner {}, expires {}). If that run is dead, run rollout state unlock --env {env}.",
                holder.owner,
                rfc3339_utc(holder.expires_at)
            );
        }
        BindError::Store(StoreError::Conflict { .. }) => {
            let _ = writeln!(
                err,
                "error: the state changed while it was being saved; nothing was written. Try again."
            );
        }
        other => {
            let _ = writeln!(err, "error: {other}");
        }
    }
    1
}

async fn run_bind(args: BindArgs, now: u64, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let (env, store) = match open_environment_store(&args.target.project, &args.target.env, err) {
        Ok(opened) => opened,
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            return 1;
        }
    };
    let written_by = format!("rollout {}", env!("CARGO_PKG_VERSION"));
    let written_at = rfc3339_utc(now);
    let lock_owner = format!("rollout-{}-{now}", std::process::id());
    let options = write_options(now, &written_by, &written_at, &lock_owner);
    match rollout_state::bind_binding(&store, &args.address, &args.id, &options).await {
        Ok(bound) => {
            let _ = writeln!(
                out,
                "Bound {} to {} in state for {env}. Add it to rollout.yml, then run rollout plan to see how it differs.",
                args.address, bound.id
            );
            0
        }
        Err(error) => report_bind_error(error, &env, err),
    }
}

async fn run_unbind(args: UnbindArgs, now: u64, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let (env, store) = match open_environment_store(&args.target.project, &args.target.env, err) {
        Ok(opened) => opened,
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            return 1;
        }
    };
    let written_by = format!("rollout {}", env!("CARGO_PKG_VERSION"));
    let written_at = rfc3339_utc(now);
    let lock_owner = format!("rollout-{}-{now}", std::process::id());
    let options = write_options(now, &written_by, &written_at, &lock_owner);
    match rollout_state::unbind_binding(&store, &args.address, &options).await {
        Ok(forgot) => {
            let _ = writeln!(
                out,
                "Forgot {} (was {}) in state for {env}. Nothing on Roblox was changed.",
                args.address, forgot.id
            );
            0
        }
        Err(error) => report_bind_error(error, &env, err),
    }
}

fn revision_summary(state: &State) -> String {
    match (state.written_at.is_empty(), state.written_by.is_empty()) {
        (false, false) => format!(
            "serial {}, written {} by {}",
            state.serial, state.written_at, state.written_by
        ),
        (false, true) => format!("serial {}, written {}", state.serial, state.written_at),
        (true, false) => format!("serial {}, written by {}", state.serial, state.written_by),
        (true, true) => format!("serial {}", state.serial),
    }
}

fn state_diff(current: Option<&State>, target: &State) -> Vec<String> {
    let mut addresses: BTreeSet<&str> = target.resources.keys().map(String::as_str).collect();
    if let Some(current) = current {
        addresses.extend(current.resources.keys().map(String::as_str));
    }

    let mut lines = Vec::new();
    for address in addresses {
        let rev = target.resources.get(address);
        let cur = current.and_then(|state| state.resources.get(address));
        match (rev, cur) {
            (Some(rev), None) => {
                lines.push(format!("  + {address}  ->  {}", rev.id));
            }
            (None, Some(cur)) => {
                lines.push(format!("  - {address}  ->  {}", cur.id));
            }
            (Some(rev), Some(cur)) => {
                if rev.id != cur.id {
                    lines.push(format!("  ~ {address}  ->  {} (now {})", rev.id, cur.id));
                } else if rev != cur {
                    lines.push(format!("  ~ {address}  files differ"));
                }
            }
            (None, None) => {}
        }
    }
    lines
}
