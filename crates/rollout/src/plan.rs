//! `rollout plan`: compare the project with the live experience and print
//! what would change. Read-only.

use std::io::Write;
use std::path::PathBuf;

use clap::Args;
use rollout_client::Credentials;
use rollout_engine::{Action, EngineError, Plan, PlanInput, ResourcePlan};
use rollout_http::{Clock, Transport};
use rollout_resources::{Definition, PropertyKind};
use serde_json::{Value, json};

use crate::api::print_warnings;
use crate::context::{Loaded, load_context, no_environment_message};

#[derive(Debug, Args)]
pub struct PlanArgs {
    /// The project directory, which holds rollout.yml.
    #[arg(long, value_name = "DIR", default_value = ".")]
    project: PathBuf,
    /// The environment to plan. By default, the one whose branches match the git branch.
    #[arg(long, value_name = "NAME")]
    env: Option<String>,
    /// Print JSON on stdout.
    #[arg(long)]
    json: bool,
    /// Exit 2 when the plan has changes.
    #[arg(long)]
    detailed_exitcode: bool,
}

pub(crate) async fn run<T: Transport, C: Clock>(
    args: PlanArgs,
    credentials: Credentials,
    transport: T,
    clock: C,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let context = match load_context(
        &args.project,
        args.env.as_deref(),
        credentials,
        transport,
        clock,
        err,
    )
    .await
    {
        Ok(Loaded::Ready(context)) => context,
        Ok(Loaded::NoEnvironment {
            branch,
            environments,
        }) => {
            let _ = writeln!(out, "{}", no_environment_message(&branch, &environments));
            return 0;
        }
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            return 1;
        }
    };

    let input = PlanInput {
        definitions: &context.definitions,
        sections: &context.sections,
        state: &context.state,
        universe: &context.environment.universe,
        project_dir: &context.dir,
    };
    let plan = match rollout_engine::plan(&context.client, &input).await {
        Ok(plan) => plan,
        Err(error) => {
            let _ = writeln!(err, "error: {}", engine_message(&error));
            return 1;
        }
    };

    if args.json {
        let value = plan_json(&plan, &context.environment.name);
        let text = serde_json::to_string_pretty(&value).unwrap_or_default();
        let _ = writeln!(out, "{text}");
    } else {
        print_text(&plan, &context.environment.name, &context.definitions, out);
    }
    print_warnings(&plan.warnings, err);
    if !plan.warnings.is_empty() {
        let _ = writeln!(
            err,
            "If Roblox renamed a field, rollout patch new writes a patch for it."
        );
    }
    if args.detailed_exitcode && plan.has_changes() {
        2
    } else {
        0
    }
}

