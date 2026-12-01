//! Inspect the overlays already loaded for this command.

use std::io::Write;

use clap::{Args, Subcommand};
use rollout_overlay::LoadedSpec;

#[derive(Debug, Args)]
pub struct PatchArgs {
    #[command(subcommand)]
    command: PatchCommand,
}

#[derive(Debug, Subcommand)]
enum PatchCommand {
    /// List overlays, exiting 1 if any spec patch no longer changes the document.
    Check,
}

pub(crate) fn run(args: PatchArgs, loaded: &LoadedSpec, out: &mut dyn Write) -> i32 {
    match args.command {
        PatchCommand::Check => {
            let mut stale = false;
            for (overlay, applied) in loaded.overlays.iter().zip(&loaded.applied) {
                let status = if applied.is_stale() {
                    "stale"
                } else {
                    "active"
                };
                stale |= applied.is_stale();
                let _ = writeln!(
                    out,
                    "{} ({}): {status} - {}",
                    overlay.name, overlay.origin, overlay.reason
                );
            }
            i32::from(stale)
        }
    }
}
