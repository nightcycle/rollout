//! `rollout state`: inspect stored state, list revision history, and remove
//! stale locks. Touches only the local state store; makes no network requests.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Args, Subcommand};
use rollout_engine::select_environment;
use rollout_state::{FileStore, State, StateStore};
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
