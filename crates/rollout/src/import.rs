//! `rollout import`: build or extend a project from a live experience.
//! Reads resource values from Roblox; writes `rollout.yml`, downloads and the selected state store.

use std::io::Write;
use std::path::{Path, PathBuf};

use clap::Args;
use rollout_client::Credentials;
use rollout_engine::import::{
    AdditionalImport, import_additional, import_overrides, is_additional_import,
};
use rollout_engine::{
    AuthMode, Environment, ImportInput, ImportOptions, ImportResult, ImportedFile, Project,
    apply_to_state, leaves_for, merge_into_sections_for,
};
use rollout_http::{Clock, Transport};
use rollout_resources::Definition;
use rollout_state::{StateStore, StoreError};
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

pub(crate) async fn run<T: Transport, C: Clock>(
    args: ImportArgs,
    credentials: Credentials,
    transport: T,
    clock: C,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if crate::bad_universe(args.universe.as_deref(), err) {
        return crate::EXIT_USAGE;
    }
    match run_inner(args, credentials, transport, clock, out, err).await {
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
    // An environment added to a project that already describes another is imported into its own
    // overrides; the shared sections are left alone.
    let additional = !project_is_new && is_additional_import(&project, &context.environment.name);
    let (result, added) = if additional {
        let resolved = project.resolved_sections(&context.environment);
        let result = import_additional(
            &context.client,
            &input,
            &AdditionalImport {
                environment: &context.environment.name,
                sections: &resolved,
            },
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
            rollout_engine::import(&context.client, &input).await
        } else {
            let resolved = project.resolved_sections(&context.environment);
            rollout_engine::import_in_project(&context.client, &input, &resolved).await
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
    if write_yml {
        let text = project.to_yaml_string().map_err(|e| e.to_string())?;
        write_atomically(&args.project.join("rollout.yml"), &text)
            .map_err(|e| format!("cannot write rollout.yml: {e}"))?;
    }

    apply_to_state(&mut context.state, &result);
    context.state.stamp(
        &format!("rollout {}", env!("CARGO_PKG_VERSION")),
        &now_rfc3339(),
    );
    let name = context.environment.name.clone();
    let written = context
        .store
        .write(&context.state, context.state_version.as_deref())
        .await;
    if let Err(error) = written {
        let cause = match error {
            StoreError::Conflict { .. } => {
                "another run changed the state while import was working; run `rollout import` again"
                    .to_owned()
            }
            other => format!("cannot write state: {other}"),
        };
        let yml = if write_yml {
            "rollout.yml was written"
        } else {
            "rollout.yml was not changed"
        };
        return Err(format!("{cause} ({yml}; state for {name} was not written)"));
    }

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
    let days = i64::try_from(seconds / 86_400).unwrap_or(0);
    let rest = seconds % 86_400;
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;
