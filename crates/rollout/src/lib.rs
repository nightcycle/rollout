//! The `rollout` command line.
//!
//! See `docs/07-project-and-cli.md`. All logic lives here so it can be tested
//! against test doubles: output goes to the writers given to [`run`],
//! credentials come from a lookup function, and the transport and clock are
//! generic.

mod api;
mod apply;
mod check;
mod context;
mod doctor;
mod import;
mod init;
mod outputs;
mod patch;
mod plan;
mod schema;
mod spec;
mod state;
mod state_store;
mod thread;
mod variables;

pub use thread::{BINARY_STACK_BYTES, run_on_thread};
pub use variables::{DotEnv, process_variable};

use std::io::{BufRead, Write};

use clap::{CommandFactory, Parser, Subcommand};
use rollout_client::Credentials;
use rollout_http::{Clock, Transport};

/// The pinned spec's metadata, read at compile time.
const PIN: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/pin.json"));

#[derive(Debug, Parser)]
#[command(
    name = "rollout",
    about = "Infrastructure-as-code for Roblox experiences.",
    disable_version_flag = true,
    arg_required_else_help = true
)]
pub struct Cli {
    /// Print the version and the pinned spec.
    #[arg(short = 'V', long)]
    version: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Write a starter rollout.yml and ignore local credentials and state.
    Init(init::InitArgs),
    /// Browse and call any operation in the spec.
    Api(Box<api::ApiArgs>),
    /// Show which Roblox API document this build carries.
    Spec(spec::SpecArgs),
    /// Check the built-in and project overlays.
    Patch(patch::PatchArgs),
    /// Write the JSON Schema of rollout.yml, with this project's patch files in it, so an editor can check the file.
    Schema(schema::SchemaArgs),
    /// Build or extend rollout.yml from live resource values and save the selected state store.
    Import(import::ImportArgs),
    /// Compare the project with the live experience and print the changes. Writes nothing.
    Plan(plan::PlanArgs),
    /// Show a plan, ask for confirmation, and apply its changes.
    Apply(apply::ApplyArgs),
    /// Print the environment's stored Roblox IDs. State in a data store, the default, needs the API key; local state needs no credentials.
    Outputs(outputs::OutputsArgs),
    /// Check what the project needs and whether its credentials work. Writes nothing.
    Doctor(doctor::DoctorArgs),
    /// Read live definitions and report fields that no longer match. Only sends GET requests.
    Check(check::CheckArgs),
    /// Inspect or unlock the stored state for an environment.
    State(state::StateArgs),
}

/// The text printed by `--version`.
pub fn version_text() -> String {
    format!(
        "rollout {}\nspec: {}\n",
        env!("CARGO_PKG_VERSION"),
        spec_line(PIN)
    )
}

fn spec_line(pin: &str) -> String {
    let commit = serde_json::from_str::<serde_json::Value>(pin)
        .ok()
        .and_then(|pin| pin.get("commit")?.as_str().map(str::to_owned));
    match commit {
        Some(commit) => format!(
            "Roblox/creator-docs {} (CC-BY-4.0, \u{a9} Roblox Corporation)",
            commit.chars().take(10).collect::<String>()
        ),
        None => "unknown".to_owned(),
    }
}

/// The exit code for a command used wrongly: an unknown flag, a missing value, a bad argument.
/// It is not 2, which `plan --detailed-exitcode` uses for "the plan has changes", so a job that
/// mistypes a flag cannot read it as a plan with changes.
pub const EXIT_USAGE: i32 = 64;

/// Says, on `err`, that `--universe` is not a string of digits, and returns true when it is not.
pub(crate) fn bad_universe(universe: Option<&str>, err: &mut dyn Write) -> bool {
    match universe {
        Some(value) if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) => {
            let _ = writeln!(
                err,
                "error: --universe must be a string of digits, got `{value}`"
            );
            true
        }
        _ => false,
    }
}

