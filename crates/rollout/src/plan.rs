//! `rollout plan`: compare the project with the live experience and print
//! what would change. Read-only.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::PathBuf;

use clap::Args;
use rollout_client::Credentials;
use rollout_engine::{
    Action, EngineError, OrderPlan, Plan, PlanInput, ResourcePlan, Sealing, sent_along,
};
use rollout_http::{Clock, Transport};
use rollout_resources::{Definition, PropertyKind, RemoveDef, sealed_variable};
use rollout_spec::Spec;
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
    /// Send a sealed value again, as <section>.<label>.<property>, such as secrets.DISCORD.value.
    /// May be repeated.
    #[arg(long, value_name = "ADDRESS.PROPERTY")]
    pub(crate) rewrite: Vec<String>,
}

/// Checks what `--rewrite` can be checked for without reading anything: each argument names a
/// property of an item, as `<section>.<label>.<property>`. Says so on `err` and returns true when
/// one does not.
pub(crate) fn bad_rewrite(rewrite: &[String], err: &mut dyn Write) -> bool {
    let mut bad = false;
    for argument in rewrite {
        if argument.split('.').filter(|part| !part.is_empty()).count() < 3
            || argument.starts_with('.')
            || argument.ends_with('.')
        {
            let _ = writeln!(
                err,
                "error: --rewrite {argument}: write <section>.<label>.<property>, such as secrets.DISCORD.value"
            );
            bad = true;
        }
    }
    bad
}

