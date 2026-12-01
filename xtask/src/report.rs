//! Watcher policy and GitHub presentation; no network access.

use rollout_spec::{Change, SpecDiff, diff};
use serde_json::{Value, json};

use crate::{read_spec, validation};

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
                "Potentially breaking changes were found. The pin was not moved; a maintainer must review these changes."
            }
            Self::Additive => {
                "Additive changes were found; a pull request moving the pin was opened for maintainer review."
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
    let report = diff(&read_spec(old_path)?, &read_spec(new_path)?);
    serde_json::to_string(&presentation(&report, old_commit, new_commit))
        .map_err(|error| format!("Could not encode report: {error}"))
}

fn classify(report: &SpecDiff) -> Class {
    if report.is_empty() {
        return if report.text_only == 0 {
            Class::None
        } else {
            Class::TextOnly
        };
    }
    if !report.removed.is_empty()
        || report
            .changed
            .iter()
            .flat_map(|operation| &operation.changes)
            .any(breaking)
    {
        Class::Breaking
    } else {
        Class::Additive
    }
}

fn breaking(change: &Change) -> bool {
    match change {
        Change::ParameterRemoved { .. }
        | Change::ParameterRequiredChanged { required: true, .. }
        | Change::ParameterAdded { required: true, .. }
        | Change::RequestFieldRemoved { .. }
        | Change::RequestFieldRetyped { .. }
        | Change::ResponseFieldRemoved { .. }
        | Change::ResponseFieldRetyped { .. }
        | Change::TransportRemoved { .. }
        | Change::Deprecated { .. } => true,
        Change::Auth { before, after } => {
            (before.api_key && !after.api_key)
                || (before.cookie && !after.cookie)
                || (before.oauth2 && !after.oauth2)
        }
        Change::TransportAdded { .. }
        | Change::Stability { .. }
        | Change::Undeprecated
        | Change::ParameterAdded {
            required: false, ..
        }
        | Change::ParameterRequiredChanged {
            required: false, ..
        }
        | Change::RequestFieldAdded { .. }
        | Change::ResponseFieldAdded { .. }
        | Change::Scopes { .. }
        | Change::RateLimit { .. } => false,
    }
}

fn presentation(report: &SpecDiff, old_commit: &str, new_commit: &str) -> Value {
    let class = classify(report);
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
    let prefix = format!("{upstream}\n\n{}\n\n", class.explanation());
    let body = bounded_body(&prefix, &report.to_markdown(), &marker);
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
    json!({
        "class": class.name(),
        "title": title,
        "labels": class.labels(),
        "marker": marker,
        "body": body,
        "pull_request": pull_request
    })
}

fn bounded_body(prefix: &str, report: &str, marker: &str) -> String {
    let suffix = format!("\n\n{marker}");
    let fixed = prefix.chars().count() + suffix.chars().count();
    if fixed + report.chars().count() <= BODY_LIMIT {
        return format!("{prefix}{report}{suffix}");
    }
    let lines: Vec<_> = report.lines().collect();
    let mut kept = lines.len();
    let mut report_length = report.chars().count();
    loop {
        let cut = lines.len() - kept;
        let notice = format!(
            "\n\nReport truncated: {cut} lines cut; `cargo xtask spec-diff` gives the full report."
        );
        if fixed + report_length + notice.chars().count() <= BODY_LIMIT || kept == 0 {
            return format!("{prefix}{}{notice}{suffix}", lines[..kept].join("\n"));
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
