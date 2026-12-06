//! Developer tasks for rollout. Run with `cargo xtask <task>`.

mod contract;
mod coverage;
mod pin;
mod reference;
mod report;
mod schema;
mod validation;

use std::{
    fs,
    io::{self, Write},
    process::ExitCode,
};

use rollout_spec::{Spec, diff};

const USAGE: &str = "Usage: cargo xtask <task>\n\nTasks:\n  contract [--spec <openapi.json>] [--patches <dir>] [--format text|json]\n  coverage [--check] [--readme <path>]\n  reference [--check] [--out <path>]\n  spec-diff <old.json> <new.json> [--format markdown|json]\n  spec-report <old.json> <new.json> --old-commit <sha> --new-commit <sha> [--format json]\n  spec-pin <new-openapi.json> --commit <sha> --committed-at <RFC3339> --fetched-at <YYYY-MM-DD> [--spec-dir <dir>]\n\nspec-diff defaults to markdown; spec-report always prints JSON. Spec differences do not cause a failure exit code. contract exits 1 for problems and 2 for invalid arguments or input. coverage --check exits 1 for stale or missing coverage blocks; coverage never inserts missing markers. reference writes the whole resource reference; --check exits 1 if it is stale or missing and never writes. schema writes the JSON Schema of rollout.yml and of each fragment form into schema/; --check exits 1 if any file is stale, missing or no longer generated, and never writes.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(report) => match writeln!(io::stdout().lock(), "{}", report.text) {
            Ok(()) => ExitCode::from(report.exit_code),
            Err(error) => {
                let _ = writeln!(io::stderr().lock(), "Could not write report: {error}");
                ExitCode::from(2)
            }
        },
        Err(message) => {
            let _ = writeln!(io::stderr().lock(), "{message}");
            ExitCode::from(2)
        }
    }
}

#[derive(Debug)]
struct TaskOutput {
    text: String,
    exit_code: u8,
}

fn run(args: &[String]) -> Result<TaskOutput, String> {
    let text = match args.first().map(String::as_str) {
        None => Ok(USAGE.to_owned()),
        Some("--help" | "-h") if args.len() == 1 => Ok(USAGE.to_owned()),
        Some("contract" | "coverage" | "reference" | "schema" | "spec-report" | "spec-pin") if matches!(&args[1..], [help] if help == "--help" || help == "-h") => {
            Ok(USAGE.to_owned())
        }
        Some("contract") => return contract::run(&args[1..]),
        Some("coverage") => return coverage::run(&args[1..]),
        Some("reference") => return reference::run(&args[1..]),
        Some("schema") => return schema::run(&args[1..]),
        Some("spec-diff") => spec_diff(&args[1..]),
        Some("spec-report") => report::run(&args[1..]),
        Some("spec-pin") => pin::run(&args[1..]),
        Some(task) => Err(format!(
            "Unknown task or invalid arguments: {task}\n\n{USAGE}"
        )),
    }?;
    Ok(TaskOutput { text, exit_code: 0 })
}

fn spec_diff(args: &[String]) -> Result<String, String> {
    if matches!(args, [help] if help == "--help" || help == "-h") {
        return Ok(USAGE.to_owned());
    }
    let (old_path, new_path, format) = match args {
        [old, new] => (old, new, "markdown"),
        [old, new, flag, format] if flag == "--format" => (old, new, format.as_str()),
        _ => return Err(format!("Invalid spec-diff arguments.\n\n{USAGE}")),
    };
    if old_path.starts_with('-') || new_path.starts_with('-') {
        return Err(format!("Expected two spec file paths.\n\n{USAGE}"));
    }
    if !matches!(format, "markdown" | "json") {
        return Err(format!(
            "Unknown format {format:?}; expected markdown or json.\n\n{USAGE}"
        ));
    }
    let old = read_spec(old_path)?;
    let new = read_spec(new_path)?;
    let report = diff(&old, &new);
    match format {
        "json" => serde_json::to_string_pretty(&report.to_json())
            .map_err(|error| format!("Could not encode report: {error}")),
        _ => Ok(report.to_markdown()),
    }
}

fn read_spec(path: &str) -> Result<Spec, String> {
    let text =
        fs::read_to_string(path).map_err(|error| format!("Could not read {path:?}: {error}"))?;
    Spec::from_json_str(&text).map_err(|error| format!("Could not parse {path:?}: {error}"))
}

#[cfg(test)]
mod tests;