pub(crate) async fn run<T: Transport, C: Clock>(
    args: PlanArgs,
    env: &dyn Fn(&str) -> Option<String>,
    credentials: Credentials,
    transport: T,
    clock: C,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if bad_rewrite(&args.rewrite, err) {
        return crate::EXIT_USAGE;
    }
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
    let sealing = Sealing {
        env,
        rewrite: &args.rewrite,
    };
    let plan = match rollout_engine::plan_with(&context.client, &input, &sealing).await {
        Ok(plan) => plan,
        Err(error) => {
            let _ = writeln!(err, "error: {}", engine_message(&error));
            return error_code(&error);
        }
    };

    let undocumented = undocumented_properties(&context.definitions, context.client.spec());
    if args.json {
        let mut value = plan_json(&plan, &context.environment.name, &undocumented);
        add_doubts(&mut value, &plan, &context.definitions);
        add_cautions(&mut value, &plan, &context.definitions);
        let text = serde_json::to_string_pretty(&value).unwrap_or_default();
        let _ = writeln!(out, "{text}");
    } else {
        print_text(
            &plan,
            &context.environment.name,
            &context.definitions,
            &undocumented,
            out,
        );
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

/// The exit code for an engine error: a usage error is 64, anything else 1.
pub(crate) fn error_code(error: &EngineError) -> i32 {
    match error {
        EngineError::Usage { .. } => crate::EXIT_USAGE,
        _ => 1,
    }
}

pub(crate) fn engine_message(error: &EngineError) -> String {
    // `Invalid` displays as `location: message`.
    error.to_string()
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Summary {
    create: usize,
    replace: usize,
    update: usize,
    remove: usize,
    /// Sections whose order would be written.
    order: usize,
    skipped: usize,
}

impl Summary {
    fn of(plan: &Plan) -> Self {
        let mut summary = Self::default();
        for resource in &plan.resources {
            match resource.action {
                Action::Create => summary.create += 1,
                Action::Replace => summary.replace += 1,
                Action::Update => summary.update += 1,
                Action::Remove => summary.remove += 1,
                Action::None => {}
            }
            summary.skipped += resource.skipped.len();
        }
        summary.order = plan.orders.iter().filter(|o| o.is_change()).count();
        summary
    }

    fn line(&self) -> String {
        let mut parts = Vec::new();
        if self.create > 0 {
            parts.push(format!("{} to create", self.create));
        }
        if self.replace > 0 {
            parts.push(format!("{} to replace", self.replace));
        }
        if self.update > 0 {
            parts.push(format!("{} to update", self.update));
        }
        if self.remove > 0 {
            parts.push(format!("{} to remove", self.remove));
        }
        if self.order > 0 {
            parts.push(format!("{} to reorder", self.order));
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
        "replace": summary.replace,
        "update": summary.update,
        "remove": summary.remove,
        "order": summary.order,
        "skipped": summary.skipped,
    })
}

/// The properties, as (kind, property name), that rest on something Roblox does not document: the
/// definition marks the property `undocumented`, or a call that reads or writes it is an
/// operation the spec marks `x-rollout-source: undocumented` (one an overlay added).
pub(crate) type Undocumented = BTreeSet<(String, String)>;

fn operation_undocumented(spec: &Spec, op: &str) -> bool {
    let Some(operation) = spec.operation(op) else {
        return false;
    };
    operation.transports.iter().any(|transport| {
        spec.pointer(&transport.pointer)
            .and_then(|value| value.get("x-rollout-source"))
            .and_then(Value::as_str)
            == Some("undocumented")
    })
}

pub(crate) fn undocumented_properties(definitions: &[Definition], spec: &Spec) -> Undocumented {
    let mut found = Undocumented::new();
    for definition in definitions {
        let read_op = |source: &str| -> Option<&str> {
            if source == "item" {
                definition.list.as_ref().map(|list| list.op.as_str())
            } else {
                definition.source(source).map(|s| s.op.as_str())
            }
        };
        let target_op = |target: &str| -> Option<&str> {
            if target == "create" {
                definition.create.as_ref().map(|t| t.op.as_str())
            } else {
                definition
                    .update
                    .iter()
                    .find(|(name, _)| name == target)
                    .map(|(_, t)| t.op.as_str())
            }
        };
        for (name, property) in &definition.properties {
            let mut ops: Vec<&str> = Vec::new();
            ops.extend(property.read.iter().filter_map(|r| read_op(&r.source)));
            ops.extend(property.write.iter().filter_map(|w| target_op(&w.target)));
            ops.extend(
                property
                    .write_when
                    .iter()
                    .filter_map(|(_, target)| target_op(target)),
            );
            ops.extend(
                property
                    .flag_writes
                    .iter()
                    .filter_map(|(_, w)| target_op(&w.target)),
            );
            if let PropertyKind::Flags { members } = &property.kind {
                ops.extend(members.iter().filter_map(|(_, r)| read_op(&r.source)));
            }
            if property.undocumented || ops.into_iter().any(|op| operation_undocumented(spec, op)) {
                found.insert((definition.kind.clone(), name.clone()));
            }
        }
    }
    found
}

/// Whether any change in the plan rests on something Roblox does not document.
fn any_undocumented(plan: &Plan, undocumented: &Undocumented) -> bool {
    plan.resources.iter().any(|resource| {
        resource
            .changes
            .iter()
            .any(|c| undocumented.contains(&(resource.kind.clone(), c.name.clone())))
    })
}

/// The doubt a definition records for the property a change writes, if any.
fn doubt_of<'a>(definitions: &'a [Definition], kind: &str, property: &str) -> Option<&'a str> {
    definitions
        .iter()
        .find(|d| d.kind == kind)
        .and_then(|d| d.property(property))
        .and_then(|p| p.doubt.as_deref())
}

/// Whether any change in the plan writes a property whose write is in doubt.
fn any_doubt(plan: &Plan, definitions: &[Definition]) -> bool {
    plan.resources.iter().any(|resource| {
        resource
            .changes
            .iter()
            .any(|c| doubt_of(definitions, &resource.kind, &c.name).is_some())
    })
}

/// Adds `"doubt": "<sentence>"` to each change in the `--json` form that writes a property in doubt.
pub(crate) fn add_doubts(value: &mut Value, plan: &Plan, definitions: &[Definition]) {
    for (resource, planned) in plan.resources.iter().enumerate() {
        for (change, planned_change) in planned.changes.iter().enumerate() {
            let Some(doubt) = doubt_of(definitions, &planned.kind, &planned_change.name) else {
                continue;
            };
            if let Some(entry) = value
                .get_mut("resources")
                .and_then(|r| r.get_mut(resource))
                .and_then(|r| r.get_mut("changes"))
                .and_then(|c| c.get_mut(change))
            {
                entry["doubt"] = json!(doubt);
            }
        }
    }
}

/// The caution a definition records for the property a change writes, if any.
fn caution_of<'a>(definitions: &'a [Definition], kind: &str, property: &str) -> Option<&'a str> {
    definitions
        .iter()
        .find(|d| d.kind == kind)
        .and_then(|d| d.property(property))
        .and_then(|p| p.caution.as_deref())
}

