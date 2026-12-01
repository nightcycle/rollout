//! The `rollout` command line.
//!
//! See `docs/07-project-and-cli.md`. All logic lives here so it can be tested
//! against test doubles: output goes to the writers given to [`run`],
//! credentials come from a lookup function, and the transport and clock are
//! generic.

mod api;

use std::io::Write;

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
    /// Browse and call any operation in the spec.
    Api(api::ApiArgs),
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

/// Runs the command line and returns the process exit code: 0 for success,
/// 1 when the command ran and failed, 2 for a usage error.
pub async fn run<T: Transport, C: Clock>(
    args: impl IntoIterator<Item = String>,
    env: &dyn Fn(&str) -> Option<String>,
    transport: T,
    clock: C,
    out: &mut dyn Write,
    err: &mut dyn Write,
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
            return error.exit_code();
        }
    };
    if cli.version {
        let _ = write!(out, "{}", version_text());
        return 0;
    }
    match cli.command {
        Some(Command::Api(args)) => {
            api::run(
                args,
                Credentials::from_lookup(env),
                transport,
                clock,
                out,
                err,
            )
            .await
        }
        None => {
            let _ = write!(err, "{}", Cli::command().render_help());
            2
        }
    }
}

#[cfg(test)]
mod tests;
