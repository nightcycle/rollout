//! `rollout state`: inspect stored state, list revision history, remove
//! stale locks, roll back to an earlier revision, move a binding to a new label, and bind or
//! unbind a label by hand, and copy state between local storage and a data store.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use rollout_engine::project::StateBackend;
use rollout_engine::{Environment, Project, select_environment};
use rollout_http::{Clock, Transport};
use rollout_resources::Definition;
use rollout_state::{
    BindError, MoveError, RollbackError, RollbackOptions, State, StateStore, StoreError,
};
use serde_json::{Value, json};

use crate::context::{
    load_project, open_state, resolve_fragments_lazily, state_client, stop_if_left_behind_in,
};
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
    /// Copy the local state to the experience's data store.
    Push(CopyArgs),
    /// Copy the experience's data store state to the local folder.
    Pull(CopyArgs),
}

impl StateCommand {
    /// Whether the command takes a label of the project as an argument. Those read the project with
    /// its fragments in, as `plan` does, since a label that a fragment holds is a label of the
    /// project (`state bind` says whether it still is). The others need only the environments and
    /// where state is kept, which `rollout.yml` itself says, so they read the project without
    /// resolving its includes: a project whose fragments do not resolve can still be unlocked, looked
    /// at and rolled back.
    fn names_a_label(&self) -> bool {
        matches!(self, Self::Mv(_) | Self::Bind(_) | Self::Unbind(_))
    }

    fn target(&self) -> &TargetArgs {
        match self {
            Self::Show(args) => &args.target,
            Self::History(args) => &args.target,
            Self::Unlock(args) => &args.target,
            Self::Rollback(args) => &args.target,
            Self::Mv(args) => &args.target,
            Self::Bind(args) => &args.target,
            Self::Unbind(args) => &args.target,
            Self::Push(args) | Self::Pull(args) => &args.target,
        }
    }
}