/// Runs the command line and returns the process exit code: 0 for success,
/// 1 when the command ran and failed, 64 for a usage error. 2 is used only by
/// `plan --detailed-exitcode`, when the plan has changes.
///
/// `env` gives the value of the variable called exactly the name it is asked, with its case, on
/// every system: [`process_variable`] is that for the process's own environment, and
/// [`DotEnv::variable`] for the process's environment and then `.env`.
pub async fn run<T: Transport, C: Clock>(
    args: impl IntoIterator<Item = String>,
    env: &dyn Fn(&str) -> Option<String>,
    transport: T,
    clock: C,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    run_with_patches(
        args,
        env,
        transport,
        clock,
        out,
        err,
        Some(std::path::Path::new("patches")),
    )
    .await
}

// Inject the patches directory for tests, without changing the process-wide cwd.
async fn run_with_patches<T: Transport, C: Clock>(
    args: impl IntoIterator<Item = String>,
    env: &dyn Fn(&str) -> Option<String>,
    transport: T,
    clock: C,
    out: &mut dyn Write,
    err: &mut dyn Write,
    patches: Option<&std::path::Path>,
) -> i32 {
    run_with_input_and_patches(
        args,
        env,
        transport,
        clock,
        &mut std::io::empty(),
        out,
        err,
        patches,
        &apply::now_unix_secs,
    )
    .await
}

/// Runs the command line with an input reader for interactive confirmation.
/// The original [`run`] uses end of input, so it never implicitly confirms a write.
pub async fn run_with_input<T: Transport, C: Clock>(
    args: impl IntoIterator<Item = String>,
    env: &dyn Fn(&str) -> Option<String>,
    transport: T,
    clock: C,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    run_with_input_and_patches(
        args,
        env,
        transport,
        clock,
        input,
        out,
        err,
        Some(std::path::Path::new("patches")),
        &apply::now_unix_secs,
    )
    .await
}

/// As [`run_with_input`], and says whether `input` is a terminal someone is typing at. When it
/// is not, `rollout apply` without `--yes` does not wait for an answer: it prints the plan, says
/// why it is not applying, and exits 1.
#[allow(clippy::too_many_arguments)]
pub async fn run_with_terminal<T: Transport, C: Clock>(
    args: impl IntoIterator<Item = String>,
    env: &dyn Fn(&str) -> Option<String>,
    transport: T,
    clock: C,
    input: &mut dyn BufRead,
    input_is_terminal: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    run_command(
        args,
        env,
        transport,
        clock,
        input,
        input_is_terminal,
        out,
        err,
        Some(std::path::Path::new("patches")),
        &apply::now_unix_secs,
    )
    .await
}

