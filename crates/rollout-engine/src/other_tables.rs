//! The tables of other environments ("One environment never changes another's table" in `docs/13`).
//!
//! A kind whose list is made for each value of a property (`list.scope`) and whose ID is made of pieces, a
//! localization table's entries, takes the value (the table) as a property of each entry. A project that names
//! it in a shared section names it for every environment, so a second environment would list the first one's
//! table with its own `gameId`, bind its entries, and change or delete them. Each environment needs a table of
//! its own, given as an override; until it has one, its entries of another environment's table are held.

use rollout_resources::{Definition, canonical_uuid};
use serde_json::Value;

use crate::plan::{Action, ResourcePlan, Skipped};
use crate::project::{Environment, Project};

/// Whether the kind's entries are kept in tables that environments may share by mistake: its list is made for
/// each value of a property, and its ID is made of pieces.
pub(crate) fn is_tabled(definition: &Definition) -> bool {
    definition
        .list
        .as_ref()
        .is_some_and(|list| list.scope.is_some() && list.pieces)
}

/// The tables the environments before `environment` (in file order) name, each with the environment that
/// names it, in the one form tables are kept in (lower case). The first environment to name a table owns it, so
/// a project with one table named in a shared section holds only the later environments: the first
/// is never held for a mistake of the second.
pub fn tables_of_earlier_environments(
    definitions: &[Definition],
    project: &Project,
    environment: &Environment,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for earlier in &project.environments {
        if earlier.name == environment.name {
            break;
        }
        let sections = project.resolved_sections(earlier);
        for definition in definitions.iter().filter(|d| is_tabled(d)) {
            let Some(scope) = definition.list.as_ref().and_then(|l| l.scope.as_ref()) else {
                continue;
            };
            let section = definition.section.as_deref().unwrap_or(&definition.kind);
            let Some(Value::Object(items)) = sections.get(section) else {
                continue;
            };
            for item in items.values() {
                let Some(Value::String(table)) = item.get(&scope.property) else {
                    continue;
                };
                let table = canonical_uuid(table).unwrap_or_else(|| table.clone());
                if table.is_empty() {
                    continue;
                }
                let entry = (table, earlier.name.clone());
                if !out.iter().any(|(t, _)| *t == entry.0) {
                    out.push(entry);
                }
            }
        }
    }
    out
}

/// The environment that owns `table`, when `other_tables` says another environment names it. `table` is
/// compared in lower case.
pub(crate) fn owner_of<'t>(other_tables: &'t [(String, String)], table: &str) -> Option<&'t str> {
    let table = canonical_uuid(table).unwrap_or_else(|| table.to_owned());
    other_tables
        .iter()
        .find(|(held, _)| *held == table)
        .map(|(_, environment)| environment.as_str())
}

/// What a plan or an import says of an entry of a table another environment names: `lead` says which entry
/// and which table (`<entry> is in the table <table>`), `section` is the section the entries are in and
/// `owner` the other environment.
pub(crate) fn held_reason(section: &str, property: &str, lead: &str, owner: &str) -> String {
    format!(
        "{lead}, which the environment {owner} names too: an entry managed here would be bound to, changed or deleted from {owner}'s table, so nothing is done with it. Each environment needs a table of its own: give this environment one as an override, with environments.<this environment>.overrides.{section}.<label>.{property} set to a table of this environment's experience for each entry, and take an entry bound to {owner}'s table out of state with rollout state unbind <address> if state binds one."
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
