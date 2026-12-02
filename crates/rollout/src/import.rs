//! `rollout import`: build or extend a project from a live experience.
//! Reads resource values from Roblox; writes `rollout.yml`, downloads and the selected state store.

use std::io::Write;
use std::path::{Path, PathBuf};

use clap::Args;
use rollout_client::Credentials;
use rollout_engine::import::{AdditionalImport, import_overrides, is_additional_import};
use rollout_engine::{
    AuthMode, Environment, ImportInput, ImportOptions, ImportResult, ImportedFile, LockSeen,
    Project, Staging, apply_to_state, import_staged, leaves_for, merge_into_sections_for,
    remove_stale_staging, see_lock,
};
use rollout_http::{Clock, Transport};
use rollout_resources::Definition;
use rollout_state::{SeenLock, StateStore, StoreError, acquire_lock_over, release_lock};
use serde_json::Map;

use crate::api::print_warnings;
use crate::context::{build_context, read_project};

#[derive(Debug, Args)]
pub struct ImportArgs {
    /// The project directory, which holds rollout.yml.
    #[arg(long, value_name = "DIR", default_value = ".")]
    project: PathBuf,
    /// The environment to import into, and whose state to write.
    #[arg(long, value_name = "NAME")]
    env: String,
    /// The experience's universe ID. Required when the environment is not in rollout.yml yet.
    #[arg(long, value_name = "ID")]
    universe: Option<String>,
    /// Do not download file properties; report them as skipped.
    #[arg(long)]
    no_files: bool,
    /// Replace files that already exist at the target path.
    #[arg(long)]
    overwrite_files: bool,
}

/// How long import holds the state lock for its two writes, in seconds. It writes a file and saves
/// state, which takes no time; the lock is released as soon as they are done.
const LOCK_SECONDS: u64 = 600;

pub(crate) async fn run<T: Transport, C: Clock>(
    args: ImportArgs,
    credentials: Credentials,
    transport: T,
    clock: C,
    now: &dyn Fn() -> u64,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if crate::bad_universe(args.universe.as_deref(), err) {
        return crate::EXIT_USAGE;
    }
    match run_inner(args, credentials, transport, clock, now, out, err).await {
        Ok(()) => 0,
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            1
        }
    }
}

