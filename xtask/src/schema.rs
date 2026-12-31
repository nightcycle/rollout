//! The JSON Schema of `rollout.yml` and of each form of fragment, generated offline from the built-in
//! definitions. See `rollout_resources::project_schema`.

use std::{collections::BTreeSet, fs, io, path::Path};

use rbx_web::spec::Spec;
use rollout_engine::doctor::{cookie_properties, cookie_writes};
use rollout_resources::{CookieFacts, Definition, fragment_schemas, project_schema, render_schema};

use crate::{TaskOutput, coverage, validation};

const DEFAULT_DIRECTORY: &str = "schema";
/// The schema of the project file; the rest of the files are fragments.
const PROJECT_FILE: &str = "rollout.schema.json";

pub(crate) fn run(args: &[String]) -> Result<TaskOutput, String> {
    let mut check = false;
    let mut out = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--check" if !check => check = true,
            "--out" if out.is_none() => {
                let value = args
                    .next()
                    .ok_or_else(|| validation::usage("schema --out needs a directory."))?;
                validation::path(value)?;
                out = Some(value.as_str());
            }
            _ => {
                return Err(validation::usage(&format!("Invalid schema option: {arg}.")));
            }
        }
    }
    let default = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(DEFAULT_DIRECTORY);
    let directory = out.map(Path::new).unwrap_or(&default);
    let label = out.unwrap_or(DEFAULT_DIRECTORY);
    let files = builtin_files()?;
    update_directory(directory, label, &files, check)
}

/// What the cookie needs of each property are, from the definitions and the spec with the built-in overlays.
pub(crate) fn cookie_facts(definitions: &[Definition], spec: &Spec) -> CookieFacts {
    CookieFacts {
        reads: cookie_properties(definitions, spec, None)
            .into_iter()
            .map(|read| (read.kind, read.property))
            .collect(),
        writes: cookie_writes(definitions, spec, None)
            .into_iter()
            .map(|write| (write.kind, write.property, write.target))
            .collect(),
    }
}

/// Every file of the schema as `(name, text)`: the project's first, then each fragment's.
pub(crate) fn builtin_files() -> Result<Vec<(String, String)>, String> {
    let (definitions, spec) = coverage::builtin_inputs("schema")?;
    let cookies = cookie_facts(&definitions, &spec);
    let mut files = vec![(
        PROJECT_FILE.to_owned(),
        render_schema(&project_schema(&definitions, &cookies)?)?,
    )];
    for (name, schema) in fragment_schemas(&definitions, &cookies)? {
        files.push((name, render_schema(&schema)?));
    }
    Ok(files)
}

fn update_directory(
    directory: &Path,
    label: &str,
    files: &[(String, String)],
    check: bool,
) -> Result<TaskOutput, String> {
    let mut stale = Vec::new();
    for (name, text) in files {
        let path = directory.join(name);
        let current = match fs::read_to_string(&path) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(format!("Could not read {label}/{name}: {error}")),
        };
        if current.is_some_and(|current| current.replace("\r\n", "\n") == *text) {
            continue;
        }
        stale.push(name.clone());
        if !check {
            fs::create_dir_all(directory)
                .map_err(|error| format!("Could not create {label}: {error}"))?;
            fs::write(&path, text)
                .map_err(|error| format!("Could not write {label}/{name}: {error}"))?;
        }
    }
    // A schema file that the definitions no longer make is stale too: the folder is the whole schema.
    let wanted: BTreeSet<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    let mut extra = Vec::new();
    match fs::read_dir(directory) {
        Ok(entries) => {
            for entry in entries {
                let name = entry
                    .map_err(|error| format!("Could not read {label}: {error}"))?
                    .file_name()
                    .to_string_lossy()
                    .into_owned();
                if name.ends_with(".schema.json") && !wanted.contains(name.as_str()) {
                    extra.push(name);
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("Could not read {label}: {error}")),
    }
    extra.sort();
    if !check {
        for name in &extra {
            fs::remove_file(directory.join(name))
                .map_err(|error| format!("Could not remove {label}/{name}: {error}"))?;
        }
    }
    if stale.is_empty() && extra.is_empty() {
        return Ok(TaskOutput {
            text: format!("{label} is up to date ({} files)", files.len()),
            exit_code: 0,
        });
    }
    if check {
        let mut text = format!("{label} is out of date; run cargo xtask schema");
        for name in &stale {
            text.push_str(&format!("\n  {name}: missing or changed"));
        }
        for name in &extra {
            text.push_str(&format!("\n  {name}: no longer generated"));
        }
        return Ok(TaskOutput { text, exit_code: 1 });
    }
    Ok(TaskOutput {
        text: format!(
            "{label} updated ({} written, {} removed)",
            stale.len(),
            extra.len()
        ),
        exit_code: 0,
    })
}

#[cfg(test)]
mod tests;
