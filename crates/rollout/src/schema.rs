//! `rollout schema`: write the JSON Schema of `rollout.yml` for this project, so an editor checks it. The schema is
//! made from the built-in resource definitions with the project's own patch files applied, so a property a patch
//! adds is in it. Offline: no credentials, no state, no request.

use std::io::Write;
use std::path::PathBuf;

use clap::Args;
use rollout_engine::doctor::{cookie_properties, cookie_writes};
use rollout_resources::{CookieFacts, project_schema, render_schema};

#[derive(Debug, Args)]
pub struct SchemaArgs {
    /// The project directory, whose patches/ folder is read.
    #[arg(long, value_name = "DIR", default_value = ".")]
    project: PathBuf,
    /// Write the schema to this file instead of standard output.
    #[arg(long, value_name = "PATH")]
    out: Option<PathBuf>,
}

pub(crate) fn run(args: SchemaArgs, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match run_inner(&args, out) {
        Ok(()) => 0,
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            1
        }
    }
}

fn run_inner(args: &SchemaArgs, out: &mut dyn Write) -> Result<(), String> {
    let text = schema_text(&args.project)?;
    match &args.out {
        Some(path) => {
            std::fs::write(path, &text)
                .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
            writeln!(out, "Wrote {}", path.display()).map_err(|error| error.to_string())
        }
        None => out
            .write_all(text.as_bytes())
            .map_err(|error| error.to_string()),
    }
}

/// The schema of the project in `dir`, as the text of the file.
pub(crate) fn schema_text(dir: &std::path::Path) -> Result<String, String> {
    let patches = dir.join("patches");
    let loaded = rollout_overlay::load_spec(patches.is_dir().then_some(patches.as_path()))
        .map_err(|error| error.to_string())?;
    let definitions = crate::context::definitions(&loaded.overlays)?;
    let cookies = CookieFacts {
        reads: cookie_properties(&definitions, &loaded.spec, None)
            .into_iter()
            .map(|read| (read.kind, read.property))
            .collect(),
        writes: cookie_writes(&definitions, &loaded.spec, None)
            .into_iter()
            .map(|write| (write.kind, write.property, write.target))
            .collect(),
    };
    render_schema(&project_schema(&definitions, &cookies)?)
}

#[cfg(test)]
#[path = "schema_tests.rs"]
mod tests;