async fn run_inner<T: Transport, C: Clock>(
    args: ImportArgs,
    credentials: Credentials,
    transport: T,
    clock: C,
    now: &dyn Fn() -> u64,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), String> {
    if let Some(universe) = &args.universe
        && (universe.is_empty() || !universe.chars().all(|c| c.is_ascii_digit()))
    {
        return Err(format!(
            "--universe must be a string of digits, got `{universe}`"
        ));
    }
    let (mut project, environment, project_is_new, environment_is_new) = resolve_project(&args)?;

    let mut context = build_context(
        &args.project,
        &project,
        environment,
        credentials,
        transport,
        clock,
        err,
    )
    .await?;

    // Import writes state and the project file, so it is a writer like the others: it looks at the
    // lock before it reads Roblox, as `rollout apply` does, and stops if another run holds it. An
    // apply that is running would find its next save of state refused once import had saved. The
    // state was read above, so a run that saves state after this sees its lock here, or has moved
    // the state, which import finds when it holds the lock (below) and refuses to write over.
    let seen = see_lock(&context.client, &context.store).await;
    let name = context.environment.name.clone();
    match &seen {
        LockSeen::Held { owner, expires_at } => {
            return Err(crate::apply::another_apply_is_running(
                &name,
                owner,
                *expires_at,
                now(),
            ));
        }
        LockSeen::Damaged => return Err(crate::state::lock_damaged_message(&name)),
        LockSeen::Unreadable(reason) => {
            return Err(format!("could not read the state lock: {reason}"));
        }
        LockSeen::Free | LockSeen::Expired { .. } => {}
    }

    let input = ImportInput {
        definitions: &context.definitions,
        universe: &context.environment.universe,
        project_dir: &context.dir,
        state: &context.state,
        options: ImportOptions {
            download_files: !args.no_files,
            overwrite_files: args.overwrite_files,
        },
    };
    // Files import downloads go to a folder of this run's own, and are moved into the project only
    // once the state has been checked under the lock, just before `rollout.yml` is written: an
    // import that stops before then leaves nothing on disk, as it says. The folder is removed when
    // `staging` is dropped, which is when this function ends, however it ends. One that a killed
    // import left more than a day ago is removed now; a younger one may belong to an import that is
    // running, and is left alone ("Import checks that state has not moved" in `docs/06`).
    let started = now();
    remove_stale_staging(&context.dir, started);
    let owner = rollout_state::new_lock_owner(started);
    let staging = Staging::new(&context.dir, started, &owner);
    // An environment added to a project that already describes another is imported into its own
    // overrides; the shared sections are left alone.
    let additional = !project_is_new && is_additional_import(&project, &context.environment.name);
    let (result, added) = if additional {
        let resolved = project.resolved_sections(&context.environment);
        let result = import_staged(
            &context.client,
            &input,
            Some(&resolved),
            Some(&AdditionalImport {
                environment: &context.environment.name,
                sections: &resolved,
            }),
            &staging,
        )
        .await
        .map_err(|error| error.to_string())?;
        let update = import_overrides(
            &context.definitions,
            &project,
            &context.environment,
            &result,
        );
        if !update.written.is_empty()
            && let Some(target) = project
                .environments
                .iter_mut()
                .find(|candidate| candidate.name == context.environment.name)
        {
            target.overrides = Some(update.overrides);
        }
        (result, update.written)
    } else {
        // An existing project names items Roblox cannot list; import reads those too.
        let result = if project_is_new {
            import_staged(&context.client, &input, None, None, &staging).await
        } else {
            let resolved = project.resolved_sections(&context.environment);
            import_staged(&context.client, &input, Some(&resolved), None, &staging).await
        }
        .map_err(|error| error.to_string())?;
        let added = merge_into_sections_for(
            &context.definitions,
            &mut project.sections,
            &result.sections,
        );
        (result, added)
    };
    let write_yml = project_is_new || environment_is_new || !added.is_empty();

    // The lock is taken for the writes, and for nothing before them: Roblox is read without it. If
    // the lock was seen expired, it is taken over only as the record that was seen. Nothing has been
    // written yet, so a lock that is not to be had stops the import with nothing changed.
    let over = match &seen {
        LockSeen::Expired { owner, expires_at } => Some(SeenLock {
            owner,
            expires_at: *expires_at,
        }),
        _ => None,
    };
    if let Err(error) = acquire_lock_over(
        &context.store,
        &owner,
        now(),
        LOCK_SECONDS,
        Some("import"),
        over,
    )
    .await
    {
        return Err(match error {
            StoreError::Locked { holder } => {
                crate::state::lock_held_message(&name, &holder.owner, holder.expires_at, now())
            }
            StoreError::LockMoved { owner, expires_at } => format!(
                "the state lock changed after this import began (it was {owner}'s, expired at {}). Nothing was written. Run rollout import again.",
                rfc3339_utc(expires_at)
            ),
            StoreError::LockDamaged(_) => crate::state::lock_damaged_message(&name),
            other => format!("could not take the state lock: {other}"),
        });
    }

    // The state is looked at again, under the lock and before anything is written: what import
    // read of Roblox, and the labels it chose, were made from the state as it was read at the
    // start, and another job's apply may have saved it since. Then both writes are made, and the
    // lock is released whichever way it all ends.
    let written = match check_state_unmoved(&context, &name).await {
        // The check has passed: the files come out of the staging folder into the project, then
        // `rollout.yml` and the state are written. A file that cannot be put in place stops the
        // import before anything else is written.
        Ok(()) => match staging.place(&context.dir, &result.files, args.overwrite_files) {
            Ok(()) => {
                write_under_the_lock(
                    &mut context,
                    &project,
                    &args.project,
                    &result,
                    write_yml,
                    &name,
                )
                .await
            }
            Err(message) => Err(format!("{message}. Nothing was written.")),
        },
        Err(message) => Err(message),
    };
    match release_lock(&context.store, &owner).await {
        Ok(true) => {}
        Ok(false) => {
            let _ = writeln!(
                err,
                "warning: the state lock was no longer held by this import when it ended"
            );
        }
        Err(error) => {
            let _ = writeln!(
                err,
                "warning: could not release the state lock: {error}. If it stays, run rollout state unlock --env {name} --force"
            );
        }
    }
    written?;

    print_report_for(
        &Report {
            environment: &context.environment,
            definitions: &context.definitions,
            result: &result,
            added: added.len(),
            yml_written: write_yml,
        },
        additional,
        out,
    );
    print_warnings(&result.warnings, err);
    Ok(())
}

