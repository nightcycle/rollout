//! `rollout import`: build or extend a project from a live experience.
//! Reads resource values from Roblox; writes `rollout.yml`, downloads and the selected state store.

use std::io::Write;
use std::path::{Path, PathBuf};

use clap::Args;
use rbx_web::client::Credentials;
use rbx_web::http::{Clock, Transport};
use rollout_engine::import::{AdditionalImport, import_overrides_over, is_additional_import};
use rollout_engine::{
    AuthMode, ChosenFragment, Environment, ImportInput, ImportOptions, ImportResult, ImportedFile,
    LockSeen, Placed, Project, SectionInclude, Staging, apply_to_state, import_staged, leaves_for,
    merge_into_written_for, remove_stale_staging, see_lock,
};
use rollout_resources::Definition;
use rollout_state::{SeenLock, StateStore, StoreError, acquire_lock_over, release_lock};
use serde_json::Map;

use crate::context::{build_context, parse_project, read_project_bytes};
use crate::state_store::SaveFailure;
use rbx_web_cli::api::print_warnings;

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

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run<T: Transport, C: Clock>(
    args: ImportArgs,
    lookup: &dyn Fn(&str) -> Option<String>,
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
    match run_inner(args, lookup, credentials, transport, clock, now, out, err).await {
        Ok(()) => 0,
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            1
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_inner<T: Transport, C: Clock>(
    args: ImportArgs,
    lookup: &dyn Fn(&str) -> Option<String>,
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
    // What `rollout.yml` holds as import reads it, byte for byte. Before import writes the file it
    // checks that this is still what is there, so that an import of another environment, or an edit,
    // made while this one reads Roblox is not written over.
    let yml_before = read_project_bytes(&args.project)?;
    let (mut project, environment, project_is_new, environment_is_new) =
        resolve_project(&args, yml_before.as_deref())?;

    // `project` is `rollout.yml` as it is written, `$include`s and all, and is what import writes
    // back. The context reads the fragments too, and holds the project as the commands see it:
    // that is what import compares Roblox with, and what it must not copy into `rollout.yml`.
    let mut context = build_context(
        &args.project,
        &project,
        environment,
        lookup,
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
        other_tables: &context.other_tables,
        unknown_tables: &context.unknown_tables,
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
    // overrides; the shared sections are left alone. What the project says is what it says with its
    // fragments in (`context.sections`, and `context.resolved` before the overrides).
    let additional =
        !project_is_new && is_additional_import(&context.resolved, &context.environment.name);
    // The resources of a fragment that import would have added something to, and left as they are.
    let mut left_alone: Vec<String> = Vec::new();
    // What import says of each label it added that a fragment may hold under other variables.
    let held: Vec<String>;
    let (result, added) = if additional {
        let result = import_staged(
            &context.client,
            &input,
            Some(&context.sections),
            Some(&AdditionalImport {
                environment: &context.environment.name,
                sections: &context.sections,
            }),
            &staging,
        )
        .await
        .map_err(|error| {
            crate::plan::engine_message(
                &error,
                &context.origins,
                &context.environment,
                &context.dir,
            )
        })?;
        // What differs goes into the environment's overrides, in `rollout.yml`, which apply on top of
        // a resource by its address whichever file it came from.
        // The update starts from the overrides as they are written, so that one that names a `$json`
        // file keeps its map: import never writes a value in its place, as it writes none into a file.
        let written_overrides = project
            .environments
            .iter()
            .find(|candidate| candidate.name == context.environment.name)
            .and_then(|candidate| candidate.overrides.clone());
        let update = import_overrides_over(
            &context.definitions,
            &context.resolved,
            (&context.environment, written_overrides.as_ref()),
            &result,
        );
        // A group import left as it was, because Roblox's empty group cannot be written over a `$json` map: said, so
        // that the person writes it by hand.
        left_alone.clone_from(&update.notes);
        if !update.written.is_empty()
            && let Some(target) = project
                .environments
                .iter_mut()
                .find(|candidate| candidate.name == context.environment.name)
        {
            target.overrides = Some(update.overrides);
        }
        let mut said = held_back(
            &update.new_labels,
            &context.section_includes,
            Wrote::Overrides(&context.environment.name),
        );
        // And each resource of a fragment that it wrote overrides for, when a path that names a
        // variable chose the fragment's file.
        said.extend(held_to_values(
            &context.origins.chosen_among(&update.written),
            &context.environment.name,
        ));
        held = said;
        (result, update.written)
    } else {
        // An existing project names items Roblox cannot list; import reads those too.
        let result = if project_is_new {
            import_staged(&context.client, &input, None, None, &staging).await
        } else {
            import_staged(
                &context.client,
                &input,
                Some(&context.sections),
                None,
                &staging,
            )
            .await
        }
        .map_err(|error| {
            crate::plan::engine_message(
                &error,
                &context.origins,
                &context.environment,
                &context.dir,
            )
        })?;
        // What goes into `rollout.yml` is what it holds itself: a resource that came from a
        // fragment is left as it is, and said so. Import never writes into a fragment, and never
        // copies one into `rollout.yml`, where it would be defined twice.
        let merged = merge_into_written_for(
            &context.definitions,
            &mut project.sections,
            &context.resolved.sections,
            &context.origins,
            &result.sections,
        );
        left_alone = merged
            .left_alone
            .iter()
            .map(|left| {
                format!(
                    "{} comes from {}; import left it as it is",
                    left.address, left.path
                )
            })
            .collect();
        held = held_back(
            &merged.new_labels,
            &context.section_includes,
            Wrote::RolloutYml,
        );
        (result, merged.added)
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
    // start, and another job's apply may have saved it since. Then the writes are made, and the
    // lock is released whichever way it all ends.
    let written = match check_state_unmoved(&context, &name).await {
        // The check has passed: the files come out of the staging folder into the project, then
        // `rollout.yml` and the state are written. A stop after the first file is moved puts the
        // project back where that is safe, and says what it could not.
        Ok(()) => {
            let writes = Writes {
                project: &project,
                project_dir: &args.project,
                result: &result,
                write_yml,
                overwrite_files: args.overwrite_files,
                yml_before: yml_before.as_deref(),
            };
            write_under_the_lock(&mut context, &staging, &writes, &name).await
        }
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

    // What the store found out about its own save that the person should hear: a save that looked as
    // if it had failed was found to have been made.
    for note in context.store.take_notes() {
        let _ = writeln!(err, "note: {note}");
    }

    // A kind read on request that the project did not ask for was not read, and is not said. The import has been
    // through the project's `observe` already: a name it refused stopped it before here.
    let asked = rollout_engine::observe_requests(&context.definitions, Some(&context.sections))
        .unwrap_or_default();
    let said: Vec<Definition> = context
        .definitions
        .iter()
        .filter(|definition| {
            definition.observed.is_none()
                || rollout_engine::is_observed_now(definition, &asked)
                || let_go_of_any(&result, definition)
        })
        .cloned()
        .collect();
    print_report_for(
        &Report {
            environment: &context.environment,
            definitions: &said,
            result: &result,
            added: added.len(),
            yml_written: write_yml,
        },
        (additional, &left_alone),
        &context.notes,
        out,
    );
    for warning in &held {
        let _ = writeln!(err, "warning: {warning}");
    }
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

/// What import writes once the check under the lock has found the state where it read it.
struct Writes<'a> {
    project: &'a Project,
    project_dir: &'a Path,
    result: &'a ImportResult,
    /// Whether `rollout.yml` changes.
    write_yml: bool,
    overwrite_files: bool,
    /// What `rollout.yml` held when import read it, byte for byte; `None` when there was no file.
    yml_before: Option<&'a [u8]>,
}

/// What import says when it stops with the project as it was: the reason, then that nothing was
/// written. `then` follows (what to do next), when there is something to say.
fn nothing_written(reason: &str, then: &str) -> String {
    format!("{reason}. Nothing was written{then}")
}

/// What import says when it stops and could not put everything back: each thing that was left, with
/// its path, and that it is as import left it. A person looks at them before running import again,
/// which would skip a file that is there.
fn left_in_place(reason: &str, left: &[String]) -> String {
    format!(
        "{reason}. These could not be put back, and are as import left them: {}. Check them before running rollout import again.",
        left.join("; ")
    )
}

/// What import says when the state was not saved, and the project was put back (or was never
/// changed): a refusal is the store saying it did not save.
fn refused_save_message(error: &StoreError, name: &str) -> String {
    let cause = match error {
        // The check under the lock found the state as it was read, and it has been saved since.
        StoreError::Conflict { .. } => format!(
            "another run saved the state for {name} after this import checked it, so state was not written"
        ),
        other => format!("cannot write state: {other}"),
    };
    let then = ": rollout.yml and the downloaded files are as they were.";
    match error {
        StoreError::Conflict { .. } => {
            nothing_written(&cause, &format!("{then} Run rollout import again."))
        }
        _ => nothing_written(&cause, then),
    }
}

/// What an import that does not know whether its save was made has left in the project.
struct LeftInPlace<'a> {
    /// `rollout.yml` was written.
    yml_written: bool,
    /// The files import put in the project, each as its path from the project folder. Files it
    /// skipped because they were there are not among them.
    files: &'a [String],
}

/// What import says when the save of state failed and nobody can tell whether the state was saved:
/// the request may have reached Roblox before it failed. The files and `rollout.yml` stay, since a
/// state that was saved binds the labels they have, and putting them back would leave a state that
/// binds labels `rollout.yml` no longer has: the next plan would create the items again.
///
/// When the save was not made, import is run again, and it skips a file that is there. So the
/// message names each file this import put in place, and says to remove those first. It does not say
/// to pass `--overwrite-files`, which writes over every file import downloads, a person's own edits
/// of other files included.
fn unknown_save_message(
    error: &StoreError,
    name: &str,
    left: &LeftInPlace<'_>,
    serials: (Option<u64>, u64),
) -> String {
    let (before, after) = serials;
    let what = match (left.yml_written, !left.files.is_empty()) {
        (true, true) => {
            "rollout.yml was written and the files import downloaded are in the project; they were left there, because putting them back could leave state binding labels that rollout.yml no longer has."
        }
        (true, false) => {
            "rollout.yml was written; it was left as it is, because putting it back could leave state binding labels that rollout.yml no longer has."
        }
        (false, true) => {
            "The files import downloaded are in the project; they were left there, because putting them back could leave state binding labels that rollout.yml no longer has."
        }
        (false, false) => "rollout.yml was not changed.",
    };
    let then = match left.files {
        [] => format!("run rollout import --env {name} again"),
        [only] => format!(
            "remove the file this import put in place ({only}), which import would skip, then run rollout import --env {name} again, which downloads and records it"
        ),
        several => format!(
            "remove the files this import put in place ({}), which import would skip, then run rollout import --env {name} again, which downloads and records them",
            several.join(", ")
        ),
    };
    // The serial says whether the save was made only while nobody else has saved the state since: when
    // the entry holds a state that is not the one this import sent, it does not, and what the state
    // binds is the thing to look at.
    let check = if matches!(
        error,
        StoreError::SaveUnknown {
            another_state_stored: true,
            ..
        }
    ) {
        format!(
            "the state stored now is not the one this import sent, so its serial does not say whether this save was made. If it binds the items this import found, the save was made and nothing more is needed. If it does not, it was not made: {then}."
        )
    } else {
        let not_saved = match before {
            Some(serial) => format!("If it still shows serial {serial}"),
            None => "If it says there is no state yet".to_owned(),
        };
        format!(
            "if it shows serial {after} or later, the save was made and nothing more is needed. {not_saved}, it was not made: {then}."
        )
    };
    format!(
        "cannot write state: {error}. Whether state for {name} was saved is not known: the request may have reached Roblox before it failed. {what} Check rollout state show --env {name}: {check}"
    )
}

/// Put back what [`Staging::place`] moved. When something cannot be put back, the staging folder
/// holds the only copy of what was there, so it is kept.
fn put_back(staging: &Staging, placed: Placed) -> Vec<String> {
    let left = placed.undo();
    if !left.is_empty() {
        staging.keep();
    }
    left
}

/// Write `bytes` to `path` by way of a temporary file in the same directory, then a rename.
fn write_bytes_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
}

/// The line import puts first in the `rollout.yml` it writes ("Editor support" in `docs/guide/project-file.md`). Import
/// writes the file from data, so every comment of the old one is dropped; the schema line is the one comment that
/// keeps the editor checking the file, so it is kept. A file that starts with such a line (after a byte-order mark,
/// when it has one) keeps that line's text; a file that does not gets none; a new file gets the line `rollout init`
/// writes. The line is written as import writes everything else: UTF-8 with no byte-order mark, and the line ends in
/// `\n` whatever ended it before (`\r\n` and a lone `\r` included): the first line ends at the first `\r`, `\n`, U+0085, U+2028 or U+2029, the breaks the YAML reader knows.
pub(crate) fn schema_line_for(before: Option<&[u8]>) -> String {
    let Some(before) = before else {
        return crate::init::SCHEMA_LINE.to_owned();
    };
    let before = before.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(before);
    // The text up to the first byte that is not UTF-8. The loader refuses such a file, so in practice this is the whole
    // file; a line that such a byte cuts short is not kept. A U+FFFD written in the file is a character like any other.
    let (text, whole) = match std::str::from_utf8(before) {
        Ok(text) => (text, true),
        Err(error) => (
            std::str::from_utf8(&before[..error.valid_up_to()]).unwrap_or_default(),
            false,
        ),
    };
    // The line ends where the YAML reader ends it: at CR, LF, NEL (U+0085), LS (U+2028) or PS (U+2029).
    let (line, complete) = match text.find(is_yaml_line_break) {
        Some(end) => (&text[..end], true),
        None => (text, whole),
    };
    if complete && line.starts_with("# yaml-language-server:") {
        format!("{line}\n")
    } else {
        String::new()
    }
}

/// A character the YAML reader ends a line at. A test pins the set against the reader the project uses.
pub(crate) fn is_yaml_line_break(c: char) -> bool {
    matches!(c, '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// Put `rollout.yml` back as import read it: its bytes, or no file when there was none.
fn restore_yml(path: &Path, before: Option<&[u8]>) -> std::io::Result<()> {
    match before {
        Some(bytes) => write_bytes_atomically(path, bytes),
        None => match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        },
    }
}

/// Move the downloaded files into the project, write `rollout.yml` when it changes, and save the
/// state, under the lock the caller holds, after it has checked that the state has not moved
/// ([`check_state_unmoved`]). The save is conditional on the version of the state that was read, so
/// a save that was made since is not overwritten.
///
/// A stop after the first file was moved puts the project back, so that "Nothing was written" is
/// true: the files that were moved in are removed, a file that was moved over is put back from the
/// copy kept before, and `rollout.yml` gets its earlier bytes. That is done for a failure to write
/// `rollout.yml`, for a `rollout.yml` that is not what import read, and for a save of state that was
/// refused (the store said it did not save). It is not done for a save whose outcome is not known
/// (a transport error, a timeout): the state may have been saved, and it binds the labels that
/// `rollout.yml` and the files have. Anything that cannot be put back is named, with its path.
async fn write_under_the_lock<T: Transport, C: Clock>(
    context: &mut crate::context::Context<T, C>,
    staging: &Staging,
    writes: &Writes<'_>,
    name: &str,
) -> Result<(), String> {
    let yml_path = writes.project_dir.join("rollout.yml");
    // The text is made before anything is moved, so that a project that cannot be written stops
    // before it has changed a thing.
    let text = if writes.write_yml {
        let body = writes.project.to_yaml_string().map_err(|e| e.to_string())?;
        Some(format!("{}{body}", schema_line_for(writes.yml_before)))
    } else {
        None
    };
    let placed = match staging.place(
        writes.project_dir,
        &writes.result.files,
        writes.overwrite_files,
    ) {
        Ok(placed) => placed,
        Err(error) if error.left.is_empty() => {
            return Err(nothing_written(&error.message, "."));
        }
        Err(error) => return Err(left_in_place(&error.message, &error.left)),
    };
    // The files this import put in the project, for a message that has to name them.
    let placed_files: Vec<String> = writes
        .result
        .files
        .iter()
        .filter(|file| file.staged)
        .map(|file| file.path.clone())
        .collect();

    if let Some(text) = &text {
        // `rollout.yml` must be what import read: another import of another environment, or an
        // edit, made while this one read Roblox would otherwise be written over.
        let found = match std::fs::read(&yml_path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        };
        let stopped = match found {
            Ok(found) if found.as_deref() == writes.yml_before => None,
            Ok(_) => Some(
                "rollout.yml changed while this import ran (another import, or an edit)".to_owned(),
            ),
            Err(error) => Some(format!(
                "cannot read rollout.yml to check it before writing: {error}"
            )),
        };
        if let Some(reason) = stopped {
            let left = put_back(staging, placed);
            return Err(if left.is_empty() {
                nothing_written(&reason, "; run rollout import again.")
            } else {
                left_in_place(&reason, &left)
            });
        }
        if let Err(error) = write_bytes_atomically(&yml_path, text.as_bytes()) {
            let left = put_back(staging, placed);
            let reason = format!("cannot write rollout.yml: {error}");
            return Err(if left.is_empty() {
                nothing_written(&reason, ".")
            } else {
                left_in_place(&reason, &left)
            });
        }
    }

    let before = context.state_version.as_ref().map(|_| context.state.serial);
    apply_to_state(&mut context.state, writes.result);
    context.state.stamp(
        &format!("rollout {}", env!("CARGO_PKG_VERSION")),
        &now_rfc3339(),
    );
    let saved = context
        .store
        .write(&context.state, context.state_version.as_deref())
        .await;
    let Err(error) = saved else {
        return Ok(());
    };
    match context.store.save_failure(&error) {
        // The store said it did not save: the project goes back to what it was.
        SaveFailure::NotSaved => {
            let mut left = put_back(staging, placed);
            if text.is_some()
                && let Err(restore) = restore_yml(&yml_path, writes.yml_before)
            {
                left.push(format!(
                    "{} could not be put back ({restore}); import wrote it, and what it held before is not kept",
                    yml_path.display()
                ));
            }
            Err(if left.is_empty() {
                refused_save_message(&error, name)
            } else {
                left_in_place(&format!("cannot write state: {error}"), &left)
            })
        }
        // Nobody can say whether the state was saved: nothing is taken back.
        SaveFailure::Unknown => Err(unknown_save_message(
            &error,
            name,
            &LeftInPlace {
                yml_written: text.is_some(),
                files: &placed_files,
            },
            (before, context.state.serial),
        )),
    }
}

/// The project to extend and the environment to import into, with whether the
/// project file and the environment are new. `yml` is what `rollout.yml` holds, when there is one.
fn resolve_project(
    args: &ImportArgs,
    yml: Option<&[u8]>,
) -> Result<(Project, Environment, bool, bool), String> {
    let new_environment = |universe: &str| Environment {
        name: args.env.clone(),
        universe: universe.to_owned(),
        branches: Vec::new(),
        overrides: None,
    };
    let Some(mut project) = yml
        .map(|bytes| parse_project(&args.project, bytes))
        .transpose()?
    else {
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
            observe: Vec::new(),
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

/// Where import put the labels it added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wrote<'a> {
    /// Into the sections of `rollout.yml`.
    RolloutYml,
    /// Whole, into the overrides of this environment.
    Overrides(&'a str),
}

/// What import says of each label it added to a section that has an include which a fragment of
/// that label may be found under: `new_labels` are the addresses (`passes.gold`), `includes` every
/// include under a section, as the project was read. Import reads the project with the variables
/// of whoever runs it and finds the files that are there, so a label that a fragment defines under
/// other variables, or in another checkout, looks new to it, and what it writes then defines the
/// label a second time (in `rollout.yml`, a plan stops; in an environment's overrides, the override
/// would lie over the fragment, and the fragment's own values would stop reaching that
/// environment). Two kinds of include may hold such a label:
///
/// - one whose path names a variable, whether or not it found files in this run: under other
///   values the same path names other files (`seasonal/${SEASON}/*.pass.yml` with `SEASON=summer`
///   did not read winter's folder);
/// - an `optional` one that found nothing and names no variable: a plan run where its folder holds
///   files finds them.
///
/// Import does not refuse and does not leave the label out: a label left out while its item is
/// bound would be planned as a removal.
///
/// One message for each such label, without `warning: `, in the order of the labels.
fn held_back(new_labels: &[String], includes: &[SectionInclude], wrote: Wrote<'_>) -> Vec<String> {
    let mut said = Vec::new();
    for address in new_labels {
        let Some((section, _)) = address.split_once('.') else {
            continue;
        };
        let relevant: Vec<&SectionInclude> = includes
            .iter()
            .filter(|include| {
                include.section == section
                    && (include.names_a_variable() || include.found_nothing())
            })
            .collect();
        if relevant.is_empty() {
            continue;
        }
        // The variables the includes name, each once, and the includes that name none (each found
        // nothing, or it would not be here).
        let mut variables: Vec<&str> = Vec::new();
        for name in relevant.iter().flat_map(|include| &include.variables) {
            if !variables.contains(&name.as_str()) {
                variables.push(name);
            }
        }
        let absent: Vec<&SectionInclude> = relevant
            .iter()
            .copied()
            .filter(|include| !include.names_a_variable())
            .collect();
        // Each include as it is written, and as it was searched when its variables changed it.
        let named = |include: &SectionInclude| {
            if include.written == include.searched {
                include.written.clone()
            } else {
                format!("{} (as {})", include.written, include.searched)
            }
        };
        let listed: Vec<String> = relevant.iter().map(|include| named(include)).collect();
        let lead = match (variables.is_empty(), absent.is_empty(), relevant.len()) {
            (false, true, 1) => "an include whose path names a variable",
            (false, true, _) => "includes whose paths name variables",
            (true, false, 1) => "an optional include that found no file in this run",
            (true, false, _) => "optional includes that found no file in this run",
            _ => "includes that may find more files than this run did",
        };
        // What was written, and what comes of it if the label is a fragment's after all: after
        // "under other values" (a plan run with them) and after "where it finds files" (a plan run
        // where the include does).
        let (what, under_other_values, where_it_finds_files) = match wrote {
            Wrote::RolloutYml => (
                format!("{address} was added to rollout.yml"),
                "a plan run with those values would then stop, since a label is defined in one file"
                    .to_owned(),
                "would then stop, since a label is defined in one file".to_owned(),
            ),
            Wrote::Overrides(environment) => {
                let lies_over = format!(
                    "this override would then lie over the fragment's resource by its address, so that edits to the fragment would no longer reach {environment}"
                );
                (
                    format!("{address} was written whole into environments.{environment}.overrides"),
                    lies_over.clone(),
                    lies_over,
                )
            }
        };
        let mut text = format!("{what}, and `{section}` has {lead}: {}.", listed.join("; "));
        if !variables.is_empty() {
            text.push_str(&format!(
                " Under other values of {}, {address} may be a fragment's, and {under_other_values}.",
                quoted_names(&variables),
            ));
        }
        if !absent.is_empty() {
            if variables.is_empty() {
                let when = if absent.len() == 1 {
                    "that include"
                } else {
                    "one of them"
                };
                text.push_str(&format!(
                    " A plan run where {when} finds files may find {address} in a fragment, and {where_it_finds_files}."
                ));
            } else {
                let which = match absent.as_slice() {
                    [only] => named(only),
                    several => format!(
                        "one of {}",
                        several
                            .iter()
                            .map(|include| named(include))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                };
                text.push_str(&format!(
                    " A plan run where {which} finds files may find {address} in a fragment too."
                ));
            }
        }
        if !variables.is_empty() {
            text.push_str(" Run rollout import with the values the plan uses.");
        }
        said.push(text);
    }
    said
}

/// What import says of each resource of a fragment that an additional import wrote overrides for,
/// when the include that found the fragment's file has a path that names a variable: `chosen` are
/// those resources, with the values written for each ([`rollout_engine::Origins::chosen_among`]
/// of the values the import wrote).
///
/// Import reads the project with the variables of whoever runs it, so it compares the environment
/// with the file those values found. The plan finds another file under other values (the person's
/// `TIER` is `silver` and CI's is `gold`; both folders define the label, so import has no new label
/// to warn of), and what import wrote is the environment's to hold from then on: an override lies
/// over the fragment's resource by its address, so that edits to the fragment no longer reach the
/// environment for those values, and nothing says why. This is as true when the values are the
/// plan's, since import cannot tell, so it is said for every override written for such a resource.
///
/// Import does not refuse and does not skip the override. One message for each resource, without
/// `warning: `, in the order of the addresses.
fn held_to_values(chosen: &[ChosenFragment], environment: &str) -> Vec<String> {
    chosen
        .iter()
        .map(|resource| {
            let found_by = &resource.found_by;
            let variables: Vec<&str> = found_by.variables.iter().map(String::as_str).collect();
            let which = if variables.len() == 1 {
                "a variable"
            } else {
                "variables"
            };
            let named = if found_by.written == found_by.searched {
                found_by.written.clone()
            } else {
                format!("{} (as {})", found_by.written, found_by.searched)
            };
            // The properties are the locations inside the resource; the resource's own address, when
            // a whole one was written, stands for itself.
            let prefix = format!("{}.", resource.address);
            let properties: Vec<&str> = resource
                .locations
                .iter()
                .map(|location| location.strip_prefix(prefix.as_str()).unwrap_or(location))
                .collect();
            let properties = quoted_names(&properties);
            format!(
                "{address} comes from {fragment}, which an include whose path names {which} found: {named}. Import wrote the values of {properties} into environments.{environment}.overrides. That would hold {environment} to these values: edits to the fragment would no longer reach {environment} for {properties}. Under other values of {names} the path may find other files, and a plan run with them would read those. Run rollout import with the values the plan uses.",
                address = resource.address,
                fragment = resource.fragment,
                names = quoted_names(&variables),
            )
        })
        .collect()
}

/// Names in backticks: `` `A` ``, `` `A` and `B` ``, `` `A`, `B` and `C` ``.
fn quoted_names(names: &[&str]) -> String {
    let quoted: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    match quoted.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

struct Report<'a> {
    environment: &'a Environment,
    definitions: &'a [Definition],
    result: &'a ImportResult,
    added: usize,
    yml_written: bool,
}

/// Whether the import let go of any binding of the kind: said for a kind read on request that the project does not ask
/// for, which is otherwise left out of the report.
fn let_go_of_any(result: &ImportResult, definition: &Definition) -> bool {
    let prefix = format!(
        "{}.",
        definition.section.as_deref().unwrap_or(&definition.kind)
    );
    result
        .unbound
        .iter()
        .any(|address| address.starts_with(&prefix))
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
    print_report_for(report, (false, &[]), &[], out);
}

/// Whether import said of the section of a kind that is only observed that state binds none of its parent's items.
fn no_parent_bound(result: &ImportResult, definition: &Definition, section: &str) -> bool {
    let reason = rollout_engine::no_parent_bound_reason(
        section,
        definition.parent.as_deref().unwrap_or("item"),
    );
    result.skipped.iter().any(|skipped| {
        skipped.property.is_none() && skipped.address == section && skipped.reason == reason
    })
}

/// The report. For an additional import (`additional`), the values went into the environment's
/// overrides, and the closing line says so. `left_alone` says of each resource that came from a
/// fragment that import left it as it is: they are notes, listed after the ones import made of
/// Roblox's values. `notes` is what reading the project had to say, each as a `note:` line under the
/// heading, as a plan prints them: an `optional` include that found no file is said every time.
fn print_report_for(
    report: &Report<'_>,
    (additional, left_alone): (bool, &[String]),
    notes: &[String],
    out: &mut dyn Write,
) {
    let result = report.result;
    let _ = writeln!(
        out,
        "rollout import: {} (universe {})",
        report.environment.name, report.environment.universe
    );
    let _ = writeln!(out);
    if !notes.is_empty() {
        for note in notes {
            let _ = writeln!(out, "note: {note}");
        }
        let _ = writeln!(out);
    }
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
        // A kind that is only observed: every item is bound and none is written, and a list of them all
        // would run to hundreds of labels. The newest are under "Observed" below.
        if definition.observed.is_some() {
            // What state held of the kind and no longer shows is let go (what state keeps is what the plan shows).
            let dropped = result
                .unbound
                .iter()
                .filter(|address| address.starts_with(&prefix))
                .count();
            // A kind read on request that the project did not ask for was not read: one line, only if it let go.
            if dropped > 0
                && definition.observed.as_ref().is_some_and(|o| o.on_request)
                && !result.observed.iter().any(|o| o.section == section)
            {
                let _ = writeln!(
                    out,
                    "{section}: not asked for in observe; let go of {}",
                    plural(dropped, "binding", "bindings")
                );
                continue;
            }
            let dropped = if dropped == 0 {
                String::new()
            } else {
                format!(", {dropped} no longer shown, unbound")
            };
            if !labels.is_empty() {
                let _ = writeln!(
                    out,
                    "{section}: {} bound, none written to rollout.yml{dropped}",
                    labels.len()
                );
            } else if no_parent_bound(result, definition, section) {
                let _ = writeln!(
                    out,
                    "{section}: none (no {parent} is bound in state to list them for; adopt one with rollout state bind){dropped}",
                    parent = definition.parent.as_deref().unwrap_or("item")
                );
            } else if not_listed {
                let _ = writeln!(out, "{section}: skipped");
            } else {
                let _ = writeln!(out, "{section}: none");
            }
            continue;
        }
        // A kind whose list is made for each value the project names (a table, for a localization
        // entry) has nothing to read until the project names one: said here, not among the skips.
        let unnamed = definition
            .list
            .as_ref()
            .and_then(|list| list.scope.as_ref())
            .filter(|scope| {
                let reason = rollout_engine::unnamed_scope_reason(section, &scope.property);
                result.skipped.iter().any(|skipped| {
                    skipped.property.is_none()
                        && skipped.address == section
                        && skipped.reason == reason
                })
            });
        if !labels.is_empty() {
            let _ = writeln!(out, "{section}: {} ({})", labels.len(), labels.join(", "));
        } else if let Some(scope) = unnamed {
            let _ = writeln!(
                out,
                "{section}: none named (Roblox lists these a {property} at a time; name a {property} in rollout.yml)",
                property = scope.property
            );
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
    if !result.observed.is_empty() {
        let _ = writeln!(
            out,
            "Observed (rollout reads these and never writes them; each is bound in state, and rollout outputs lists it):"
        );
        for observation in &result.observed {
            for line in observation.lines() {
                let _ = writeln!(out, "{line}");
            }
        }
        let _ = writeln!(out);
    }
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
    // Nor is a kind whose list is made for each value the project names, when it names none.
    let unnamed: Vec<(String, String)> = report
        .definitions
        .iter()
        .filter_map(|definition| {
            let scope = definition.list.as_ref()?.scope.as_ref()?;
            let section = definition.section.as_deref().unwrap_or(&definition.kind);
            Some((
                section.to_owned(),
                rollout_engine::unnamed_scope_reason(section, &scope.property),
            ))
        })
        .collect();
    let skipped: Vec<_> = result
        .skipped
        .iter()
        .filter(|skipped| {
            // The same for a kind that is only observed and has no parent bound to list for.
            if skipped.property.is_none()
                && report.definitions.iter().any(|definition| {
                    definition.observed.is_some()
                        && definition.section.as_deref().unwrap_or(&definition.kind)
                            == skipped.address
                        && no_parent_bound(result, definition, &skipped.address)
                })
            {
                return false;
            }
            // A skip that concerns a whole kind is reported on the kind's own line when the kind has
            // none to list, or no value to list for.
            skipped.property.is_some()
                || !(unlistable.contains(&skipped.address.as_str())
                    || unnamed.iter().any(|(section, reason)| {
                        *section == skipped.address && *reason == skipped.reason
                    }))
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
    if !result.notes.is_empty() || !left_alone.is_empty() {
        let _ = writeln!(out, "Notes: {}", result.notes.len() + left_alone.len());
        for note in &result.notes {
            let _ = writeln!(out, "  {}.{}: {}", note.address, note.property, note.text);
        }
        for line in left_alone {
            let _ = writeln!(out, "  {line}");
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
