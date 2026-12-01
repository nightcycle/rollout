//! `rollout spec status`: identify the embedded document and available overlays.

use std::io::Write;
use std::path::PathBuf;

use clap::{Args, Subcommand};
use rollout_overlay::Origin;
use rollout_spec::Spec;
use serde_json::{Value, json};

#[derive(Debug, Args)]
pub struct SpecArgs {
    #[command(subcommand)]
    command: SpecCommand,
}

#[derive(Debug, Subcommand)]
enum SpecCommand {
    /// Show the pinned Roblox API document and overlay counts. Needs no project file.
    Status(StatusArgs),
}

#[derive(Debug, Args)]
struct StatusArgs {
    /// The project directory, which may hold a patches directory.
    #[arg(long, value_name = "DIR", default_value = ".")]
    project: PathBuf,
    /// Print one JSON object on stdout.
    #[arg(long)]
    json: bool,
}

pub(crate) fn run(args: SpecArgs, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let SpecCommand::Status(args) = args.command;
    match status(args, out) {
        Ok(()) => 0,
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            1
        }
    }
}

fn status(args: StatusArgs, out: &mut dyn Write) -> Result<(), String> {
    // Report the document this build carries; patches must not change these counts.
    let spec = Spec::embedded().map_err(|error| error.to_string())?;
    let pin: Value = serde_json::from_str(crate::PIN).map_err(|error| error.to_string())?;
    let commit = pin_string(&pin, "commit")?;
    let committed_at = pin_string(&pin, "committed_at")?;
    let date = committed_at
        .split_once('T')
        .map_or(committed_at, |(date, _)| date);
    let sha256 = pin_string(&pin, "sha256")?;
    let builtin = rollout_overlay::builtin()
        .map_err(|error| error.to_string())?
        .len();
    let project = rollout_overlay::load_dir(&args.project.join("patches"), Origin::Project)
        .map_err(|error| error.to_string())?
        .len();

    let text = if args.json {
        serde_json::to_string_pretty(&json!({
            "commit": commit,
            "date": date,
            "sha256": sha256,
            "operations": spec.len(),
            "rawOperations": spec.raw_operation_count(),
            "overlays": { "builtin": builtin, "project": project },
        }))
        .map_err(|error| error.to_string())?
    } else {
        format!(
            "Roblox OpenAPI document\n  commit:      {} ({date})\n  operations:  {} ({} before merging duplicates)\n  overlays:    {builtin} built-in, {project} project",
            commit.chars().take(12).collect::<String>(),
            grouped_count(spec.len()),
            grouped_count(spec.raw_operation_count()),
        )
    };
    writeln!(out, "{text}").map_err(|error| format!("cannot write status: {error}"))
}

fn pin_string<'a>(pin: &'a Value, field: &str) -> Result<&'a str, String> {
    pin.get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("embedded spec pin has no non-empty string `{field}`"))
}

fn grouped_count(count: usize) -> String {
    let digits = count.to_string();
    let mut formatted = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            formatted.push(',');
        }
        formatted.push(digit);
    }
    formatted
}

#[cfg(test)]
#[path = "spec_tests.rs"]
mod tests;