/// What import says when the stored state is not the version it read at the start. Nothing has
/// been written: this is said before the first write.
fn state_moved_message(name: &str) -> String {
    format!(
        "state for {name} changed while this import was reading Roblox (someone else saved it). Nothing was written; run rollout import again."
    )
}

/// What import says when its save of the state is refused as stale although the check under the lock
/// found the state as it was read: another writer got in between the two. `rollout.yml` may have
/// been written by then, and then it holds labels that state does not bind. Import's labels were
/// chosen from the state as it was read, so one of them can be for an item that the other writer's
/// state binds under another label, and the next plan would create that item a second time. Saying
/// "run import again" and no more would leave that to be found out.
fn saved_since_message(name: &str, yml_written: bool) -> String {
    let cause = format!(
        "another run saved the state for {name} after this import checked it, so state was not written."
    );
    if yml_written {
        format!(
            "{cause} rollout.yml was written. Before running rollout import again, compare the labels import added to rollout.yml with the bindings in state (rollout state show --env {name}), and remove a label for an item that state binds under another label: the next plan would create that item again."
        )
    } else {
        format!("{cause} rollout.yml was not changed. Run rollout import again.")
    }
}

/// Checks, under the lock and before anything is written, that the stored state is still the
/// version import read at the start (or still absent, if it read none), as `apply` does before it
/// sends anything. If it is not, another job saved it while import was reading Roblox, and what
/// import is about to write was made without that save: the error says nothing was written.
async fn check_state_unmoved<T: Transport, C: Clock>(
    context: &crate::context::Context<T, C>,
    name: &str,
) -> Result<(), String> {
    match context.store.read().await {
        Ok(stored) => {
            let found = stored.as_ref().map(|versioned| versioned.version.as_str());
            if found == context.state_version.as_deref() {
                Ok(())
            } else {
                Err(state_moved_message(name))
            }
        }
        Err(error) => Err(format!(
            "could not read the state to check it before writing: {error}. Nothing was written."
        )),
    }
}

/// Write `rollout.yml` when it changes, and save the state, under the lock the caller holds, after
/// it has checked that the state has not moved ([`check_state_unmoved`]). The save is conditional
/// on the version of the state that was read, so a save that was made since is not overwritten.
async fn write_under_the_lock<T: Transport, C: Clock>(
    context: &mut crate::context::Context<T, C>,
    project: &Project,
    project_dir: &Path,
    result: &ImportResult,
    write_yml: bool,
    name: &str,
) -> Result<(), String> {
    if write_yml {
        let text = project.to_yaml_string().map_err(|e| e.to_string())?;
        write_atomically(&project_dir.join("rollout.yml"), &text)
            .map_err(|e| format!("cannot write rollout.yml: {e}"))?;
    }

    apply_to_state(&mut context.state, result);
    context.state.stamp(
        &format!("rollout {}", env!("CARGO_PKG_VERSION")),
        &now_rfc3339(),
    );
    let written = context
        .store
        .write(&context.state, context.state_version.as_deref())
        .await;
    if let Err(error) = written {
        let cause = match error {
            // The check under the lock found the state as it was read, and it has been saved since.
            StoreError::Conflict { .. } => return Err(saved_since_message(name, write_yml)),
            other => format!("cannot write state: {other}"),
        };
        let yml = if write_yml {
            "rollout.yml was written"
        } else {
            "rollout.yml was not changed"
        };
        return Err(format!("{cause} ({yml}; state for {name} was not written)"));
    }
    Ok(())
}