/// The caution on the `remove` call of a kind, if it has one.
fn removal_caution<'a>(definitions: &'a [Definition], kind: &str) -> Option<&'a str> {
    match definitions
        .iter()
        .find(|d| d.kind == kind)
        .map(|d| &d.remove)
    {
        Some(RemoveDef::Call(target)) => target.caution.as_deref(),
        _ => None,
    }
}

/// Adds `"caution": "<sentence>"` to each change in the `--json` form that writes a property with
/// a caution, and to each removal of a kind whose `remove` call has one.
pub(crate) fn add_cautions(value: &mut Value, plan: &Plan, definitions: &[Definition]) {
    for (resource, planned) in plan.resources.iter().enumerate() {
        let Some(entry) = value.get_mut("resources").and_then(|r| r.get_mut(resource)) else {
            continue;
        };
        if planned.action == Action::Remove
            && let Some(caution) = removal_caution(definitions, &planned.kind)
        {
            entry["caution"] = json!(caution);
        }
        for (change, planned_change) in planned.changes.iter().enumerate() {
            let Some(caution) = caution_of(definitions, &planned.kind, &planned_change.name) else {
                continue;
            };
            if let Some(change_entry) = entry.get_mut("changes").and_then(|c| c.get_mut(change)) {
                change_entry["caution"] = json!(caution);
            }
        }
    }
}

/// The properties a change sends along that are not changes themselves, by the position of the
/// change in its resource's `changes`.
fn sent_with_of(definitions: &[Definition], resource: &ResourcePlan) -> Vec<(usize, Vec<String>)> {
    definitions
        .iter()
        .find(|d| d.kind == resource.kind)
        .map(|d| sent_along(d, resource))
        .unwrap_or_default()
}

const DOUBT_NOTE: &str =
    "Some of these writes are in doubt and have not been tried against Roblox; each says why.";

const UNDOCUMENTED_NOTE: &str = "Some of these properties use fields or operations Roblox does not document. They may change without notice.";

pub(crate) fn plan_json(plan: &Plan, environment: &str, undocumented: &Undocumented) -> Value {
    let mut value = plan.to_json();
    for (resource, planned) in plan.resources.iter().enumerate() {
        for (change, planned_change) in planned.changes.iter().enumerate() {
            let flag = undocumented.contains(&(planned.kind.clone(), planned_change.name.clone()));
            if let Some(entry) = value
                .get_mut("resources")
                .and_then(|r| r.get_mut(resource))
                .and_then(|r| r.get_mut("changes"))
                .and_then(|c| c.get_mut(change))
            {
                entry["undocumented"] = json!(flag);
            }
        }
    }
    value["environment"] = json!(environment);
    value["summary"] = summary_json(&Summary::of(plan));
    value
}

pub(crate) fn print_text(
    plan: &Plan,
    environment: &str,
    definitions: &[Definition],
    undocumented: &Undocumented,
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
        print_resource(resource, definitions, undocumented, out);
        let _ = writeln!(out);
    }
    for order in &plan.orders {
        print_order(order, out);
        let _ = writeln!(out);
    }
    let _ = writeln!(out, "{}", Summary::of(plan).line());
    if any_undocumented(plan, undocumented) {
        let _ = writeln!(out, "{UNDOCUMENTED_NOTE}");
    }
    if any_doubt(plan, definitions) {
        let _ = writeln!(out, "{DOUBT_NOTE}");
    }
}

