//! `rollout plan`: compare the project with the live experience and print
//! what would change. Read-only.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use clap::Args;
use rollout_client::Credentials;
use rollout_engine::{
    Action, EngineError, LockSeen, MoneyChange, OrderPlan, Origin, Plan, PlanInput, ResourcePlan,
    Sealing, SentWith,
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
    /// Exit 2 when the plan has changes, when a create an earlier run started is still unsettled,
    /// or when a property that commits money could not be judged (apply fails that resource).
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
        env,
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
        other_tables: &context.other_tables,
        unknown_tables: &context.unknown_tables,
    };
    let sealing = Sealing {
        env,
        rewrite: &args.rewrite,
    };
    // The state was read above, and the engine reads the lock before Roblox: a run that is
    // applying has taken it before its first save, so this plan is either made from a state that
    // run has already moved, or sees the lock. It cannot be trusted until that run is over.
    let plan = match rollout_engine::plan_guarded(&context.client, &input, &context.store, &sealing)
        .await
    {
        Ok(plan) => plan,
        Err(error) => {
            let _ = writeln!(
                err,
                "error: {}",
                engine_message(&error, &context.origins, &context.environment, &context.dir)
            );
            return error_code(&error);
        }
    };

    match &plan.lock {
        Some(LockSeen::Held { .. }) => {
            let _ = writeln!(
                err,
                "warning: another apply is running on {}; this plan may be out of date before it is read",
                context.environment.name
            );
        }
        Some(LockSeen::Damaged) => {
            let _ = writeln!(
                err,
                "warning: {}",
                crate::state::lock_damaged_message(&context.environment.name)
            );
        }
        Some(LockSeen::Unreadable(reason)) => {
            let _ = writeln!(err, "warning: {reason}");
        }
        Some(LockSeen::Free | LockSeen::Expired { .. }) | None => {}
    }

    let undocumented = undocumented_properties(&context.definitions, context.client.spec());
    if args.json {
        let mut value = plan_json(&plan, &context.environment.name, &undocumented);
        add_doubts(&mut value, &plan, &context.definitions);
        add_cautions(&mut value, &plan, &context.definitions);
        add_sent_with_doubts(&mut value, &plan, &context.definitions);
        add_spending(&mut value, &plan, &context.definitions);
        let notes = notes_of(&context.notes, &plan);
        add_project_notes(&mut value, &notes);
        let text = serde_json::to_string_pretty(&value).unwrap_or_default();
        let _ = writeln!(out, "{text}");
    } else {
        print_text_noting(
            &plan,
            &context.environment.name,
            &context.definitions,
            &undocumented,
            &notes_of(&context.notes, &plan),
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
    // A create that an earlier run started and never recorded is held back, so it is not a change
    // to apply; but it is something to settle, and a plan that has it is not a clean one. Nor is
    // one with a property that commits money whose live value could not be read: it is not a
    // change either, and apply fails the resource for it, so a plan job must not pass over it.
    if args.detailed_exitcode
        && (plan.has_changes()
            || !plan.pending_creates().is_empty()
            || plan.unjudged_resources() > 0)
    {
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

/// What an engine error says. `Invalid` displays as `location: message`. When an override of the
/// environment set the value, the overrides are named after the location (see
/// [`crate::context::name_the_overrides`]); when the location is in a resource that came from a
/// fragment and no override set the value, the fragment is (see
/// [`crate::context::name_the_fragment`]).
pub(crate) fn engine_message(
    error: &EngineError,
    origins: &rollout_engine::Origins,
    environment: &rollout_engine::Environment,
    project: &Path,
) -> String {
    let text = match error {
        EngineError::Invalid { location, message } => {
            crate::context::name_the_overrides(location, message, environment)
                .or_else(|| {
                    crate::context::name_the_fragment(location, message, origins, environment)
                })
                .unwrap_or_else(|| error.to_string())
        }
        other => other.to_string(),
    };
    // A command in the text that needs `--env` says which environment this run is for, and which project when this run
    // was given one: the command runs in whatever folder the person is in, so it must be able to be pasted as printed.
    let mut flags = flag_with("--env", &environment.name);
    if project != Path::new(".") {
        flags.push(' ');
        flags.push_str(&flag_with("--project", &project.to_string_lossy()));
    }
    text.replace(rollout_engine::THIS_ENVIRONMENT_FLAG, &flags)
}

/// A flag and its value as a person can paste them. A value that starts with `-` is joined to the flag, `--env=-x`,
/// because the command line reader takes `--env -x` for two flags; any other value follows the flag after a space.
pub(crate) fn flag_with(flag: &str, value: &str) -> String {
    if value.starts_with('-') {
        format!("{flag}={}", shell_word(value))
    } else {
        format!("{flag} {}", shell_word(value))
    }
}

/// A word of a command line that a person can paste as printed. A name of only ASCII letters, digits, `.`, `_` and `-`
/// is as it is; anything else is in single quotes, which POSIX shells read literally, and so does PowerShell (7, and
/// Windows PowerShell 5.1 for a word that has neither a double quote nor a typographic single quote). A single quote
/// inside is written the POSIX way, `'\''` (close the quote, an escaped quote, open it again); PowerShell reads that
/// form differently. So the word is right for a POSIX shell always, and for PowerShell except when the word holds a
/// single quote, a double quote (Windows PowerShell 5.1 splits the argument there) or U+2019 (PowerShell takes it for
/// a single quote, and the line does not parse). The guide says so ("Assets you upload" in
/// `docs/guide/project-file.md`).
fn shell_word(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// What the plan says to a job that applies unattended: what reading the project had to say, and each record of a
/// replacement that is held until a person settles it (`Plan::held_record_notes`).
pub(crate) fn notes_of(project: &[String], plan: &Plan) -> Vec<String> {
    let mut notes = project.to_vec();
    notes.extend(plan.held_record_notes());
    notes
}

/// Adds `"notes": [...]` to the `--json` form of a plan when reading the project had something to
/// say: an `optional` include that found no file. A plan with none has no such key.
pub(crate) fn add_project_notes(value: &mut Value, notes: &[String]) {
    if !notes.is_empty() {
        value["notes"] = json!(notes);
    }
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
                    .filter_map(|(_, write)| target_op(&write.target)),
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

/// Whether any change in the plan writes a property whose write is in doubt, or carries one.
fn any_doubt(plan: &Plan, definitions: &[Definition]) -> bool {
    plan.resources.iter().any(|resource| {
        resource
            .changes
            .iter()
            .any(|c| doubt_of(definitions, &resource.kind, &c.name).is_some())
            || sent_with_of(resource)
                .iter()
                .flat_map(|(_, items)| items)
                .any(|item| doubt_of(definitions, &resource.kind, &item.name).is_some())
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

/// Whether the plan's removal of a resource is a forget: nothing is sent and nothing is discarded, so the
/// `remove` call's caution does not apply to it.
fn is_forget(planned: &rollout_engine::plan::ResourcePlan) -> bool {
    planned
        .notes
        .iter()
        .any(|note| note.name == rollout_engine::plan::FORGET_NOTE)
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
            && !is_forget(planned)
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

/// The properties a change sends along that are not changes themselves, with their values and
/// where the values come from, by the position of the change in its resource's `changes`.
fn sent_with_of(resource: &ResourcePlan) -> &[(usize, Vec<SentWith>)] {
    &resource.sent_with
}

/// Adds the property's `doubt` and `caution` to each `sentWith` entry of the `--json` form that has one, the
/// `label` of an entry whose value is the ID a label was turned into, and, to a change whose call goes without a
/// value the project left out and the definition says what that means, `without`: `{ "name", "says" }` for each. The
/// entries themselves are the engine's (`Plan::to_json`): one JSON form of what a write sends.
pub(crate) fn add_sent_with_doubts(value: &mut Value, plan: &Plan, definitions: &[Definition]) {
    for (resource, planned) in plan.resources.iter().enumerate() {
        for change in 0..planned.changes.len() {
            let without: Vec<Value> = left_out(definitions, planned, change)
                .into_iter()
                .map(|(name, says)| json!({"name": name, "says": says}))
                .collect();
            let Some(change_entry) = value
                .get_mut("resources")
                .and_then(|r| r.get_mut(resource))
                .and_then(|r| r.get_mut("changes"))
                .and_then(|c| c.get_mut(change))
            else {
                continue;
            };
            if !without.is_empty() {
                change_entry["without"] = Value::Array(without);
            }
            let Some(entries) = change_entry
                .get_mut("sentWith")
                .and_then(Value::as_array_mut)
            else {
                continue;
            };
            for entry in entries {
                let name = entry
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_default();
                let doubt = doubt_of(definitions, &planned.kind, &name).map(str::to_owned);
                let caution = caution_of(definitions, &planned.kind, &name).map(str::to_owned);
                let label = labelled(definitions, planned, &name, entry.get("value"))
                    .map(|(label, _)| label);
                if let Some(doubt) = doubt {
                    entry["doubt"] = json!(doubt);
                }
                if let Some(caution) = caution {
                    entry["caution"] = json!(caution);
                }
                if let Some(label) = label {
                    entry["label"] = json!(label);
                }
            }
        }
    }
}

/// The label the project gave a value that the plan sends as the ID it was turned into (`translate`), and the
/// value shown with it (`other (variant 9002)`), for the property `name` whose sent value is `sent`.
fn labelled(
    definitions: &[Definition],
    resource: &ResourcePlan,
    name: &str,
    sent: Option<&Value>,
) -> Option<(String, String)> {
    let translate = definitions
        .iter()
        .find(|d| d.kind == resource.kind)?
        .property(name)?
        .translate
        .as_ref()?;
    let label = resource
        .desired
        .iter()
        .find(|(n, _)| n == name)
        .and_then(|(_, v)| v.as_str())?;
    let id = match sent? {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let shown = match &translate.called {
        Some(called) => format!("{label} ({called} {id})"),
        None => format!("{label} ({id})"),
    };
    Some((label.to_owned(), shown))
}

/// What the definition says of a change's call going without a value the project left out (`when-left-out`): each
/// value for the call that the value of the change chooses, that is optional, that the project did not set, with
/// the definition's sentence.
fn left_out(
    definitions: &[Definition],
    resource: &ResourcePlan,
    change: usize,
) -> Vec<(String, String)> {
    let Some(planned) = resource.changes.get(change) else {
        return Vec::new();
    };
    let Some(definition) = definitions.iter().find(|d| d.kind == resource.kind) else {
        return Vec::new();
    };
    rollout_resources::call_inputs(definition, &planned.name, &planned.to)
        .into_iter()
        .filter(|(_, optional)| *optional)
        .filter(|(input, _)| !resource.desired.iter().any(|(n, _)| n == input))
        .filter_map(|(input, _)| {
            let says = definition.property(&input)?.when_left_out.clone()?;
            Some((input, says))
        })
        .collect()
}

/// Whether carrying out a resource's plan would commit money, by its kind's definition.
fn commits_money(resource: &ResourcePlan, definitions: &[Definition]) -> bool {
    definitions
        .iter()
        .find(|d| d.kind == resource.kind)
        .is_some_and(|definition| rollout_engine::spends_money(definition, resource))
}

/// Adds `"spendsMoney": true` to each resource in the `--json` form whose plan would commit money
/// ("A guard on spending" in `docs/13`). A resource that commits none has no such key.
pub(crate) fn add_spending(value: &mut Value, plan: &Plan, definitions: &[Definition]) {
    for (resource, planned) in plan.resources.iter().enumerate() {
        if !commits_money(planned, definitions) {
            continue;
        }
        if let Some(entry) = value.get_mut("resources").and_then(|r| r.get_mut(resource)) {
            entry["spendsMoney"] = json!(true);
        }
    }
}

/// The last line of a plan that commits money: how many resources it is, and what apply does about
/// them. `None` when the plan commits none.
fn money_line(plan: &Plan, definitions: &[Definition]) -> Option<String> {
    let count = plan
        .resources
        .iter()
        .filter(|resource| commits_money(resource, definitions))
        .count();
    match count {
        0 => None,
        1 => Some(
            "1 resource would commit money; rollout apply skips it unless --allow-spending is given."
                .to_owned(),
        ),
        n => Some(format!(
            "{n} resources would commit money; rollout apply skips them unless --allow-spending is given."
        )),
    }
}

/// The heading of the list of creates an earlier run started and never recorded that no resource of
/// the plan holds back (`Plan::unsettled`).
/// What the plan says above what a kind that is only observed found.
const OBSERVED_HEADING: &str = "Observed (rollout reads these and never writes them):";
const UNSETTLED_HEADING: &str = "Creates an earlier run started and never recorded:";

const DOUBT_NOTE: &str = "Some of these writes are in doubt: Roblox may refuse them, or not do what they ask; each says why.";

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

/// The text of a plan with nothing to note about reading the project: what a project with no
/// `$include` prints.
#[cfg(test)]
pub(crate) fn print_text(
    plan: &Plan,
    environment: &str,
    definitions: &[Definition],
    undocumented: &Undocumented,
    out: &mut dyn Write,
) {
    print_text_noting(plan, environment, definitions, undocumented, &[], out);
}

/// As [`print_text`], with what reading the project had to say, each as a `note:` line under the
/// heading: an `optional` include that found no file is said every time the plan is made.
pub(crate) fn print_text_noting(
    plan: &Plan,
    environment: &str,
    definitions: &[Definition],
    undocumented: &Undocumented,
    notes: &[String],
    out: &mut dyn Write,
) {
    let _ = writeln!(
        out,
        "rollout plan: {environment} (universe {})",
        plan.universe
    );
    let _ = writeln!(out);
    if !notes.is_empty() {
        for note in notes {
            let _ = writeln!(out, "note: {note}");
        }
        let _ = writeln!(out);
    }
    for resource in &plan.resources {
        if resource.action == Action::None
            && resource.skipped.is_empty()
            && resource.notes.is_empty()
        {
            continue;
        }
        print_resource(resource, definitions, undocumented, out);
        let _ = writeln!(out);
    }
    for order in &plan.orders {
        print_order(order, out);
        let _ = writeln!(out);
    }
    // The creates an earlier run started that no resource above holds back: each is named, so a
    // person finds what to settle even when the project no longer mentions it.
    if !plan.unsettled.is_empty() {
        let _ = writeln!(out, "{UNSETTLED_HEADING}");
        for entry in &plan.unsettled {
            let _ = writeln!(out, "  {}: {}", entry.address, entry.reason);
        }
        let _ = writeln!(out);
    }
    // What a kind that is only observed found: no change, and nothing here is written.
    if !plan.observed.is_empty() {
        let _ = writeln!(out, "{OBSERVED_HEADING}");
        for observation in &plan.observed {
            for line in observation.lines() {
                let _ = writeln!(out, "{line}");
            }
        }
        let _ = writeln!(out);
    }
    let _ = writeln!(out, "{}", Summary::of(plan).line());
    if any_undocumented(plan, undocumented) {
        let _ = writeln!(out, "{UNDOCUMENTED_NOTE}");
    }
    if any_doubt(plan, definitions) {
        let _ = writeln!(out, "{DOUBT_NOTE}");
    }
    if let Some(line) = money_line(plan, definitions) {
        let _ = writeln!(out, "{line}");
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
        && !is_forget(resource)
        && let Some(caution) = removal_caution(definitions, &resource.kind)
    {
        let _ = writeln!(out, "    caution: {caution}");
    }
    let definition = definitions.iter().find(|d| d.kind == resource.kind);
    if resource.action == Action::Remove
        && definition.is_some_and(|d| matches!(d.remove, RemoveDef::None))
    {
        let _ = writeln!(
            out,
            "    rollout only forgets it: Roblox has no way to remove it, so it stays"
        );
    }
    let along = sent_with_of(resource);
    for (index, change) in resource.changes.iter().enumerate() {
        let kind = definition
            .and_then(|d| d.property(&change.name))
            .map(|p| &p.kind);
        let sealed = matches!(kind, Some(PropertyKind::Sealed { .. }));
        let (to, to_cut) = if sealed {
            (show_sealed(&change.to, change.note.as_deref()), false)
        } else {
            show_property_value_cut(&change.to, kind)
        };
        let mut from_cut = false;
        let label = if undocumented.contains(&(resource.kind.clone(), change.name.clone())) {
            format!("{} (undocumented)", change.name)
        } else {
            change.name.clone()
        };
        let mut line = match &change.from {
            Some(from) => {
                let (shown, cut) = show_property_value_cut(from, kind);
                from_cut = cut;
                format!("    {label}: {shown} \u{2192} {to}")
            }
            None => format!("    {label}: {to}"),
        };
        // A sealed value carries its note inside its own parentheses.
        if let Some(note) = &change.note
            && !sealed
        {
            line.push_str(&format!("  ({note})"));
        }
        if to_cut || from_cut {
            line.push_str(CUT_NOTE);
        }
        let _ = writeln!(out, "{line}");
        if let Some((_, items)) = along.iter().find(|(at, _)| *at == index) {
            let _ = writeln!(out, "        sent with it:");
            for item in items {
                let item_kind = definition
                    .and_then(|d| d.property(&item.name))
                    .map(|p| &p.kind);
                let shown = match item.from {
                    Origin::Environment => show_sealed(&item.value, None),
                    _ => show_whole_value(&item.value, item_kind),
                };
                let suffix = match item.from {
                    Origin::Project | Origin::Environment => "",
                    Origin::Roblox => "  (from Roblox)",
                    Origin::Default => "  (default)",
                };
                let shown = labelled(definitions, resource, &item.name, Some(&item.value))
                    .map_or(shown, |(_, shown)| shown);
                let _ = writeln!(out, "            {}: {shown}{suffix}", item.name);
                if let Some(doubt) = doubt_of(definitions, &resource.kind, &item.name) {
                    let _ = writeln!(out, "                in doubt: {doubt}");
                }
                if let Some(caution) = caution_of(definitions, &resource.kind, &item.name) {
                    let _ = writeln!(out, "                caution: {caution}");
                }
            }
        }
        for (name, says) in left_out(definitions, resource, index) {
            let _ = writeln!(out, "        {name} not set: {says}");
        }
        if let Some(doubt) = doubt_of(definitions, &resource.kind, &change.name) {
            let _ = writeln!(out, "        in doubt: {doubt}");
        }
        if let Some(caution) = caution_of(definitions, &resource.kind, &change.name) {
            let _ = writeln!(out, "        caution: {caution}");
        }
    }
    if let Some(definition) = definition
        && rollout_engine::spends_money(definition, resource)
    {
        let money = rollout_engine::money_changes(definition, resource);
        for MoneyChange { name, value } in &money {
            let kind = definition.property(name).map(|p| &p.kind);
            let _ = writeln!(
                out,
                "    spends money: {name} {}",
                show_whole_value(value, kind)
            );
        }
        // The create commits money by its own mark, with no money property among what it carries.
        if money.is_empty() {
            let _ = writeln!(out, "    spends money: creating this commits money");
        }
    }
    for skipped in &resource.skipped {
        let _ = writeln!(out, "    ? {}: skipped ({})", skipped.name, skipped.reason);
    }
    // A property that commits money and could not be read is not written, and is not passed over:
    // apply fails the resource for it, and says so here first.
    if !resource.unjudged.is_empty() {
        let names: Vec<&str> = resource.unjudged.iter().map(|u| u.name.as_str()).collect();
        let (verb, them) = if names.len() == 1 {
            ("commits", "it")
        } else {
            ("commit", "them")
        };
        let _ = writeln!(
            out,
            "    ! {} {verb} money and could not be judged: nothing is sent for {them}, and rollout apply fails this resource",
            name_list(&names)
        );
    }
    // What is worth saying of a property that is not a change.
    for note in &resource.notes {
        let _ = writeln!(out, "    note: {}: {}", note.name, note.text);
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

/// The names as a list in a sentence: `a`, `a and b`, `a, b and c`.
fn name_list(names: &[&str]) -> String {
    match names.split_last() {
        Some((last, [])) => (*last).to_owned(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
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
#[cfg(test)]
fn show_property_value(value: &Value, kind: Option<&PropertyKind>) -> String {
    show_property_value_cut(value, kind).0
}

/// As [`show_property_value`], and whether the text was cut.
fn show_property_value_cut(value: &Value, kind: Option<&PropertyKind>) -> (String, bool) {
    if matches!(kind, Some(PropertyKind::Json)) {
        let text = value.to_string();
        if text.chars().count() > 80 {
            let short: String = text.chars().take(79).collect();
            return (format!("{short}\u{2026}"), true);
        }
        return (text, false);
    }
    (
        show_value(value, matches!(kind, Some(PropertyKind::File { .. }))),
        false,
    )
}

/// A value that is sent with a change, printed whole: what the write carries is never cut.
fn show_whole_value(value: &Value, kind: Option<&PropertyKind>) -> String {
    if matches!(kind, Some(PropertyKind::Json)) {
        return value.to_string();
    }
    show_value(value, matches!(kind, Some(PropertyKind::File { .. })))
}

/// What a line says when either side of its change was cut.
const CUT_NOTE: &str = "  \u{2026} (cut; rollout plan --json has all of it)";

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
                notes: vec![],
                desired: vec![],
                live: vec![],
                defaulted: vec![],
                sent_with: vec![],
                uploads: vec![],
                unjudged: vec![],
            }],
            orders: vec![],
            warnings: Default::default(),
            contexts: Vec::new(),
            versions: Vec::new(),
            lock: None,
            unsettled: Vec::new(),
            observed: Vec::new(),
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
                notes: vec![],
                desired: vec![],
                live: vec![],
                defaulted: vec![],
                sent_with: vec![],
                uploads: vec![],
                unjudged: vec![],
            }],
            orders: vec![],
            warnings: Default::default(),
            contexts: Vec::new(),
            versions: Vec::new(),
            lock: None,
            unsettled: Vec::new(),
            observed: Vec::new(),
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
            notes: vec![],
            desired: vec![],
            live: vec![],
            defaulted: vec![],
            sent_with: vec![],
            uploads: vec![],
            unjudged: vec![],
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
            versions: Vec::new(),
            lock: None,
            unsettled: Vec::new(),
            observed: Vec::new(),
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
            versions: Vec::new(),
            lock: None,
            unsettled: Vec::new(),
            observed: Vec::new(),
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
            versions: Vec::new(),
            lock: None,
            unsettled: Vec::new(),
            observed: Vec::new(),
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
            versions: Vec::new(),
            lock: None,
            unsettled: Vec::new(),
            observed: Vec::new(),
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
            versions: Vec::new(),
            lock: None,
            unsettled: Vec::new(),
            observed: Vec::new(),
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

    const CUSTOM: &str = "Seen live on 2026-12-02: the update sets the weight of each signal the map names, and a signal the map leaves out keeps the weight it had (a map of no entries, sent for a signal at weight 1, left it at 1; a map naming only a, sent to a configuration with signals a and b, left b's weight as it was), so rollout compares the map as a merge and sends the entries that differ; not tried: an entry for a signal that does not exist yet.";
    const ALT: &str = "Roblox's document says this call refuses the source language (error 26, You can't update translations for source language).";

    fn definitions() -> Vec<Definition> {
        // The built-in thumbnail offers no write, so the doubt on a create and a replacement is
        // shown over the fixture that still has them, with the doubt it used to carry.
        let mut thumbnail = Definition::from_yaml_str(include_str!(
            "../../rollout-resources/fixtures/writable-thumbnail.yml"
        ))
        .unwrap();
        for (name, property) in &mut thumbnail.properties {
            if name == "altText" {
                property.doubt = Some(ALT.to_owned());
            }
        }
        let mut all: Vec<Definition> = ["experience", "scoringConfiguration"]
            .iter()
            .map(|kind| builtin_definition(kind).unwrap().unwrap())
            .collect();
        all.push(thumbnail);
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
            notes: vec![],
            desired: vec![],
            live: vec![],
            defaulted: vec![],
            sent_with: vec![],
            uploads: vec![],
            unjudged: vec![],
        }
    }

    fn plan_of(resources: Vec<ResourcePlan>) -> Plan {
        Plan {
            universe: "100".to_owned(),
            resources,
            orders: vec![],
            warnings: Default::default(),
            contexts: Vec::new(),
            versions: Vec::new(),
            lock: None,
            unsettled: Vec::new(),
            observed: Vec::new(),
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
            "scoringConfigurations.casual",
            "scoringConfiguration",
            Action::Update,
            vec![
                change("customSignalWeights", Some(json!({})), json!({"skill": 8})),
                change("name", Some(json!("Old")), json!("New")),
            ],
        )]);
        assert_eq!(
            text(&plan),
            format!(
                "rollout plan: production (universe 100)\n\n~ scoringConfigurations.casual\n    customSignalWeights: {{}} \u{2192} {{\"skill\":8}}\n        in doubt: {CUSTOM}\n    name: Old \u{2192} New\n\nPlan: 1 to update.\n{DOUBT_NOTE}\n"
            )
        );
        assert_eq!(
            DOUBT_NOTE,
            "Some of these writes are in doubt: Roblox may refuse them, or not do what they ask; each says why."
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
            "scoringConfigurations.casual",
            "scoringConfiguration",
            Action::Update,
            vec![
                change("customSignalWeights", Some(json!({})), json!({"skill": 8})),
                change("name", Some(json!("Old")), json!("New")),
            ],
        )]);
        let mut value = plan_json(&plan, "production", &Undocumented::new());
        add_doubts(&mut value, &plan, &definitions());
        let changes = &value["resources"][0]["changes"];
        assert_eq!(changes[0]["doubt"], json!(CUSTOM));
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
        // The built-in thumbnail offers no write; the fixture that still has them carries the
        // doubt and the caution the tests show.
        let mut thumbnail = Definition::from_yaml_str(include_str!(
            "../../rollout-resources/fixtures/writable-thumbnail.yml"
        ))
        .unwrap();
        for (name, property) in &mut thumbnail.properties {
            if name == "altText" {
                property.doubt = Some(ALT_DOUBT.to_owned());
                property.caution = Some(ALT_CAUTION.to_owned());
            }
        }
        let mut all = builtin_with_patches(&[]).unwrap();
        all.retain(|d| ["experience", "place", "secret"].contains(&d.kind.as_str()));
        all.push(thumbnail);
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
            notes: vec![],
            desired: vec![],
            live: vec![],
            defaulted: vec![],
            sent_with: vec![],
            uploads: vec![],
            unjudged: vec![],
        }
    }

    fn plan_of(resources: Vec<ResourcePlan>) -> Plan {
        Plan {
            universe: "100".to_owned(),
            resources,
            orders: vec![],
            warnings: Default::default(),
            contexts: Vec::new(),
            versions: Vec::new(),
            lock: None,
            unsettled: Vec::new(),
            observed: Vec::new(),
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
    fn a_move_of_an_experiment_s_lifecycle_says_the_caution_and_the_doubt_under_it() {
        let mut all = definitions();
        all.extend(
            builtin_with_patches(&[])
                .unwrap()
                .into_iter()
                .filter(|d| d.kind == "experiment"),
        );
        let mut run = resource(
            "experiments.greeting",
            "experiment",
            Action::Update,
            vec![change("state", Some(json!("draft")), json!("running"))],
        );
        run.id = Some("exp-1".to_owned());
        let plan = plan_of(vec![run]);
        let mut output = Vec::new();
        print_text(&plan, "production", &all, &Undocumented::new(), &mut output);
        let shown = String::from_utf8(output).unwrap();
        assert!(
            shown.contains("    state: draft \u{2192} running\n"),
            "{shown}"
        );
        assert!(shown.contains("        caution: Roblox's document says starting an experiment starts it immediately"), "{shown}");
        assert!(shown.contains("each acts on players."), "{shown}");
        assert!(
            shown.contains("        in doubt: The spec does not say from which states"),
            "{shown}"
        );
        let mut value = plan_json(&plan, "production", &Undocumented::new());
        add_cautions(&mut value, &plan, &all);
        assert!(
            value["resources"][0]["changes"][0]["caution"]
                .as_str()
                .is_some_and(|c| c.contains("acts on players"))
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

#[cfg(test)]
mod sent_with_tests {
    use rollout_engine::PropertyChange;
    use rollout_resources::builtin;

    use super::*;

    fn definitions() -> Vec<Definition> {
        let mut all = builtin().unwrap();
        all.retain(|d| ["experience", "scoringConfiguration"].contains(&d.kind.as_str()));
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
        changes: Vec<PropertyChange>,
        desired: Vec<(&str, Value)>,
        live: Vec<(&str, Value)>,
    ) -> ResourcePlan {
        let own = |pairs: Vec<(&str, Value)>| {
            pairs
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value))
                .collect()
        };
        let mut plan = ResourcePlan {
            address: address.to_owned(),
            kind: kind.to_owned(),
            id: Some("10".to_owned()),
            action: Action::Update,
            changes,
            skipped: vec![],
            notes: vec![],
            desired: own(desired),
            live: own(live),
            defaulted: vec![],
            sent_with: vec![],
            uploads: vec![],
            unjudged: vec![],
        };
        // What the planner does: it works out what each change sends along.
        if let Some(definition) = definitions().iter().find(|d| d.kind == plan.kind) {
            plan.sent_with = rollout_engine::sent_values(definition, &plan);
        }
        plan
    }

    fn plan_of(resources: Vec<ResourcePlan>) -> Plan {
        Plan {
            universe: "100".to_owned(),
            resources,
            orders: vec![],
            warnings: Default::default(),
            contexts: Vec::new(),
            versions: Vec::new(),
            lock: None,
            unsettled: Vec::new(),
            observed: Vec::new(),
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
        add_sent_with_doubts(&mut value, plan, &definitions());
        value
    }

    const CUSTOM_DOUBT: &str = "Seen live on 2026-12-02: the update sets the weight of each signal the map names, and a signal the map leaves out keeps the weight it had (a map of no entries, sent for a signal at weight 1, left it at 1; a map naming only a, sent to a configuration with signals a and b, left b's weight as it was), so rollout compares the map as a merge and sends the entries that differ; not tried: an entry for a signal that does not exist yet.";

    fn casual() -> Plan {
        plan_of(vec![resource(
            "scoringConfigurations.casual",
            "scoringConfiguration",
            vec![change("weights.latency", Some(json!(2)), json!(3))],
            vec![
                ("name", json!("Casual Play")),
                ("weights.latency", json!(3)),
            ],
            vec![
                ("weights.occupancy", json!(1)),
                ("customSignalWeights", json!({})),
            ],
        )])
    }

    #[test]
    fn the_text_lists_every_property_sent_with_a_change_with_its_value_and_where_it_is_from() {
        let shown = text(&casual());
        assert_eq!(
            shown,
            format!(
                "rollout plan: production (universe 100)\n\n~ scoringConfigurations.casual\n    weights.latency: 2 \u{2192} 3\n        sent with it:\n            name: \"Casual Play\"\n            weights.occupancy: 1  (from Roblox)\n            customSignalWeights: {{}}  (from Roblox)\n                in doubt: {CUSTOM_DOUBT}\n\nPlan: 1 to update.\nSome of these writes are in doubt: Roblox may refuse them, or not do what they ask; each says why.\n"
            )
        );
    }

    #[test]
    fn the_json_gives_each_change_its_sent_with_list_with_the_doubt() {
        let value = json_of(&casual());
        let sent = &value["resources"][0]["changes"][0]["sentWith"];
        assert_eq!(
            *sent,
            json!([
                {"name": "name", "value": "Casual Play", "from": "project"},
                {"name": "weights.occupancy", "value": 1, "from": "roblox"},
                {"name": "customSignalWeights", "value": {}, "from": "roblox", "doubt": CUSTOM_DOUBT}
            ])
        );
    }

    #[test]
    fn a_change_that_carries_nothing_has_an_empty_list() {
        let plan = plan_of(vec![resource(
            "experience",
            "experience",
            vec![change("name", Some(json!("A")), json!("B"))],
            vec![("name", json!("B"))],
            vec![],
        )]);
        let value = json_of(&plan);
        assert_eq!(value["resources"][0]["changes"][0]["sentWith"], json!([]));
        assert!(!text(&plan).contains("sent with it"));
    }

    #[test]
    fn a_masked_pair_shows_the_other_half_with_the_projects_value_and_no_suffix() {
        let plan = plan_of(vec![resource(
            "experience",
            "experience",
            vec![change(
                "socialLinks.discord.title",
                Some(json!("Old")),
                json!("Chat"),
            )],
            vec![
                ("socialLinks.discord.title", json!("Chat")),
                ("socialLinks.discord.uri", json!("https://discord.gg/abc")),
            ],
            vec![],
        )]);
        let shown = text(&plan);
        assert!(
            shown.contains(
                "    socialLinks.discord.title: Old \u{2192} Chat\n        sent with it:\n            socialLinks.discord.uri: \"https://discord.gg/abc\"\n\nPlan:"
            ),
            "{shown}"
        );
        let value = json_of(&plan);
        assert_eq!(
            value["resources"][0]["changes"][0]["sentWith"],
            json!([{"name": "socialLinks.discord.uri", "value": "https://discord.gg/abc", "from": "project"}])
        );
    }
}

#[cfg(test)]
mod spending_tests {
    use rollout_engine::PropertyChange;

    use super::*;

    /// A kind whose create commits money by its own key, and two of whose properties are money.
    const SPEND: &str = "kind: spend\nsection: spends\nparent: experience\nlabel: { from: 'item:/name' }\nlist: { op: GET x/ID, items: /campaigns, id: /id }\nread:\n  main: { op: GET x/ID }\ncreate: { op: POST x/ID, body: json, id: /id, spends-money: true }\nupdate:\n  main: { op: PATCH x/ID, body: json }\nproperties:\n  name: { type: string, read: 'main:/name', write: ['create:/name', 'main:/name'] }\n  budget.amountMicros: { type: string, read: 'main:/budget/amountMicros', money: true, write: ['create:/budget/amountMicros', 'main:/budget/amountMicros'] }\n  autoReloadAdCreditEnabled: { type: boolean, read: 'main:/autoReload', money: true, write: ['create:/autoReload', 'main:/autoReload'] }\n";

    /// The same kind with a create that says nothing about money.
    fn quiet() -> String {
        SPEND.replace(", spends-money: true", "")
    }

    fn definitions() -> Vec<Definition> {
        vec![Definition::from_yaml_str(SPEND).unwrap()]
    }

    fn change(name: &str, from: Option<Value>, to: Value) -> PropertyChange {
        PropertyChange {
            name: name.to_owned(),
            from,
            to,
            note: None,
        }
    }

    fn resource(address: &str, action: Action, changes: Vec<PropertyChange>) -> ResourcePlan {
        ResourcePlan {
            address: address.to_owned(),
            kind: "spend".to_owned(),
            id: Some("10".to_owned()),
            action,
            changes,
            skipped: vec![],
            notes: vec![],
            desired: vec![],
            live: vec![],
            defaulted: vec![],
            sent_with: vec![],
            uploads: vec![],
            unjudged: vec![],
        }
    }

    fn plan_of(resources: Vec<ResourcePlan>) -> Plan {
        Plan {
            universe: "100".to_owned(),
            resources,
            orders: vec![],
            warnings: Default::default(),
            contexts: Vec::new(),
            versions: Vec::new(),
            lock: None,
            unsettled: Vec::new(),
            observed: Vec::new(),
        }
    }

    fn text_with(plan: &Plan, definitions: &[Definition]) -> String {
        let mut output = Vec::new();
        print_text(
            plan,
            "production",
            definitions,
            &Undocumented::new(),
            &mut output,
        );
        String::from_utf8(output).unwrap()
    }

    fn text(plan: &Plan) -> String {
        text_with(plan, &definitions())
    }

    fn json_of(plan: &Plan, definitions: &[Definition]) -> Value {
        let mut value = plan_json(plan, "production", &Undocumented::new());
        add_spending(&mut value, plan, definitions);
        value
    }

    const HEAD: &str = "rollout plan: production (universe 100)\n\n";
    const ONE: &str =
        "1 resource would commit money; rollout apply skips it unless --allow-spending is given.\n";

    fn summer() -> ResourcePlan {
        resource(
            "spends.summer",
            Action::Create,
            vec![
                change("name", None, json!("Summer")),
                change("budget.amountMicros", None, json!("5000000")),
                change("autoReloadAdCreditEnabled", None, json!(true)),
            ],
        )
    }

    #[test]
    fn a_create_says_every_money_property_it_carries_with_its_value() {
        assert_eq!(
            text(&plan_of(vec![summer()])),
            format!(
                "{HEAD}+ spends.summer (create)\n    name: Summer\n    budget.amountMicros: \"5000000\"\n    autoReloadAdCreditEnabled: true\n    spends money: budget.amountMicros \"5000000\"\n    spends money: autoReloadAdCreditEnabled true\n\nPlan: 1 to create.\n{ONE}"
            )
        );
    }

    #[test]
    fn an_update_says_only_the_money_property_it_changes() {
        let update = resource(
            "spends.summer",
            Action::Update,
            vec![
                change("name", Some(json!("Summer")), json!("Autumn")),
                change(
                    "budget.amountMicros",
                    Some(json!("5000000")),
                    json!("7000000"),
                ),
            ],
        );
        assert_eq!(
            text(&plan_of(vec![update])),
            format!(
                "{HEAD}~ spends.summer\n    name: Summer \u{2192} Autumn\n    budget.amountMicros: \"5000000\" \u{2192} \"7000000\"\n    spends money: budget.amountMicros \"7000000\"\n\nPlan: 1 to update.\n{ONE}"
            )
        );
    }

    #[test]
    fn a_change_that_commits_no_money_says_nothing_of_it() {
        let update = resource(
            "spends.summer",
            Action::Update,
            vec![change("name", Some(json!("Summer")), json!("Autumn"))],
        );
        let shown = text(&plan_of(vec![update]));
        assert_eq!(
            shown,
            format!(
                "{HEAD}~ spends.summer\n    name: Summer \u{2192} Autumn\n\nPlan: 1 to update.\n"
            )
        );
        assert!(!shown.contains("money"), "{shown}");
    }

    #[test]
    fn a_create_the_definition_marks_says_so_even_with_no_money_property_in_it() {
        let create = resource(
            "spends.summer",
            Action::Create,
            vec![change("name", None, json!("Summer"))],
        );
        assert_eq!(
            text(&plan_of(vec![create])),
            format!(
                "{HEAD}+ spends.summer (create)\n    name: Summer\n    spends money: creating this commits money\n\nPlan: 1 to create.\n{ONE}"
            )
        );
    }

    #[test]
    fn a_create_with_no_mark_and_no_money_property_commits_nothing() {
        let definitions = vec![Definition::from_yaml_str(&quiet()).unwrap()];
        let create = resource(
            "spends.summer",
            Action::Create,
            vec![change("name", None, json!("Summer"))],
        );
        let shown = text_with(&plan_of(vec![create]), &definitions);
        assert!(!shown.contains("money"), "{shown}");
    }

    #[test]
    fn a_replacement_commits_money_as_a_create_does() {
        let mut replace = resource(
            "spends.summer",
            Action::Replace,
            vec![change("name", Some(json!("Summer")), json!("Autumn"))],
        );
        // The new item is made from everything the project sets, the budget among it, though only
        // the name changed.
        replace.desired = vec![
            ("name".to_owned(), json!("Autumn")),
            ("budget.amountMicros".to_owned(), json!("6000000")),
        ];
        let shown = text(&plan_of(vec![replace]));
        assert!(
            shown.contains("    spends money: budget.amountMicros \"6000000\"\n"),
            "{shown}"
        );
        assert!(shown.ends_with(ONE), "{shown}");
    }

    #[test]
    fn a_removal_and_a_resource_with_no_change_commit_nothing() {
        let removal = resource("spends.old", Action::Remove, vec![]);
        let mut skipped = resource("spends.held", Action::None, vec![]);
        skipped.skipped = vec![rollout_engine::Skipped {
            name: "(create)".to_owned(),
            reason: "Roblox requires objective, which the project does not set".to_owned(),
        }];
        let plan = plan_of(vec![removal, skipped]);
        let shown = text(&plan);
        assert!(!shown.contains("money"), "{shown}");
        let value = json_of(&plan, &definitions());
        for entry in value["resources"].as_array().unwrap() {
            assert!(entry.get("spendsMoney").is_none(), "{entry}");
        }
    }

    #[test]
    fn the_last_line_counts_the_resources_that_would_commit_money() {
        let mut other = summer();
        other.address = "spends.autumn".to_owned();
        let free = resource(
            "spends.winter",
            Action::Update,
            vec![change("name", Some(json!("A")), json!("B"))],
        );
        let shown = text(&plan_of(vec![summer(), free, other]));
        assert!(
            shown.ends_with(
                "2 resources would commit money; rollout apply skips them unless --allow-spending is given.\n"
            ),
            "{shown}"
        );
        // One line, and only that one.
        assert_eq!(shown.matches("would commit money").count(), 1, "{shown}");
    }

    #[test]
    fn the_money_line_comes_after_the_notes_that_follow_the_summary() {
        // A property in doubt adds its own note after the summary: the money line is still last.
        let with_doubt = SPEND.replace(
            "money: true, write: ['create:/autoReload', 'main:/autoReload']",
            "money: true, doubt: 'It may be refused.', write: ['create:/autoReload', 'main:/autoReload']",
        );
        let definitions = vec![Definition::from_yaml_str(&with_doubt).unwrap()];
        let shown = text_with(&plan_of(vec![summer()]), &definitions);
        assert!(
            shown.contains("Some of these writes are in doubt"),
            "{shown}"
        );
        assert!(shown.ends_with(ONE), "{shown}");
    }

    #[test]
    fn json_marks_a_resource_that_would_commit_money_and_no_other() {
        let free = resource(
            "spends.winter",
            Action::Update,
            vec![change("name", Some(json!("A")), json!("B"))],
        );
        let value = json_of(&plan_of(vec![summer(), free]), &definitions());
        assert_eq!(value["resources"][0]["spendsMoney"], json!(true));
        assert!(value["resources"][1].get("spendsMoney").is_none());
    }
}

#[cfg(test)]
mod notes_tests {
    use rollout_engine::{Note, PropertyChange};

    use super::*;

    /// A kind with a list Roblox can only add to, and a number it applies later.
    const LISTED: &str = "kind: listed\nsection: listeds\nlabel: { from: 'item:/name' }\nlist: { op: GET x/ID, items: /campaigns, id: /id }\nread:\n  main: { op: GET x/ID }\nupdate:\n  main: { op: PATCH x/ID, body: json }\nproperties:\n  name: { type: string, read: 'main:/name', write: 'main:/name' }\n  creativeAssetIds: { type: json, add-only: true, read: 'main:/creativeAssetIds', write: 'main:/creativeAssetIds' }\n";

    const HEAD: &str = "rollout plan: production (universe 100)\n\n";
    const EXTRA: &str = "1 on Roblox not in the project; Roblox cannot remove them";

    fn definitions() -> Vec<Definition> {
        vec![Definition::from_yaml_str(LISTED).unwrap()]
    }

    fn resource(action: Action, changes: Vec<PropertyChange>, notes: Vec<Note>) -> ResourcePlan {
        ResourcePlan {
            address: "listeds.summer".to_owned(),
            kind: "listed".to_owned(),
            id: Some("10".to_owned()),
            action,
            changes,
            skipped: vec![],
            notes,
            desired: vec![],
            live: vec![],
            defaulted: vec![],
            sent_with: vec![],
            uploads: vec![],
            unjudged: vec![],
        }
    }

    fn plan_of(resources: Vec<ResourcePlan>) -> Plan {
        Plan {
            universe: "100".to_owned(),
            resources,
            orders: vec![],
            warnings: Default::default(),
            contexts: Vec::new(),
            versions: Vec::new(),
            lock: None,
            unsettled: Vec::new(),
            observed: Vec::new(),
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

    fn note(name: &str, text: &str) -> Note {
        Note {
            name: name.to_owned(),
            text: text.to_owned(),
        }
    }

    #[test]
    fn a_note_on_a_resource_with_nothing_to_change_is_printed_and_is_no_change() {
        let plan = plan_of(vec![resource(
            Action::None,
            vec![],
            vec![note("creativeAssetIds", EXTRA)],
        )]);
        assert!(!plan.has_changes());
        assert_eq!(
            text(&plan),
            format!(
                "{HEAD}~ listeds.summer\n    note: creativeAssetIds: {EXTRA}\n\nPlan: no changes.\n"
            )
        );
    }

    #[test]
    fn a_note_follows_the_changes_and_the_skips_of_its_resource() {
        let mut update = resource(
            Action::Update,
            vec![PropertyChange {
                name: "creativeAssetIds".to_owned(),
                from: Some(json!(["111"])),
                to: json!(["222"]),
                note: Some(
                    "adds these to the list on Roblox; it cannot remove an element".to_owned(),
                ),
            }],
            vec![note("creativeAssetIds", EXTRA)],
        );
        update.skipped = vec![rollout_engine::Skipped {
            name: "name".to_owned(),
            reason: "the live value could not be read".to_owned(),
        }];
        assert_eq!(
            text(&plan_of(vec![update])),
            format!(
                "{HEAD}~ listeds.summer\n    creativeAssetIds: [\"111\"] \u{2192} [\"222\"]  (adds these to the list on Roblox; it cannot remove an element)\n    ? name: skipped (the live value could not be read)\n    note: creativeAssetIds: {EXTRA}\n\nPlan: 1 to update. 1 property skipped.\n"
            )
        );
    }

    #[test]
    fn a_resource_with_no_note_and_nothing_to_say_is_still_left_out() {
        let plan = plan_of(vec![resource(Action::None, vec![], vec![])]);
        assert_eq!(text(&plan), format!("{HEAD}Plan: no changes.\n"));
    }

    #[test]
    fn json_carries_the_notes_of_each_resource() {
        let plan = plan_of(vec![resource(
            Action::None,
            vec![],
            vec![note("creativeAssetIds", EXTRA)],
        )]);
        let value = plan_json(&plan, "production", &Undocumented::new());
        assert_eq!(
            value["resources"][0]["notes"],
            json!([{"name": "creativeAssetIds", "text": EXTRA}])
        );
    }

    #[test]
    fn a_held_write_is_a_note_of_the_plan_for_a_job_and_a_note_about_an_item_left_alone_is_not() {
        use rollout_engine::plan::HELD_WRITE_NOTE;
        let held = plan_of(vec![resource(
            Action::None,
            vec![],
            vec![note(
                HELD_WRITE_NOTE,
                "held: state is running, and rollout writes only while it is draft",
            )],
        )]);
        let notes = notes_of(&[], &held);
        assert_eq!(
            notes,
            ["listeds.summer: held: state is running, and rollout writes only while it is draft"]
        );
        let mut value = plan_json(&held, "production", &Undocumented::new());
        add_project_notes(&mut value, &notes);
        assert_eq!(value["notes"], json!(notes));
        // A hold does not change what `--detailed-exitcode` counts.
        assert!(!held.has_changes());
        // An item the project asks nothing of is only reported, under the property's name.
        let alone = plan_of(vec![resource(
            Action::None,
            vec![],
            vec![note("state", "held: state is running")],
        )]);
        assert!(notes_of(&[], &alone).is_empty());
        let mut value = plan_json(&alone, "production", &Undocumented::new());
        add_project_notes(&mut value, &notes_of(&[], &alone));
        assert!(value.get("notes").is_none());
    }
}

#[cfg(test)]
mod homepage_thumbnail_tests {
    use rollout_engine::PropertyChange;
    use rollout_resources::builtin_with_patches;

    use super::*;

    fn definitions() -> Vec<Definition> {
        let mut all = builtin_with_patches(&[]).unwrap();
        all.retain(|d| d.kind == "homepageThumbnail");
        all
    }

    fn resource(action: Action, changes: Vec<PropertyChange>) -> ResourcePlan {
        ResourcePlan {
            address: "homepageThumbnails.hero".to_owned(),
            kind: "homepageThumbnail".to_owned(),
            id: Some("0f8fad5b-d9cb-469f-a165-70867728950e".to_owned()),
            action,
            changes,
            skipped: vec![],
            notes: vec![],
            desired: vec![],
            live: vec![],
            defaulted: vec![],
            sent_with: vec![],
            uploads: vec![],
            unjudged: vec![],
        }
    }

    fn text(resource: ResourcePlan) -> String {
        let plan = Plan {
            universe: "100".to_owned(),
            resources: vec![resource],
            orders: vec![],
            warnings: Default::default(),
            contexts: Vec::new(),
            versions: Vec::new(),
            lock: None,
            unsettled: Vec::new(),
            observed: Vec::new(),
        };
        let mut output = Vec::new();
        print_text(
            &plan,
            "production",
            &definitions(),
            &Undocumented::new(),
            &mut output,
        );
        String::from_utf8(output).unwrap()
    }

    #[test]
    fn an_upload_says_the_image_is_in_doubt_and_a_replacement_says_the_file_changed() {
        let image = |from: Option<Value>, note: &str| PropertyChange {
            name: "image".to_owned(),
            from,
            to: json!("art/hero.png"),
            note: Some(note.to_owned()),
        };
        let shown = text(resource(
            Action::Create,
            vec![image(None, "not uploaded by rollout yet")],
        ));
        assert!(
            shown.contains("+ homepageThumbnails.hero (create)"),
            "{shown}"
        );
        assert!(shown.contains("art/hero.png"), "{shown}");
        assert!(
            shown.contains("in doubt: A 1920 by 1080 PNG was uploaded"),
            "{shown}"
        );
        assert!(
            shown.contains("Roblox's document does not say which other image types or sizes"),
            "{shown}"
        );
        let shown = text(resource(
            Action::Replace,
            vec![image(Some(json!("9000")), "the local file changed")],
        ));
        assert!(
            shown.contains("-/+ homepageThumbnails.hero (replace)"),
            "{shown}"
        );
        assert!(shown.contains("the local file changed"), "{shown}");
    }

    #[test]
    fn a_removal_says_that_a_thumbnail_the_active_configuration_shows_is_not_held() {
        let shown = text(resource(Action::Remove, vec![]));
        assert!(
            shown.contains("- homepageThumbnails.hero (remove)"),
            "{shown}"
        );
        assert!(
            shown.contains(
                "caution: Roblox's document does not say that a deleted thumbnail can be recovered, or what deleting one that the active personalization configuration shows does to that configuration."
            ),
            "{shown}"
        );
    }
}

/// What the plan says of an experiment's completion (round 41): the winner by its label and ID, the cautions and
/// doubts of what is sent with the change, and a completion with no winner.
#[cfg(test)]
mod completion_tests {
    use rollout_engine::{Origin, PropertyChange, SentWith};
    use rollout_resources::builtin_with_patches;

    use super::*;

    fn definitions() -> Vec<Definition> {
        builtin_with_patches(&[])
            .unwrap()
            .into_iter()
            .filter(|d| d.kind == "experiment")
            .collect()
    }

    fn completion(winner: Option<&str>) -> Plan {
        let mut desired = vec![("state".to_owned(), json!("completed"))];
        let mut sent = Vec::new();
        if let Some(label) = winner {
            desired.push(("completeWith".to_owned(), json!(label)));
            sent.push(SentWith {
                name: "completeWith".to_owned(),
                value: json!("9002"),
                from: Origin::Project,
            });
        }
        let resource = ResourcePlan {
            address: "experiments.greeting".to_owned(),
            kind: "experiment".to_owned(),
            id: Some("exp-1".to_owned()),
            action: Action::Update,
            changes: vec![PropertyChange {
                name: "state".to_owned(),
                from: Some(json!("running")),
                to: json!("completed"),
                note: None,
            }],
            skipped: vec![],
            notes: vec![],
            desired,
            live: vec![],
            defaulted: vec![],
            sent_with: if sent.is_empty() {
                Vec::new()
            } else {
                vec![(0, sent)]
            },
            uploads: vec![],
            unjudged: vec![],
        };
        Plan {
            universe: "100".to_owned(),
            resources: vec![resource],
            orders: vec![],
            warnings: Default::default(),
            contexts: Vec::new(),
            versions: Vec::new(),
            lock: None,
            unsettled: Vec::new(),
            observed: Vec::new(),
        }
    }

    fn shown(plan: &Plan) -> String {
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
        add_cautions(&mut value, plan, &definitions());
        add_sent_with_doubts(&mut value, plan, &definitions());
        value
    }

    #[test]
    fn a_completion_shows_the_winner_by_label_and_id_with_the_cautions_of_what_is_sent_with_it() {
        let text = shown(&completion(Some("other")));
        assert!(
            text.contains("            completeWith: other (variant 9002)\n"),
            "{text}"
        );
        assert!(
            text.contains("                caution: Roblox's document says the completion 'rolls out the selected variant'"),
            "{text}"
        );
        // The caution of `state` no longer says a variant is rolled out: that is said where one is.
        let state_caution = text
            .lines()
            .find(|l| l.starts_with("        caution: Roblox's document says starting"))
            .unwrap_or_default();
        assert!(!state_caution.contains("rolls out"), "{text}");
        // The JSON form says the same.
        let value = json_of(&completion(Some("other")));
        let sent = &value["resources"][0]["changes"][0]["sentWith"][0];
        assert_eq!(sent["label"], json!("other"), "{sent}");
        assert!(
            sent["caution"].as_str().unwrap().contains("rolls out"),
            "{sent}"
        );
    }

    #[test]
    fn a_completion_with_no_winner_says_so_and_does_not_say_a_variant_is_rolled_out() {
        let plan = completion(None);
        let text = shown(&plan);
        assert!(
            text.contains("stopped with no winner: no variant is rolled out"),
            "{text}"
        );
        assert!(!text.contains("rolls out"), "{text}");
        assert!(!text.contains("rolled out the"), "{text}");
        let value = json_of(&plan);
        assert_eq!(
            value["resources"][0]["changes"][0]["without"][0]["name"],
            json!("completeWith"),
            "{value}"
        );
    }
}