#[derive(Debug, Args)]
struct CopyArgs {
    #[command(flatten)]
    target: TargetArgs,
    /// Replace existing destination state, as a new revision.
    #[arg(long)]
    force: bool,
    /// For `push`: write the state in this file (as `state show --json` prints it, or as a
    /// rollback kept it in .rollout/rollback) as the new current state of the project's store,
    /// instead of copying the local state to the data store.
    #[arg(long, value_name = "FILE")]
    from: Option<PathBuf>,
    /// With `--from`: confirm and write.
    #[arg(long)]
    yes: bool,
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
    /// Replace the binding of a label that is bound to another ID (the item with that ID stays on
    /// Roblox, and rollout no longer manages it), or bind an ID that another label of the same
    /// section is bound to (both labels then stand for one item).
    #[arg(long)]
    force: bool,
    /// Record the file the project names for the label now (its `image`, `icon` and so on) as the
    /// item's own, so the next plan has no change for it and uploads nothing. Roblox may serve an
    /// item's image re-encoded, so rollout cannot tell by the bytes which item holds which file:
    /// this says it. The label must be in rollout.yml, and its kind must have a file property. Also
    /// works for a label that is bound to this ID already.
    #[arg(long)]
    file_is_current: bool,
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

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_at<T: Transport, C: Clock>(
    args: StateArgs,
    now: u64,
    lookup: &dyn Fn(&str) -> Option<String>,
    transport: T,
    clock: C,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    match run_command(args, now, lookup, transport, clock, out, err).await {
        Ok(code) => code,
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            1
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_command<T: Transport, C: Clock>(
    args: StateArgs,
    now: u64,
    lookup: &dyn Fn(&str) -> Option<String>,
    transport: T,
    clock: C,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, String> {
    let target = args.command.target();
    let project_dir = target.project.clone();
    let project = load_project(&target.project)?;
    let environment = select_environment(&project, Some(&target.env), None)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("unknown environment `{}`", target.env))?;
    // The project as the commands read it, with its fragments in: a label that a fragment holds is
    // a label of the project (`state bind` says whether it still is). Only the commands that name a
    // label read it so; the others need the environments and where state is kept, which are
    // `rollout.yml`'s own, and do not stop on fragments that do not resolve.
    let resolved = if args.command.names_a_label() {
        Some(resolve_fragments_lazily(&target.project, &project, lookup)?.project)
    } else {
        None
    };
    if let StateCommand::Pull(copy) = &args.command
        && (copy.from.is_some() || copy.yes)
    {
        return Err("--from and --yes are for push: pull has no file to read".to_owned());
    }
    if let StateCommand::Push(copy) = &args.command
        && copy.from.is_none()
        && copy.yes
    {
        return Err("--yes confirms a push --from <file>; a copy needs no confirmation".to_owned());
    }
    let restoring = matches!(&args.command, StateCommand::Push(copy) if copy.from.is_some());
    let copying =
        !restoring && matches!(args.command, StateCommand::Push(_) | StateCommand::Pull(_));
    let backend = if copying {
        StateBackend::DataStore
    } else {
        project.state_backend()
    };
    let client = state_client(&target.project, &project, backend, lookup, transport, clock)?;
    if copying {
        let local = open_state(&target.project, StateBackend::Local, environment, None, err)?;
        let remote = open_state(
            &target.project,
            StateBackend::DataStore,
            environment,
            client,
            err,
        )?;
        let (source, destination, source_name, destination_name, force) = match &args.command {
            StateCommand::Push(args) => (&local, &remote, "local", "data store", args.force),
            StateCommand::Pull(args) => (&remote, &local, "data store", "local", args.force),
            _ => return Err("expected a state copy command".to_owned()),
        };
        let copied = copy_state(source, destination, force, now).await?;
        for note in remote.take_notes() {
            let _ = writeln!(err, "note: {note}");
        }
        let _ = writeln!(
            out,
            "Copied state for {} (serial {}, {} resources) from {source_name} to {destination_name}.",
            environment.name,
            copied.serial,
            copied.resources.len()
        );
        return Ok(0);
    }
    let store = open_state(&target.project, backend, environment, client, err)?;
    // The copies between the folder and the data store have returned above, and name their own
    // directions. Every other command works on the project's store, and a project that has not
    // said where its state lives is not taken to an empty one while it has state in its folder.
    stop_if_left_behind_in(&target.project, &project, &environment.name, &store).await?;
    let env = environment.name.as_str();
    let named = match &args.command {
        StateCommand::Mv(_) | StateCommand::Bind(_) => named_sections(&target.project),
        _ => Vec::new(),
    };
    // The kinds whose ID is made of pieces: `bind` takes only an ID with the number of pieces the kind's has.
    let pieced = match &args.command {
        StateCommand::Bind(_) => piece_definitions(&target.project),
        _ => Vec::new(),
    };
    // The sections of the kinds whose replacement keeps the old item as a record until the new one is approved
    // (`replace-after-listed`): binding a label back to the old item settles that record for them alone.
    let replacing = match &args.command {
        StateCommand::Bind(_) => replacing_sections(&target.project),
        _ => Vec::new(),
    };
    // Whether the label a bind is for is in `rollout.yml` still: a refusal that says to clear the
    // record of a create that was started has to say, when it is, to take the label out first.
    let in_project = match (&args.command, &resolved) {
        (StateCommand::Bind(bind), Some(resolved)) => {
            address_in_project(resolved, environment, &bind.address)
        }
        _ => false,
    };
    // The files `--file-is-current` records: read before anything is saved, so that a label that has none is
    // refused with state as it was.
    let adopted =
        match (&args.command, &resolved) {
            (StateCommand::Bind(bind), Some(resolved)) if bind.file_is_current => Some(
                current_files(&target.project, resolved, environment, &bind.address)?,
            ),
            _ => None,
        };
    let result = match args.command {
        StateCommand::Show(args) => run_show(args, env, &store, out).await.map(|()| 0),
        StateCommand::History(args) => run_history(args, env, &store, out).await.map(|()| 0),
        StateCommand::Unlock(args) => run_unlock(args, env, &store, now, out).await.map(|()| 0),
        StateCommand::Rollback(args) => {
            Ok(run_rollback(args, env, &store, &project_dir, now, out, err).await)
        }
        StateCommand::Push(copy) => {
            Ok(run_restore(copy, env, &store, &project_dir, now, out, err).await)
        }
        StateCommand::Mv(args) => Ok(run_mv(args, env, &store, now, &named, out, err).await),
        StateCommand::Bind(args) => Ok(run_bind(
            args,
            env,
            &store,
            now,
            (&named, &pieced, &replacing),
            (in_project, adopted.as_deref()),
            out,
            err,
        )
        .await),
        StateCommand::Unbind(args) => Ok(run_unbind(args, env, &store, now, out, err).await),
        StateCommand::Pull(_) => Err("expected a state command".to_owned()),
    };
    // What the store found out about its own save: one that looked as if it had failed was made.
    for note in store.take_notes() {
        let _ = writeln!(err, "note: {note}");
    }
    result
}

/// Copy one snapshot under the destination's lock; its version and serial belong
/// to the destination. The source and both stores' earlier revisions are retained.
async fn copy_state<S: StateStore, D: StateStore>(
    source: &S,
    destination: &D,
    force: bool,
    now: u64,
) -> Result<State, String> {
    let mut state = source
        .read()
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "the source holds no state; nothing was copied".to_owned())?
        .value;
    let owner = rollout_state::new_lock_owner(now);
    rollout_state::acquire_lock(destination, &owner, now, 600, Some("state copy"))
        .await
        .map_err(|error| error.to_string())?;
    let result = async {
        let current = destination
            .read()
            .await
            .map_err(|error| error.to_string())?;
        if current.is_some() && !force {
            return Err(
                "the destination already holds state; pass --force to replace it as a new revision"
                    .to_owned(),
            );
        }
        state.serial = current
            .as_ref()
            .map_or(0, |versioned| versioned.value.serial);
        if state.serial == u64::MAX {
            return Err("the destination state serial cannot be increased".to_owned());
        }
        state.stamp(
            &format!("rollout {}", env!("CARGO_PKG_VERSION")),
            &rfc3339_utc(now),
        );
        destination
            .write(
                &state,
                current.as_ref().map(|versioned| versioned.version.as_str()),
            )
            .await
            .map_err(|error| match error {
                StoreError::Conflict { .. } => {
                    "the destination state changed while copying; nothing was written. Try again."
                        .to_owned()
                }
                other => other.to_string(),
            })?;
        Ok(state)
    }
    .await;
    let released = rollout_state::release_lock(destination, &owner).await;
    match (result, released) {
        (Err(message), _) => Err(message),
        (Ok(state), Ok(true)) => Ok(state),
        (Ok(_), Ok(false)) => Err(
            "state was copied, but the destination lock is no longer owned by this run".to_owned(),
        ),
        (Ok(_), Err(error)) => Err(format!(
            "state was copied, but the destination lock could not be released: {error}"
        )),
    }
}

async fn run_show(
    args: ShowArgs,
    env: &str,
    store: &impl StateStore,
    out: &mut dyn Write,
) -> Result<(), String> {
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
        print_state(env, &state, out);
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

    if !state.resources.is_empty() {
        let _ = writeln!(out);
    }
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
    if !state.pending.is_empty() {
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "pending creates (started, and the outcome was not recorded; a plan does not create these again):"
        );
        for (address, entry) in &state.pending {
            if entry.at.is_empty() {
                let _ = writeln!(out, "{address}");
            } else {
                let _ = writeln!(out, "{address}  since {}", entry.at);
            }
            // What binding the new item carries over (see `rollout state bind`).
            if !entry.files.is_empty() {
                let names: Vec<&str> = entry.files.keys().map(String::as_str).collect();
                let _ = writeln!(
                    out,
                    "    sent {}: binding the new item records the file as its own, so a plan does not upload it again",
                    names.join(", ")
                );
            }
            if let Some(old) = &entry.replaces {
                let _ = writeln!(
                    out,
                    "    replaces {old}: binding the new item with --force records {old} for removal once the new item is approved"
                );
            }
        }
        let _ = writeln!(
            out,
            "If one is not bound above and exists on Roblox, adopt it with rollout state bind <address> <id>; if it does not exist, clear it with rollout state unbind <address>."
        );
        // A bound address is refused by `bind` without `--force`: it is bound to the item the new
        // one would replace.
        let _ = writeln!(
            out,
            "An address that is also bound above is a replacement that was started: the new item may exist, and the address is bound to the item it would replace. Adopt the new item with rollout state bind <address> <id> --force (the item it is bound to then stays on Roblox, unmanaged), or, if there is none, clear the entry and keep the binding with rollout state bind <address> <the ID it is bound to>; rollout state unbind would forget that binding too. An entry that came back with rollout state rollback may be one that was settled since; clear it the same way."
        );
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
    env: &str,
    store: &impl StateStore,
    out: &mut dyn Write,
) -> Result<(), String> {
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
        let serial = revision
            .serial
            .map_or_else(|| "?".to_owned(), |serial| serial.to_string());
        let mut line = format!("{}  serial {serial}", revision.version);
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
    // Only a data store lists a revision without its contents.
    if revisions.iter().any(|revision| revision.serial.is_none()) {
        let _ = writeln!(
            out,
            "Roblox keeps fewer revisions than rollout makes saves: in a live check, one for each hour. A revision's serial is not known until it is read."
        );
    }
    Ok(())
}

/// What a message says of when a lock that someone holds ends. While its lease runs it is
/// `<live> <time>`, with the word the message has always used (`until`, or `expires`). Once the
/// lease has run out and the grace has not ([`rollout_state::LOCK_GRACE_SECONDS`]), the lock is
/// still held, and the message says when it can be taken over.
pub(crate) fn lock_ends(expires_at: u64, now: u64, live: &str) -> String {
    if now >= expires_at {
        format!(
            "expired at {}; it can be taken over at {}",
            rfc3339_utc(expires_at),
            rfc3339_utc(expires_at.saturating_add(rollout_state::LOCK_GRACE_SECONDS))
        )
    } else {
        format!("{live} {}", rfc3339_utc(expires_at))
    }
}

/// What is said, after `error: `, of a lock another run holds, for a command that wanted it.
pub(crate) fn lock_held_message(env: &str, owner: &str, expires_at: u64, now: u64) -> String {
    format!(
        "another apply holds the lock on {env} (owner {owner}, {}). If that run is dead, run rollout state unlock --env {env} --force.",
        lock_ends(expires_at, now, "expires")
    )
}

/// What is said of a lock record that cannot be read, and what to do about it.
pub(crate) fn lock_damaged_message(env: &str) -> String {
    format!("the lock record for {env} is damaged; run rollout state unlock --env {env} --force")
}

async fn run_unlock(
    args: UnlockArgs,
    env: &str,
    store: &impl StateStore,
    now: u64,
    out: &mut dyn Write,
) -> Result<(), String> {
    let lock = match store.read_lock().await {
        Ok(Some(lock)) => lock,
        Ok(None) => {
            let _ = writeln!(out, "no lock on {env}");
            return Ok(());
        }
        // A record that cannot be read is neither held nor free. Without --force it is reported;
        // with it, it is removed, since nobody can say whose it was.
        Err(StoreError::LockDamaged(_)) => {
            if !args.force {
                return Err(lock_damaged_message(env));
            }
            store
                .delete_lock()
                .await
                .map_err(|error| error.to_string())?;
            let _ = writeln!(out, "removed the damaged lock record on {env}");
            return Ok(());
        }
        Err(error) => return Err(error.to_string()),
    };
    let expires = rfc3339_utc(lock.expires_at);
    let note = match lock.note.as_deref() {
        Some(text) if !text.is_empty() => format!(" ({text})"),
        _ => String::new(),
    };
    // A lock that ran out less than the grace ago is still held: the run that holds it judges its
    // lease by a clock that may be behind this one's.
    if lock.can_be_taken_over(now) {
        // Only the lock that was read: if it was taken over meanwhile, that is not removed.
        let removed = store
            .remove_lock(&lock)
            .await
            .map_err(|error| error.to_string())?;
        if !removed {
            return Err(format!(
                "the lock on {env} changed while it was being removed; run rollout state unlock again"
            ));
        }
        let _ = writeln!(
            out,
            "removed expired lock on {env} (held by {}{note}, expired at {expires})",
            lock.owner
        );
        return Ok(());
    }
    let ends = if now >= lock.expires_at {
        format!("({})", lock_ends(lock.expires_at, now, "until"))
    } else {
        format!("until {expires}")
    };
    if !args.force {
        return Err(format!(
            "state for {env} is locked by {}{note} {ends}; pass --force if that run is really dead",
            lock.owner
        ));
    }
    store
        .delete_lock()
        .await
        .map_err(|error| error.to_string())?;
    let _ = writeln!(
        out,
        "removed lock on {env} (was held by {}{note} {})",
        lock.owner,
        if now >= lock.expires_at {
            format!("until {expires}, which had passed")
        } else {
            format!("until {expires}")
        }
    );
    Ok(())
}

/// Where a replaced state is kept, under the project.
const KEPT_DIR: [&str; 2] = [".rollout", "rollback"];

/// Save the state that is about to be replaced as a file in the project, so that it is not lost
/// with the revision a data store drops after an hour. The file is the state's own JSON, as
/// `state show --json` prints it. Returns where it is, for the person to read.
/// Take back the copy `keep_replaced` wrote, when nothing was replaced after all. A file that was
/// there before this run is left alone.
fn drop_kept(dir: &Path, env: &str, serial: u64, existed: bool) {
    if !existed {
        let _ = std::fs::remove_file(kept_file(dir, env, serial));
    }
}

fn kept_file(dir: &Path, env: &str, serial: u64) -> PathBuf {
    KEPT_DIR
        .iter()
        .fold(dir.to_path_buf(), |path, part| path.join(part))
        .join(format!("{env}-serial-{serial}.json"))
}

fn keep_replaced(dir: &Path, env: &str, current: &State) -> Result<PathBuf, String> {
    let folder = KEPT_DIR
        .iter()
        .fold(dir.to_path_buf(), |path, part| path.join(part));
    let path = folder.join(format!("{env}-serial-{}.json", current.serial));
    std::fs::create_dir_all(&folder)
        .and_then(|()| std::fs::write(&path, current.to_json_string()))
        .map_err(|error| {
            format!(
                "could not keep the state this replaces in {}: {error}",
                path.display()
            )
        })?;
    Ok(if dir == Path::new(".") {
        KEPT_DIR
            .iter()
            .collect::<PathBuf>()
            .join(format!("{env}-serial-{}.json", current.serial))
    } else {
        path
    })
}

#[allow(clippy::too_many_arguments)]
async fn run_rollback(
    args: RollbackArgs,
    env: &str,
    store: &impl StateStore,
    dir: &Path,
    now: u64,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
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

    // The state this replaces is saved before anything is changed: a data store keeps about one
    // revision an hour, and the save below can push it out of that history.
    let mut kept_here = None;
    if let Some(current) = &current {
        let existed = kept_file(dir, env, current.value.serial).exists();
        match keep_replaced(dir, env, &current.value) {
            Ok(path) => {
                let _ = writeln!(
                    out,
                    "The state this replaces is kept in {}.",
                    path.display()
                );
                kept_here = Some((current.value.serial, existed));
            }
            Err(message) => {
                let _ = writeln!(err, "error: {message}; nothing was changed");
                return 1;
            }
        }
    }
    let shown = current.as_ref().map(|v| v.version.as_str());

    let written_by = format!("rollout {}", env!("CARGO_PKG_VERSION"));
    let written_at = rfc3339_utc(now);
    let lock_owner = rollout_state::new_lock_owner(now);
    let options = RollbackOptions {
        lock_owner: &lock_owner,
        now,
        lock_seconds: 600,
        written_by: &written_by,
        written_at: &written_at,
    };

    match rollout_state::rollback_shown(store, &args.revision, shown, &options).await {
        Ok(rolled) => {
            let _ = writeln!(
                out,
                "Rolled back. State for {env} is now version {} (serial {}).",
                rolled.version, rolled.state.serial
            );
            0
        }
        Err(RollbackError::Changed) => {
            if let Some((serial, existed)) = kept_here {
                drop_kept(dir, env, serial, existed);
            }
            let _ = writeln!(
                err,
                "error: state for {env} changed after it was shown (someone else saved it). Nothing was replaced; run the command again."
            );
            1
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
                "error: {}",
                lock_held_message(env, &holder.owner, holder.expires_at, now)
            );
            1
        }
        Err(RollbackError::Store(StoreError::LockDamaged(_))) => {
            let _ = writeln!(err, "error: {}", lock_damaged_message(env));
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

/// `rollout state push --from <file>`: write the state in a file as the new current state, after
/// showing how its bindings differ from the current ones and asking for `--yes`.
async fn run_restore(
    args: CopyArgs,
    env: &str,
    store: &impl StateStore,
    dir: &Path,
    now: u64,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let Some(file) = &args.from else {
        let _ = writeln!(err, "error: expected a file to read");
        return 1;
    };
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) => {
            let _ = writeln!(err, "error: could not read {}: {error}", file.display());
            return 1;
        }
    };
    // A state file is one the strict reader takes whole: another tool's JSON, or a state with a
    // repaired format or binding, would read as a smaller state and drop bindings.
    let target = match State::from_json_str_strict(&text) {
        Ok(state) => state,
        Err(reason) => {
            let _ = writeln!(
                err,
                "error: {} is not a rollout state file: {reason}. Nothing was changed.",
                file.display()
            );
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
    let diffs = state_diff(current.as_ref().map(|v| &v.value), &target);
    if diffs.is_empty() {
        let _ = writeln!(
            out,
            "{} already matches the current state. Nothing to do.",
            file.display()
        );
        return 0;
    }
    let _ = writeln!(
        out,
        "Restore state for {env} from {} (serial {}):",
        file.display(),
        target.serial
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
        let _ = writeln!(out, "Run again with --yes to restore.");
        return 1;
    }
    let mut kept_here = None;
    if let Some(current) = &current {
        let existed = kept_file(dir, env, current.value.serial).exists();
        match keep_replaced(dir, env, &current.value) {
            Ok(path) => {
                let _ = writeln!(
                    out,
                    "The state this replaces is kept in {}.",
                    path.display()
                );
                kept_here = Some((current.value.serial, existed));
            }
            Err(message) => {
                let _ = writeln!(err, "error: {message}; nothing was changed");
                return 1;
            }
        }
    }
    let shown = current.as_ref().map(|v| v.version.as_str());
    let written_by = format!("rollout {}", env!("CARGO_PKG_VERSION"));
    let written_at = rfc3339_utc(now);
    let lock_owner = rollout_state::new_lock_owner(now);
    let options = RollbackOptions {
        lock_owner: &lock_owner,
        now,
        lock_seconds: 600,
        written_by: &written_by,
        written_at: &written_at,
    };
    let from = file.display().to_string();
    match rollout_state::restore_shown(store, target, &from, shown, &options).await {
        Ok(restored) => {
            let _ = writeln!(
                out,
                "Restored. State for {env} is now version {} (serial {}).",
                restored.version, restored.state.serial
            );
            0
        }
        Err(RollbackError::Changed) => {
            if let Some((serial, existed)) = kept_here {
                drop_kept(dir, env, serial, existed);
            }
            let _ = writeln!(
                err,
                "error: state for {env} changed after it was shown (someone else saved it). Nothing was replaced; run the command again."
            );
            1
        }
        Err(RollbackError::AlreadyCurrent(_)) => {
            let _ = writeln!(
                out,
                "{from} already matches the current state. Nothing to do."
            );
            0
        }
        Err(RollbackError::Store(StoreError::Locked { holder })) => {
            let _ = writeln!(
                err,
                "error: {}",
                lock_held_message(env, &holder.owner, holder.expires_at, now)
            );
            1
        }
        Err(RollbackError::Store(StoreError::LockDamaged(_))) => {
            let _ = writeln!(err, "error: {}", lock_damaged_message(env));
            1
        }
        Err(RollbackError::Store(StoreError::Conflict { .. })) => {
            let _ = writeln!(
                err,
                "error: the state changed while it was being restored; nothing was written. Try again."
            );
            1
        }
        Err(other) => {
            let _ = writeln!(err, "error: {other}");
            1
        }
    }
}

/// The sections whose items are named by the project (`id: label`), from the definitions with the
/// project's patches. Empty when the definitions cannot be loaded: the check is then skipped.
fn named_sections(dir: &Path) -> Vec<String> {
    let patches = dir.join("patches");
    let Ok(loaded) = rollout_overlay::load_spec(patches.is_dir().then_some(patches.as_path()))
    else {
        return Vec::new();
    };
    let Ok(definitions) = crate::context::definitions(&loaded.overlays) else {
        return Vec::new();
    };
    definitions
        .iter()
        .filter(|definition| definition.id_is_label() && !definition.singleton)
        .map(|definition| {
            definition
                .section
                .clone()
                .unwrap_or_else(|| definition.kind.clone())
        })
        .collect()
}

/// The definitions, with the project's patches. `None` when they cannot be loaded.
fn project_definitions(dir: &Path) -> Option<Vec<Definition>> {
    let patches = dir.join("patches");
    let loaded = rollout_overlay::load_spec(patches.is_dir().then_some(patches.as_path())).ok()?;
    crate::context::definitions(&loaded.overlays).ok()
}

/// The sections of the definitions whose `create` says `replace-after-listed`, from the definitions with the
/// project's patches. Empty when the definitions cannot be loaded.
fn replacing_sections(dir: &Path) -> Vec<String> {
    project_definitions(dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|definition| {
            definition
                .create
                .as_ref()
                .is_some_and(|create| create.replace_after_listed)
        })
        .map(|definition| definition.section.unwrap_or(definition.kind))
        .collect()
}

/// The definitions whose item's ID is made of pieces (`id: pieces`), from the definitions with the project's
/// patches. Empty when the definitions cannot be loaded: the check is then skipped.
fn piece_definitions(dir: &Path) -> Vec<Definition> {
    project_definitions(dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|definition| definition.id_is_pieces() && !definition.singleton)
        .collect()
}

/// A file the project names for a label, with the hash of its bytes now (`--file-is-current`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct CurrentFile {
    /// The file property, such as `image`.
    property: String,
    /// The path the project gives for it.
    path: String,
    sha256: String,
}

/// The files the project names for the label `address` now, for `rollout state bind --file-is-current`: one for
/// each file property of the label's kind that the project sets. A refusal says why, and nothing is saved: the
/// label's kind has no file property, the label is not in the project, or it names no file the bind can read.
fn current_files(
    dir: &Path,
    project: &Project,
    environment: &Environment,
    address: &str,
) -> Result<Vec<CurrentFile>, String> {
    let (section, label) = address
        .split_once('.')
        .ok_or_else(|| format!("--file-is-current needs a label such as {address}.<label>"))?;
    let definitions = project_definitions(dir)
        .ok_or_else(|| "--file-is-current could not load the resource definitions".to_owned())?;
    let definition = definitions
        .iter()
        .find(|definition| {
            !definition.singleton
                && definition.section.as_deref().unwrap_or(&definition.kind) == section
        })
        .ok_or_else(|| {
            format!("--file-is-current: `{section}` is not a section rollout manages, so there is no file to record")
        })?;
    let properties: Vec<&str> = definition
        .properties
        .iter()
        .filter(|(_, property)| {
            matches!(property.kind, rollout_resources::PropertyKind::File { .. })
        })
        .map(|(name, _)| name.as_str())
        .collect();
    if properties.is_empty() {
        return Err(format!(
            "--file-is-current is for a label whose kind has a file property, and the kind of {section} ({}) has none: there is no file to record",
            definition.kind
        ));
    }
    let sections = project.resolved_sections(&environment.name);
    let value = sections
        .get(section)
        .and_then(Value::as_object)
        .and_then(|labels| labels.get(label))
        .ok_or_else(|| {
            format!("{address} is not in rollout.yml for {}, so there is no file to record: add the label with its file first", environment.name)
        })?;
    let mut files = Vec::new();
    for property in properties {
        let Some(path) = rollout_engine::get_path(value, property).and_then(Value::as_str) else {
            continue;
        };
        let sha256 = rollout_engine::file_sha256(&dir.join(path))
            .map_err(|error| format!("--file-is-current cannot read {path}: {error}"))?;
        files.push(CurrentFile {
            property: property.to_owned(),
            path: path.to_owned(),
            sha256,
        });
    }
    if files.is_empty() {
        return Err(format!(
            "--file-is-current: {address} names no file ({}), so there is nothing to record",
            definition
                .properties
                .iter()
                .filter(|(_, property)| matches!(
                    property.kind,
                    rollout_resources::PropertyKind::File { .. }
                ))
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(files)
}

/// The definition whose section an address is in, among those with an ID made of pieces.
fn piece_definition<'a>(pieced: &'a [Definition], address: &str) -> Option<&'a Definition> {
    pieced.iter().find(|definition| {
        let section = definition.section.as_deref().unwrap_or(&definition.kind);
        address
            .strip_prefix(section)
            .is_some_and(|rest| rest.starts_with('.'))
    })
}

/// The label of an address in one of the named sections, when it is in one.
fn named_label<'a>(named: &[String], address: &'a str) -> Option<&'a str> {
    named.iter().find_map(|section| {
        address
            .strip_prefix(section.as_str())
            .and_then(|rest| rest.strip_prefix('.'))
    })
}

async fn run_mv(
    args: MvArgs,
    env: &str,
    store: &impl StateStore,
    now: u64,
    named: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    for address in [&args.from, &args.to] {
        if named_label(named, address).is_some() {
            let _ = writeln!(
                err,
                "error: {address} is named by the project: its label is its name on Roblox, and moving the binding would not rename it."
            );
            return 1;
        }
    }
    let written_by = format!("rollout {}", env!("CARGO_PKG_VERSION"));
    let written_at = rfc3339_utc(now);
    let lock_owner = rollout_state::new_lock_owner(now);
    let options = RollbackOptions {
        lock_owner: &lock_owner,
        now,
        lock_seconds: 600,
        written_by: &written_by,
        written_at: &written_at,
    };
    match rollout_state::move_binding(store, &args.from, &args.to, &options).await {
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
                "error: {}",
                lock_held_message(env, &holder.owner, holder.expires_at, now)
            );
            1
        }
        Err(MoveError::Store(StoreError::LockDamaged(_))) => {
            let _ = writeln!(err, "error: {}", lock_damaged_message(env));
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
fn report_bind_error(error: BindError, env: &str, now: u64, err: &mut dyn Write) -> i32 {
    match error {
        BindError::Store(StoreError::Locked { holder }) => {
            let _ = writeln!(
                err,
                "error: {}",
                lock_held_message(env, &holder.owner, holder.expires_at, now)
            );
        }
        BindError::Store(StoreError::LockDamaged(_)) => {
            let _ = writeln!(err, "error: {}", lock_damaged_message(env));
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

/// Whether the project names `address` (`section.label`) for `environment`: its overrides count, as
/// they do for every command that reads the project.
fn address_in_project(project: &Project, environment: &Environment, address: &str) -> bool {
    let Some((section, label)) = address.split_once('.') else {
        return false;
    };
    project
        .resolved_sections(&environment.name)
        .get(section)
        .and_then(Value::as_object)
        .is_some_and(|labels| labels.contains_key(label))
}

#[allow(clippy::too_many_arguments)]
async fn run_bind(
    args: BindArgs,
    env: &str,
    store: &impl StateStore,
    now: u64,
    (named, pieced, replacing): (&[String], &[Definition], &[String]),
    (in_project, adopted): (bool, Option<&[CurrentFile]>),
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut id = args.id.clone();
    if let Some(definition) = piece_definition(pieced, &args.address) {
        if let Some(problem) = rollout_resources::id_pieces_problem(definition, &id) {
            let _ = writeln!(err, "error: {problem}.");
            return 1;
        }
        // The table in the one form the project and the plan use, whatever case it was typed in.
        if let Some(canonical) = rollout_resources::canonical_id(definition, &id) {
            id = canonical;
        }
    }
    if let Some(label) = named_label(named, &args.address)
        && args.id != label
    {
        let _ = writeln!(
            err,
            "error: {} is named by the project: its ID is its label. Bind it as rollout state bind {} {label}.",
            args.address, args.address
        );
        return 1;
    }
    let written_by = format!("rollout {}", env!("CARGO_PKG_VERSION"));
    let written_at = rfc3339_utc(now);
    let lock_owner = rollout_state::new_lock_owner(now);
    let options = write_options(now, &written_by, &written_at, &lock_owner);
    // Binding over a binding is replacing it, and the old item stays on Roblox with nothing to
    // remember it by: only `--force` does it.
    let files: Vec<(String, String)> = adopted
        .unwrap_or_default()
        .iter()
        .map(|file| (file.property.clone(), file.sha256.clone()))
        .collect();
    let kind = rollout_state::BindKind {
        settles_records: replacing.iter().any(|section| {
            args.address
                .strip_prefix(section.as_str())
                .is_some_and(|rest| rest.starts_with('.'))
        }),
    };
    let result = rollout_state::bind_binding_as(
        store,
        &args.address,
        &id,
        &files,
        (args.force, kind),
        &options,
    )
    .await;
    match result {
        Ok(bound) => {
            let _ = writeln!(
                out,
                "Bound {} to {} in state for {env}. Add it to rollout.yml, then run rollout plan to see how it differs.",
                args.address, bound.id
            );
            if let Some(old) = &bound.previous_id
                && bound.kept_old.is_none()
                && bound.kept_new.is_none()
            {
                let _ = writeln!(
                    out,
                    "Replaced the binding to {old}: that item is still on Roblox, and rollout no longer manages it."
                );
            }
            // Only with `--force`: without it the bind was refused.
            if let Some(other) = &bound.shared_with {
                if rollout_state::is_record_address(other) {
                    let _ = writeln!(
                        out,
                        "{other} is a record that holds {} too: the plan holds a record while a label is bound to its ID, so nothing removes the item. Forget the record with rollout state unbind {other} when it is not needed.",
                        bound.id
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "{other} is bound to {} too: both addresses now stand for one item, so taking either out of rollout.yml removes the item the other still wants.",
                        bound.id
                    );
                }
            }
            for record in &bound.settled_dropped {
                let _ = writeln!(
                    out,
                    "{record} is forgotten: {} is bound to {}, so nothing removes it.",
                    args.address, bound.id
                );
            }
            if bound.cleared_pending {
                let _ = writeln!(
                    out,
                    "The create of {} that a run started and did not record is cleared.",
                    args.address
                );
            }
            // What the create that was started sent is the new item's now.
            if !bound.carried_files.is_empty() {
                let _ = writeln!(
                    out,
                    "The file the create sent ({}) is recorded as {}'s, so the next plan does not upload it again.",
                    bound.carried_files.join(", "),
                    bound.id
                );
            }
            // The label was bound back to the old item of a replacement a record kept.
            if !bound.restored_files.is_empty() {
                let _ = writeln!(
                    out,
                    "The file record {} had for it ({}) is put back on {}, and the record of the replacement is settled.",
                    bound.id,
                    bound.restored_files.join(", "),
                    args.address
                );
            }
            if let (Some(record), Some(new)) = (&bound.kept_new, &bound.previous_id) {
                let _ = writeln!(
                    out,
                    "{new}, the item that replaced it, is recorded as {record}: the next plan removes it, as it removes any item the project does not have. To keep it on Roblox instead, run rollout state unbind {record}."
                );
            }
            // What `--file-is-current` recorded.
            if let Some(adopted) = adopted
                && !bound.adopted_files.is_empty()
            {
                let named: Vec<String> = adopted
                    .iter()
                    .filter(|file| bound.adopted_files.contains(&file.property))
                    .map(|file| format!("{}: {}", file.property, file.path))
                    .collect();
                let _ = writeln!(
                    out,
                    "Recorded the file the project names now ({}) as {}'s own, so the next plan has no change for it and uploads nothing. Roblox's identity for it was not read: the next apply reads it from Roblox and records it, and the plan compares it as usual after that.",
                    named.join(", "),
                    bound.id
                );
            }
            if let (Some(record), Some(old)) = (&bound.kept_old, &bound.previous_id) {
                let _ = writeln!(
                    out,
                    "{old}, the item that was replaced, is recorded as {record}: the next plan removes it once {} is approved. To keep it on Roblox instead, run rollout state unbind {record}.",
                    bound.id
                );
            }
            0
        }
        Err(error) => report_bind_error(error.with_address_in_project(in_project), env, now, err),
    }
}

async fn run_unbind(
    args: UnbindArgs,
    env: &str,
    store: &impl StateStore,
    now: u64,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let written_by = format!("rollout {}", env!("CARGO_PKG_VERSION"));
    let written_at = rfc3339_utc(now);
    let lock_owner = rollout_state::new_lock_owner(now);
    let options = write_options(now, &written_by, &written_at, &lock_owner);
    match rollout_state::unbind_binding(store, &args.address, &options).await {
        Ok(forgot) if forgot.id.is_empty() && forgot.cleared_pending => {
            let _ = writeln!(
                out,
                "Cleared the create of {} that a run started and did not record, in state for {env}. Nothing on Roblox was changed. The next plan offers to create it again if rollout.yml still names it.",
                args.address
            );
            0
        }
        Ok(forgot) => {
            let _ = writeln!(
                out,
                "Forgot {} (was {}) in state for {env}. Nothing on Roblox was changed.",
                args.address, forgot.id
            );
            0
        }
        Err(error) => report_bind_error(error, env, now, err),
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

#[cfg(test)]
#[path = "datastore_tests.rs"]
mod datastore_tests;

#[cfg(test)]
#[path = "state_race_tests.rs"]
mod state_race_tests;