fn print_resource(
    resource: &ResourcePlan,
    definitions: &[Definition],
    undocumented: &Undocumented,
    out: &mut dyn Write,
) {
    let address = &resource.address;
    match resource.action {
        Action::Create => {
            let _ = writeln!(out, "+ {address} (create)");
        }
        Action::Replace => {
            let _ = writeln!(out, "-/+ {address} (replace)");
        }
        Action::Remove => {
            let _ = writeln!(out, "- {address} (remove)");
        }
        Action::Update | Action::None => {
            let _ = writeln!(out, "~ {address}");
        }
    }
    if resource.action == Action::Remove
        && let Some(caution) = removal_caution(definitions, &resource.kind)
    {
        let _ = writeln!(out, "    caution: {caution}");
    }
    let definition = definitions.iter().find(|d| d.kind == resource.kind);
    let along = sent_with_of(definitions, resource);
    for (index, change) in resource.changes.iter().enumerate() {
        let kind = definition
            .and_then(|d| d.property(&change.name))
            .map(|p| &p.kind);
        let sealed = matches!(kind, Some(PropertyKind::Sealed { .. }));
        let to = if sealed {
            show_sealed(&change.to, change.note.as_deref())
        } else {
            show_property_value(&change.to, kind)
        };
        let label = if undocumented.contains(&(resource.kind.clone(), change.name.clone())) {
            format!("{} (undocumented)", change.name)
        } else {
            change.name.clone()
        };
        let mut line = match &change.from {
            Some(from) => format!(
                "    {label}: {} \u{2192} {to}",
                show_property_value(from, kind)
            ),
            None => format!("    {label}: {to}"),
        };
        // A sealed value carries its note inside its own parentheses.
        if let Some(note) = &change.note
            && !sealed
        {
            line.push_str(&format!("  ({note})"));
        }
        let _ = writeln!(out, "{line}");
        if let Some((_, names)) = along.iter().find(|(at, _)| *at == index) {
            let _ = writeln!(out, "        sent with it: {}", names.join(", "));
        }
        if let Some(doubt) = doubt_of(definitions, &resource.kind, &change.name) {
            let _ = writeln!(out, "        in doubt: {doubt}");
        }
        if let Some(caution) = caution_of(definitions, &resource.kind, &change.name) {
            let _ = writeln!(out, "        caution: {caution}");
        }
    }
    for skipped in &resource.skipped {
        let _ = writeln!(out, "    ? {}: skipped ({})", skipped.name, skipped.reason);
    }
}

fn print_order(order: &OrderPlan, out: &mut dyn Write) {
    let _ = writeln!(out, "~ {} (order)", order.section);
    if let Some(reason) = &order.skipped {
        let _ = writeln!(out, "    ? order: skipped ({reason})");
        return;
    }
    let labels = |labels: &[String]| {
        if labels.is_empty() {
            "(none)".to_owned()
        } else {
            labels.join(", ")
        }
    };
    let mut line = format!(
        "    order: {} \u{2192} {}",
        labels(&order.from),
        labels(&order.to)
    );
    if let Some(note) = &order.note {
        line.push_str(&format!("  ({note})"));
    }
    let _ = writeln!(out, "{line}");
}

/// A sealed value as the plan shows it: the variable it comes from, never the value.
fn show_sealed(value: &Value, note: Option<&str>) -> String {
    let from = match sealed_variable(value) {
        Some(name) => format!("sealed, from ${name}"),
        None => "sealed".to_owned(),
    };
    match note {
        Some(note) => format!("({from}; {note})"),
        None => format!("({from})"),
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

pub(crate) use rollout_engine::show_value;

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
                live: vec![],
                uploads: vec![],
            }],
            orders: vec![],
            warnings: Default::default(),
            contexts: Vec::new(),
        };
        let mut output = Vec::new();
        print_text(
            &plan,
            "production",
            &[definition],
            &Undocumented::new(),
            &mut output,
        );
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

    #[test]
    fn a_kind_rollout_cannot_create_is_shown_as_a_skip_and_is_no_change() {
        let definition = Definition::from_yaml_str(
            "kind: plugin\nsection: plugins\nread:\n  main: { op: GET x/ID }\nproperties:\n  name: { type: string, read: 'main:/name' }\n",
        ).unwrap();
        let reason = "rollout cannot create a plugin: adopt an existing one with rollout state bind plugins.editor <id>";
        let plan = Plan {
            universe: "100".to_owned(),
            resources: vec![ResourcePlan {
                address: "plugins.editor".to_owned(),
                kind: "plugin".to_owned(),
                id: None,
                action: Action::None,
                changes: vec![],
                skipped: vec![rollout_engine::Skipped {
                    name: "(create)".to_owned(),
                    reason: reason.to_owned(),
                }],
                desired: vec![],
                live: vec![],
                uploads: vec![],
            }],
            orders: vec![],
            warnings: Default::default(),
            contexts: Vec::new(),
        };
        // Not a change: `--detailed-exitcode` has nothing to report, and the summary has no create.
        assert!(!plan.has_changes());
        assert_eq!(
            Summary::of(&plan).line(),
            "Plan: no changes. 1 property skipped."
        );
        let mut output = Vec::new();
        print_text(
            &plan,
            "production",
            &[definition],
            &Undocumented::new(),
            &mut output,
        );
        let text = String::from_utf8(output).unwrap();
        assert!(
            text.contains(&format!("? (create): skipped ({reason})")),
            "{text}"
        );
        assert!(
            text.ends_with("Plan: no changes. 1 property skipped.\n"),
            "{text}"
        );
    }
}

