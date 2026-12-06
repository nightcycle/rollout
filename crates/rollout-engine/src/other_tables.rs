//! The tables of other environments ("One environment never changes another's table" in `docs/13`).
//!
//! A kind whose list is made for each value of a property (`list.scope`) and whose ID is made of pieces, a
//! localization table's entries, takes the value (the table) as a property of each entry. A project that names
//! it in a shared section names it for every environment, so each environment would list the same table with its
//! own `gameId`, bind its entries, and change or delete them. Each environment needs a table of its own, given as
//! an override; until it has one, the entries of a table more than one environment names are held in every one of
//! them, whatever their order in the file.

use rollout_resources::{Definition, canonical_uuid};
use serde_json::Value;

use crate::plan::{Action, ResourcePlan, Skipped};
use crate::project::{Environment, Origins, Project, ResolvedProject};

/// Whether the kind's entries are kept in tables that environments may share by mistake: its list is made for
/// each value of a property, and its ID is made of pieces.
pub(crate) fn is_tabled(definition: &Definition) -> bool {
    definition
        .list
        .as_ref()
        .is_some_and(|list| list.scope.is_some() && list.pieces)
}

/// The tables the other environments name, each with the environments that name it, in the one form tables are
/// kept in (lower case). The rule does not depend on the order of `environments`: a table that another
/// environment resolves (after its overrides) as well as this one is held in every environment that names it, so
/// that none owns it by standing first in the file. A table only another environment names is listed too, with
/// that environment alone: an entry this environment's state still binds in it (an import made before the person
/// gave this environment a table of its own) must not be changed or deleted from there either.
///
/// The second member of each pair says which environments name the table, as a phrase for a message
/// (`the environments staging and production`), this environment included when it names the table.
///
/// This works from a project as it stands, whatever made it: a project with fragments is better served by
/// [`tables_of_other_environments_from`], which knows what a variable chose.
pub fn tables_of_other_environments(
    definitions: &[Definition],
    project: &Project,
    environment: &Environment,
) -> Vec<(String, String)> {
    tables_named(definitions, project, &Origins::default(), environment).tables
}

/// What is known of the tables the other environments name: see [`tables_of_other_environments_from`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OtherTables {
    /// Each table another environment names, with the environments that name it (as [`tables_of_other_environments`]).
    pub tables: Vec<(String, String)>,
    /// The addresses of the entries whose table in another environment cannot be told from here, in the order
    /// the sections and labels are in: see [`tables_of_other_environments_from`].
    pub unknown: Vec<String>,
}

impl OtherTables {
    /// What to tell the person when some table of another environment could not be told (`unknown`), or `None` when
    /// every one could.
    pub fn note(&self) -> Option<String> {
        (!self.unknown.is_empty()).then(|| unknown_reason(&self.unknown))
    }
}

/// As [`tables_of_other_environments`], for a project whose fragments are resolved, and it says what it cannot
/// tell. A fragment is found by an include whose path may name an environment variable ("Filled in from the
/// environment" in `docs/guide/project-file.md`), and the variables are this run's: another environment's own run
/// finds other files, so the resolved project says what *this* run's fragments hold, not what another environment's
/// do. So another environment's table is worked out only from what does not depend on a variable: its
/// overrides, a label written in `rollout.yml`, and a fragment whose path names no variable. An entry that
/// comes from a fragment found by a path that names a variable, and whose table that environment's overrides do
/// not set, is listed in [`OtherTables::unknown`] instead: nothing says which table that environment's run gives
/// it, and taking this run's table for it would hold the entry in every environment, whichever it belongs to.
/// This environment's own tables are worked out from everything, as they always were.
pub fn tables_of_other_environments_from(
    definitions: &[Definition],
    resolved: &ResolvedProject,
    environment: &Environment,
) -> OtherTables {
    tables_named(
        definitions,
        &resolved.project,
        &resolved.origins,
        environment,
    )
}

fn tables_named(
    definitions: &[Definition],
    project: &Project,
    origins: &Origins,
    environment: &Environment,
) -> OtherTables {
    // Every table named by an environment's project, with the environments that name it, in file order.
    let mut named: Vec<(String, Vec<&str>)> = Vec::new();
    let mut unknown: Vec<String> = Vec::new();
    for each in &project.environments {
        let sections = project.resolved_sections(&each.name);
        for definition in definitions.iter().filter(|d| is_tabled(d)) {
            let Some(scope) = definition.list.as_ref().and_then(|l| l.scope.as_ref()) else {
                continue;
            };
            let section = definition.section.as_deref().unwrap_or(&definition.kind);
            let Some(Value::Object(items)) = sections.get(section) else {
                continue;
            };
            for (label, item) in items {
                let Some(Value::String(table)) = item.get(&scope.property) else {
                    continue;
                };
                // Another environment's run may find another file than this run's: unless that environment's
                // own overrides say the table, it is not known.
                let address = format!("{section}.{label}");
                let chosen_by_a_variable = origins
                    .found_by(&address)
                    .is_some_and(|found| found.names_a_variable());
                let overridden = each
                    .overrides
                    .as_ref()
                    .and_then(|overrides| overrides.get(section))
                    .and_then(|labels| labels.get(label))
                    .is_some_and(|item| item.get(&scope.property).is_some());
                if each.name != environment.name && chosen_by_a_variable && !overridden {
                    if !unknown.contains(&address) {
                        unknown.push(address);
                    }
                    continue;
                }
                let table = canonical_uuid(table).unwrap_or_else(|| table.clone());
                if table.is_empty() {
                    continue;
                }
                match named.iter_mut().find(|(held, _)| *held == table) {
                    Some((_, names)) => {
                        if !names.contains(&each.name.as_str()) {
                            names.push(each.name.as_str());
                        }
                    }
                    None => named.push((table, vec![each.name.as_str()])),
                }
            }
        }
    }
    OtherTables {
        tables: named
            .into_iter()
            .filter(|(_, names)| names.iter().any(|name| *name != environment.name))
            .map(|(table, names)| (table, environments_phrase(&names)))
            .collect(),
        unknown,
    }
}

