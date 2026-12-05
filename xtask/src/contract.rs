//! Offline validation of the definitions against an overlaid spec.

use std::{collections::BTreeSet, path::Path};

use rollout_overlay::{Origin, Overlay, apply_to_spec};
use rollout_resources::{
    Definition, PropertyKind, builtin, builtin_with_patches, validate, validate_blocked_by,
};
use rollout_spec::Spec;
use serde_json::{Value, json};

use crate::{TaskOutput, read_spec, validation};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Problem {
    pub definition: String,
    pub kind: String,
    pub location: String,
    pub message: String,
}

impl Problem {
    fn to_json(&self) -> Value {
        json!({
            "definition": self.definition,
            "kind": self.kind,
            "location": self.location,
            "message": self.message,
        })
    }
}

#[derive(Debug)]
pub(crate) struct Contract {
    pub definitions: Vec<Definition>,
    pub problems: Vec<Problem>,
    pub stale_overlays: Vec<String>,
}

impl Contract {
    pub fn problems_json(&self) -> Value {
        self.problems.iter().map(Problem::to_json).collect()
    }

    pub fn to_json(&self) -> Value {
        json!({"definitions": self.definitions.len(), "problems": self.problems_json()})
    }

    fn to_text(&self) -> String {
        let mut lines: Vec<_> = self
            .problems
            .iter()
            .map(|problem| {
                format!(
                    "{}: {}: {}",
                    problem.definition, problem.location, problem.message
                )
            })
            .collect();
        lines.push(format!(
            "{} definitions, {} problems",
            self.definitions.len(),
            self.problems.len()
        ));
        lines.join("\n")
    }
}

/// Continue past failed overlays (which are atomic), then check every definition.
/// Both the command and the watcher use this same contract policy.
pub(crate) fn check(mut spec: Spec, overlays: &[Overlay]) -> Result<Contract, String> {
    let mut problems = Vec::new();
    let mut stale_overlays = Vec::new();
    for overlay in overlays {
        match apply_to_spec(&mut spec, std::slice::from_ref(overlay)) {
            Ok(applied) => {
                stale_overlays.extend(
                    applied
                        .into_iter()
                        .filter(|report| report.origin == Origin::Builtin && report.is_stale())
                        .map(|report| report.name),
                );
            }
            Err(error) => problems.push(Problem {
                definition: overlay.name.clone(),
                kind: "overlay-apply".to_owned(),
                location: "spec".to_owned(),
                message: error.to_string(),
            }),
        }
    }
    let originals = builtin().map_err(|error| format!("Could not load definitions: {error}"))?;
    let patches: Vec<_> = overlays
        .iter()
        .flat_map(|overlay| {
            originals.iter().filter_map(|definition| {
                overlay
                    .resource_patch(&definition.kind)
                    .map(|patch| (definition.kind.as_str(), patch))
            })
        })
        .collect();
    let definitions = builtin_with_patches(&patches)
        .map_err(|error| format!("Could not load patched definitions: {error}"))?;
    for definition in &definitions {
        problems.extend(
            validate(definition, &spec)
                .into_iter()
                .map(|problem| Problem {
                    definition: definition.kind.clone(),
                    kind: problem.kind,
                    location: problem.location,
                    message: problem.message,
                }),
        );
    }
    // What a kind's `blocked-by` says of the other kind, which the check of one definition cannot see.
    problems.extend(
        validate_blocked_by(&definitions, &spec)
            .into_iter()
            .map(|(kind, problem)| Problem {
                definition: kind,
                kind: problem.kind,
                location: problem.location,
                message: problem.message,
            }),
    );
    Ok(Contract {
        definitions,
        problems,
        stale_overlays,
    })
}

/// Resolve definition names through each index, including the old spec for removals.
pub(crate) fn used_operations(definitions: &[Definition], specs: &[&Spec]) -> BTreeSet<String> {
    let mut used = BTreeSet::new();
    for definition in definitions {
        let mut names: Vec<&str> = definition
            .list
            .iter()
            .map(|list| list.op.as_str())
            .collect();
        names.extend(definition.read.iter().map(|(_, source)| source.op.as_str()));
        for (_, property) in &definition.properties {
            if let PropertyKind::File { import, .. } = &property.kind {
                // An entry that downloads a URL the item already carries names no operation.
                names.extend(
                    import
                        .iter()
                        .filter(|source| source.url.is_none())
                        .map(|source| source.op.as_str()),
                );
            }
        }
        for name in names {
            for spec in specs {
                if let Some(operation) = spec.operation(name) {
                    used.insert(operation.id.clone());
                }
            }
        }
    }
    used
}

pub(crate) fn run(args: &[String]) -> Result<TaskOutput, String> {
    let options = validation::options(args, &["--spec", "--patches", "--format"])?;
    let format = options.get("--format").copied().unwrap_or("text");
    if !matches!(format, "text" | "json") {
        return Err(validation::usage(
            "contract supports --format text or json.",
        ));
    }
    for option in ["--spec", "--patches"] {
        if let Some(path) = options.get(option) {
            validation::path(path)?;
        }
    }
    let spec = match options.get("--spec") {
        Some(path) => read_spec(path)?,
        None => Spec::embedded().map_err(|error| format!("Could not load pinned spec: {error}"))?,
    };
    let mut overlays = rollout_overlay::builtin().map_err(|error| error.to_string())?;
    if let Some(directory) = options.get("--patches") {
        // An explicitly supplied directory must be readable. load_dir also serves
        // optional project directories elsewhere and treats missing ones as empty.
        std::fs::read_dir(directory)
            .map_err(|error| format!("Could not read patches {directory:?}: {error}"))?;
        overlays.extend(
            rollout_overlay::load_dir(Path::new(directory), Origin::Project)
                .map_err(|error| error.to_string())?,
        );
    }
    let contract = check(spec, &overlays)?;
    let text = match format {
        "json" => serde_json::to_string(&contract.to_json())
            .map_err(|error| format!("Could not encode contract: {error}"))?,
        _ => contract.to_text(),
    };
    Ok(TaskOutput {
        text,
        exit_code: u8::from(!contract.problems.is_empty()),
    })
}

#[cfg(test)]
pub(crate) mod tests;