#[cfg(test)]
mod order_text_tests {
    use rollout_engine::{OrderPlan, PropertyChange};

    use super::*;

    const THUMBNAIL: &str = "kind: thumbnail\nsection: thumbnails\nlabel: { from: 'item:/altText' }\nlist: { op: GET x/ID, items: /data, id: /imageId }\nproperties:\n  image: { type: file, read: 'item:/imageId' }\n";

    fn order(from: &[&str], to: &[&str]) -> OrderPlan {
        OrderPlan {
            section: "thumbnails".to_owned(),
            kind: "thumbnail".to_owned(),
            from: from.iter().map(|s| (*s).to_owned()).collect(),
            to: to.iter().map(|s| (*s).to_owned()).collect(),
            skipped: None,
            note: None,
            live: vec![],
        }
    }

    fn replacement() -> ResourcePlan {
        ResourcePlan {
            address: "thumbnails.hero".to_owned(),
            kind: "thumbnail".to_owned(),
            id: Some("10".to_owned()),
            action: Action::Replace,
            changes: vec![PropertyChange {
                name: "image".to_owned(),
                from: Some(json!("10")),
                to: json!("hero.png"),
                note: Some("the local file changed".to_owned()),
            }],
            skipped: vec![],
            desired: vec![],
            live: vec![],
            uploads: vec![],
        }
    }

    fn text(plan: &Plan) -> String {
        let definition = Definition::from_yaml_str(THUMBNAIL).unwrap();
        let mut output = Vec::new();
        print_text(
            plan,
            "production",
            &[definition],
            &Undocumented::new(),
            &mut output,
        );
        String::from_utf8(output).unwrap()
    }

    #[test]
    fn a_replacement_and_an_order_change_print_in_the_style_of_the_other_actions() {
        let plan = Plan {
            universe: "100".to_owned(),
            resources: vec![replacement()],
            orders: vec![order(&["second", "hero"], &["hero", "second"])],
            warnings: Default::default(),
            contexts: Vec::new(),
        };
        assert_eq!(
            text(&plan),
            concat!(
                "rollout plan: production (universe 100)\n\n",
                "-/+ thumbnails.hero (replace)\n",
                "    image: 10 \u{2192} hero.png  (the local file changed)\n\n",
                "~ thumbnails (order)\n",
                "    order: second, hero \u{2192} hero, second\n\n",
                "Plan: 1 to replace, 1 to reorder.\n"
            )
        );
    }

    #[test]
    fn an_order_change_alone_is_a_change() {
        let plan = Plan {
            universe: "100".to_owned(),
            resources: vec![],
            orders: vec![order(&["a", "b"], &["b", "a"])],
            warnings: Default::default(),
            contexts: Vec::new(),
        };
        assert!(plan.has_changes());
        assert_eq!(
            text(&plan),
            "rollout plan: production (universe 100)\n\n~ thumbnails (order)\n    order: a, b \u{2192} b, a\n\nPlan: 1 to reorder.\n"
        );
    }

    #[test]
    fn an_order_that_could_not_be_compared_is_shown_as_skipped_and_is_no_change() {
        let mut skipped = order(&[], &["a", "b"]);
        skipped.skipped = Some("the live order could not be read".to_owned());
        let plan = Plan {
            universe: "100".to_owned(),
            resources: vec![],
            orders: vec![skipped],
            warnings: Default::default(),
            contexts: Vec::new(),
        };
        assert!(!plan.has_changes());
        assert_eq!(
            text(&plan),
            "rollout plan: production (universe 100)\n\n~ thumbnails (order)\n    ? order: skipped (the live order could not be read)\n\nPlan: no changes.\n"
        );
    }

