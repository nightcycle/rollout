//! Watcher policy and GitHub presentation; no network access.

use rollout_spec::{SpecDiff, diff};
use serde_json::{Value, json};

use crate::{
    contract::{self, Contract},
    read_spec, validation,
};

const BODY_LIMIT: usize = 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    None,
    TextOnly,
    Breaking,
    Additive,
}

impl Class {
    fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::TextOnly => "text-only",
            Self::Breaking => "breaking",
            Self::Additive => "additive",
        }
    }

    fn labels(self) -> &'static [&'static str] {
        match self {
            Self::None | Self::TextOnly => &[],
            Self::Breaking => &["spec-desync", "breaking"],
            Self::Additive => &["spec-desync", "opportunity"],
        }
    }

    fn explanation(self) -> &'static str {
        match self {
            Self::None => "No operation changes were found; no issue or pin update is needed.",
            Self::TextOnly => {
                "Only text-only edits were found; a pull request moving the pin was opened, without an issue."
            }
            Self::Breaking => {
                "The rollout contract check failed. The pin was not moved; a maintainer must review these changes."
            }
            Self::Additive => {
                "Structural changes passed the rollout contract check; a pull request moving the pin was opened for maintainer review."
            }
        }
    }
}

pub(crate) fn run(args: &[String]) -> Result<String, String> {
    let [old_path, new_path, flags @ ..] = args else {
        return Err(validation::usage("Invalid spec-report arguments."));
    };
    validation::path(old_path)?;
    validation::path(new_path)?;
    let options = validation::options(flags, &["--old-commit", "--new-commit", "--format"])?;
    let old_commit = validation::required(&options, "--old-commit")?;
    let new_commit = validation::required(&options, "--new-commit")?;
    validation::commit(old_commit)?;
    validation::commit(new_commit)?;
    if options
        .get("--format")
        .is_some_and(|format| *format != "json")
    {
        return Err(validation::usage(
            "spec-report only supports --format json.",
        ));
    }
    let old = read_spec(old_path)?;
    let new = read_spec(new_path)?;
    let report = diff(&old, &new);
    let overlays = rollout_overlay::builtin().map_err(|error| error.to_string())?;
    let contract = contract::check(new.clone(), &overlays)?;
    let used = contract::used_operations(&contract.definitions, &[&old, &new]);
    let used_operations_changed: Vec<_> = report
        .changed
        .iter()
        .map(|operation| &operation.id)
        .chain(report.removed.iter().map(|operation| &operation.id))
        .filter(|id| used.contains(*id))
        .cloned()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    serde_json::to_string(&presentation(
        &report,
        &contract,
        &used_operations_changed,
        old_commit,
        new_commit,
    )?)
    .map_err(|error| format!("Could not encode report: {error}"))
}

fn classify(report: &SpecDiff, contract: &Contract) -> Class {
    if report.is_empty() {
        return if report.text_only == 0 {
            Class::None
        } else {
            Class::TextOnly
        };
    }
    if contract.problems.is_empty() {
        Class::Additive
    } else {
        Class::Breaking
    }
}

fn impact_section(class: Class, contract: &Contract, used_operations_changed: &[String]) -> String {
    let mut lines = vec!["## What this means for rollout".to_owned(), String::new()];
    if class == Class::Breaking {
        lines.extend(contract.problems.iter().map(|problem| {
            format!(
                "- {}: {}: {}",
                problem.definition, problem.location, problem.message
            )
        }));
    }
    lines.extend(
        used_operations_changed
            .iter()
            .map(|id| format!("- {id}: changed and used by rollout")),
    );
    lines.extend(
        contract
            .stale_overlays
            .iter()
            .map(|name| format!("- {name}: can be deleted")),
    );
    if contract.problems.is_empty()
        && used_operations_changed.is_empty()
        && contract.stale_overlays.is_empty()
    {
        lines.push("No operation or field rollout uses is affected.".to_owned());
    }
    lines.join("\n")
}

fn presentation(
    report: &SpecDiff,
    contract: &Contract,
    used_operations_changed: &[String],
    old_commit: &str,
    new_commit: &str,
) -> Result<Value, String> {
    let class = classify(report, contract);
    // The CLI validates ASCII commits first. chars() also keeps this helper
    // safe for callers with shorter strings.
    let old_short: String = old_commit.chars().take(7).collect();
    let new_short: String = new_commit.chars().take(7).collect();
    let comparison = format!("creator-docs {old_short} → {new_short}");
    let title = match class {
        Class::TextOnly => format!("Spec update: text-only edits ({comparison})"),
        Class::None => format!("Spec desync: no changes ({comparison})"),
        _ => {
            let counts = [
                (report.removed.len(), "removed"),
                (report.changed.len(), "changed"),
                (report.added.len(), "added"),
            ]
            .into_iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, label)| format!("{count} {label}"))
            .collect::<Vec<_>>()
            .join(", ");
            format!("Spec desync: {counts} ({comparison})")
        }
    };
    let marker = format!("<!-- rollout-spec-desync:{new_commit} -->");
    let upstream = format!(
        "Upstream: https://github.com/Roblox/creator-docs/compare/{old_commit}...{new_commit}"
    );
    let impact = impact_section(class, contract, used_operations_changed);
    let prefix = format!("{upstream}\n\n{}\n\n{impact}\n\n", class.explanation());
    let body = bounded_body(&prefix, &report.to_markdown(), &marker)?;
    // Additional metadata keeps PR naming and prose out of the workflow. The
    // workflow substitutes only the issue URL returned by GitHub in this exact
    // token; text-only PRs have no token. No spec text is used as a template.
    let pull_request = match class {
        Class::Additive | Class::TextOnly => {
            let related = if class == Class::Additive {
                "\n\nRelated issue: {{issue_url}}."
            } else {
                ""
            };
            json!({
                "branch": format!("spec/{new_short}"),
                "title": format!("Spec update: pin creator-docs {new_short}"),
                "body": format!("{upstream}\n\nMove the pinned OpenAPI snapshot to `{new_commit}` and update its commit, dates and SHA-256.{related}\n\n{marker}")
            })
        }
        Class::None | Class::Breaking => Value::Null,
    };
    Ok(json!({
        "contract": contract.problems_json(),
        "stale_overlays": contract.stale_overlays,
        "used_operations_changed": used_operations_changed,
        "class": class.name(),
        "title": title,
        "labels": class.labels(),
        "marker": marker,
        "body": body,
        "pull_request": pull_request
    }))
}

fn bounded_body(prefix: &str, report: &str, marker: &str) -> Result<String, String> {
    let suffix = format!("\n\n{marker}");
    let fixed = prefix.chars().count() + suffix.chars().count();
    if fixed + report.chars().count() <= BODY_LIMIT {
        return Ok(format!("{prefix}{report}{suffix}"));
    }
    let lines: Vec<_> = report.lines().collect();
    let mut kept = lines.len();
    let mut report_length = report.chars().count();
    loop {
        let cut = lines.len() - kept;
        let notice = format!(
            "\n\nReport truncated: {cut} lines cut; `cargo xtask spec-diff` gives the full report."
        );
        if fixed + report_length + notice.chars().count() <= BODY_LIMIT {
            return Ok(format!(
                "{prefix}{}{notice}{suffix}",
                lines[..kept].join("\n")
            ));
        }
        if kept == 0 {
            return Err(
                "The rollout impact section exceeds the issue body limit; it cannot be truncated."
                    .to_owned(),
            );
        }
        kept -= 1;
        report_length = report_length.saturating_sub(lines[kept].chars().count());
        if kept > 0 {
            report_length = report_length.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests;