pub(crate) fn engine_message(error: &EngineError) -> String {
    // `Invalid` displays as `location: message`.
    error.to_string()
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Summary {
    create: usize,
    update: usize,
    remove: usize,
    skipped: usize,
}

impl Summary {
    fn of(plan: &Plan) -> Self {
        let mut summary = Self::default();
        for resource in &plan.resources {
            match resource.action {
                Action::Create => summary.create += 1,
                Action::Update => summary.update += 1,
                Action::Remove => summary.remove += 1,
                Action::None => {}
            }
            summary.skipped += resource.skipped.len();
        }
        summary
    }

    fn line(&self) -> String {
        let mut parts = Vec::new();
        if self.create > 0 {
            parts.push(format!("{} to create", self.create));
        }
        if self.update > 0 {
            parts.push(format!("{} to update", self.update));
        }
        if self.remove > 0 {
            parts.push(format!("{} to remove", self.remove));
        }
        let mut line = if parts.is_empty() {
            "Plan: no changes.".to_owned()
        } else {
            format!("Plan: {}.", parts.join(", "))
        };
        match self.skipped {
            0 => {}
            1 => line.push_str(" 1 property skipped."),
            n => line.push_str(&format!(" {n} properties skipped.")),
        }
        line
    }
}

fn summary_json(summary: &Summary) -> Value {
    json!({
        "create": summary.create,
        "update": summary.update,
        "remove": summary.remove,
        "skipped": summary.skipped,
    })
}

pub(crate) fn plan_json(plan: &Plan, environment: &str) -> Value {
    let mut value = plan.to_json();
    value["environment"] = json!(environment);
    value["summary"] = summary_json(&Summary::of(plan));
    value
}

pub(crate) fn print_text(
    plan: &Plan,
    environment: &str,
    definitions: &[Definition],
    out: &mut dyn Write,
) {
    let _ = writeln!(
        out,
        "rollout plan: {environment} (universe {})",
        plan.universe
    );
    let _ = writeln!(out);
    for resource in &plan.resources {
        if resource.action == Action::None && resource.skipped.is_empty() {
            continue;
        }
        print_resource(resource, definitions, out);
        let _ = writeln!(out);
    }
    let _ = writeln!(out, "{}", Summary::of(plan).line());
}

fn print_resource(resource: &ResourcePlan, definitions: &[Definition], out: &mut dyn Write) {
    let address = &resource.address;
    match resource.action {
        Action::Create => {
            let _ = writeln!(out, "+ {address} (create)");
        }
        Action::Remove => {
            let _ = writeln!(out, "- {address} (remove)");
        }
        Action::Update | Action::None => {
            let _ = writeln!(out, "~ {address}");
        }
    }
    let definition = definitions.iter().find(|d| d.kind == resource.kind);
    for change in &resource.changes {
        let kind = definition
            .and_then(|d| d.property(&change.name))
            .map(|p| &p.kind);
        let to = show_property_value(&change.to, kind);
        let mut line = match &change.from {
            Some(from) => format!(
                "    {}: {} \u{2192} {to}",
                change.name,
                show_property_value(from, kind)
            ),
            None => format!("    {}: {to}", change.name),
        };
        if let Some(note) = &change.note {
            line.push_str(&format!("  ({note})"));
        }
        let _ = writeln!(out, "{line}");
    }
    for skipped in &resource.skipped {
        let _ = writeln!(out, "    ? {}: skipped ({})", skipped.name, skipped.reason);
    }
}

/// Whole JSON values retain JSON spelling and fit within 80 characters, including the ellipsis.
fn show_property_value(value: &Value, kind: Option<&PropertyKind>) -> String {
    if matches!(kind, Some(PropertyKind::Json)) {
        let text = value.to_string();
        if text.chars().count() > 80 {
            let short: String = text.chars().take(79).collect();
            return format!("{short}\u{2026}");
        }
        return text;
    }
    show_value(value, matches!(kind, Some(PropertyKind::File { .. })))
}

/// How a value is shown. Strings are bare when they are plain words or, for a
/// file property, any path; everything else is compact JSON. Lists show their
/// items the same way, separated by `, `.
pub(crate) fn show_value(value: &Value, is_file: bool) -> String {
    match value {
        Value::String(text) if is_file && is_path(text) => text.clone(),
        Value::String(text) if is_plain_word(text) => text.clone(),
        Value::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(|item| show_value(item, false))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn is_path(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
}

/// A string that cannot be mistaken for a number, boolean or null, and has
/// nothing in it that needs quoting.
fn is_plain_word(text: &str) -> bool {
    is_path(text) && serde_json::from_str::<Value>(text).is_err()
}

#[cfg(test)]
mod json_tests {
    use rollout_engine::PropertyChange;

    use super::*;

    #[test]
    fn json_values_keep_compact_json_spelling() {
        for (value, expected) in [
            (
                json!([{"category": "a", "rank": 1}]),
                r#"[{"category":"a","rank":1}]"#,
            ),
            (json!(["a", "b"]), r#"["a","b"]"#),
            (json!("plain"), r#""plain""#),
            (json!({"text": "two\nlines"}), r#"{"text":"two\nlines"}"#),
            (json!(false), "false"),
        ] {
            assert_eq!(
                show_property_value(&value, Some(&PropertyKind::Json)),
                expected
            );
        }
    }

    #[test]
    fn long_json_values_are_cut_to_eighty_characters_including_the_ellipsis() {
        for character in ['a', '\u{732b}'] {
            let text = character.to_string().repeat(78);
            let at_limit = json!(text);
            assert_eq!(
                show_property_value(&at_limit, Some(&PropertyKind::Json)),
                at_limit.to_string()
            );
            let over_limit = json!(character.to_string().repeat(79));
            let rendered = show_property_value(&over_limit, Some(&PropertyKind::Json));
            assert_eq!(rendered.chars().count(), 80);
            assert_eq!(rendered, format!("\"{text}\u{2026}"));
            assert!(!rendered.contains('\n'));
        }
    }

    #[test]
    fn changed_json_property_prints_both_whole_values() {
        let definition = Definition::from_yaml_str(
            "kind: event\nsingleton: true\nread:\n  main: { op: GET x/ID }\nproperties:\n  categories: { type: json, read: 'main:/categories' }\n",
        ).unwrap();
        let plan = Plan {
            universe: "100".to_owned(),
            resources: vec![ResourcePlan {
                address: "events.launch".to_owned(),
                kind: "event".to_owned(),
                id: Some("7".to_owned()),
                action: Action::Update,
                changes: vec![PropertyChange {
                    name: "categories".to_owned(),
                    from: Some(json!([{"category": "a", "rank": 1}])),
                    to: json!([{"category": "b", "rank": 1}]),
                    note: None,
                }],
                skipped: vec![],
                desired: vec![],
            }],
            warnings: Default::default(),
        };
        let mut output = Vec::new();
        print_text(&plan, "production", &[definition], &mut output);
        assert_eq!(
            String::from_utf8(output).unwrap(),
            concat!(
                "rollout plan: production (universe 100)\n\n",
                "~ events.launch\n",
                "    categories: [{\"category\":\"a\",\"rank\":1}] \u{2192} [{\"category\":\"b\",\"rank\":1}]\n\n",
                "Plan: 1 to update.\n"
            )
        );
    }
}