/// The project to extend and the environment to import into, with whether the
/// project file and the environment are new.
fn resolve_project(args: &ImportArgs) -> Result<(Project, Environment, bool, bool), String> {
    let new_environment = |universe: &str| Environment {
        name: args.env.clone(),
        universe: universe.to_owned(),
        branches: Vec::new(),
        overrides: None,
    };
    let Some(mut project) = read_project(&args.project)? else {
        let Some(universe) = &args.universe else {
            return Err(format!(
                "no rollout.yml in {}; pass --universe <id> to start a new project",
                args.project.display()
            ));
        };
        let environment = new_environment(universe);
        let project = Project {
            environments: vec![environment.clone()],
            auth: AuthMode::default(),
            state: Default::default(),
            sections: Map::new(),
        };
        return Ok((project, environment, true, true));
    };
    if let Some(environment) = project.environment(&args.env) {
        if let Some(universe) = &args.universe
            && *universe != environment.universe
        {
            return Err(format!(
                "--universe {universe} does not match universe {} of environment `{}` in rollout.yml",
                environment.universe, args.env
            ));
        }
        let environment = environment.clone();
        return Ok((project, environment, false, false));
    }
    let Some(universe) = &args.universe else {
        return Err(format!(
            "environment `{}` is not in rollout.yml; pass --universe <id> to add it",
            args.env
        ));
    };
    let environment = new_environment(universe);
    project.environments.push(environment.clone());
    Ok((project, environment, false, true))
}

/// Writes to a temporary file in the same directory, then renames it into place.
fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
}

struct Report<'a> {
    environment: &'a Environment,
    definitions: &'a [Definition],
    result: &'a ImportResult,
    added: usize,
    yml_written: bool,
}

fn plural(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        format!("{count} {one}")
    } else {
        format!("{count} {many}")
    }
}

/// The report of a first import.
#[cfg(test)]
fn print_report(report: &Report<'_>, out: &mut dyn Write) {
    print_report_for(report, false, out);
}