// Inject project-independent patches and wall time without changing global state. The input
// counts as a terminal, so a test that passes answers gets asked.
#[allow(clippy::too_many_arguments)]
async fn run_with_input_and_patches<T: Transport, C: Clock>(
    args: impl IntoIterator<Item = String>,
    env: &dyn Fn(&str) -> Option<String>,
    transport: T,
    clock: C,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    err: &mut dyn Write,
    patches: Option<&std::path::Path>,
    now: &dyn Fn() -> u64,
) -> i32 {
    run_command(
        args, env, transport, clock, input, true, out, err, patches, now,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn run_command<T: Transport, C: Clock>(
    args: impl IntoIterator<Item = String>,
    env: &dyn Fn(&str) -> Option<String>,
    transport: T,
    clock: C,
    input: &mut dyn BufRead,
    input_is_terminal: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
    patches: Option<&std::path::Path>,
    now: &dyn Fn() -> u64,
) -> i32 {
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(error) => {
            let text = error.render().to_string();
            if error.use_stderr() {
                let _ = write!(err, "{text}");
            } else {
                let _ = write!(out, "{text}");
            }
            // Help and the version go to standard output and exit 0; every real error is usage.
            return if error.use_stderr() {
                EXIT_USAGE
            } else {
                error.exit_code()
            };
        }
    };
    let (version, command) = (cli.version, cli.command);
    // Project commands load overlays from their own project directory.
    let command = match command {
        Some(Command::Init(args)) if !version => {
            return init::run(args, out, err);
        }
        Some(Command::Spec(args)) if !version => {
            return spec::run(args, out, err);
        }
        Some(Command::Schema(args)) if !version => {
            return schema::run(args, out, err);
        }
        Some(Command::Apply(args)) if !version => {
            return Box::pin(apply::run(
                args,
                env,
                Credentials::from_lookup(env),
                transport,
                clock,
                input,
                input_is_terminal,
                out,
                err,
                now,
            ))
            .await;
        }
        Some(Command::Outputs(args)) if !version => {
            return Box::pin(outputs::run(args, env, transport, clock, out, err)).await;
        }
        Some(Command::Doctor(args)) if !version => {
            return Box::pin(doctor::run(
                args,
                env,
                Credentials::from_lookup(env),
                transport,
                clock,
                out,
                err,
            ))
            .await;
        }
        Some(Command::Check(args)) if !version => {
            return Box::pin(check::run(
                args,
                env,
                Credentials::from_lookup(env),
                transport,
                clock,
                out,
                err,
            ))
            .await;
        }
        Some(Command::Plan(args)) if !version => {
            return Box::pin(plan::run(
                args,
                env,
                Credentials::from_lookup(env),
                transport,
                clock,
                out,
                err,
            ))
            .await;
        }
        Some(Command::Import(args)) if !version => {
            return Box::pin(import::run(
                args,
                env,
                Credentials::from_lookup(env),
                transport,
                clock,
                now,
                out,
                err,
            ))
            .await;
        }
        Some(Command::State(args)) if !version => {
            return Box::pin(state::run_at(args, now(), env, transport, clock, out, err)).await;
        }
        Some(Command::Patch(args)) if !version && args.is_new() => {
            return patch::run_new(args, now, out, err);
        }
        Some(Command::Patch(args)) if !version && args.is_check_in_project() => {
            return patch::run_check_in_project(args, out, err);
        }
        other => other,
    };
    let loaded = match rollout_overlay::load_spec(patches) {
        Ok(loaded) => loaded,
        Err(error) => {
            let _ = writeln!(err, "error: {error}");
            return 1;
        }
    };
    if version {
        let _ = write!(out, "{}", version_text());
        return 0;
    }
    match command {
        Some(Command::Api(args)) => {
            Box::pin(api::run(
                *args,
                loaded,
                Credentials::from_lookup(env),
                transport,
                clock,
                out,
                err,
            ))
            .await
        }
        Some(Command::Patch(args)) => patch::run(args, &loaded, out, err),
        Some(
            Command::Init(_)
            | Command::Spec(_)
            | Command::Schema(_)
            | Command::Plan(_)
            | Command::Import(_)
            | Command::Doctor(_)
            | Command::Check(_)
            | Command::State(_)
            | Command::Apply(_)
            | Command::Outputs(_),
        ) => EXIT_USAGE,
        None => {
            let _ = write!(err, "{}", Cli::command().render_help());
            EXIT_USAGE
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "../../rollout-resources/src/schema_validator.rs"]
mod schema_validator;

#[cfg(test)]
mod include_tests;

#[cfg(test)]
mod plan_tests;

#[cfg(test)]
mod state_tests;

#[cfg(test)]
mod apply_tests;
#[cfg(test)]
mod experiment_tests;
#[cfg(test)]
mod secret_tests;
#[cfg(test)]
mod thread_tests;

#[cfg(test)]
mod observe_tests;

#[cfg(test)]
mod round65_tests;

#[cfg(test)]
mod round66_tests;

#[cfg(test)]
mod round69_tests;

#[cfg(test)]
mod outputs_tests;