/// Why nothing is bound, removed or replaced in a table another environment might name, while `unknown` (the
/// entries whose table in another environment cannot be told) is not empty.
pub(crate) fn unknown_reason(unknown: &[String]) -> String {
    format!(
        "the tables of other environments are not worked out for {}: the fragment that holds each was found by a path that names an environment variable, whose value is this run's, so nothing says which table another environment's run gives it, and a table that environment names cannot be told from this one's. Until it can be, no entry is bound here and no removal or replacement is sent in a table another environment might name (creates and updates in this environment's own table go on). Give each environment its table as an override (environments.<environment>.overrides.<section>.<label>.table), which does not depend on a variable, and the check covers it",
        unknown.join(", ")
    )
}

/// Whether `unknown` holds an entry of `section`.
pub(crate) fn unknown_in(section: &str, unknown: &[String]) -> bool {
    let prefix = format!("{section}.");
    unknown.iter().any(|address| address.starts_with(&prefix))
}

/// Hold a removal, or a replacement (whose deletion would be sent), in a section where another environment's
/// table cannot be told: the old entry may be in a table another environment names. A create or an update
/// names this environment's own table and goes on.
pub(crate) fn hold_while_others_unknown(
    section: &str,
    resource: &mut ResourcePlan,
    unknown: &[String],
) {
    if !matches!(resource.action, Action::Remove | Action::Replace) || !unknown_in(section, unknown)
    {
        return;
    }
    let reason = format!(
        "{} is not removed or replaced here: {}",
        resource.address,
        unknown_reason(unknown)
    );
    resource.action = Action::None;
    resource.changes.clear();
    resource.skipped.push(Skipped {
        name: "(table)".to_owned(),
        reason,
    });
}

/// `the environment production`, `the environments staging and production`, `the environments a, b and c`.
fn environments_phrase(names: &[&str]) -> String {
    match names {
        [] => "no environment".to_owned(),
        [only] => format!("the environment {only}"),
        [first @ .., last] => format!("the environments {} and {last}", first.join(", ")),
    }
}

/// The environments that name `table`, as a phrase for a message, when `other_tables` says another environment
/// names it. `table` is compared in lower case.
pub(crate) fn owner_of<'t>(other_tables: &'t [(String, String)], table: &str) -> Option<&'t str> {
    let table = canonical_uuid(table).unwrap_or_else(|| table.to_owned());
    other_tables
        .iter()
        .find(|(held, _)| *held == table)
        .map(|(_, environments)| environments.as_str())
}

/// What a plan or an import says of an entry of a table another environment names: `lead` says which entry
/// and which table (`<entry> is in the table <table>`), `section` is the section the entries are in and
/// `names` the environments that name the table, as a phrase (`the environments staging and production`).
pub(crate) fn held_reason(section: &str, property: &str, lead: &str, names: &str) -> String {
    format!(
        "{lead}, a table that is named by {names}: an entry managed here would be bound to, changed or deleted from a table another environment manages, so the entries of a table more than one environment names are held in every one of them, and nothing is done with this one. Each environment needs a table of its own: give this environment one as an override, with environments.<this environment>.overrides.{section}.<label>.{property} set to a table of this environment's experience for each entry, and take an entry bound to the shared table out of state with rollout state unbind <address> if state binds one."
    )
}

/// Hold the planned work for an entry of a table another environment names: nothing is created, changed,
/// replaced or removed, and the resource says why. The table is the new entry's (the project's) or the old
/// one's (the ID state holds), whichever another environment owns. A resource that names neither is left alone.
pub(crate) fn hold_for_other_environment(
    definition: &Definition,
    section: &str,
    resource: &mut ResourcePlan,
    other_tables: &[(String, String)],
) {
    let Some(list) = &definition.list else {
        return;
    };
    let Some(scope) = &list.scope else {
        return;
    };
    let wanted = resource
        .desired
        .iter()
        .find(|(name, _)| *name == scope.property)
        .and_then(|(_, value)| value.as_str())
        .map(str::to_owned);
    let held = resource.id.as_deref().and_then(|id| list.scope_of_id(id));
    let Some((table, owner)) = [wanted, held]
        .into_iter()
        .flatten()
        .find_map(|table| owner_of(other_tables, &table).map(|owner| (table, owner)))
    else {
        return;
    };
    let lead = format!("{} is in the table {table}", resource.address);
    let reason = held_reason(section, &scope.property, &lead, owner);
    resource.action = Action::None;
    resource.changes.clear();
    resource.skipped.push(Skipped {
        name: format!("({})", scope.property),
        reason,
    });
}