    #[test]
    fn a_new_section_prints_none_for_the_old_sequence_and_a_note_after_the_line() {
        let mut first = order(&[], &["a"]);
        first.note = Some("apply will skip this: no cookie".to_owned());
        let plan = Plan {
            universe: "100".to_owned(),
            resources: vec![],
            orders: vec![first],
            warnings: Default::default(),
            contexts: Vec::new(),
        };
        assert_eq!(
            text(&plan),
            "rollout plan: production (universe 100)\n\n~ thumbnails (order)\n    order: (none) \u{2192} a  (apply will skip this: no cookie)\n\nPlan: 1 to reorder.\n"
        );
    }

    #[test]
    fn the_json_has_the_replacement_the_order_entry_and_both_counts() {
        let plan = Plan {
            universe: "100".to_owned(),
            resources: vec![replacement()],
            orders: vec![order(&["second", "hero"], &["hero", "second"])],
            warnings: Default::default(),
            contexts: Vec::new(),
        };
        let value = plan_json(&plan, "production", &Undocumented::new());
        assert_eq!(value["resources"][0]["action"], "replace");
        assert_eq!(value["resources"][0]["id"], "10");
        assert_eq!(
            value["orders"],
            json!([{
                "section": "thumbnails",
                "kind": "thumbnail",
                "from": ["second", "hero"],
                "to": ["hero", "second"],
                "skipped": null,
                "note": null
            }])
        );
        assert_eq!(
            value["summary"],
            json!({"create": 0, "replace": 1, "update": 0, "remove": 0, "order": 1, "skipped": 0})
        );
    }
}

#[cfg(test)]
mod doubt_tests {
    use rollout_engine::PropertyChange;
    use rollout_resources::builtin_definition;

    use super::*;

    const PLAYER: &str = "An update must carry the whole default value and the whole value location: a live call with both was accepted on 2026-12-01, made by hand. rollout's own update has not been run since it began sending both.";
    const ALT: &str = "Roblox's document says this call refuses the source language (error 26, You can't update translations for source language).";

    fn definitions() -> Vec<Definition> {
        ["experience", "thumbnail", "playerAttribute"]
            .iter()
            .map(|kind| builtin_definition(kind).unwrap().unwrap())
            .collect()
    }

    fn change(name: &str, from: Option<Value>, to: Value) -> PropertyChange {
        PropertyChange {
            name: name.to_owned(),
            from,
            to,
            note: None,
        }
    }

    fn resource(
        address: &str,
        kind: &str,
        action: Action,
        changes: Vec<PropertyChange>,
    ) -> ResourcePlan {
        ResourcePlan {
            address: address.to_owned(),
            kind: kind.to_owned(),
            id: Some("10".to_owned()),
            action,
            changes,
            skipped: vec![],
            desired: vec![],
            live: vec![],
            uploads: vec![],
        }
    }

    fn plan_of(resources: Vec<ResourcePlan>) -> Plan {
        Plan {
            universe: "100".to_owned(),
            resources,
            orders: vec![],
            warnings: Default::default(),
            contexts: Vec::new(),
        }
    }

    fn text(plan: &Plan) -> String {
        let mut output = Vec::new();
        print_text(
            plan,
            "production",
            &definitions(),
            &Undocumented::new(),
            &mut output,
        );
        String::from_utf8(output).unwrap()
    }

    #[test]
    fn an_update_that_writes_a_property_in_doubt_says_why_under_the_change() {
        let plan = plan_of(vec![resource(
            "playerAttributes.skill",
            "playerAttribute",
            Action::Update,
            vec![
                change("defaultValue.numericValue", Some(json!(1000)), json!(1200)),
                change("name", Some(json!("Old")), json!("New")),
            ],
        )]);
        assert_eq!(
            text(&plan),
            format!(
                "rollout plan: production (universe 100)\n\n~ playerAttributes.skill\n    defaultValue.numericValue: 1000 \u{2192} 1200\n        in doubt: {PLAYER}\n    name: Old \u{2192} New\n\nPlan: 1 to update.\n{DOUBT_NOTE}\n"
            )
        );
        assert_eq!(
            DOUBT_NOTE,
            "Some of these writes are in doubt and have not been tried against Roblox; each says why."
        );
    }