/// The report. For an additional import (`additional`), the values went into the environment's
/// overrides, and the closing line says so.
fn print_report_for(report: &Report<'_>, additional: bool, out: &mut dyn Write) {
    let result = report.result;
    let _ = writeln!(
        out,
        "rollout import: {} (universe {})",
        report.environment.name, report.environment.universe
    );
    let _ = writeln!(out);
    for definition in report.definitions {
        let section = definition.section.as_deref().unwrap_or(&definition.kind);
        if definition.singleton {
            let count = result
                .sections
                .get(section)
                .map_or(0, |value| leaves_for(definition, value).len());
            let _ = writeln!(
                out,
                "{section}: {}",
                plural(count, "property", "properties")
            );
            continue;
        }
        let prefix = format!("{section}.");
        let labels: Vec<&str> = result
            .bindings
            .iter()
            .filter_map(|binding| binding.address.strip_prefix(&prefix))
            .collect();
        // A kind that could not be listed is not the same as a kind with nothing in it. A kind
        // Roblox cannot list still has the items state already holds, which import reads.
        let not_listed = result
            .skipped
            .iter()
            .any(|skipped| skipped.property.is_none() && skipped.address == section);
        if !labels.is_empty() {
            let _ = writeln!(out, "{section}: {} ({})", labels.len(), labels.join(", "));
        } else if definition.list.is_none() && definition.id_is_label() {
            let _ = writeln!(
                out,
                "{section}: none named (Roblox cannot list these; name one in rollout.yml)"
            );
        } else if definition.list.is_none() {
            // Not a failure: there is nothing to list. Say it here, not among the skips.
            let _ = writeln!(
                out,
                "{section}: none in state (Roblox cannot list these; adopt one with rollout state bind)"
            );
        } else if not_listed {
            let _ = writeln!(out, "{section}: skipped");
        } else {
            let _ = writeln!(out, "{section}: none");
        }
    }
    let _ = writeln!(out);
    // In an additional import a file the same as the one the project already names is not kept.
    let own_folder = format!("assets/{}/", report.environment.name);
    let kept = |file: &ImportedFile| !additional || file.path.starts_with(&own_folder);
    if !result.files.is_empty() {
        let _ = writeln!(
            out,
            "Files: {} downloaded",
            result.files.iter().filter(|file| kept(file)).count()
        );
        for file in &result.files {
            let note = if !kept(file) {
                " (identical to the file already in the project; no copy kept)"
            } else if file.lossy {
                " (thumbnail copy)"
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "  {}.{} -> {}{note}",
                file.address, file.property, file.path
            );
        }
        let _ = writeln!(out);
    }
    // A kind Roblox cannot list is reported on its own line above, not as something skipped.
    let unlistable: Vec<&str> = report
        .definitions
        .iter()
        .filter(|definition| !definition.singleton && definition.list.is_none())
        .map(|definition| definition.section.as_deref().unwrap_or(&definition.kind))
        .collect();
    let skipped: Vec<_> = result
        .skipped
        .iter()
        .filter(|skipped| {
            !(skipped.property.is_none() && unlistable.contains(&skipped.address.as_str()))
        })
        .collect();
    if !skipped.is_empty() {
        let _ = writeln!(out, "Skipped: {}", skipped.len());
        for skipped in skipped {
            match &skipped.property {
                Some(property) => {
                    let _ = writeln!(out, "  {}.{property}: {}", skipped.address, skipped.reason);
                }
                None => {
                    let _ = writeln!(out, "  {}: {}", skipped.address, skipped.reason);
                }
            }
        }
        let _ = writeln!(out);
    }
    // What import wrote that is not what Roblox reports now. Each property is brought in, so these
    // are no skips: a value Roblox has queued is written instead of the one it has.
    if !result.notes.is_empty() {
        let _ = writeln!(out, "Notes: {}", result.notes.len());
        for note in &result.notes {
            let _ = writeln!(out, "  {}.{}: {}", note.address, note.property, note.text);
        }
        let _ = writeln!(out);
    }
    let name = &report.environment.name;
    if additional {
        if report.added > 0 {
            let _ = writeln!(
                out,
                "Wrote rollout.yml ({} added under environments.{name}.overrides; the shared sections were not changed) and state for {name}.",
                plural(report.added, "value", "values")
            );
        } else {
            let _ = writeln!(out, "rollout.yml already describes {name}; nothing added.");
            let _ = writeln!(out, "Wrote state for {name}.");
        }
    } else if report.yml_written {
        let _ = writeln!(
            out,
            "Wrote rollout.yml ({}) and state for {name}.",
            plural(report.added, "value added", "values added")
        );
    } else {
        let _ = writeln!(
            out,
            "Wrote state for {name}. rollout.yml was left untouched: nothing to add."
        );
    }
}

/// The current UTC time as RFC 3339, e.g. `2026-12-01T10:00:00Z`.
fn now_rfc3339() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    rfc3339_utc(seconds)
}

/// Seconds since the Unix epoch as an RFC 3339 UTC timestamp.
pub(crate) fn rfc3339_utc(seconds: u64) -> String {
    rollout_state::rfc3339_utc(seconds)
}

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;