    #[test]
    fn a_create_and_a_replacement_say_why_too() {
        let create = resource(
            "thumbnails.hero",
            "thumbnail",
            Action::Create,
            vec![change("altText", None, json!("Hero"))],
        );
        assert_eq!(
            text(&plan_of(vec![create])),
            format!(
                "rollout plan: production (universe 100)\n\n+ thumbnails.hero (create)\n    altText: Hero\n        in doubt: {ALT}\n\nPlan: 1 to create.\n{DOUBT_NOTE}\n"
            )
        );
        let replace = resource(
            "thumbnails.hero",
            "thumbnail",
            Action::Replace,
            vec![change("altText", Some(json!("Old")), json!("Hero"))],
        );
        assert_eq!(
            text(&plan_of(vec![replace])),
            format!(
                "rollout plan: production (universe 100)\n\n-/+ thumbnails.hero (replace)\n    altText: Old \u{2192} Hero\n        in doubt: {ALT}\n\nPlan: 1 to replace.\n{DOUBT_NOTE}\n"
            )
        );
    }

    #[test]
    fn a_property_in_doubt_that_is_not_changing_prints_nothing() {
        let plan = plan_of(vec![resource(
            "experience",
            "experience",
            Action::Update,
            vec![change("name", Some(json!("Old")), json!("New"))],
        )]);
        let shown = text(&plan);
        assert!(!shown.contains("doubt"), "{shown}");
        let value = {
            let mut value = plan_json(&plan, "production", &Undocumented::new());
            add_doubts(&mut value, &plan, &definitions());
            value
        };
        assert!(value["resources"][0]["changes"][0].get("doubt").is_none());
    }

    #[test]
    fn json_carries_the_doubt_on_the_change_that_has_one() {
        let plan = plan_of(vec![resource(
            "playerAttributes.skill",
            "playerAttribute",
            Action::Update,
            vec![
                change("defaultValue.numericValue", Some(json!(1000)), json!(1200)),
                change("name", Some(json!("Old")), json!("New")),
            ],
        )]);
        let mut value = plan_json(&plan, "production", &Undocumented::new());
        add_doubts(&mut value, &plan, &definitions());
        let changes = &value["resources"][0]["changes"];
        assert_eq!(changes[0]["doubt"], json!(PLAYER));
        assert!(changes[1].get("doubt").is_none());
    }
}

#[cfg(test)]
mod caution_tests {
    use rollout_engine::PropertyChange;
    use rollout_resources::builtin_with_patches;

    use super::*;

    const AVATAR: &str = "Roblox's document lists, among this change's errors, a failure to shut down all instances of the game after changing the avatar type, which suggests the change shuts its servers down.";
    const VOICE: &str =
        "Roblox's document says updating this value will not affect active servers.";
    const PLACE: &str = "Roblox's document says the experience's name and description can be updated by updating the root place's, so changing these on the root place changes the experience's.";
    const SECRET: &str =
        "Roblox's document says deleting a secret is permanent and cannot be undone.";
    const ALT_DOUBT: &str = "Roblox's document says this call refuses the source language (error 26, You can't update translations for source language).";
    const ALT_CAUTION: &str = "Roblox's document says this changes more.";

    fn definitions() -> Vec<Definition> {
        let patch = json!({"properties": {"altText": {"caution": ALT_CAUTION}}});
        let mut all = builtin_with_patches(&[("thumbnail", &patch)]).unwrap();
        all.retain(|d| ["experience", "thumbnail", "place", "secret"].contains(&d.kind.as_str()));
        all
    }

    fn change(name: &str, from: Option<Value>, to: Value) -> PropertyChange {
        PropertyChange {
            name: name.to_owned(),
            from,
            to,
            note: None,
        }
    }

    fn resource(
        address: &str,
        kind: &str,
        action: Action,
        changes: Vec<PropertyChange>,
    ) -> ResourcePlan {
        ResourcePlan {
            address: address.to_owned(),
            kind: kind.to_owned(),
            id: Some("10".to_owned()),
            action,
            changes,
            skipped: vec![],
            desired: vec![],
            live: vec![],
            uploads: vec![],
        }
    }

    fn plan_of(resources: Vec<ResourcePlan>) -> Plan {
        Plan {
            universe: "100".to_owned(),
            resources,
            orders: vec![],
            warnings: Default::default(),
            contexts: Vec::new(),
        }
    }

    fn text(plan: &Plan) -> String {
        let mut output = Vec::new();
        print_text(
            plan,
            "production",
            &definitions(),
            &Undocumented::new(),
            &mut output,
        );
        String::from_utf8(output).unwrap()
    }

    fn json_of(plan: &Plan) -> Value {
        let mut value = plan_json(plan, "production", &Undocumented::new());
        add_doubts(&mut value, plan, &definitions());
        add_cautions(&mut value, plan, &definitions());
        value
    }

    const HEAD: &str = "rollout plan: production (universe 100)\n\n";

    #[test]
    fn an_update_says_the_caution_without_the_settled_avatar_doubt() {
        let plan = plan_of(vec![resource(
            "experience",
            "experience",
            Action::Update,
            vec![
                change("avatar.type", Some(json!("r6")), json!("r15")),
                change("voiceChat", Some(json!(false)), json!(true)),
                change("name", Some(json!("Old")), json!("New")),
            ],
        )]);
        assert_eq!(
            text(&plan),
            format!(
                "{HEAD}~ experience\n    avatar.type: r6 \u{2192} r15\n        caution: {AVATAR}\n    voiceChat: false \u{2192} true\n        caution: {VOICE}\n    name: Old \u{2192} New\n\nPlan: 1 to update.\n"
            )
        );
    }

    #[test]
    fn a_caution_alone_adds_no_line_after_the_summary() {
        let plan = plan_of(vec![resource(
            "places.main",
            "place",
            Action::Update,
            vec![change("name", Some(json!("Old")), json!("New"))],
        )]);
        assert_eq!(
            text(&plan),
            format!(
                "{HEAD}~ places.main\n    name: Old \u{2192} New\n        caution: {PLACE}\n\nPlan: 1 to update.\n"
            )
        );
    }

    #[test]
    fn a_create_and_a_replacement_say_the_caution_too() {
        let create = resource(
            "thumbnails.hero",
            "thumbnail",
            Action::Create,
            vec![change("altText", None, json!("Hero"))],
        );
        assert_eq!(
            text(&plan_of(vec![create])),
            format!(
                "{HEAD}+ thumbnails.hero (create)\n    altText: Hero\n        in doubt: {ALT_DOUBT}\n        caution: {ALT_CAUTION}\n\nPlan: 1 to create.\n{DOUBT_NOTE}\n"
            )
        );
        let replace = resource(
            "thumbnails.hero",
            "thumbnail",
            Action::Replace,
            vec![change("altText", Some(json!("Old")), json!("Hero"))],
        );
        assert_eq!(
            text(&plan_of(vec![replace])),
            format!(
                "{HEAD}-/+ thumbnails.hero (replace)\n    altText: Old \u{2192} Hero\n        in doubt: {ALT_DOUBT}\n        caution: {ALT_CAUTION}\n\nPlan: 1 to replace.\n{DOUBT_NOTE}\n"
            )
        );
    }

    #[test]
    fn a_removal_says_the_removes_caution_under_it() {
        let remove = resource("secrets.old", "secret", Action::Remove, vec![]);
        assert_eq!(
            text(&plan_of(vec![remove])),
            format!("{HEAD}- secrets.old (remove)\n    caution: {SECRET}\n\nPlan: 1 to remove.\n")
        );
    }

    #[test]
    fn a_property_with_a_caution_that_is_not_changing_prints_nothing() {
        let plan = plan_of(vec![resource(
            "places.main",
            "place",
            Action::Update,
            vec![change("reservedSlots", Some(json!(1)), json!(2))],
        )]);
        let shown = text(&plan);
        assert!(!shown.contains("caution"), "{shown}");
        let value = json_of(&plan);
        assert!(value["resources"][0]["changes"][0].get("caution").is_none());
        assert!(value["resources"][0].get("caution").is_none());
    }

    #[test]
    fn json_carries_the_caution_on_the_change_or_the_removal() {
        let plan = plan_of(vec![
            resource(
                "experience",
                "experience",
                Action::Update,
                vec![
                    change("avatar.type", Some(json!("r6")), json!("r15")),
                    change("name", Some(json!("Old")), json!("New")),
                ],
            ),
            resource("secrets.old", "secret", Action::Remove, vec![]),
        ]);
        let value = json_of(&plan);
        let changes = &value["resources"][0]["changes"];
        assert_eq!(changes[0]["caution"], json!(AVATAR));
        assert!(changes[0].get("doubt").is_none());
        assert!(changes[1].get("caution").is_none());
        assert_eq!(value["resources"][1]["caution"], json!(SECRET));
    }
}
