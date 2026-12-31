//! Compares the project with live values and says what would change. Writes nothing.
//!
//! See `docs/02-architecture.md`.

use std::collections::BTreeMap;
use std::path::Path;

use rbx_web::client::{CallOptions, Client, ClientError};
use rbx_web::http::{Clock, Transport};
use rbx_web::lenient::Warnings;
use rollout_resources::{
    AbsenceDoubt, AsList, ContextValues, Definition, Difference, Observed, ParamContext,
    PropertyDef, PropertyKind, Sources, add_only_extra, compare, create_params_unset,
    create_property_values, filters_the_project_sets, listing_uses_context, merge_extra,
    missing_required, new_item_id, normalize_desired, observe_property, observe_scheduled,
    reading_uses_context, reads_item, scope_values, sealed_variable, sources_needed,
    unlisted_values,
};
use rollout_state::{ResourceState, State, StateStore, StoreError};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::companions::{SentWith, sent_values};
use crate::project::leaves_for;
use crate::reader::{
    ContextCache, EngineError, Gap, ItemRead, LiveItem, ReadContext, list_items_noted,
    read_sources_status, unread_reason,
};
use crate::seal::{Sealing, not_set_reason};

/// What `plan` needs.
pub struct PlanInput<'a> {
    pub definitions: &'a [Definition],
    /// The project's sections with the environment's overrides already applied.
    pub sections: &'a Map<String, Value>,
    pub state: &'a State,
    pub universe: &'a str,
    /// File paths in the project are relative to this directory.
    pub project_dir: &'a Path,
    /// The tables other environments of the project name, each with the environment: an entry of another
    /// environment's table is held ("One environment never changes another's table" in `docs/13`).
    pub other_tables: &'a [(String, String)],
    /// The addresses of the entries whose table in another environment cannot be told ([`crate::OtherTables::unknown`]): while there are any, a removal and a replacement's deletion in a table another environment might name are held.
    pub unknown_tables: &'a [String],
}

/// The result of planning.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub universe: String,
    /// In the order apply works through them: every create, update and replacement first, in the order of
    /// the kinds and of the project, then every removal, in the reverse (the last kind first, and within a
    /// kind the item planned last first). See [`removals_last`].
    pub resources: Vec<ResourcePlan>,
    /// One entry for each section of a kind with `order` whose items are to be put in order, or
    /// whose order could not be compared. After `resources`, in definition order.
    pub orders: Vec<OrderPlan>,
    pub warnings: Warnings,
    /// The context values each kind's reads used, by kind, as they were when the plan read them.
    /// Apply uses these, so that what it writes goes where the plan said, even when the apply
    /// itself changes the property a context value is read from (the source language). Each value
    /// stands on its own: one the plan could not read is in the list as an error, and apply reads
    /// it again before its first write. A kind none of whose values was read is not here. Not part
    /// of the JSON output.
    pub contexts: Vec<(String, ContextValues)>,
    /// The highest version each read with a `version-at` showed in this plan, by key (`VersionLog::key`): apply starts
    /// its own log from them, so that a read just before a write whose version is lower than the plan's is unreadable.
    /// Not part of the JSON output.
    pub versions: Vec<(String, i64)>,
    /// What the plan saw of the state lock before it read Roblox, when it was made by
    /// [`plan_guarded`] or [`plan_for_apply`]. `None` for a plan made any other way: such a plan
    /// cannot say whether another run was applying while it was read, and `apply_plan_with`
    /// refuses it. Not part of the JSON output.
    pub lock: Option<LockSeen>,
    /// Every create an earlier run started and never recorded (state's pending creates) that no
    /// resource of the plan holds back: the label is no longer in the project, or the plan makes no
    /// create for it now. The ones a resource holds back are on that resource, and
    /// [`Plan::pending_creates`] counts both. In address order.
    pub unsettled: Vec<UnsettledCreate>,
    /// What was found of each kind that is only observed (`observed` in its definition): for each asset state
    /// binds, the newest versions and how many there are. Nothing in it is a change, and apply does nothing
    /// with it. Empty when no kind is observed, and in a plan made to be applied. See [`crate::observed`].
    pub observed: Vec<crate::observed::Observation>,
}

/// A create an earlier run started and never recorded, which no resource of the plan holds back
/// (`pendingCreates` in "Format" in `docs/06`). The item may exist on Roblox, so a person settles it
/// (`rollout state bind` or `unbind`); until then the plan names it, and `rollout apply` and
/// `rollout plan --detailed-exitcode` do not pass over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsettledCreate {
    /// The address state holds the entry under, such as `passes.vip`.
    pub address: String,
    /// What is true of the entry now, and what settles it: one or two sentences.
    pub reason: String,
}

/// What a plan saw of the state lock, read after the state and before Roblox ("Concurrent runs" in
/// `docs/06`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockSeen {
    /// No lock.
    Free,
    /// A lock whose time had passed on the wall clock by more than the grace. It is ignored, as
    /// `acquire_lock` ignores it.
    Expired { owner: String, expires_at: u64 },
    /// A lock another run holds, until `expires_at` (Unix seconds), or one that ran out less than
    /// the grace ago. A wall clock that cannot be read counts every lock as held.
    Held { owner: String, expires_at: u64 },
    /// A lock record that cannot be read as one. Only a person can say whether it is held.
    Damaged,
    /// The lock could not be read at all; this says why.
    Unreadable(String),
}

/// What would happen to the order of one section's items ("Order" in `docs/13`).
///
/// The labels are the project's: `from` is the order Roblox lists the managed items in, `to` is
/// the order the labels are written in `rollout.yml`. Items the project does not manage are left
/// out of both.
#[derive(Debug, Clone, PartialEq)]
pub struct OrderPlan {
    /// The section key, such as `thumbnails`.
    pub section: String,
    pub kind: String,
    /// The managed items in live order. Empty when `skipped` is set.
    pub from: Vec<String>,
    /// Every label of the section, in project order.
    pub to: Vec<String>,
    /// Why the live order is not known, so no order change was planned. Set only when the list
    /// failed.
    pub skipped: Option<String>,
    /// Apply will skip this, and why, when no credential at hand can make the order call.
    pub note: Option<String>,
    /// The ID of every live item, in the order Roblox listed them when the plan was made. Apply
    /// uses it to place the items the project does not manage. Not part of the JSON output.
    pub live: Vec<String>,
}

impl OrderPlan {
    /// Whether apply has an order to write.
    pub fn is_change(&self) -> bool {
        self.skipped.is_none()
    }
}

/// What would happen to one resource.
#[derive(Debug, Clone, PartialEq)]
pub struct ResourcePlan {
    /// `experience` or `passes.vip`.
    pub address: String,
    pub kind: String,
    pub id: Option<String>,
    pub action: Action,
    pub changes: Vec<PropertyChange>,
    pub skipped: Vec<Skipped>,
    /// What is worth saying of a property that is not a change: a list Roblox cannot remove from
    /// holds more than the project lists, or a change takes effect later.
    pub notes: Vec<Note>,
    /// Every value the project sets for this resource, changed or not, normalized. Apply needs
    /// the unchanged ones when a write must carry them along. Not part of the JSON output.
    pub desired: Vec<(String, Value)>,
    /// The live values of the properties that a property of `desired` lists under `sent-with`,
    /// where the project does not set them: a change is sent with them. Not part of the JSON
    /// output.
    pub live: Vec<(String, Value)>,
    /// The names in `live` whose value is the definition's `default`: Roblox returned nothing for
    /// them. Not part of the JSON output.
    pub defaulted: Vec<String>,
    /// For each change, by its position in `changes`, the properties its write sends that are not
    /// changes themselves, with their values and where the values come from. Made by the planner
    /// (see [`crate::sent_values`]); `to_json` gives it as `sentWith`.
    pub sent_with: Vec<(usize, Vec<SentWith>)>,
    /// Every local file the project sets for this resource, with the hash the plan saw and what it
    /// read live of the file's identity. Apply uploads a file only if it still has this hash, and
    /// confirms an upload only by a change from the identity read here. Not part of the JSON
    /// output.
    pub uploads: Vec<PlannedUpload>,
    /// The properties marked `money` that the project sets and whose live value is unknown: the
    /// campaign could not be read, or its field is missing from what Roblox returned, so that
    /// what the project asks cannot be judged ("A guard on spending" in `docs/13`). Each is a
    /// skip too, with the same reason, and nothing is sent for it; but a change that commits
    /// money and cannot be judged is not one to pass over, so apply fails the resource, and the
    /// run with it. Empty for every other kind of skip, and for a replacement, which writes every
    /// value the project sets whatever was there. In the JSON output only when there is one.
    pub unjudged: Vec<Skipped>,
}

/// One local file a plan saw, and what Roblox had for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedUpload {
    /// The property that names the file.
    pub property: String,
    /// Lower-case hex SHA-256 of the file's bytes when the plan read it.
    pub sha256: String,
    /// What the plan read of the file's identity on Roblox before any upload.
    pub live: LiveFile,
}

/// What a plan read of a file's identity on Roblox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveFile {
    /// Roblox reported this identity.
    Identity(String),
    /// Roblox has no file there: a new item, or an empty field.
    Absent,
    /// The plan could not read it, so an identity read after an upload cannot be told from the
    /// old one.
    Unread,
}

/// What would happen to a resource as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    Update,
    Create,
    /// A property Roblox cannot change in place changes: create the new item, then remove the old.
    Replace,
    Remove,
}

impl Action {
    fn name(self) -> &'static str {
        match self {
            Action::None => "none",
            Action::Update => "update",
            Action::Create => "create",
            Action::Replace => "replace",
            Action::Remove => "remove",
        }
    }
}

/// One property that would change.
#[derive(Debug, Clone, PartialEq)]
pub struct PropertyChange {
    pub name: String,
    pub from: Option<Value>,
    pub to: Value,
    pub note: Option<String>,
}

/// One property that could not be compared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub name: String,
    pub reason: String,
}

/// Something worth saying about a property that is neither a change nor a skip: Roblox has
/// elements of an add-only list that the project does not list, or applies a change later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub name: String,
    pub text: String,
}

/// The names as a list in a sentence: `a`, `a and b`, `a, b and c`.
pub(crate) fn name_list<S: AsRef<str>>(names: &[S]) -> String {
    match names.split_last() {
        Some((last, [])) => last.as_ref().to_owned(),
        Some((last, rest)) => format!(
            "{} and {}",
            rest.iter()
                .map(AsRef::as_ref)
                .collect::<Vec<_>>()
                .join(", "),
            last.as_ref()
        ),
        None => String::new(),
    }
}

impl ResourcePlan {
    /// The properties of this resource whose value in the project is what Roblox has queued and
    /// not yet applied ("A change Roblox applies later" in `docs/13`): the live value differs, the
    /// queued value is the project's, so the plan makes no change for the property and says so in a
    /// note. Each is named with the time the note gives (`None` when Roblox gave none). A call that
    /// goes after every other call of the resource is held for them, with no read of its own, since
    /// the plan read the item and has said it: what an earlier run (or a person) left queued would
    /// otherwise be sent past.
    pub(crate) fn queued_by_roblox(
        &self,
        definition: &Definition,
    ) -> Vec<(String, Option<String>)> {
        self.notes
            .iter()
            .filter(|note| {
                definition
                    .property(&note.name)
                    .is_some_and(|property| property.scheduled.is_some())
            })
            .filter_map(|note| {
                if let Some(at) = note.text.strip_prefix(QUEUED_UNTIL) {
                    Some((note.name.clone(), Some(at.to_owned())))
                } else if note.text == QUEUED_FOR_LATER {
                    Some((note.name.clone(), None))
                } else {
                    None
                }
            })
            .collect()
    }

    /// The reason apply fails this resource for what it could not judge, when it could not judge
    /// something that commits money (`ResourcePlan::unjudged`): each property and why, and what
    /// was done about it. `None` when nothing was left unjudged.
    pub fn unjudged_message(&self) -> Option<String> {
        if self.unjudged.is_empty() {
            return None;
        }
        // The properties that could not be read for one reason are named together: a campaign that
        // cannot be read at all has every one of them unread for the same reason.
        let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
        for skipped in &self.unjudged {
            let reason = skipped.reason.trim_end_matches('.');
            match groups.iter_mut().find(|(found, _)| *found == reason) {
                Some((_, names)) => names.push(&skipped.name),
                None => groups.push((reason, vec![&skipped.name])),
            }
        }
        let what: Vec<String> = groups
            .iter()
            .map(|(reason, names)| format!("{} ({reason})", name_list(names)))
            .collect();
        Some(format!(
            "a change that commits money could not be judged, and nothing was sent for it: {}. rollout writes only what it can read, and does not let a change that commits money pass unjudged",
            what.join("; ")
        ))
    }
}

impl Plan {
    /// Whether an apply of this plan records something even with no change to make: a file record whose identity
    /// was not read (`rollout state bind` made it) gets the identity Roblox shows, the first time a run reads the
    /// item ("A file record whose identity was not read" in `docs/13`). It writes state and nothing on Roblox.
    pub fn records_identities(&self) -> bool {
        self.resources.iter().any(|resource| {
            matches!(resource.action, Action::None | Action::Update)
                && resource
                    .notes
                    .iter()
                    .any(|note| note.name == UNREAD_FILE_NOTE)
        })
    }

    /// What a person has to look at before the plan can go on without them: each record of a replacement that is
    /// held for a reason that does not pass by itself (a label bound back to the old item, a label bound to
    /// nothing). A job that applies unattended stops when the plan has any (`notes` of `rollout plan --json`). A
    /// record that only waits for Roblox's review is not one: it is removed by a later plan. One is also each update or
    /// removal that a kind's `only-when` holds (`HELD_WRITE_NOTE`), and each label the project names whose
    /// item Roblox no longer has: the project asks for something that is not sent.
    pub fn held_record_notes(&self) -> Vec<String> {
        self.resources
            .iter()
            .flat_map(|resource| {
                resource
                    .notes
                    .iter()
                    .filter(|note| note.name == HELD_RECORD_NOTE || note.name == HELD_WRITE_NOTE)
                    .map(|note| format!("{}: {}", resource.address, note.text))
            })
            .collect()
    }

    /// Whether any resource would be created, replaced, updated or removed, or any section's
    /// order written.
    pub fn has_changes(&self) -> bool {
        self.resources.iter().any(|r| r.action != Action::None)
            || self.orders.iter().any(OrderPlan::is_change)
    }

    /// How many resources have a property marked `money` that the project sets and whose live
    /// value is unknown (`ResourcePlan::unjudged`). Nothing is sent for it, and `rollout apply`
    /// fails the resource, and ends in failure, whether or not the plan has changes.
    pub fn unjudged_resources(&self) -> usize {
        self.resources
            .iter()
            .filter(|resource| !resource.unjudged.is_empty())
            .count()
    }

    /// A stable shape another program can read.
    pub fn to_json(&self) -> Value {
        let resources: Vec<Value> = self
            .resources
            .iter()
            .map(|r| {
                let mut resource = json!({
                    "address": r.address,
                    "kind": r.kind,
                    "id": r.id,
                    "action": r.action.name(),
                    "changes": r.changes.iter().enumerate().map(|(index, c)| json!({
                        "name": c.name,
                        "from": c.from,
                        "to": c.to,
                        "note": c.note,
                        "sentWith": sent_with_json(r, index),
                    })).collect::<Vec<_>>(),
                    "skipped": r.skipped.iter().map(|s| json!({
                        "name": s.name,
                        "reason": s.reason,
                    })).collect::<Vec<_>>(),
                    "notes": r.notes.iter().map(|n| json!({
                        "name": n.name,
                        "text": n.text,
                    })).collect::<Vec<_>>(),
                });
                // Only when there is one, as `spendsMoney` is: a resource that could judge
                // everything has no such key.
                if !r.unjudged.is_empty() {
                    resource["unjudged"] = Value::Array(
                        r.unjudged
                            .iter()
                            .map(|s| json!({"name": s.name, "reason": s.reason}))
                            .collect(),
                    );
                }
                resource
            })
            .collect();
        let orders: Vec<Value> = self
            .orders
            .iter()
            .map(|o| {
                json!({
                    "section": o.section,
                    "kind": o.kind,
                    "from": o.from,
                    "to": o.to,
                    "skipped": o.skipped,
                    "note": o.note,
                })
            })
            .collect();
        let warnings: Vec<String> = self.warnings.iter().map(|w| w.to_string()).collect();
        let unsettled: Vec<Value> = self
            .unsettled
            .iter()
            .map(|entry| json!({"address": entry.address, "reason": entry.reason}))
            .collect();
        let mut value = json!({
            "universe": self.universe,
            "resources": resources,
            "orders": orders,
            "unsettledCreates": unsettled,
            "warnings": warnings,
        });
        // Only when a kind is observed and something was read, as `spendsMoney` is: a plan of a project
        // with no such kind has no such key.
        if !self.observed.is_empty() {
            value["observed"] = Value::Array(
                self.observed
                    .iter()
                    .map(crate::observed::Observation::to_json)
                    .collect(),
            );
        }
        value
    }
}

/// The `sentWith` of one change in the JSON form: every property its write carries that is not
/// itself a change, as `{ "name", "value", "from" }`. `from` is `project`, `roblox`, `default` or
/// `environment`; a sealed value is its variable's name, never its content.
fn sent_with_json(resource: &ResourcePlan, change: usize) -> Value {
    let items = resource
        .sent_with
        .iter()
        .find(|(at, _)| *at == change)
        .map(|(_, items)| items.as_slice())
        .unwrap_or_default();
    Value::Array(
        items
            .iter()
            .map(|item| {
                let value = if item.from == crate::companions::Origin::Environment {
                    rollout_resources::sealed_variable(&item.value)
                        .map_or(Value::Null, |n| json!(n))
                } else {
                    item.value.clone()
                };
                json!({"name": item.name, "value": value, "from": item.from.name()})
            })
            .collect(),
    )
}

/// A property whose value a plan would commit money to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoneyChange<'a> {
    pub name: &'a str,
    pub value: &'a Value,
}

/// The properties of a resource's plan that commit money ("A guard on spending" in `docs/13`): the
/// ones its definition marks `money`, among what would be created or changed, and, for a list of
/// values (`money: [active]`), only when the value is one of them. A create carries every property
/// the project sets, and so does a replacement, which makes a new item; an update carries only the
/// ones that change. A resource that would do nothing, or only be removed, commits none.
pub fn money_changes<'a>(
    definition: &Definition,
    resource: &'a ResourcePlan,
) -> Vec<MoneyChange<'a>> {
    let commits = |name: &str, to: &Value| {
        definition
            .property(name)
            .is_some_and(|p| p.commits_money(to))
    };
    match resource.action {
        Action::Create | Action::Update => resource
            .changes
            .iter()
            .filter(|change| commits(&change.name, &change.to))
            .map(|change| MoneyChange {
                name: &change.name,
                value: &change.to,
            })
            .collect(),
        Action::Replace => resource
            .desired
            .iter()
            .filter(|(name, value)| commits(name, value))
            .map(|(name, value)| MoneyChange { name, value })
            .collect(),
        Action::None | Action::Remove => Vec::new(),
    }
}

/// Whether carrying out this resource's plan would commit money: its create is marked
/// `spends-money`, or it carries a property marked `money` (one marked with a list of values, to
/// one of them). Apply skips such a resource unless it is given `--allow-spending`.
pub fn spends_money(definition: &Definition, resource: &ResourcePlan) -> bool {
    let creates = matches!(resource.action, Action::Create | Action::Replace)
        && definition.create.as_ref().is_some_and(|c| c.spends_money);
    creates || !money_changes(definition, resource).is_empty()
}

/// Lower-case hex SHA-256 of a file's contents.
pub fn file_sha256(path: &Path) -> Result<String, EngineError> {
    let failed = |e: std::io::Error| EngineError::File {
        path: path.display().to_string(),
        message: e.to_string(),
    };
    // Read a block at a time: the file is not held in memory, whatever its size.
    let mut file = std::fs::File::open(path).map_err(failed)?;
    let mut sha = Sha256::new();
    read_blocks(&mut file, |block| sha.update(block)).map_err(failed)?;
    Ok(sha.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The block a file is read in when it is hashed.
const HASH_BLOCK: usize = 1 << 20;

/// Read `reader` to its end a block at a time, and hand each block to `each`. A read that was interrupted is made
/// again, as the standard library's own whole-file read does. Gives the number of bytes read.
pub(crate) fn read_blocks(
    reader: &mut impl std::io::Read,
    mut each: impl FnMut(&[u8]),
) -> std::io::Result<u64> {
    let mut block = vec![0_u8; HASH_BLOCK];
    let mut size: u64 = 0;
    loop {
        let read = match reader.read(&mut block) {
            Ok(0) => break,
            Ok(read) => read,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if let Some(bytes) = block.get(..read) {
            each(bytes);
        }
        size = size.saturating_add(u64::try_from(read).unwrap_or(0));
    }
    Ok(size)
}

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut current = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let substitute = previous[j] + usize::from(ca != cb);
            let delete = previous[j + 1] + 1;
            let insert = current[j] + 1;
            current.push(substitute.min(delete).min(insert));
        }
        previous = current;
    }
    previous[b.len()]
}

/// What to say of a `$json` written on a group of properties (`conditionalRules: { $json: x.json }`): the path ends in
/// `.$json`, and what is before it is not a property but the start of the names of some. `$json` takes the whole value
/// of one `json` property, so the message names the `json` properties of the group, or all of them when none is.
fn json_on_a_group(definition: &Definition, path: &str) -> Option<String> {
    let group = path.strip_suffix(".$json")?;
    let prefix = format!("{group}.");
    let members: Vec<(&str, bool)> = definition
        .properties
        .iter()
        .filter(|(name, _)| name.starts_with(&prefix))
        .map(|(name, property)| (name.as_str(), matches!(property.kind, PropertyKind::Json)))
        .collect();
    if members.is_empty() {
        return None;
    }
    let json: Vec<&str> = members
        .iter()
        .filter(|(_, is_json)| *is_json)
        .map(|(name, _)| *name)
        .collect();
    let list = |names: &[&str]| {
        names
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(" and ")
    };
    let all: Vec<&str> = members.iter().map(|(name, _)| *name).collect();
    Some(if json.is_empty() {
        format!(
            "`$json` takes the whole value of one `json` property, and `{group}` is not a property: it holds {}, and none of them is `json`.",
            list(&all)
        )
    } else {
        format!(
            "`$json` takes the whole value of one `json` property, and `{group}` is not a property: it holds {}. Write `$json` under {}.",
            list(&json),
            if json.len() == 1 { "it" } else { "one of them" }
        )
    })
}

/// What to say of a group of properties that holds none of them (`conditionalRules: {}`, which is what an override's
/// `null` for each member leaves): the loader stays strict, since a group with nothing in it says nothing, and the
/// message names what happened and the two ways out. `None` when `path` is not a group of the definition.
fn empty_group(definition: &Definition, path: &str) -> Option<String> {
    let prefix = format!("{path}.");
    let members: Vec<String> = definition
        .properties
        .iter()
        .filter(|(name, _)| name.starts_with(&prefix))
        .map(|(name, _)| format!("`{name}`"))
        .collect();
    if members.is_empty() {
        return None;
    }
    let key = path.rsplit('.').next().unwrap_or(path);
    Some(format!(
        "`{path}` sets none of its properties ({}): an override's `null` may have taken them all away. Set one of them, or write `{key}: null` to take the group away.",
        members.join(", ")
    ))
}

fn nearest_property<'a>(definition: &'a Definition, name: &str) -> Option<&'a str> {
    let lowered = name.to_lowercase();
    definition
        .properties
        .iter()
        .map(|(n, _)| (edit_distance(&lowered, &n.to_lowercase()), n.as_str()))
        .min_by_key(|(d, _)| *d)
        .filter(|(d, n)| *d <= (n.chars().count().max(name.chars().count()) / 3).max(2))
        .map(|(_, n)| n)
}

/// What to say of a value the project asks for that Roblox has queued but not applied: when the
/// property's `scheduled` value is the project's, the change is made, and this says when it takes
/// effect. `None` when nothing is queued, or what is queued is something else.
pub(crate) fn scheduled_text(
    property: &PropertyDef,
    desired: &Value,
    sources: &Sources,
    context: &str,
    warnings: &mut Warnings,
) -> Option<String> {
    let queued = observe_scheduled(property, sources, context, warnings)?;
    if compare(property, desired, &Observed::Known(queued.value)) != Difference::Same {
        return None;
    }
    Some(match queued.at {
        Some(at) => format!("{QUEUED_UNTIL}{at}"),
        None => QUEUED_FOR_LATER.to_owned(),
    })
}

/// What a note says of a value that Roblox has queued, with the time it takes effect after it
/// (`scheduled_text`). [`ResourcePlan::queued_by_roblox`] reads them back from the notes.
const QUEUED_UNTIL: &str = "scheduled: takes effect at ";
/// What the note says when Roblox gives no time.
const QUEUED_FOR_LATER: &str = "scheduled: takes effect later";

/// What the plan says of a change to an add-only list: it adds these elements, and no more.
const ADD_ONLY_NOTE: &str = "adds these to the list on Roblox; it cannot remove an element";

/// What the plan says of a change to a map that Roblox merges into: it sets these entries, and no more.
const MERGE_NOTE: &str =
    "sets these entries on Roblox; it keeps every other entry and cannot take one away";

/// The same, for a map kept as a list that has a flag to take an entry away: an entry the project sets
/// to null is taken away, and every other entry is kept ("A map kept as a list" in `docs/13`).
const MERGE_DELETES_NOTE: &str =
    "sets these entries on Roblox and takes away the ones set to null; it keeps every other entry";

/// What a project file that sets `extra` is told.
const EXTRA_MESSAGE: &str = "rollout has no pass-through fields. To use a field rollout does not know, add it as a property in a patch file under patches/ (see docs/guide/when-roblox-changes.md).";

/// A desired property: its name and normalized value.
pub(crate) type Desired = Vec<(String, Value)>;

pub(crate) fn parse_desired(
    definition: &Definition,
    location: &str,
    value: &Value,
) -> Result<Desired, EngineError> {
    if !value.is_null() && !value.is_object() {
        return Err(EngineError::Invalid {
            location: location.to_owned(),
            message: "expected a map of properties".to_owned(),
        });
    }
    let mut out = Vec::new();
    for (path, leaf) in leaves_for(definition, value) {
        let here = format!("{location}.{path}");
        let Some(property) = definition.property(&path) else {
            if path == "extra" || path.starts_with("extra.") {
                return Err(EngineError::Invalid {
                    location: format!("{location}.extra"),
                    message: EXTRA_MESSAGE.to_owned(),
                });
            }
            if leaf.as_object().is_some_and(serde_json::Map::is_empty)
                && let Some(message) = empty_group(definition, &path)
            {
                return Err(EngineError::Invalid {
                    location: here,
                    message,
                });
            }
            if let Some(message) = json_on_a_group(definition, &path) {
                return Err(EngineError::Invalid {
                    location: here,
                    message,
                });
            }
            let hint = match nearest_property(definition, &path) {
                Some(near) => format!("did you mean `{near}`?"),
                None => format!(
                    "known properties: {}",
                    definition
                        .properties
                        .iter()
                        .map(|(n, _)| n.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            };
            return Err(EngineError::Invalid {
                location: here,
                message: format!("unknown property; {hint}"),
            });
        };
        if property.read_only {
            let mut message = "rollout cannot write this property: it is read-only (Roblox only reports it, or is known to refuse a write to it); remove it from the project".to_owned();
            // A property that is set somewhere else says where, in the definition's own words
            // ("Properties" in `docs/13`).
            if let Some(note) = &property.read_only_note {
                message.push_str(". ");
                message.push_str(note);
            }
            return Err(EngineError::Invalid {
                location: here,
                message,
            });
        }
        let normalized =
            normalize_desired(&path, property, &leaf).map_err(|message| EngineError::Invalid {
                location: here.clone(),
                message,
            })?;
        // A value Roblox is known to refuse is judged once the plan knows what it would send ([`check_sent`]), not
        // here: a value equal to what Roblox has is sent by nothing.
        if matches!(property.kind, PropertyKind::File { .. }) && normalized.is_null() {
            return Err(EngineError::Invalid {
                location: here,
                message: "expected a path; found null".to_owned(),
            });
        }
        // A file's extension is not judged here either ("Files" in `docs/13`, `content-types`): only a file the plan
        // sends is, in `check_sent`. A file the project names that the plan does not send (a recorded file that is
        // unchanged, such as the `file.bin` that `rollout import` names a download) is never judged.
        out.push((path, normalized));
    }
    Ok(out)
}

/// The values the project sets that are not sent because a member of a map has nothing in it that Roblox needs there
/// (`members-need`, "A rule with nothing in it" in `docs/13`): the property, and each property it names to be held back
/// with it, leave the desired values and are skips with the reason. The rest is what the plan goes on with, so that a
/// call that carries them anyway takes them as Roblox has them, never as the project gives them.
pub(crate) fn without_hollow(
    definition: &Definition,
    address: &str,
    desired: &Desired,
) -> (Desired, Vec<Skipped>) {
    let mut held: Vec<(String, String)> = Vec::new();
    for (name, value) in desired {
        let Some(property) = definition.property(name) else {
            continue;
        };
        let Some(need) = &property.members_need else {
            continue;
        };
        let hollow = rollout_resources::hollow_members(property, value);
        if hollow.is_empty() {
            continue;
        }
        let list = hollow
            .iter()
            .map(|member| format!("`{member}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let reason = format!(
            "{address}.{name} is not sent: {list} {} nothing at {}. {}",
            if hollow.len() == 1 { "has" } else { "have" },
            need.at,
            need.text
        );
        for held_name in std::iter::once(name).chain(need.with.iter()) {
            if !held.iter().any(|(already, _)| already == held_name) {
                held.push((held_name.clone(), reason.clone()));
            }
        }
    }
    if held.is_empty() {
        return (desired.clone(), Vec::new());
    }
    let kept: Desired = desired
        .iter()
        .filter(|(name, _)| !held.iter().any(|(held_name, _)| held_name == name))
        .cloned()
        .collect();
    let skipped = held
        .into_iter()
        .filter(|(name, _)| desired.iter().any(|(set, _)| set == name))
        .map(|(name, reason)| Skipped { name, reason })
        .collect();
    (kept, skipped)
}

/// Judge the values the plan would send against each property's `check` ("A rule a value must meet" in `docs/13`),
/// and the file of each against the extensions its property accepts (`content-types`): every value a create or a
/// replacement writes, and the value of each change of an update. A value equal to what Roblox has is no change and
/// is sent by nothing, and a write that is held is not sent, so neither is judged: a file the plan does not send is
/// never judged by its extension. The first value a rule refuses stops the plan, with its reason and the rule's
/// source, before anything is sent.
fn check_sent(definitions: &[Definition], resources: &[ResourcePlan]) -> Result<(), EngineError> {
    for resource in resources {
        let Some(definition) = definitions.iter().find(|d| d.kind == resource.kind) else {
            continue;
        };
        let values: Vec<(&str, &Value)> = match resource.action {
            Action::Create | Action::Replace => resource
                .desired
                .iter()
                .map(|(name, value)| (name.as_str(), value))
                .collect(),
            Action::Update => resource
                .changes
                .iter()
                .map(|change| (change.name.as_str(), &change.to))
                .collect(),
            Action::Remove | Action::None => Vec::new(),
        };
        for (name, value) in values {
            let Some(property) = definition.property(name) else {
                continue;
            };
            if let Value::String(file) = value
                && let Some(problem) = rollout_resources::file_extension_problem(property, file)
            {
                return Err(EngineError::Invalid {
                    location: format!("{}.{name}", resource.address),
                    message: format!(
                        "the file of `{name}`: {problem}{}",
                        file_way_out(property, resource).unwrap_or_default()
                    ),
                });
            }
            rollout_resources::check_desired(name, property, value).map_err(|message| {
                EngineError::Invalid {
                    location: format!("{}.{name}", resource.address),
                    message,
                }
            })?;
        }
    }
    Ok(())
}

/// Refuse the writes the plan would send that a property's `refused-when` says Roblox refuses ("A write Roblox refuses
/// for some values of another property" in `docs/13`): every value of a create or a replacement, and each change of
/// an update, judged against the value the project gives the other property of the same item. A refusal for updates
/// only (`on: update`) is judged for an update's changes alone, and a refusal for one value (`value:`) for that value
/// alone. The other property is the project's own value: one the project leaves out is not judged, for the plan holds
/// no other word of what the item is. The first refusal stops the plan, with the item, the property, the reason and
/// where the reason comes from, before anything is sent: the project asks for something that cannot be done, which is
/// not a skip.
fn refuse_sent(definitions: &[Definition], resources: &[ResourcePlan]) -> Result<(), EngineError> {
    for resource in resources {
        let Some(definition) = definitions.iter().find(|d| d.kind == resource.kind) else {
            continue;
        };
        let updating = resource.action == Action::Update;
        let values: Vec<(&str, &Value)> = match resource.action {
            Action::Create | Action::Replace => resource
                .desired
                .iter()
                .map(|(name, value)| (name.as_str(), value))
                .collect(),
            Action::Update => resource
                .changes
                .iter()
                .map(|change| (change.name.as_str(), &change.to))
                .collect(),
            Action::Remove | Action::None => Vec::new(),
        };
        for (name, value) in values {
            let Some(property) = definition.property(name) else {
                continue;
            };
            for refusal in &property.refused_when {
                if refusal.updates_only && !updating {
                    continue;
                }
                if let Some(only) = &refusal.value
                    && value.as_str() != Some(only.as_str())
                {
                    continue;
                }
                let Some(Value::String(other)) = resource
                    .desired
                    .iter()
                    .find(|(n, _)| *n == refusal.property)
                    .map(|(_, v)| v)
                else {
                    continue;
                };
                if !refusal.applies_to(other) {
                    continue;
                }
                let mut message = format!(
                    "Roblox refuses this write while `{}` is `{other}`. {} ({})",
                    refusal.property,
                    refusal.reason,
                    refusal.source.describe()
                );
                message.push_str(&file_way_out(property, resource).unwrap_or_default());
                return Err(EngineError::Invalid {
                    location: format!("{}.{name}", resource.address),
                    message,
                });
            }
        }
    }
    Ok(())
}

/// What stands for the name of the environment in a message the engine writes for a command that needs `--env`: the
/// plan does not know the name, and the command that prints the message puts it in.
pub const THIS_ENVIRONMENT_FLAG: &str = "--env <this environment>";

/// The sentence that follows a refusal of a file's change: the way out of it. A file change is shown when the owner
/// changed nothing too (a label bound without `--file-is-current`, a `revisionId` that moved, a re-import after state
/// was lost), and the way out is to record the file as the item's own. Only for a file, on an update, of an item
/// bound to an ID: a create has no ID, so it has no such way.
fn file_way_out(property: &PropertyDef, resource: &ResourcePlan) -> Option<String> {
    let id = resource.id.as_ref()?;
    (is_file(property) && resource.action == Action::Update).then(|| {
        format!(
            " If the project's file is already the content Roblox has for this item (after `rollout import`, or for an item adopted with `rollout state bind`), record it as the item's own with `rollout state bind {THIS_ENVIRONMENT_FLAG} {} {id} --file-is-current`: the next plan then has no change, and nothing is uploaded.",
            resource.address
        )
    })
}

fn is_file(property: &PropertyDef) -> bool {
    matches!(property.kind, PropertyKind::File { .. })
}

fn is_sealed(property: &PropertyDef) -> bool {
    matches!(property.kind, PropertyKind::Sealed { .. })
}

/// What the plan needs of the environment and of `--rewrite`, with the rewrites already matched to
/// the items and properties the project names.
struct Seals<'a> {
    sealing: &'a Sealing<'a>,
    /// `(address, property)` for each `--rewrite`.
    rewrites: Vec<(String, String)>,
}

impl Seals<'_> {
    fn rewrites(&self, address: &str, property: &str) -> bool {
        self.rewrites
            .iter()
            .any(|(a, p)| a == address && p == property)
    }

    /// A `--rewrite` of an item that Roblox does not have yet is a usage error: the create sends
    /// the value anyway.
    fn refuse_new_item(&self, address: &str) -> Result<(), EngineError> {
        match self.rewrites.iter().find(|(a, _)| a == address) {
            Some((_, property)) => Err(EngineError::Usage {
                message: format!(
                    "--rewrite {address}.{property}: {address} does not exist on Roblox yet; it is created with its value, so there is nothing to send again"
                ),
            }),
            None => Ok(()),
        }
    }

    /// The reason a sealed value cannot be sent: the variable it names has nothing in it.
    fn missing(&self, value: &Value) -> Option<String> {
        let variable = sealed_variable(value)?;
        (!self.sealing.is_set(variable)).then(|| not_set_reason(variable))
    }
}

/// What a file property's local hash says, before any live read.
enum FileCheck {
    /// Needs the live identity to decide.
    NeedsLive {
        remote_id: String,
        hash: String,
    },
    Settled(PropertyChange, String),
}

impl FileCheck {
    fn hash(&self) -> &str {
        match self {
            FileCheck::NeedsLive { hash, .. } | FileCheck::Settled(_, hash) => hash,
        }
    }
}

fn check_file(
    name: &str,
    path_text: &str,
    project_dir: &Path,
    state: Option<&ResourceState>,
) -> Result<FileCheck, EngineError> {
    let hash = file_sha256(&project_dir.join(path_text))?;
    let to = Value::String(path_text.to_owned());
    let change = |from: Option<Value>, note: &str| {
        FileCheck::Settled(
            PropertyChange {
                name: name.to_owned(),
                from,
                to: to.clone(),
                note: Some(note.to_owned()),
            },
            hash.clone(),
        )
    };
    Ok(match state.and_then(|s| s.files.get(name)) {
        None => change(None, "not uploaded by rollout yet"),
        Some(binding) if binding.sha256 != hash => change(
            Some(Value::String(binding.remote_id.clone())),
            "the local file changed",
        ),
        Some(binding) => FileCheck::NeedsLive {
            remote_id: binding.remote_id.clone(),
            hash: hash.clone(),
        },
    })
}

/// Whether every call that writes this file answers with the new file's identity.
fn identity_in_response(definition: &Definition, property: &PropertyDef) -> bool {
    let targets = property.write_targets();
    !targets.is_empty()
        && targets.iter().all(|target| {
            if *target == "create" {
                definition
                    .create
                    .as_ref()
                    .is_some_and(|c| c.identity.is_some())
            } else {
                definition
                    .update
                    .iter()
                    .find(|(name, _)| name == target)
                    .is_some_and(|(_, update)| update.identity.is_some())
            }
        })
}

fn unknown_reason(property: &PropertyDef, sources: &Sources) -> String {
    unread_reason(property, sources)
}

/// An item read as it is on Roblox, and whether the read that identifies it said it is not there.
struct Existing {
    plan: ResourcePlan,
    /// The identifying source answered 404, or the kind's guard read the item as gone.
    gone: bool,
    /// Why the kind's guard says the item is gone, when it does.
    gone_reason: Option<String>,
}

/// The source whose answer says whether an item named by the project exists: the first source
/// under `read` that is not `optional`. A source marked `optional` is allowed to fail, so its
/// failure says nothing about the item. `None` when every source is optional, or the kind has only
/// its list (see `plan`, which then looks for the label in the list).
pub(crate) fn identifying_source(definition: &Definition) -> Option<&str> {
    definition
        .read
        .iter()
        .find(|(_, source)| !source.optional)
        .map(|(name, _)| name.as_str())
}

#[allow(clippy::too_many_arguments)]
async fn plan_existing<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    address: &str,
    id: &str,
    desired: &Desired,
    state: Option<&ResourceState>,
    item: &ItemRead,
    cache: &mut ContextCache,
    input: &PlanInput<'_>,
    warnings: &mut Warnings,
    identify: Option<&str>,
    seals: &Seals<'_>,
) -> Result<Existing, EngineError> {
    // A map with a member that has nothing Roblox needs in it is not sent, nor what goes with it.
    let (kept_desired, hollow_skips) = without_hollow(definition, address, desired);
    let desired = &kept_desired;
    // Hash files first, so a missing file stops the plan before any call.
    let mut files: BTreeMap<&str, FileCheck> = BTreeMap::new();
    for (name, value) in desired {
        let Some(property) = definition.property(name) else {
            continue;
        };
        if is_file(property)
            && let Value::String(path) = value
        {
            files.insert(
                name,
                check_file(name, path, input.project_dir, state).map_err(|e| match e {
                    EngineError::File { path, message } => EngineError::File {
                        path,
                        message: format!("{address}.{name}: {message}"),
                    },
                    other => other,
                })?,
            );
        }
    }

    // Every property the project sets is read. So is a file whose upload is decided by the local
    // hash alone, so that the identity Roblox had for it before the upload is on record: it is
    // what a read after the upload is told apart from. Not so a file whose every write call
    // answers with the new identity: nothing is read back to tell it, and the plan makes no call
    // for it.
    let mut needed_properties: Vec<&str> = desired
        .iter()
        .map(|(n, _)| n.as_str())
        .filter(|n| {
            !matches!(files.get(n), Some(FileCheck::Settled(..)))
                || !definition
                    .property(n)
                    .is_some_and(|p| identity_in_response(definition, p))
        })
        // A sealed value is never read: nothing is compared, so nothing is asked for.
        .filter(|n| !definition.property(n).is_some_and(is_sealed))
        // Nor is a value for another property's call: it is never compared, unless the definition holds a change to
        // it once the call is made (`held-when-changed`), which needs what Roblox has.
        .filter(|n| {
            definition
                .property(n)
                .is_none_or(|p| p.input_for.is_none() || p.held_when_changed.is_some())
        })
        .collect();
    // A property that another lists under `sent-with` is read when the project does not set it:
    // it travels with a change, with its live value. What it lists in turn is read too. A file is
    // not read: its live value is an identity, which is never something to send.
    let mut listed: Vec<&str> = Vec::new();
    // Of those, the ones that are listed because a `whole` target carries them: the item not
    // having one is no failure to read it.
    let mut whole_listed: Vec<&str> = Vec::new();
    let mut next = 0;
    let mut roots: Vec<&str> = desired.iter().map(|(n, _)| n.as_str()).collect();
    while let Some(root) = roots.get(next).copied() {
        next += 1;
        let Some(property) = definition.property(root) else {
            continue;
        };
        // A value that is being taken away takes no companion along, so none is read for it.
        if desired
            .iter()
            .any(|(d, value)| d == root && crate::companions::is_taken_away(definition, d, value))
        {
            continue;
        }
        // The lists a label for the call this value chooses is looked up in are read too, with their live values.
        let looked_up: Vec<&str> = desired
            .iter()
            .filter(|(d, _)| d == root)
            .flat_map(|(_, value)| rollout_resources::call_inputs(definition, root, value))
            .filter_map(|(input, _)| {
                definition
                    .property(&input)
                    .and_then(|p| p.translate.as_ref())
            })
            .flat_map(|translate| translate.from.iter().map(String::as_str))
            .collect();
        // Whatever the project sets of them, it is the live value that holds the IDs.
        for name in looked_up {
            if !listed.contains(&name) {
                listed.push(name);
            }
        }
        for name in property.sent_with.iter().map(String::as_str) {
            if desired.iter().any(|(d, _)| d == name)
                || listed.contains(&name)
                || definition.property(name).is_some_and(is_file)
                // A sealed value is never read, and never taken from Roblox.
                || definition.property(name).is_some_and(is_sealed)
            {
                continue;
            }
            listed.push(name);
            roots.push(name);
        }
        // What shares a `whole` target with it goes in the call too, with its live value.
        for name in crate::companions::whole_companions(definition, root) {
            let Some((name, property)) = definition.properties.iter().find(|(n, _)| *n == name)
            else {
                continue;
            };
            if desired.iter().any(|(d, _)| d == name)
                || listed.contains(&name.as_str())
                || is_file(property)
            {
                continue;
            }
            listed.push(name);
            whole_listed.push(name);
            roots.push(name);
        }
    }
    needed_properties.extend(listed.iter().copied());
    // The property a guard reads is read whatever the project sets: a write is held by what Roblox has now
    // ("A write that waits for the item's state" in `docs/13`).
    for name in guarded_properties(definition) {
        if !needed_properties.contains(&name) {
            needed_properties.push(name);
        }
    }
    let mut names = sources_needed(definition, Some(&needed_properties));
    if let Some(source) = identify
        && !names.iter().any(|n| n == source)
    {
        // Keep the order of `read`.
        names = definition
            .read
            .iter()
            .map(|(n, _)| n.clone())
            .filter(|n| n == source || names.contains(n))
            .collect();
    }
    let context = ReadContext {
        experience_id: input.universe,
        parent_id: parent_id(definition, input),
    };
    // The context is read once for the definition, and only when a call needs it.
    let context_id = definition.singleton.then_some(id);
    let ctx = if !reading_uses_context(definition, Some(&needed_properties)) {
        cache.without_context()
    } else {
        cache
            .get(client, definition, context_id, &context, warnings)
            .await
            .clone()
    };
    let (mut sources, statuses) = read_sources_status(
        client,
        definition,
        id,
        &context,
        &ctx,
        item.value(),
        &names,
        warnings,
    )
    .await;
    item.note_failure(&mut sources);
    // Only a 404 from the identifying source says the item is not there. Any other failure says
    // nothing about whether it exists.
    let gone = identify.is_some_and(|source| {
        statuses
            .iter()
            .any(|(name, status)| name == source && *status == 404)
    });
    // What the kind's guard says of the item, read once: a read that answers 404, or a value `gone-when`
    // names, says it is not on Roblox, whatever the project asks of it.
    let verdict = judge_guard(definition, &sources, &statuses, address, warnings);
    let gone_reason = match &verdict {
        Verdict::Gone(why) => Some(why.clone()),
        _ => None,
    };
    let gone = gone || gone_reason.is_some();
    // A 404 the second call of `absent-only-if` does not agree with (or that could not be checked) is not the item being
    // absent: nothing is offered for it, and a note says to run again.
    if let Some(source) = identify
        && let Some(doubt) = sources.absence_doubt(source)
    {
        return Ok(Existing {
            plan: absent_doubt_resource(definition, address, id, desired, doubt),
            gone: false,
            gone_reason: None,
        });
    }

    let mut changes = Vec::new();
    let mut skipped = hollow_skips;
    let mut notes: Vec<Note> = Vec::new();
    // What the project sets that commits money and whose live value is unknown.
    let mut unjudged: Vec<Skipped> = Vec::new();
    for (name, value) in desired {
        let Some(property) = definition.property(name) else {
            continue;
        };
        // A value for the call another property chooses is never a change of its own: it goes with that
        // property's change, and a project that sets it alone asks for nothing ("A value for the call another
        // property chooses" in `docs/13`).
        if property.input_for.is_some() {
            if let Some(held) = held_input(definition, name, desired, &sources, address, warnings) {
                match held {
                    HeldInput::Hold(reason) => {
                        if !notes
                            .iter()
                            .any(|n| n.name == HELD_WRITE_NOTE && n.text == reason)
                        {
                            notes.push(Note {
                                name: HELD_WRITE_NOTE.to_owned(),
                                text: reason.clone(),
                            });
                        }
                        skipped.push(Skipped {
                            name: name.clone(),
                            reason,
                        });
                    }
                    HeldInput::Unread => skipped.push(Skipped {
                        name: name.clone(),
                        reason: unknown_reason(property, &sources),
                    }),
                }
            }
            continue;
        }
        if let Some(FileCheck::Settled(change, _)) = files.get(name.as_str()) {
            changes.push(change.clone());
            continue;
        }
        // A sealed value cannot be read back, so it is never compared. It is sent again only when
        // the person asked for it.
        if is_sealed(property) {
            if seals.rewrites(address, name) {
                match seals.missing(value) {
                    Some(reason) => skipped.push(Skipped {
                        name: name.clone(),
                        reason,
                    }),
                    None => changes.push(PropertyChange {
                        name: name.clone(),
                        from: None,
                        to: value.clone(),
                        note: Some("sent again because of --rewrite".to_owned()),
                    }),
                }
            }
            continue;
        }
        let observed = observe_property(name, property, &sources, address, warnings);
        if let Some(FileCheck::NeedsLive { remote_id, .. }) = files.get(name.as_str()) {
            // A record `rollout state bind` made from a started create has the hash of the file that
            // was sent and no identity: the item is the one the file made, whatever Roblox reads.
            if remote_id == rollout_state::UNREAD_FILE_IDENTITY {
                notes.push(Note {
                    name: UNREAD_FILE_NOTE.to_owned(),
                    text: format!(
                        "{name}: the file is recorded as the item's own, but its identity was never read from Roblox (rollout state bind made the record), so it is not compared with what Roblox shows until an apply reads the item, and the plan takes it as the item's own. rollout apply records the identity, and the plan compares it as usual after that"
                    ),
                });
                continue;
            }
            match observed {
                Observed::Known(Value::String(live)) if &live == remote_id => {}
                Observed::Known(live) => changes.push(PropertyChange {
                    name: name.clone(),
                    from: Some(live),
                    to: value.clone(),
                    note: Some("changed on Roblox since the last apply".to_owned()),
                }),
                Observed::Absent => changes.push(PropertyChange {
                    name: name.clone(),
                    from: None,
                    to: value.clone(),
                    note: Some("changed on Roblox since the last apply".to_owned()),
                }),
                Observed::Unknown => skipped.push(Skipped {
                    name: name.clone(),
                    reason: unknown_reason(property, &sources),
                }),
            }
            continue;
        }
        // What Roblox holds of an add-only list that the project does not list is no change, since
        // Roblox cannot remove it: it is said once for the property.
        if property.add_only {
            let extra = add_only_extra(value, &observed);
            if extra > 0 {
                notes.push(Note {
                    name: name.clone(),
                    text: format!(
                        "{extra} on Roblox not in the project; Roblox cannot remove them"
                    ),
                });
            }
        }
        // The same for the entries of a map that Roblox merges into and the project does not set:
        // Roblox keeps them, and an update does not take them away.
        if property.merge {
            let extra = merge_extra(value, &observed);
            if extra > 0 {
                notes.push(Note {
                    name: name.clone(),
                    text: format!("{extra} on Roblox not in the project; Roblox keeps them"),
                });
            }
        }
        // A name in the project's list that names nothing on the project's own side is left out of the comparison, as
        // Roblox's is by what Roblox has (`names-in`).
        let named =
            rollout_resources::keep_named_desired(definition, name, value, (desired, &sources));
        let value = &named;
        match compare(property, value, &observed) {
            Difference::Same => {}
            // Roblox applies some changes later and reports the value it has queued: when that is
            // the project's, the change is made, and the plan says when it takes effect.
            Difference::Changed { from, to } => {
                // A value Roblox has moved past asks for nothing: it is said as information, and nothing is held
                // ("A value the item has moved past" in `docs/13`).
                if let Some(text) = moved_past(property, value, &observed) {
                    notes.push(Note {
                        name: name.clone(),
                        text,
                    });
                    continue;
                }
                match scheduled_text(property, value, &sources, address, warnings) {
                    Some(text) => notes.push(Note {
                        name: name.clone(),
                        text,
                    }),
                    None => changes.push(PropertyChange {
                        name: name.clone(),
                        from,
                        to,
                        note: if property.add_only {
                            Some(ADD_ONLY_NOTE.to_owned())
                        } else if property.as_list.as_ref().is_some_and(AsList::deletes) {
                            Some(MERGE_DELETES_NOTE.to_owned())
                        } else {
                            property.merge.then(|| MERGE_NOTE.to_owned())
                        },
                    }),
                }
            }
            Difference::Unknown => {
                let unread = Skipped {
                    name: name.clone(),
                    reason: unknown_reason(property, &sources),
                };
                // A property the project sets that commits money, whose live value cannot be
                // read, is not written (read before write), and is not passed over either: it
                // fails the resource, so that the run does not pass while a campaign the project
                // says is paused (or cut) keeps spending.
                if property.money.is_marked() {
                    unjudged.push(unread.clone());
                }
                skipped.push(unread);
            }
        }
    }
    // What the plan read of each file's identity, for the upload to be told from the old file. A
    // file's read that fails is no skip here (a change decided by the local hash needs no live
    // read), so its warnings are dropped.
    let mut scratch = Warnings::new();
    let mut uploads: Vec<PlannedUpload> = Vec::new();
    for (name, _) in desired {
        let (Some(check), Some(property)) = (files.get(name.as_str()), definition.property(name))
        else {
            continue;
        };
        let live = match observe_property(name, property, &sources, address, &mut scratch) {
            Observed::Known(Value::String(identity)) if !identity.is_empty() => {
                LiveFile::Identity(identity)
            }
            Observed::Known(Value::Null | Value::String(_)) | Observed::Absent => LiveFile::Absent,
            Observed::Known(other) => LiveFile::Identity(key_text(&other)),
            Observed::Unknown => LiveFile::Unread,
        };
        uploads.push(PlannedUpload {
            property: name.clone(),
            sha256: check.hash().to_owned(),
            live,
        });
    }
    let mut live: Vec<(String, Value)> = Vec::new();
    let mut defaulted: Vec<String> = Vec::new();
    // The properties a change must be sent with whose live value is not there to take.
    let mut unreadable: Vec<String> = Vec::new();
    for name in listed {
        if live.iter().any(|(n, _)| n == name) {
            continue;
        }
        let Some(property) = definition.property(name) else {
            unreadable.push(name.to_owned());
            continue;
        };
        // What a `whole` target carries is read as any property is: Known, Absent (the item does
        // not have it: the call leaves it out, or sends its default) or Unknown (skips the change,
        // with the warning the reader gave). A field that is missing is unknown unless the
        // definition says Roblox omits it while unset.
        let carried = whole_listed.contains(&name);
        let (observed, from_default) =
            rollout_resources::observe_property_origin(property, &sources, address, warnings);
        match observed {
            Observed::Known(value) if !value.is_null() => {
                if from_default {
                    defaulted.push(name.to_owned());
                }
                live.push((name.to_owned(), value));
            }
            Observed::Absent | Observed::Known(_) if carried => {}
            _ => unreadable.push(name.to_owned()),
        }
    }
    let replacing = changes
        .iter()
        .any(|c| definition.property(&c.name).is_some_and(|p| p.recreate));
    if replacing {
        // A replacement writes every value the project sets to a new item, whatever the old one
        // had, so what could not be read of the old one judges nothing.
        unjudged.clear();
    }
    if !replacing {
        // A changed property that no update target writes, in an item that is not being
        // replaced, cannot be changed by an update: say so here instead of offering a change
        // that apply cannot make. One that has a `create` binding can be set only when the item
        // is created; one with no write at all cannot be set by rollout.
        let changed: Vec<(String, Value)> = changes
            .iter()
            .map(|c| (c.name.clone(), c.to.clone()))
            .collect();
        if let Ok((_, unwritable)) = rollout_resources::update_targets(definition, &changed) {
            changes.retain(|change| {
                if !unwritable.contains(&change.name) {
                    return true;
                }
                // A value no call writes, which the definition holds with a reason of its own ("A value that no
                // call writes" in `docs/13`): said in a note too, so that a job that stops on held writes does.
                if let Some(text) = definition
                    .property(&change.name)
                    .and_then(|p| rollout_resources::held_value(p, &change.to))
                {
                    let reason = format!(
                        "held: {} cannot be set to {}: {text}",
                        change.name,
                        crate::apply::show_value(&change.to, false)
                    );
                    skipped.push(Skipped {
                        name: change.name.clone(),
                        reason: reason.clone(),
                    });
                    if !notes
                        .iter()
                        .any(|n| n.name == HELD_WRITE_NOTE && n.text == reason)
                    {
                        notes.push(Note {
                            name: HELD_WRITE_NOTE.to_owned(),
                            text: reason,
                        });
                    }
                    return false;
                }
                let create_only = definition
                    .property(&change.name)
                    .is_some_and(PropertyDef::written_to_create);
                skipped.push(Skipped {
                    name: change.name.clone(),
                    reason: if create_only {
                        format!("{} can only be set when the item is created", change.name)
                    } else {
                        format!("rollout cannot write {}", change.name)
                    },
                });
                false
            });
        }
        // A change that cannot be sent with the properties it must go with is a skip here, so that
        // the plan and the apply say the same: a companion the project does not set (under a mask
        // or a `whole` target), one that cannot be read, one that is itself a skip. A skip can
        // take another change's companion with it, so this goes on until nothing more moves.
        loop {
            // A property the project leaves unset and Roblox gave no value for cannot be sent
            // along either: the apply would skip the change, so the plan does.
            let mut unread = crate::companions::unread_names(definition, &skipped, desired);
            unread.extend(unreadable.iter().cloned());
            let known = crate::companions::Known {
                desired,
                live: &live,
                unread: &unread,
                address,
                held: &[],
                safe: &[],
            };
            let refused = changes.iter().enumerate().find_map(|(index, change)| {
                crate::companions::together(definition, &change.name, &change.to, known)
                    .map(|group| {
                        // A sealed value that comes along needs its variable to hold something.
                        group.iter().skip(1).find_map(|(name, value)| {
                            let sealed = definition.property(name).is_some_and(is_sealed);
                            sealed
                                .then(|| seals.missing(value))
                                .flatten()
                                .map(|reason| crate::companions::Refused {
                                    reason: format!("{name} must be sent with it, and {reason}"),
                                })
                        })
                    })
                    .map_or_else(
                        |refused| Some((index, refused.reason)),
                        |found| found.map(|refused| (index, refused.reason)),
                    )
            });
            let Some((index, reason)) = refused else {
                break;
            };
            let change = changes.remove(index);
            // A call that lacks a value another property gives it (a start time, a variant) is held, and a note
            // says so as a held write does.
            if !rollout_resources::call_inputs(definition, &change.name, &change.to).is_empty()
                && !notes
                    .iter()
                    .any(|n| n.name == HELD_WRITE_NOTE && n.text == reason)
            {
                notes.push(Note {
                    name: HELD_WRITE_NOTE.to_owned(),
                    text: format!("held: {reason}"),
                });
            }
            skipped.push(Skipped {
                name: change.name,
                reason,
            });
        }
    }
    // An item not in the state the guard names is reported and not written: every change is held, with the
    // reason, and the plan says so even when the project asks for nothing. An item that is not there (the
    // read said 404) has nothing to hold. A call that has a guard of its own is judged by that guard, and
    // every other call by the kind's.
    // A hold is a note when something was held: an update the project asks for that is not sent. An item the
    // project asks nothing of is only reported, under the property's name, unless the project itself says the
    // state it wants of it (and Roblox has it): that needs no word.
    if !gone {
        let kind_hold = match &verdict {
            Verdict::Hold { property, reason } => Some((property.clone(), reason.clone())),
            _ => None,
        };
        let by_target = target_holds(definition, &sources, address, warnings);
        let asked = !changes.is_empty();
        let mut kept: Vec<PropertyChange> = Vec::new();
        for change in changes.drain(..) {
            let reason = hold_of_change(
                definition,
                &update_targets_for(definition, &change),
                kind_hold.as_ref().map(|(_, reason)| reason.as_str()),
                &by_target,
            );
            match reason {
                Some(reason) => {
                    if !notes
                        .iter()
                        .any(|n| n.name == HELD_WRITE_NOTE && n.text == reason)
                    {
                        notes.push(Note {
                            name: HELD_WRITE_NOTE.to_owned(),
                            text: reason.clone(),
                        });
                    }
                    skipped.push(Skipped {
                        name: change.name,
                        reason,
                    });
                }
                None => kept.push(change),
            }
        }
        changes = kept;
        if let Some((property, reason)) = kind_hold
            && !asked
            && !desired.iter().any(|(name, _)| *name == property)
        {
            notes.push(Note {
                name: property,
                text: reason,
            });
        }
    }
    // A move that waits for the item's other changes goes only when every one of them is made: with one held or
    // skipped, the move is held too ("A move that waits for the item's other changes" in `docs/13`).
    if !gone {
        hold_waiting_moves(definition, &mut changes, &mut skipped, &mut notes);
        // A call that publishes an entry of another kind says what it publishes, and is held when the project's own
        // value for that entry would put the old one back ("A call that publishes an entry" in `docs/13`).
        say_publications(
            definition,
            input,
            (desired, &live),
            (&mut changes, &mut skipped, &mut notes),
        );
    }
    note_missing_credentials(client, definition, &mut changes, replacing);
    note_chunked(definition, input.project_dir, &mut changes, replacing);
    let action = if changes.is_empty() {
        Action::None
    } else if replacing {
        Action::Replace
    } else {
        Action::Update
    };
    let mut plan = ResourcePlan {
        address: address.to_owned(),
        kind: definition.kind.clone(),
        id: Some(id.to_owned()),
        action,
        changes,
        skipped,
        notes,
        desired: desired.clone(),
        live,
        defaulted,
        sent_with: Vec::new(),
        uploads,
        unjudged,
    };
    plan.sent_with = sent_values(definition, &plan);
    Ok(Existing {
        plan,
        gone,
        gone_reason,
    })
}

/// Hold each change whose call is a move that waits for the item's other changes (`after-changes`) while the plan
/// holds or skips any other change of the item: the change leaves `changes` for `skipped`, with the reason the apply
/// gives, and a `(held write)` note, so that the plan and the apply say the same.
fn hold_waiting_moves(
    definition: &Definition,
    changes: &mut Vec<PropertyChange>,
    skipped: &mut Vec<Skipped>,
    notes: &mut Vec<Note>,
) {
    let waiting: Vec<(String, String)> = changes
        .iter()
        .filter_map(|change| {
            update_targets_for(definition, change)
                .iter()
                .find_map(|target| {
                    definition
                        .update
                        .iter()
                        .find(|(name, _)| name == target)
                        .and_then(|(_, call)| call.after_changes.clone())
                })
                .map(|why| (change.name.clone(), why))
        })
        .collect();
    if waiting.is_empty() {
        return;
    }
    let mut unmade: Vec<String> = Vec::new();
    for skip in skipped.iter() {
        if !waiting.iter().any(|(name, _)| *name == skip.name) && !unmade.contains(&skip.name) {
            unmade.push(skip.name.clone());
        }
    }
    if unmade.is_empty() {
        return;
    }
    for (name, why) in waiting {
        changes.retain(|change| change.name != name);
        let reason = format!("held: {}", crate::apply::waiting_reason(&unmade, &[], &why));
        if !notes
            .iter()
            .any(|n| n.name == HELD_WRITE_NOTE && n.text == reason)
        {
            notes.push(Note {
                name: HELD_WRITE_NOTE.to_owned(),
                text: reason.clone(),
            });
        }
        skipped.push(Skipped { name, reason });
    }
}

/// What a value for a call says of itself once the property that chooses the call already reads what the project
/// asks for (`held-when-changed`).
enum HeldInput {
    /// It differs from what Roblox has: the change is held, with this reason.
    Hold(String),
    /// What Roblox has could not be read, so nothing can be said.
    Unread,
}

/// Whether a value for a call (`input-for`) that the definition holds once the call is made (`held-when-changed`) is
/// held: the project asks for the state that the property choosing the call already reads on Roblox, so the call is
/// not made again, and a value that differs from Roblox's (compared as the property compares: times as times) is a
/// change that no call carries. `None` when the property says nothing of it, when the project's value for the
/// chooser carries no such call, when Roblox is not in that state yet or has moved past it, and when the values agree.
fn held_input(
    definition: &Definition,
    name: &str,
    desired: &Desired,
    sources: &Sources,
    address: &str,
    warnings: &mut Warnings,
) -> Option<HeldInput> {
    let property = definition.property(name)?;
    let why = property.held_when_changed.as_ref()?;
    let chooser_name = property.input_for.as_deref()?;
    let chooser = definition.property(chooser_name)?;
    let (_, asked) = desired.iter().find(|(n, _)| n == chooser_name)?;
    if !rollout_resources::call_inputs(definition, chooser_name, asked)
        .iter()
        .any(|(input, _)| input == name)
    {
        return None;
    }
    let (_, value) = desired.iter().find(|(n, _)| n == name)?;
    let there = observe_property(chooser_name, chooser, sources, address, warnings);
    if compare(chooser, asked, &there) != Difference::Same {
        return None;
    }
    let observed = observe_property(name, property, sources, address, warnings);
    match compare(property, value, &observed) {
        Difference::Same => None,
        Difference::Unknown => Some(HeldInput::Unread),
        Difference::Changed { from, to } => {
            let live = from.map_or_else(
                || "not set".to_owned(),
                |from| crate::apply::show_value(&from, false),
            );
            Some(HeldInput::Hold(format!(
                "held: {name} is {live} on Roblox and the project says {}: {why}",
                crate::apply::show_value(&to, false)
            )))
        }
    }
}

/// What the plan says of a value that Roblox has moved past (`moves-on`): the project's value is earlier in the
/// order than the one Roblox reads, so it asks for nothing. `None` for a value that is not earlier, one the order
/// does not list, and a property with no order.
fn moved_past(property: &PropertyDef, desired: &Value, observed: &Observed) -> Option<String> {
    let Observed::Known(live) = observed else {
        return None;
    };
    let (live_step, asked_step) = (property.step_of(live)?, property.step_of(desired)?);
    if live_step <= asked_step {
        return None;
    }
    Some(format!(
        "Roblox has moved on to {}; the project's `{}` asks for nothing",
        value_text(live),
        value_text(desired)
    ))
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// What a change's call publishes to another kind's map: the entry the project's label names (`translate.publishes`),
/// with the key it sets and the value it sets there.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Publication {
    /// The label the project gave the winner.
    pub label: String,
    /// The ID of the variant the label names.
    pub id: String,
    /// The key the call sets in the map, and the value it sets there (`None` for a variant that has none of its own).
    pub key: String,
    pub value: Option<Value>,
    pub publishes: rollout_resources::Publishes,
}

/// Each entry the call of a change publishes (`translate.publishes` of the value it is sent with), as the variants in
/// `live` show them. Nothing for a label that cannot be told, and for a variant with no key (a matchmaking one).
pub(crate) fn publications(
    definition: &Definition,
    (name, to): (&str, &Value),
    (desired, live): (&Desired, &[(String, Value)]),
) -> Vec<Publication> {
    let mut out = Vec::new();
    for (input_name, _) in rollout_resources::call_inputs(definition, name, to) {
        let Some(translate) = definition
            .property(&input_name)
            .and_then(|p| p.translate.as_ref())
        else {
            continue;
        };
        let Some(publishes) = &translate.publishes else {
            continue;
        };
        let Some(Value::String(label)) = desired
            .iter()
            .find(|(n, _)| *n == input_name)
            .map(|(_, v)| v)
        else {
            continue;
        };
        let lives: Vec<(&str, Option<&Value>)> = translate
            .from
            .iter()
            .map(|from| {
                (
                    from.as_str(),
                    live.iter().find(|(n, _)| n == from).map(|(_, v)| v),
                )
            })
            .collect();
        let Ok((_, entry)) =
            rollout_resources::translate_entry(&input_name, translate, label, &lives)
        else {
            continue;
        };
        // A variant with no key (a matchmaking one) publishes no config entry.
        let Some(Value::String(key)) = entry.pointer(&publishes.key) else {
            continue;
        };
        out.push(Publication {
            label: label.clone(),
            id: entry
                .pointer(&translate.take)
                .map(value_text)
                .unwrap_or_default(),
            key: key.clone(),
            value: entry
                .pointer(&publishes.value)
                .filter(|v| !v.is_null())
                .cloned(),
            publishes: publishes.clone(),
        });
    }
    out
}

/// For each change whose call publishes an entry of another kind (`translate.publishes` of the value it is sent
/// with), say what it publishes. The entry is the variant the project's label names among the lists Roblox's read
/// shows. When the project manages the map the entry goes to ("A call that publishes an entry" in `docs/13`) and its
/// value for the key is not the one published (or it has none), the change is held: the next deploy would put the
/// project's value back. A project that manages no such map, or already holds the value, is told what is published
/// and nothing is held.
fn say_publications(
    definition: &Definition,
    input: &PlanInput<'_>,
    (desired, live): (&Desired, &[(String, Value)]),
    (changes, skipped, notes): (&mut Vec<PropertyChange>, &mut Vec<Skipped>, &mut Vec<Note>),
) {
    let mut held: Vec<(String, String)> = Vec::new();
    for change in changes.iter() {
        for found in publications(definition, (&change.name, &change.to), (desired, live)) {
            let Publication {
                label,
                id,
                key,
                value,
                publishes,
            } = found;
            let said = match &value {
                Some(value) => format!(
                    "{key} = {}",
                    serde_json::to_string(value).unwrap_or_default()
                ),
                None => format!(
                    "{key} (the variant has no value of its own, so it defers to the one published)"
                ),
            };
            let place = format!("{} {}", publishes.kind, publishes.label);
            let head = format!(
                "completing with `{label}` (variant {id}) publishes {said} to {}",
                publishes.label
            );
            // What the project says of the map that holds the entry, when it manages it.
            let section = input
                .definitions
                .iter()
                .find(|d| d.kind == publishes.kind)
                .and_then(|d| d.section.as_deref());
            let managed = section
                .and_then(|section| input.sections.get(section))
                .and_then(|items| items.get(&publishes.label))
                .and_then(|item| item.get(&publishes.property));
            let at = format!(
                "{}.{}.{}",
                section.unwrap_or(&publishes.kind),
                publishes.label,
                publishes.property
            );
            let line = match (managed, &value) {
                (None, _) => format!(
                    "{head}; the project does not manage {place}, so nothing there puts another value back (a write to {place} carries its entries as Roblox has them just before the call, with this winner's value once the completion is seen on Roblox)"
                ),
                (Some(_), None) => format!("{head}; the project's {at} is left as it is"),
                (Some(entries), Some(wanted)) => match entries.get(&key) {
                    Some(have) if rollout_resources::value_eq(have, wanted) => {
                        format!("{head}; the project's {at} already holds it")
                    }
                    other => {
                        let have = other.map_or_else(
                            || "no entry".to_owned(),
                            |v| serde_json::to_string(v).unwrap_or_default(),
                        );
                        held.push((
                            change.name.clone(),
                            format!(
                                "held: {head}, and the project's {at} has {have} for it, so the next deploy puts that back and rolls the winner back for every player: put {} at {at}.{key} in the same change. {}",
                                serde_json::to_string(wanted).unwrap_or_default(),
                                publishes.text
                            ),
                        ));
                        continue;
                    }
                },
            };
            notes.push(Note {
                name: change.name.clone(),
                text: line,
            });
        }
    }
    for (name, reason) in held {
        changes.retain(|change| change.name != name);
        notes.push(Note {
            name: HELD_WRITE_NOTE.to_owned(),
            text: reason.clone(),
        });
        skipped.push(Skipped { name, reason });
    }
}

fn key_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The update targets that write a change, by name: the calls an apply would make for it. A value
/// that is taken away (a null, for a property with `unset`) is the call of its own that the
/// property names, and not the call that sets it.
pub(crate) fn update_targets_for(definition: &Definition, change: &PropertyChange) -> Vec<String> {
    rollout_resources::update_targets(definition, &[(change.name.clone(), change.to.clone())])
        .map(|(targets, _)| targets)
        .unwrap_or_default()
}

fn add_note(change: &mut PropertyChange, reason: &str) {
    append_note(change, &format!("apply will skip this: {reason}"));
}

/// Adds a note to a change that apply still makes, after any note it has.
fn append_note(change: &mut PropertyChange, text: &str) {
    change.note = Some(match change.note.take() {
        Some(existing) => format!("{existing}; {text}"),
        None => text.to_owned(),
    });
}

/// Adds a note to each change that apply would skip because no credential at hand can make the
/// call that writes it. The change stays in the plan: the difference is real.
fn note_missing_credentials<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    changes: &mut [PropertyChange],
    creating: bool,
) {
    let options = CallOptions::default();
    let refusal = |op: &str| match client.check_credential(op, &options) {
        Err(ClientError::NeedsCredential { reason, .. }) => Some(reason),
        _ => None,
    };
    // A creation that cannot be made is skipped whole.
    if creating
        && let Some(create) = &definition.create
        && let Some(reason) = refusal(&create.op)
    {
        for change in changes.iter_mut() {
            add_note(change, &reason);
        }
        return;
    }
    for change in changes.iter_mut() {
        let made_by_create = creating
            && definition.property(&change.name).is_some_and(|p| {
                p.in_create_params || p.write.iter().any(|r| r.target == "create")
            });
        if made_by_create {
            continue;
        }
        for target in update_targets_for(definition, change) {
            let Some((_, def)) = definition.update.iter().find(|(n, _)| *n == target) else {
                continue;
            };
            if let Some(reason) = refusal(&def.op) {
                add_note(change, &reason);
                break;
            }
        }
    }
}

/// Adds a note to each change of a file that apply will send in chunks, through Roblox's multipart upload ("A file sent in
/// chunks" in `docs/13`): the file has more bytes than the `above` of the call that writes it. The upload is EXPERIMENTAL
/// in Roblox's document, and the note says so. A file that cannot be measured is left alone: the plan has read it
/// already, and says what is wrong with it elsewhere.
fn note_chunked(
    definition: &Definition,
    project_dir: &Path,
    changes: &mut [PropertyChange],
    creating: bool,
) {
    for change in changes.iter_mut() {
        let Some(property) = definition.property(&change.name) else {
            continue;
        };
        let Value::String(path) = &change.to else {
            continue;
        };
        if !is_file(property) {
            continue;
        }
        let made_by_create = creating && property.write.iter().any(|r| r.target == "create");
        let chunked = if made_by_create {
            definition.create.as_ref().and_then(|c| c.chunked.as_ref())
        } else {
            update_targets_for(definition, change)
                .into_iter()
                .find_map(|target| {
                    definition
                        .update
                        .iter()
                        .find(|(name, _)| *name == target)
                        .and_then(|(_, def)| def.chunked.as_ref())
                })
        };
        let Some(chunked) = chunked else {
            continue;
        };
        let Ok(size) = std::fs::metadata(project_dir.join(path)).map(|m| m.len()) else {
            continue;
        };
        if size <= chunked.above {
            continue;
        }
        let text = match rollout_resources::chunk_plan(size, chunked.chunk_size) {
            Ok(plan) => format!(
                "sent in {} {} of up to {} bytes (Roblox's multipart upload, EXPERIMENTAL)",
                plan.len(),
                if plan.len() == 1 { "chunk" } else { "chunks" },
                chunked.chunk_size
            ),
            Err(reason) => format!("cannot be sent in chunks: {reason}"),
        };
        // Not a skip: apply sends the file, in chunks (or fails with the reason the plan gives).
        append_note(change, &text);
    }
}

fn parent_id<'a>(definition: &Definition, input: &PlanInput<'a>) -> Option<&'a str> {
    match definition.parent.as_deref() {
        Some("experience") => Some(input.universe),
        _ => None,
    }
}

/// What a create would lack that Roblox requires, as skips ("What Roblox requires" in `docs/13`).
///
/// The call is built as apply will build it, with stand-ins where a value is not known yet: the ID
/// of an item Roblox has not named, and the context values. A body only has a field or lacks it,
/// so a stand-in changes nothing. When the call cannot be built here, nothing is found, and the
/// check before the call is sent decides; but for an item named by the project (`id` is its label)
/// the builder's reason is returned as the error, since nothing about the call is waiting on Roblox.
fn missing_for_create<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    address: &str,
    desired: &Desired,
    input: &PlanInput<'_>,
    id: Option<&str>,
) -> Result<Vec<Skipped>, String> {
    let mut stand_ins: Vec<(String, Result<String, String>)> = definition
        .context
        .iter()
        .map(|(name, _)| (name.clone(), Ok("0".to_owned())))
        .collect();
    // What the create takes from the project's own values, in its parameters and in the pieces of the
    // ID it makes.
    stand_ins.extend(create_property_values(definition, desired));
    let context = ParamContext {
        id: Some(id.unwrap_or("0")),
        experience_id: Some(input.universe),
        parent_id: parent_id(definition, input),
        value: None,
        context: &stand_ins,
        fresh: &[],
    };
    let call = match rollout_resources::plan_create(definition, desired, &context) {
        Ok((call, _)) => call,
        Err(reason) if id.is_some() && definition.id_is_label() => return Err(reason),
        Err(_) => return Ok(Vec::new()),
    };
    // What the project wrote into a json value is checked as the call is sent: an element it left
    // incomplete is not a field it "does not set".
    let whole: Vec<String> = definition
        .properties
        .iter()
        .filter(|(name, property)| {
            matches!(property.kind, PropertyKind::Json) && desired.iter().any(|(n, _)| n == name)
        })
        .flat_map(|(_, property)| property.write.iter())
        .filter(|r| r.target == "create")
        .map(|r| format!("{}/", r.pointer.to_lowercase()))
        .collect();
    Ok(missing_required(&call, client.spec())
        .into_iter()
        .filter(|m| {
            let at = m.pointer.to_lowercase();
            !whole.iter().any(|prefix| at.starts_with(prefix.as_str()))
        })
        .map(|missing| {
            let field = missing.pointer.trim_start_matches('/').to_owned();
            let supplier = definition.properties.iter().find(|(_, property)| {
                property.write.iter().any(|r| {
                    r.target == "create"
                        && r.pointer.to_lowercase() == missing.pointer.to_lowercase()
                })
            });
            match supplier {
                Some((name, _)) => Skipped {
                    name: name.clone(),
                    reason: format!("Roblox requires {field}: set {address}.{name}"),
                },
                None => Skipped {
                    name: "(create)".to_owned(),
                    reason: format!("Roblox requires {field}, which the project does not set"),
                },
            }
        })
        .collect())
}

/// Why rollout cannot create a kind: apply's skip and the plan's carry the same text.
pub(crate) fn cannot_create(definition: &Definition, address: &str) -> String {
    let instead = if definition.list.is_some() {
        "create it on Roblox, then run rollout import".to_owned()
    } else {
        format!("adopt an existing one with rollout state bind {address} <id>")
    };
    format!("rollout cannot create a {}: {instead}", definition.kind)
}

/// A resource that will not be changed, with one skip that says why.
/// For a kind whose create makes the item's ID from the pieces of its identifier (`id: pieces`): why the
/// project names none of them, when it names none. The scope (the table) does not count, since it says where
/// the item is and not which item it is: every other piece is empty or left out. `None` when the project names
/// one, and for a kind whose ID is not made of pieces.
fn names_no_identifier(
    definition: &Definition,
    address: &str,
    desired: &Desired,
) -> Option<String> {
    if !definition.id_is_pieces() {
        return None;
    }
    let create = definition.create.as_ref()?;
    let scope = definition
        .list
        .as_ref()
        .and_then(|list| list.scope.as_ref())
        .map(|scope| scope.property.as_str());
    let identifying: Vec<&String> = create
        .id_from
        .iter()
        .filter(|name| Some(name.as_str()) != scope)
        .collect();
    if identifying.is_empty() {
        return None;
    }
    let names_one = identifying.iter().any(|name| {
        desired
            .iter()
            .any(|(n, value)| n == *name && value.as_str().is_some_and(|text| !text.is_empty()))
    });
    if names_one {
        return None;
    }
    let properties: Vec<String> = identifying
        .iter()
        .map(|name| format!("{address}.{name}"))
        .collect();
    let bare: Vec<&str> = identifying.iter().map(|name| name.as_str()).collect();
    Some(format!(
        "a {} with none of {} set has no identifier, so nothing is created for it: set at least one of {}",
        definition.kind,
        or_list(&bare),
        or_list(&properties)
    ))
}

fn skipped_resource(
    definition: &Definition,
    address: &str,
    id: Option<&str>,
    desired: &Desired,
    skipped: Vec<Skipped>,
) -> ResourcePlan {
    ResourcePlan {
        address: address.to_owned(),
        kind: definition.kind.clone(),
        id: id.map(str::to_owned),
        action: Action::None,
        changes: Vec::new(),
        skipped,
        notes: Vec::new(),
        desired: desired.clone(),
        live: Vec::new(),
        defaulted: Vec::new(),
        sent_with: Vec::new(),
        uploads: Vec::new(),
        unjudged: Vec::new(),
    }
}

/// What the plan says of a label the project names whose bound item Roblox no longer has (the read says 404, or
/// reads as a value `gone-when` names): each value the project sets is skipped with the words for an item that
/// is gone, nothing is sent, and a note says what to do, so that a job that applies unattended stops. The label
/// stays bound until a person unbinds it, after which the next plan makes the item again.
fn gone_resource(
    definition: &Definition,
    address: &str,
    id: &str,
    desired: &Desired,
    why: &str,
) -> ResourcePlan {
    let reason = format!("Roblox no longer has {id} ({why})");
    let skipped = if desired.is_empty() {
        vec![Skipped {
            name: "(gone)".to_owned(),
            reason: reason.clone(),
        }]
    } else {
        desired
            .iter()
            .map(|(name, _)| Skipped {
                name: name.clone(),
                reason: reason.clone(),
            })
            .collect()
    };
    let mut gone = skipped_resource(definition, address, Some(id), desired, skipped);
    gone.notes.push(Note {
        name: HELD_WRITE_NOTE.to_owned(),
        text: format!(
            "{reason}, and the project still names {address}. Nothing is sent for it. If the {kind} is not wanted any more, take {address} out of the project; to have it made again, forget the binding with rollout state unbind {address}, and the next plan creates it from the project's values",
            kind = definition.kind
        ),
    });
    gone
}

/// What a read that answered 404 for an item whose 404 is believed only when a second call agrees (`absent-only-if`) says
/// when that call does not agree: the answer is not believed ("An item that is never gone" in `docs/13`). Each value the
/// project sets is skipped, nothing is offered, and a note says to run again, so that a job that applies unattended stops.
fn absent_doubt_resource(
    definition: &Definition,
    address: &str,
    id: &str,
    desired: &Desired,
    doubt: &AbsenceDoubt,
) -> ResourcePlan {
    let reason = absent_doubt_reason(address, doubt);
    let skipped = if desired.is_empty() {
        vec![Skipped {
            name: "(read)".to_owned(),
            reason: reason.clone(),
        }]
    } else {
        desired
            .iter()
            .map(|(name, _)| Skipped {
                name: name.clone(),
                reason: reason.clone(),
            })
            .collect()
    };
    let mut resource = skipped_resource(definition, address, Some(id), desired, skipped);
    resource.notes.push(Note {
        name: HELD_WRITE_NOTE.to_owned(),
        text: format!(
            "{reason}. Nothing is offered for it: a create would publish the project's values over whatever Roblox has. If this stays so, look at {address} in the Creator Hub"
        ),
    });
    resource
}

/// The sentence an item whose 404 is not believed is held with, in the plan and at apply.
pub(crate) fn absent_doubt_reason(address: &str, doubt: &AbsenceDoubt) -> String {
    match doubt {
        AbsenceDoubt::Shown => format!(
            "Roblox answered 404 for {address}, but its revision list shows a published revision; run again"
        ),
        AbsenceDoubt::Unreadable(why) => format!(
            "Roblox answered 404 for {address}, and its revision list could not be read ({why}), so rollout cannot tell whether {address} exists; run again"
        ),
    }
}

/// Plan the creation of an item. `id` is its ID when that is known before it exists: the label of
/// an item named by the project.
fn plan_create<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    address: &str,
    desired: &Desired,
    input: &PlanInput<'_>,
    id: Option<&str>,
    seals: &Seals<'_>,
) -> Result<ResourcePlan, EngineError> {
    seals.refuse_new_item(address)?;
    // A map with a member that has nothing Roblox needs in it is not sent, nor what goes with it.
    let (kept_desired, hollow_skips) = without_hollow(definition, address, desired);
    let desired = &kept_desired;
    if definition.create.is_none() {
        return Ok(skipped_resource(
            definition,
            address,
            id,
            desired,
            vec![Skipped {
                name: "(create)".to_owned(),
                reason: cannot_create(definition, address),
            }],
        ));
    }
    // What the create names in its parameters (a language, in its path) is the project's to set: a
    // call cannot be made without it.
    let unnamed = unset_create_params(definition, address, desired);
    if !unnamed.is_empty() {
        return Ok(skipped_resource(definition, address, id, desired, unnamed));
    }
    // An item whose ID is its identifier's pieces needs at least one of them: a create that names none would
    // make nothing, and be bound to an ID no item has.
    if let Some(reason) = names_no_identifier(definition, address, desired) {
        return Ok(skipped_resource(
            definition,
            address,
            id,
            desired,
            vec![Skipped {
                name: CREATE_SKIP.to_owned(),
                reason,
            }],
        ));
    }
    // A sealed value is what the create carries that cannot be left out: a secret cannot be made
    // without it, and with no value to seal nothing is sent for the item at all.
    let mut unsendable: Vec<Skipped> = Vec::new();
    for (name, property) in &definition.properties {
        if !is_sealed(property) {
            continue;
        }
        match desired.iter().find(|(n, _)| n == name) {
            None if property.write.iter().any(|r| r.target == "create") => {
                unsendable.push(Skipped {
                    name: name.clone(),
                    reason: format!(
                        "a {} cannot be created without it: set {address}.{name}",
                        definition.kind
                    ),
                });
            }
            None => {}
            Some((_, value)) => {
                if let Some(reason) = seals.missing(value) {
                    unsendable.push(Skipped {
                        name: name.clone(),
                        reason,
                    });
                }
            }
        }
    }
    if !unsendable.is_empty() {
        return Ok(skipped_resource(
            definition, address, id, desired, unsendable,
        ));
    }
    // A create with nothing to carry is not made. With nothing for an update target to write
    // either, there is nothing to do at all.
    let carries_nothing = rollout_resources::create_carries_nothing(definition, desired);
    if carries_nothing
        && rollout_resources::update_targets(definition, desired).is_ok_and(|(t, _)| t.is_empty())
    {
        let names: Vec<&str> = definition
            .properties
            .iter()
            .filter(|(_, p)| {
                !p.write.is_empty() || !p.flag_writes.is_empty() || !p.write_when.is_empty()
            })
            .map(|(name, _)| name.as_str())
            .collect();
        let list = match names.split_last() {
            Some((last, [])) => (*last).to_owned(),
            Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
            None => String::new(),
        };
        return Ok(skipped_resource(
            definition,
            address,
            id,
            desired,
            vec![Skipped {
                name: "(create)".to_owned(),
                reason: format!("nothing to write: set {list}"),
            }],
        ));
    }
    let mut changes = Vec::new();
    let mut uploads = Vec::new();
    for (name, value) in desired {
        let is_file_property = definition.property(name).is_some_and(is_file);
        let note = if is_file_property {
            if let Value::String(path) = value {
                let sha256 = file_sha256(&input.project_dir.join(path)).map_err(|e| match e {
                    EngineError::File { path, message } => EngineError::File {
                        path,
                        message: format!("{address}.{name}: {message}"),
                    },
                    other => other,
                })?;
                // A new item has no file of its own yet.
                uploads.push(PlannedUpload {
                    property: name.clone(),
                    sha256,
                    live: LiveFile::Absent,
                });
            }
            Some("not uploaded by rollout yet".to_owned())
        } else {
            None
        };
        changes.push(PropertyChange {
            name: name.clone(),
            from: None,
            to: value.clone(),
            note,
        });
    }
    // A create that would lack a field Roblox requires is not planned: it would be refused.
    // A call that cannot be built for an item whose ID is already known is refused here.
    let missing = if carries_nothing {
        Ok(Vec::new())
    } else {
        missing_for_create(client, definition, address, desired, input, id)
    };
    let missing = match missing {
        Ok(missing) => missing,
        Err(reason) => {
            let skip = Skipped {
                name: "(create)".to_owned(),
                reason,
            };
            return Ok(skipped_resource(
                definition,
                address,
                id,
                desired,
                vec![skip],
            ));
        }
    };
    if !missing.is_empty() {
        return Ok(skipped_resource(definition, address, id, desired, missing));
    }
    // A value for a call is never written by itself: the create carries what it carries, and the calls after it go
    // only for the values that choose them ("What a new item reads as" in `docs/13`).
    let after = judge_after_create(definition, address, desired);
    changes.retain(|change| !after.leave_out.contains(&change.name));
    note_missing_credentials(client, definition, &mut changes, !carries_nothing);
    note_chunked(definition, input.project_dir, &mut changes, true);
    Ok(ResourcePlan {
        address: address.to_owned(),
        kind: definition.kind.clone(),
        id: id.map(str::to_owned),
        action: Action::Create,
        changes,
        skipped: hollow_skips.into_iter().chain(after.skipped).collect(),
        notes: after.notes,
        desired: desired.clone(),
        live: Vec::new(),
        defaulted: Vec::new(),
        sent_with: Vec::new(),
        uploads,
        unjudged: Vec::new(),
    })
}

/// What the plan makes of the values of a create that are for the calls after it ("What a new item reads as" in
/// `docs/13`): the project's values for a property that a call chooses (`write-when`), and the values for those calls
/// (`input-for`).
#[derive(Debug, Default)]
struct AfterCreate {
    /// The properties that are no change of the create: a value for a call (carried only by the call its owner's value
    /// chooses), a value the new item already has, and a value that is held.
    leave_out: Vec<String>,
    skipped: Vec<Skipped>,
    notes: Vec<Note>,
}

/// What the guard says of an item that the project no longer names: as [`judge_guard`], and an item that
/// `forget-when` says is finished is one whose removal only forgets it, whatever `only-when` says of it.
pub(crate) fn judge_removal(
    definition: &Definition,
    sources: &Sources,
    statuses: &[(String, u16)],
    place: &str,
    warnings: &mut Warnings,
) -> Verdict {
    let verdict = judge_guard(definition, sources, statuses, place, warnings);
    if matches!(verdict, Verdict::Gone(_)) {
        return verdict;
    }
    let Some(forget) = &definition.forget_when else {
        return verdict;
    };
    let Some(property) = definition.property(&forget.property) else {
        return verdict;
    };
    match observe_property(&forget.property, property, sources, place, warnings) {
        Observed::Known(value)
            if forget
                .is
                .iter()
                .any(|finished| rollout_resources::value_eq(&value, finished)) =>
        {
            let found = match &value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            Verdict::Forget(format!("{} is {found}", forget.property))
        }
        _ => verdict,
    }
}

/// The reason each update target that has a guard of its own holds its call for an item that reads as the kind's
/// `create.starts-as` says: a property not listed there reads as not set.
fn holds_for_a_new_item(definition: &Definition) -> Vec<(String, String)> {
    let Some(create) = &definition.create else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (name, call) in &definition.update {
        for guard in &call.only_when {
            let observed = create
                .starts_as
                .iter()
                .find(|(n, _)| *n == guard.property)
                .map_or(Observed::Absent, |(_, value)| {
                    Observed::Known(value.clone())
                });
            if let Some(reason) = guard.hold_reason(&observed) {
                out.push((name.clone(), reason));
                break;
            }
        }
    }
    out
}

/// Judge the values of a create that choose a call, or are values for one, as the plan of an update judges them of an
/// item that reads as the create's `starts-as`: a value the new item already has is no change (`state: draft`), a value
/// that no call writes is held with its sentence, a call whose guard the new item does not meet is held with the guard's
/// reason, a call that lacks a value the project leaves out is held, and a value for a call goes only with the call its
/// owner's value chooses. Each hold is a skip and a `(held write)` note, and the create still goes.
fn judge_after_create(definition: &Definition, address: &str, desired: &Desired) -> AfterCreate {
    let mut judged = AfterCreate::default();
    let Some(create) = &definition.create else {
        return judged;
    };
    let live: Vec<(String, Value)> = create.starts_as.clone();
    let known = crate::companions::Known {
        desired,
        live: &live,
        unread: &[],
        address,
        held: &[],
        safe: &[],
    };
    let by_target = holds_for_a_new_item(definition);
    for (name, value) in desired {
        let Some(property) = definition.property(name) else {
            continue;
        };
        // A value for a call is carried by the call, when its owner's value chooses one, and is no change of its own.
        if property.input_for.is_some() {
            judged.leave_out.push(name.clone());
            continue;
        }
        if property.written_to_create()
            || (property.write_when.is_empty() && property.write_hold.is_empty())
        {
            continue;
        }
        // A hold is a skip, and a note when the text of the note is given.
        let hold = |judged: &mut AfterCreate, reason: String, note: Option<String>| {
            if let Some(text) = note
                && !judged
                    .notes
                    .iter()
                    .any(|n| n.name == HELD_WRITE_NOTE && n.text == text)
            {
                judged.notes.push(Note {
                    name: HELD_WRITE_NOTE.to_owned(),
                    text,
                });
            }
            judged.skipped.push(Skipped {
                name: name.clone(),
                reason,
            });
        };
        judged.leave_out.push(name.clone());
        let change = PropertyChange {
            name: name.clone(),
            from: None,
            to: value.clone(),
            note: None,
        };
        // What a new item already is asks for nothing.
        let same = create
            .starts_as
            .iter()
            .find(|(n, _)| n == name)
            .is_some_and(|(_, start)| {
                matches!(
                    compare(property, value, &Observed::Known(start.clone())),
                    Difference::Same
                )
            });
        if same {
            continue;
        }
        // A value that no call writes.
        if let Some(text) = rollout_resources::held_value(property, value) {
            let reason = format!(
                "held: {name} cannot be set to {}: {text}",
                crate::apply::show_value(value, false)
            );
            hold(&mut judged, reason.clone(), Some(reason));
            continue;
        }
        let targets = update_targets_for(definition, &change);
        if targets.is_empty() {
            judged.skipped.push(Skipped {
                name: name.clone(),
                reason: format!("rollout cannot write {name}"),
            });
            continue;
        }
        // A call whose guard the new item does not meet.
        if let Some(reason) = hold_of_change(definition, &targets, None, &by_target) {
            hold(&mut judged, reason.clone(), Some(reason));
            continue;
        }
        // A call that lacks a value the project leaves out, or that cannot be translated.
        if let Err(refused) = crate::companions::together(definition, name, value, known) {
            let note = (!rollout_resources::call_inputs(definition, name, value).is_empty())
                .then(|| format!("held: {}", refused.reason));
            hold(&mut judged, refused.reason, note);
            continue;
        }
        // The call goes: the value stays a change of the create's plan.
        judged.leave_out.retain(|n| n != name);
    }
    judged
}

/// The `name` of the skip that concerns the creation of a whole resource, not one property.
const CREATE_SKIP: &str = "(create)";

/// How the reason begins that a plan gives for holding back a create whose address is pending: a
/// previous run started it and never recorded the outcome. One text, made in
/// [`hold_for_pending`] and found again by [`ResourcePlan::is_held_for_pending_create`].
const PENDING_HOLD: &str = "a previous run started creating ";

impl ResourcePlan {
    /// Whether the plan holds this resource back because a previous run started creating it and
    /// never recorded the outcome: it may exist on Roblox, and a person must settle it
    /// (`rollout state bind` or `unbind`) before anything is created for the address. Such a
    /// resource has no change, and it is not settled either.
    pub fn is_held_for_pending_create(&self) -> bool {
        self.action == Action::None
            && self
                .skipped
                .iter()
                .any(|skip| skip.name == CREATE_SKIP && skip.reason.starts_with(PENDING_HOLD))
    }
}

impl Plan {
    /// The addresses of every create an earlier run started and never recorded, whatever the
    /// project now says of the address, held ones first, in plan order (see
    /// [`ResourcePlan::is_held_for_pending_create`]), then [`Plan::unsettled`]. A plan with any has
    /// no change to carry out for them, but a person has something to settle, so `rollout apply`
    /// ends in failure and `rollout plan --detailed-exitcode` says the plan has changes.
    pub fn pending_creates(&self) -> Vec<&str> {
        self.resources
            .iter()
            .filter(|resource| resource.is_held_for_pending_create())
            .map(|resource| resource.address.as_str())
            .chain(self.unsettled.iter().map(|entry| entry.address.as_str()))
            .collect()
    }
}

/// The properties the create names in its parameters that the project does not set, each as a skip
/// that says what to set ("A property's value in a parameter" in `docs/13`): the call cannot be
/// made without them.
fn unset_create_params(definition: &Definition, address: &str, desired: &Desired) -> Vec<Skipped> {
    create_params_unset(definition, desired)
        .into_iter()
        .map(|name| Skipped {
            reason: missing_for_create_reason(definition, address, &name),
            name,
        })
        .collect()
}

/// Why a create cannot be made without a property the project does not set: Roblox's call takes it in
/// a parameter, or the new item's ID is made of it ("A property's value in a parameter" and "A create
/// the list shows under another ID" in `docs/13`).
pub(crate) fn missing_for_create_reason(
    definition: &Definition,
    address: &str,
    name: &str,
) -> String {
    if rollout_resources::create_names_in_params(definition, name) {
        format!(
            "a {} cannot be created without it: Roblox's call takes it in a parameter; set {address}.{name}",
            definition.kind
        )
    } else {
        format!(
            "a {} cannot be created without it: the new item's ID is made of it; set {address}.{name}",
            definition.kind
        )
    }
}

/// What a plan says of a create, or a replacement, of an item the kind's list would not show ("A
/// create the list would not show" in `docs/13`): it is not made, and the skip says which value and
/// which filter. A replacement keeps its old item. The context a filter needs is read only when the
/// project sets a property that reads a field the list's `where` or `except` tests; one that cannot
/// be read holds the create, with the reason, and nothing is guessed.
async fn refuse_unlisted<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    mut plan: ResourcePlan,
    (cache, input): (&mut ContextCache, &PlanInput<'_>),
    warnings: &mut Warnings,
) -> ResourcePlan {
    // A replacement makes a new item from the project's values, so it needs what a create needs.
    if plan.action == Action::Replace {
        let unnamed = unset_create_params(definition, &plan.address, &plan.desired);
        if !unnamed.is_empty() {
            plan.action = Action::None;
            plan.changes.clear();
            plan.skipped.extend(unnamed);
            return plan;
        }
    }
    if !matches!(plan.action, Action::Create | Action::Replace)
        || !filters_the_project_sets(definition, &plan.desired)
    {
        return plan;
    }
    let values = if listing_uses_context(definition) {
        let context = ReadContext {
            experience_id: input.universe,
            parent_id: parent_id(definition, input),
        };
        cache
            .get(client, definition, None, &context, warnings)
            .await
            .values
            .clone()
    } else {
        Vec::new()
    };
    let skips: Vec<Skipped> = match unlisted_values(definition, &plan.desired, &values) {
        Ok(found) => found
            .iter()
            .map(|unlisted| Skipped {
                name: unlisted.property.clone(),
                reason: unlisted.reason(&definition.kind, &plan.address),
            })
            .collect(),
        Err(reason) => vec![Skipped {
            name: CREATE_SKIP.to_owned(),
            reason: format!("could not tell whether the list would show it: {reason}"),
        }],
    };
    if skips.is_empty() {
        return plan;
    }
    plan.action = Action::None;
    plan.changes.clear();
    plan.skipped.extend(skips);
    plan
}

/// The reason a skip gives when nothing says whether an item exists: `what` is the item (an address, or
/// the kind and the ID) and `reason` why not, the list that failed or the gap in the one that was read.
fn could_not_tell(what: &str, reason: &str) -> String {
    format!("could not tell whether {what} exists: {reason}")
}

/// Says once for the kind, in a warning, that its list is not whole: its response lacked a list of items there, or
/// the read stopped short (a full page, an offset not proven against its total).
fn warn_of_doubt_once(
    warning: rbx_web::lenient::Warning,
    listed: &mut Option<Listed>,
    warnings: &mut Warnings,
) {
    if let Some(listed) = listed.as_mut()
        && !listed.warned
    {
        listed.warned = true;
        warnings.push(warning);
    }
}

/// What a plan warns when a list was read in part and not whole: the kind and why.
fn partial_warning(definition: &Definition, why: &str) -> rbx_web::lenient::Warning {
    rbx_web::lenient::Warning {
        context: format!("list {}", definition.kind),
        pointer: String::new(),
        expected: "the whole list".to_owned(),
        found: format!("{why}; the list is not complete"),
    }
}

/// Why a read that stopped short leaves an item's existence open.
fn partial_reason(why: &str) -> String {
    format!("{why}, so a list read in part proves nothing of an item it does not show")
}

/// The warning and the reason when the kind's list is not whole (a gap, or a read that stopped short), for an item
/// it does not show: nothing says the item is gone. `None` when the list is whole, or was not read.
fn doubt_of_list(
    definition: &Definition,
    listed: &Option<Listed>,
) -> Option<(rbx_web::lenient::Warning, String)> {
    let listed = listed.as_ref()?;
    if let Some(gap) = &listed.gap {
        return Some((gap_warning(definition, gap), gap_reason(gap)));
    }
    let why = listed.partial.as_ref()?;
    Some((partial_warning(definition, why), partial_reason(why)))
}

/// What a plan says of an item that the kind's list does not show when the list is not whole: the response of the
/// list lacked its list of items ("A list in groups" in `docs/13`), or the read stopped short of the rows Roblox
/// lists (a full page of the one-page form, an offset not proven against its total). The item may be in the part
/// that was not read, so nothing says it does not exist, and the plan says it could not tell, with the doubt named
/// once for the kind. A kind named by the project, and a bound item, are told the same way. `None` when the list is
/// whole: the caller then knows what it knew. It is for an item the list was read for and does not show.
fn unknown_for_a_gap(
    definition: &Definition,
    address: &str,
    (listed, warnings): (&mut Option<Listed>, &mut Warnings),
) -> Option<String> {
    let (warning, reason) = doubt_of_list(definition, listed)?;
    warn_of_doubt_once(warning, listed, warnings);
    Some(could_not_tell(address, &reason))
}

/// The names as a list that ends in "or": `a`, `a or b`, `a, b or c`.
fn or_list<S: AsRef<str>>(names: &[S]) -> String {
    match names.split_last() {
        Some((last, [])) => last.as_ref().to_owned(),
        Some((last, rest)) => format!(
            "{} or {}",
            rest.iter()
                .map(AsRef::as_ref)
                .collect::<Vec<_>>()
                .join(", "),
            last.as_ref()
        ),
        None => String::new(),
    }
}

/// What the labels of one section make of the ID of the item a create gives from the project's values:
/// each label's address and that ID ([`new_item_id`]). Empty for a kind whose create does not say its ID so,
/// and a label that sets no value for a piece makes none.
type MadeIds = Vec<(String, String)>;

fn made_ids(definition: &Definition, parsed: &[(String, String, Desired)]) -> MadeIds {
    parsed
        .iter()
        .filter_map(
            |(_, address, desired)| match new_item_id(definition, desired) {
                Some(Ok(id)) => Some((address.clone(), id)),
                _ => None,
            },
        )
        .collect()
}

/// The label of a section that holds `id` in state, other than `address`: the item the label stands for is
/// that item.
fn holder_of<'s>(state: &'s State, section_key: &str, id: &str, address: &str) -> Option<&'s str> {
    let prefix = format!("{section_key}.");
    state
        .resources
        .iter()
        .find(|(held, bound)| {
            held.starts_with(&prefix) && held.as_str() != address && bound.id == id
        })
        .map(|(held, _)| held.as_str())
}

/// The section a create's new ID is looked up in: its key, what each of its labels would make of the ID,
/// and the labels the project has.
struct Section<'s> {
    key: &'s str,
    made: &'s [(String, String)],
    labels: &'s [(String, String, Desired)],
}

/// What a plan says of a create, or a replacement, whose new item's ID is made of the project's values
/// ("A create whose ID the plan looks up" in `docs/13`): the ID is known before anything is sent, so the plan
/// looks it up, and makes no create for an ID that is not free. It is not free when another label of the
/// section holds it in state (a label this plan removes or replaces included), when two labels of the
/// project make it, or when the kind's list shows it and no label holds it. A list that cannot tell (it
/// failed, or its response lacked its list of items) holds the create as well: nothing says the item is not
/// there. A replacement is skipped whole, and its old item stays. The skip says what to do, and nothing is
/// adopted on its own: a label is bound by import or by `rollout state bind`. The check at apply, a create
/// answered with an ID another label holds, stays as the backstop.
async fn refuse_known_id<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    plan: ResourcePlan,
    section: &Section<'_>,
    (cache, listed, warnings): (&mut ContextCache, &mut Option<Listed>, &mut Warnings),
    input: &PlanInput<'_>,
) -> ResourcePlan {
    if !matches!(plan.action, Action::Create | Action::Replace) {
        return plan;
    }
    // A piece the project does not set is a skip already.
    let Some(Ok(id)) = new_item_id(definition, &plan.desired) else {
        return plan;
    };
    let pieces: &[String] = definition
        .create
        .as_ref()
        .map_or(&[], |create| create.id_from.as_slice());
    let replacing = plan.action == Action::Replace;
    let address = plan.address.clone();
    let kind = definition.kind.as_str();
    let skip = |mut plan: ResourcePlan, name: &str, reason: String| {
        plan.action = Action::None;
        plan.changes.clear();
        plan.skipped.push(Skipped {
            name: name.to_owned(),
            reason,
        });
        plan
    };
    let ids = IdPieces::of(pieces);
    if let Some(reason) = names_no_identifier(definition, &address, &plan.desired) {
        return skip(plan, CREATE_SKIP, reason);
    }
    // A replacement whose new values give the ID its own label is bound to would make a second item
    // under one ID, which Roblox refuses: nothing says it is an item no label stands for.
    if replacing && plan.id.as_deref() == Some(id.as_str()) {
        let reason = format!(
            "{address} is bound to the {kind} {id} already, which is the ID its new values would give: a replacement makes a new item, and Roblox refuses a second one under one ID, so nothing is replaced."
        );
        return skip(plan, CREATE_SKIP, reason);
    }
    // Another label holds the ID: the item is managed under it, and two labels cannot stand for one.
    if let Some(holder) = holder_of(input.state, section.key, &id, &address) {
        // The old entry of a replacement kept because a failure was listed: the record holds the ID until it is
        // settled, and its own hold says how, so this label does not promise that the plan removes it.
        if crate::leftover::leftover_of(holder).is_some_and(|record| record.refused) {
            let reason = format!(
                "{address} would make the ID {id}, which {holder} records as the old entry of a replacement kept because the answer to its create listed a failure, so nothing is created or replaced for this label. The record is held until the entry this label is bound to holds what the project sets, and its own hold says what to do (if the project means the old entry again, bind {address} to it and forget the record)."
            );
            return skip(plan, CREATE_SKIP, reason);
        }
        let in_project = section.labels.iter().any(|(_, label, _)| label == holder);
        let reason =
            held_by_another_label((kind, &id), (&address, holder, in_project), replacing, &ids);
        return skip(plan, CREATE_SKIP, reason);
    }
    // Two labels of the project make the ID, and neither holds it: neither is made.
    let makers: Vec<&str> = section
        .made
        .iter()
        .filter(|(_, made)| *made == id)
        .map(|(label, _)| label.as_str())
        .collect();
    if makers.len() > 1 && makers.contains(&address.as_str()) {
        let (neither, take_out, change) = if makers.len() == 2 {
            ("either", "Take one of the two labels", "one of them")
        } else {
            ("any of them", "Take all but one of them", "the others")
        };
        let reason = format!(
            "{} make the same ID, {id}, from their {}, and two labels cannot stand for one {kind}, so nothing is created or replaced for {neither}. {take_out} out of rollout.yml, or change {} of {change}.",
            name_list(&makers),
            ids.and,
            ids.or,
        );
        return skip(plan, CREATE_SKIP, reason);
    }
    // The list shows the ID, or cannot say whether it does.
    if definition.list.is_none() {
        return plan;
    }
    let listing = list_once(client, definition, input, cache, warnings, listed).await;
    let shown = matches!(listing, Ok(items) if items.iter().any(|item| item.id == id));
    let failure = listing.as_ref().err().cloned();
    // An entry the list shows whose ID differs from the new one only in case: whether Roblox compares keys without
    // case is not known, and if it does, the create is written into that entry.
    let twin = if definition.id_is_pieces() {
        listing.as_ref().ok().and_then(|items| {
            let lower = id.to_lowercase();
            items
                .iter()
                .find(|item| item.id != id && item.id.to_lowercase() == lower)
                .map(|item| item.id.clone())
        })
    } else {
        None
    };
    if shown {
        let reason = if replacing {
            let old = plan.id.clone().unwrap_or_default();
            let leftover = crate::leftover::leftover_address(input.state, &address, &id, false);
            format!(
                "Roblox has the {kind} {id} already and no label stands for it, so {address} is not replaced and the {kind} it is bound to stays. To finish the replacement with it, run rollout state bind {address} {id} --force, which makes the label stand for it, and then rollout state bind {leftover} {old}, which records {old}, the {kind} the label is bound to now, as one no label stands for: the next apply removes it, once the list shows {id} (to keep {old} on Roblox unmanaged, leave the second command out). Or change what makes the ID ({}) to make another one.",
                ids.the_and
            )
        } else {
            format!(
                "Roblox has the {kind} {id} already and no label stands for it, so nothing is created: adopt it with rollout state bind {address} {id}, or change what makes the ID ({}) to make another one.",
                ids.the_and
            )
        };
        return skip(plan, CREATE_SKIP, reason);
    }
    if let Some(twin) = twin {
        let (this, stays) = if replacing {
            (
                format!("{address} is not replaced"),
                format!(" and the {kind} it is bound to stays"),
            )
        } else {
            (format!("nothing is created for {address}"), String::new())
        };
        let reason = format!(
            "Roblox lists the {kind} {twin}, which differs from {id} only in case. It is not known whether Roblox compares the parts of an identifier without case, and if it does the create would be written into {twin}, which nobody asked to change: {this}{stays}. It is held until it is known how Roblox compares keys. Change what makes the ID ({}) so that it differs by more than case.",
            ids.the_and
        );
        return skip(plan, CREATE_SKIP, reason);
    }
    // Another label of the section makes an ID that differs from this one only in case: the same doubt, and the
    // second create would be written into the entry the first made. Both are held, each naming the other.
    if definition.id_is_pieces()
        && let Some((other, other_id)) = section.made.iter().find(|(label, made)| {
            *label != address && **made != id && made.to_lowercase() == id.to_lowercase()
        })
    {
        let (this, stays) = if replacing {
            (
                format!("{address} is not replaced"),
                format!(" and the {kind} it is bound to stays"),
            )
        } else {
            (format!("nothing is created for {address}"), String::new())
        };
        let reason = format!(
            "{other} would make the {kind} {other_id}, which differs from {id} only in case. It is not known whether Roblox compares the parts of an identifier without case, and if it does the second create would be written into the entry the first made, which nobody asked to change: {this}{stays}, and {other} is held for the same reason. They are held until it is known how Roblox compares keys. Change what makes the ID ({}) of one of them so that it differs by more than case.",
            ids.the_and
        );
        return skip(plan, CREATE_SKIP, reason);
    }
    let what = format!("the {kind} {id}");
    if let Some(why) = unlisted_reason(definition, listed, &id) {
        return skip(plan, "(list)", could_not_tell(&what, &why));
    }
    if let Some(reason) = failure {
        return skip(plan, "(list)", could_not_tell(&what, &reason));
    }
    if let Some((warning, reason)) = doubt_of_list(definition, listed) {
        warn_of_doubt_once(warning, listed, warnings);
        return skip(plan, "(list)", could_not_tell(&what, &reason));
    }
    plan
}

/// What the pieces of a create's ID are called in a sentence: the properties, as a plain list, as a list of
/// "the" and the property joined by "and", and joined by "or".
struct IdPieces {
    and: String,
    the_and: String,
    or: String,
}

impl IdPieces {
    fn of(pieces: &[String]) -> Self {
        let the: Vec<String> = pieces.iter().map(|piece| format!("the {piece}")).collect();
        Self {
            and: name_list(pieces),
            the_and: name_list(&the),
            or: or_list(&the),
        }
    }
}

/// What a plan says of a create, or a replacement, whose ID another label holds in state: `(kind, id)` is
/// the item, `(address, holder, in_project)` the label that would make it, the label that holds it, and
/// whether the project still has that one.
fn held_by_another_label(
    (kind, id): (&str, &str),
    (address, holder, in_project): (&str, &str, bool),
    replacing: bool,
    ids: &IdPieces,
) -> String {
    let because = format!(
        "{holder} holds the ID {id}, which this label would make from its {}",
        ids.and
    );
    match (replacing, in_project) {
        (false, true) => format!(
            "{because}, and two labels cannot stand for one {kind}, so nothing is created. If this label is {holder} under a new name, move the binding with rollout state mv {holder} {address} and take {holder} out of rollout.yml; otherwise take one of the two labels out of rollout.yml, or change {} of one of them.",
            ids.or
        ),
        (false, false) => format!(
            "{because}, and {holder} is no longer in rollout.yml, so this plan removes it. Nothing is created for this label yet: if it is {holder} under a new name, move the binding first with rollout state mv {holder} {address}; otherwise apply this plan, which removes {holder}, and the next plan makes it."
        ),
        (true, true) => format!(
            "{because}, and two labels cannot stand for one {kind}, so this label is not replaced and the {kind} it is bound to stays. Take one of the two labels out of rollout.yml, or change {} of one of them.",
            ids.or
        ),
        (true, false) => format!(
            "{because}, and {holder} is no longer in rollout.yml, so this plan removes it. This label is not replaced yet, and the {kind} it is bound to stays: apply this plan, which removes {holder}, and the next plan replaces it."
        ),
    }
}

/// The name of the note under a replacement that says what removing its old item does
/// ([`removal_warning`]); an apply says it again.
pub(crate) const REPLACE_NOTE: &str = "(replace)";

/// The name of the note a plan has under a resource with a file record whose identity was not read.
pub const UNREAD_FILE_NOTE: &str = "(file identity)";

/// The name of the note a plan has under a record that is held and needs a person to settle it.
pub const HELD_RECORD_NOTE: &str = "(held record)";

/// The name of the note a plan has under an update or a removal that the kind's `only-when` holds: the
/// project asks for a write and rollout does not send it, so a person has to look ("A write that waits for
/// the item's state" in `docs/13`).
pub const HELD_WRITE_NOTE: &str = "(held write)";

/// The name of the note a plan has under the removal of a finished item that `forget-when` names: nothing is
/// sent and nothing is discarded, the label is only forgotten ("An item that is finished" in `docs/13`).
pub const FORGET_NOTE: &str = "(forget)";

/// What a kind's guard says of an item, from one read of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// The item meets every condition of `only-when` (or the kind has no guard): a call may be made.
    Go,
    /// The first condition the item does not meet, or cannot be judged by, and the reason.
    Hold { property: String, reason: String },
    /// The item is not on Roblox: the read answered 404, or `gone-when` names the value it read.
    Gone(String),
    /// The item is on Roblox and finished, and a removal of it only forgets it: `forget-when` names the value it
    /// read ("An item that is finished" in `docs/13`). Only a removal is told so.
    Forget(String),
}

/// The names of the properties a kind's guard reads: those of every condition of `only-when`, and the one
/// `gone-when` names.
pub(crate) fn guarded_properties(definition: &Definition) -> Vec<&str> {
    let mut names: Vec<&str> = Vec::new();
    for name in definition
        .only_when
        .iter()
        .chain(
            definition
                .update
                .iter()
                .flat_map(|(_, call)| &call.only_when),
        )
        .map(|guard| guard.property.as_str())
        .chain(
            definition
                .gone_when
                .iter()
                .map(|gone| gone.property.as_str()),
        )
        .chain(
            definition
                .forget_when
                .iter()
                .map(|forget| forget.property.as_str()),
        )
    {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// What the kind's guard says of an item whose guarded properties were read into `sources`, with the
/// HTTP status of every source whose call failed. A read of a guarded property that answered 404, and a
/// value `gone-when` names, say the item is gone ("An item that is gone" in `docs/13`); otherwise the
/// first condition of `only-when` that the item does not meet, or that cannot be judged, holds it.
pub(crate) fn judge_guard(
    definition: &Definition,
    sources: &Sources,
    statuses: &[(String, u16)],
    place: &str,
    warnings: &mut Warnings,
) -> Verdict {
    let names = guarded_properties(definition);
    if names.is_empty() {
        return Verdict::Go;
    }
    let answered_404 = names.iter().any(|name| {
        definition.property(name).is_some_and(|property| {
            property.read.iter().any(|read| {
                statuses
                    .iter()
                    .any(|(source, status)| *source == read.source && *status == 404)
            })
        })
    });
    if answered_404 {
        // A kind whose removal says a 404 does not mean the item is gone (`not-found-is-not-gone`, "Remove" in
        // `docs/13`) is not told so by a read: the guard cannot judge an item it cannot read, and the call that
        // is made says what its own answer means.
        if matches!(
            &definition.remove,
            rollout_resources::RemoveDef::Call(target) if target.not_found_is_not_gone.is_some()
        ) {
            return Verdict::Go;
        }
        return Verdict::Gone("Roblox's read of it answered 404".to_owned());
    }
    if let Some(gone) = &definition.gone_when
        && let Some(property) = definition.property(&gone.property)
    {
        let observed = observe_property(&gone.property, property, sources, place, warnings);
        if gone.says_gone(&observed) {
            return Verdict::Gone(format!("Roblox's read of it says {}", gone.reason()));
        }
    }
    for guard in &definition.only_when {
        let observed = match definition.property(&guard.property) {
            Some(property) => observe_property(&guard.property, property, sources, place, warnings),
            None => Observed::Unknown,
        };
        if let Some(reason) = guard.hold_reason(&observed) {
            return Verdict::Hold {
                property: guard.property.clone(),
                reason,
            };
        }
    }
    Verdict::Go
}

/// The reason each update target that has a guard of its own holds its call for an item whose guarded properties
/// were read into `sources`: the first condition the item does not meet, or cannot be judged by. A target the item
/// meets is not listed ("A guard of one call" in `docs/13`).
pub(crate) fn target_holds(
    definition: &Definition,
    sources: &Sources,
    place: &str,
    warnings: &mut Warnings,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (name, call) in &definition.update {
        for guard in &call.only_when {
            let observed = match definition.property(&guard.property) {
                Some(property) => {
                    observe_property(&guard.property, property, sources, place, warnings)
                }
                None => Observed::Unknown,
            };
            if let Some(reason) = guard.hold_reason(&observed) {
                out.push((name.clone(), reason));
                break;
            }
        }
    }
    out
}

/// Why a change is held, when it is: the first of the calls that write it whose guard the item does not meet. A
/// call with a guard of its own is judged by it (`by_target`), every other call by the kind's (`kind`).
pub(crate) fn hold_of_change(
    definition: &Definition,
    targets: &[String],
    kind: Option<&str>,
    by_target: &[(String, String)],
) -> Option<String> {
    if targets.is_empty() {
        return kind.map(str::to_owned);
    }
    targets.iter().find_map(|target| {
        let own = definition
            .update
            .iter()
            .any(|(name, call)| name == target && !call.only_when.is_empty());
        if own {
            by_target
                .iter()
                .find(|(name, _)| name == target)
                .map(|(_, reason)| reason.clone())
        } else {
            kind.map(str::to_owned)
        }
    })
}

/// What the kind's guard says of the item `id` before it is removed, read afresh. `Go` when the kind has no
/// guard (or no removal) and when the item may be removed; `Gone` when the read says the item is not there
/// (404, or a value `gone-when` names): the removal then only forgets the label, as it does for an item
/// Roblox no longer has, for any kind.
async fn removal_verdict<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    input: &PlanInput<'_>,
    (cache, warnings): (&mut ContextCache, &mut Warnings),
    id: &str,
) -> Verdict {
    let needed = guarded_properties(definition);
    if needed.is_empty() || matches!(definition.remove, rollout_resources::RemoveDef::None) {
        return Verdict::Go;
    }
    let names = sources_needed(definition, Some(&needed));
    let context = ReadContext {
        experience_id: input.universe,
        parent_id: parent_id(definition, input),
    };
    let context_id = definition.singleton.then_some(id);
    let ctx = if reading_uses_context(definition, Some(&needed)) {
        cache
            .get(client, definition, context_id, &context, warnings)
            .await
            .clone()
    } else {
        cache.without_context()
    };
    let (sources, statuses) = read_sources_status(
        client, definition, id, &context, &ctx, None, &names, warnings,
    )
    .await;
    judge_removal(definition, &sources, &statuses, id, warnings)
}

/// What the kind's `warn-when` says of the item `id`, when the list shows it as the rule names: a
/// thumbnail the active configuration shows is said so wherever it is removed, under a removal and
/// under the replacement that removes it.
async fn removal_warning<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    input: &PlanInput<'_>,
    (cache, warnings, listed): (&mut ContextCache, &mut Warnings, &mut Option<Listed>),
    id: &str,
) -> Option<String> {
    let rollout_resources::RemoveDef::Call(target) = &definition.remove else {
        return None;
    };
    let warning = target.warn_when.as_ref()?;
    definition.list.as_ref()?;
    let Ok(items) = list_once(client, definition, input, cache, warnings, listed).await else {
        return None;
    };
    items
        .iter()
        .any(|item| {
            item.id == id
                && item.item.pointer(&warning.at).and_then(Value::as_str)
                    == Some(warning.is.as_str())
        })
        .then(|| warning.text.clone())
}

/// What a plan says of a create or a replacement whose address has a pending create: a previous
/// run started it and never recorded the outcome, so the item may exist. Not a change.
fn hold_for_pending(state: &State, mut plan: ResourcePlan) -> ResourcePlan {
    if !matches!(plan.action, Action::Create | Action::Replace) || !state.is_pending(&plan.address)
    {
        return plan;
    }
    plan.action = Action::None;
    plan.changes.clear();
    let address = &plan.address;
    // A bound address with a pending create is a replacement that was started: the old item is
    // bound, and the new one may exist. Adopting the new item replaces the binding, which `bind`
    // refuses without `--force`; binding the old item again keeps it and clears the entry.
    // What binding the new item carries over: the file the create sent, as the new item's file, so that
    // the next plan does not upload it again, and, for a replacement of a kind that keeps the old item
    // until the new one is approved, the old item as a record that the next plan removes.
    let entry = state.pending.get(address);
    let carried = if entry.is_some_and(|entry| !entry.files.is_empty()) {
        " The file the create sent is recorded as the new item's, so the next plan does not upload it again (--file-is-current records the file the project names now instead)."
    } else {
        ""
    };
    let reason = match state.resource(address) {
        None => format!(
            "{PENDING_HOLD}{address} and did not record the outcome. If it exists on Roblox, adopt it with rollout state bind {address} <id>; if it does not, clear this with rollout state unbind {address}.{carried} An entry brought back by rollout state rollback may be old: rollout state show lists them."
        ),
        Some(old) => {
            let keeps = entry.and_then(|entry| entry.replaces.as_deref()) == Some(old.id.as_str());
            let then = if keeps {
                format!(
                    "that replaces the binding and records {old} as {address}~old=<id>, which the next plan removes once the new item is approved",
                    old = old.id
                )
            } else {
                format!(
                    "that replaces the binding, and {old} stays on Roblox, unmanaged",
                    old = old.id
                )
            };
            format!(
                "{PENDING_HOLD}{address} and did not record the outcome. {address} is bound to {old}, the item being replaced. If the new item exists on Roblox, adopt it with rollout state bind {address} <id> --force: {then}.{carried} If it does not, clear this with rollout state bind {address} {old}, which keeps the binding (rollout state unbind {address} would forget {old} too). An entry brought back by rollout state rollback may be old: rollout state show lists them.",
                old = old.id
            )
        }
    };
    plan.skipped.push(Skipped {
        name: CREATE_SKIP.to_owned(),
        reason,
    });
    plan
}

/// What a record of a half-done replacement waits for (`address` is that record, see [`crate::leftover`]): the
/// address of the label it was made for, the ID of the entry the replacement made, which the old entry waits
/// for, and whether the record was kept because the create's answer listed a failure. A record says the entry
/// itself; one written before it did is read by its label, which gives the entry only while the project still
/// has the label and state binds it. `None` for an address that is no record.
fn leftover_new_entry(
    state: &State,
    parsed: &[(String, String, Desired)],
    address: &str,
) -> Option<LeftoverWait> {
    let record = crate::leftover::leftover_of(address)?;
    let new = match record.new {
        Some(new) => Some(new.to_owned()),
        None => parsed
            .iter()
            .find(|(_, label, _)| label == record.base)
            .and_then(|_| state.resource(record.base))
            .map(|bound| bound.id.clone()),
    };
    Some(LeftoverWait {
        base: record.base.to_owned(),
        new,
        refused: record.refused,
    })
}

/// What a record of a half-done replacement waits for: see [`leftover_new_entry`].
struct LeftoverWait {
    base: String,
    new: Option<String>,
    refused: bool,
}

/// The address of the label of the project that state binds to `new`, the entry a replacement made: the label
/// the replacement's record has to be settled through, which is the label the replacement was made for unless it
/// was renamed (`rollout state mv`) since.
fn label_bound_to(
    state: &State,
    parsed: &[(String, String, Desired)],
    new: Option<&str>,
) -> Option<String> {
    let new = new?;
    parsed
        .iter()
        .find(|(_, address, _)| state.resource(address).is_some_and(|bound| bound.id == new))
        .map(|(_, address, _)| address.clone())
}

/// The label a `~refused` record is judged through, and the entry state binds that label to now: the label the
/// record was made for when the project still has it and state binds it, and otherwise the label of the project
/// that state binds to the entry the replacement made (the label may have been renamed since).
fn judged_label(
    state: &State,
    parsed: &[(String, String, Desired)],
    wait: &LeftoverWait,
) -> Option<(String, String)> {
    let by_base = parsed
        .iter()
        .find(|(_, address, _)| *address == wait.base)
        .and_then(|(_, address, _)| {
            state
                .resource(address)
                .map(|bound| (address.clone(), bound.id.clone()))
        });
    by_base.or_else(|| {
        let address = label_bound_to(state, parsed, wait.new.as_deref())?;
        let entry = state.resource(&address)?.id.clone();
        Some((address, entry))
    })
}

/// What a plan says of a `~refused` record whose label names the old entry again: removing the record would
/// remove the entry the project names, so the way out is to give the old entry back to the label.
fn reverted_hold_reason(address: &str, old: &str, label: &str, base: &str) -> String {
    format!(
        "{address} records the entry {old}, which is left from replacing {base}, and it is not removed: {label} names {old} again (the project's values make its ID, or state binds it), so removing the record would remove the entry the project names. Bind {label} to the old entry again with rollout state bind {label} {old} --force and forget this record with rollout state unbind {address}."
    )
}

/// What a plan says of a record of a half-done replacement it does not remove yet.
struct LeftoverHold<'a> {
    /// The record's address, and the entry it records.
    address: &'a str,
    old: &'a str,
    /// The address of the label that was replaced, and the section of the record.
    base: &'a str,
    section: &'a str,
    /// The entry the replacement made, when it is known.
    new: Option<&'a str>,
    /// Whether the table lists the new entry.
    shown: bool,
    /// Whether the record was kept because the create's answer listed a failure.
    refused: bool,
    /// The address of the label of the project that state binds to the new entry, when there is one.
    label: Option<&'a str>,
    /// Whether the label that was replaced is a label of the project still.
    base_in_project: bool,
}

/// Why a record of a half-done replacement is not removed yet, and what to do.
fn leftover_hold_reason(hold: &LeftoverHold<'_>) -> String {
    let LeftoverHold {
        address,
        old,
        base,
        section,
        new,
        shown,
        refused,
        label,
        base_in_project,
    } = *hold;
    let also = if refused {
        match label {
            Some(label) => format!(
                " This record was kept because the answer to the create listed a failure (what Roblox refused may be what the new entry lacks), so it also waits until the entry {label} binds holds what the project sets: until the table lists it and the plan for {label} has no change and no skip."
            ),
            None => " This record was kept because the answer to the create listed a failure (what Roblox refused may be what the new entry lacks), so it also waits until the new entry holds what the project sets, and no label of the project is bound to the new entry, so nothing says it does; it waits until it is forgotten.".to_owned(),
        }
    } else {
        String::new()
    };
    let wait = match (new, shown) {
        (Some(new), false) => format!(
            "the table does not list the new entry {new}, so nothing says the old entry is a row of its own. Once the table lists {new} the next plan removes {old}{}",
            if refused {
                ", when the new entry holds what the project sets too"
            } else {
                ""
            }
        ),
        (Some(new), true) => format!(
            "the table lists the entry {new}, but it does not hold what the project sets yet (the plan for its label has a change or a skip), and the answer that made the replacement listed a failure, so the old entry may be the only place what it lacks is kept. The next plan removes {old} once it does"
        ),
        (None, _) => format!(
            "this record does not say which entry replaced it, and {base} is not a label of the project that state binds, so nothing says the new entry was made. It stays until it is settled by hand"
        ),
    };
    // The first way out gives the old entry back to a label: the label state binds to the new entry, or the label
    // that was replaced when the project has it. With neither, a label the project does not have would be removed
    // at once by the next plan, with the entry it was meant to keep, so the label is put back first.
    let first = match (label, base_in_project) {
        (Some(label), _) => format!(
            "bind {label}, the label of the project that state binds to the new entry, to the old one again with rollout state bind {label} {old} --force and forget this record with rollout state unbind {address}"
        ),
        (None, true) => format!(
            "bind {base} to the old one again with rollout state bind {base} {old} --force and forget this record with rollout state unbind {address}"
        ),
        (None, false) => format!(
            "no label of the project is bound to the new entry, and {base} is not a label of the project, so put the label back first: write {base} in rollout.yml under {section} (with the values the old entry has), then bind it to the old one with rollout state bind {base} {old} --force and forget this record with rollout state unbind {address} (a label the project does not have is removed by the next plan, with the entry it is bound to)"
        ),
    };
    format!(
        "{address} records the entry {old}, which is left from replacing {base}, and it is not removed yet: {wait}.{also} If the new entry was never made, {first}; if {old} should stay on Roblox unmanaged, forget the record with rollout state unbind {address}; to have {old} removed now, without waiting, forget the record with rollout state unbind {address} and bind {old} to a label the project does not have (rollout state bind {section}.<a label the project does not have> {old}): the next plan removes it."
    )
}

/// Whether the project has a label for `address` in the section of that name.
fn labelled_in_project(address: &str, checked: &[Checked<'_>]) -> bool {
    let Some((section, label)) = address.split_once('.') else {
        return false;
    };
    checked.iter().any(|(definition, key, parsed)| {
        !definition.singleton && *key == section && parsed.iter().any(|(l, _, _)| l == label)
    })
}

/// What a plan says of a create, or a replacement, it does not make, because a create an earlier run
/// started in the same section is unsettled and its label is no longer in the project: that create
/// may have made this very item, under the label it had then. A replacement makes a new item from
/// the project's values just as a create does, so it waits too, and its old item is not removed
/// while it does. An update or a removal in the section goes on.
fn hold_for_unsettled_label(plan: &mut ResourcePlan, waiting: &[&str]) {
    plan.action = Action::None;
    plan.changes.clear();
    let reason = match waiting {
        [only] => format!(
            "not created while {only}, a create an earlier run started, is unsettled: it may be this item under another label"
        ),
        several => format!(
            "not created while {}, creates an earlier run started, are unsettled: one of them may be this item under another label",
            several.join(", ")
        ),
    };
    plan.skipped.push(Skipped {
        name: CREATE_SKIP.to_owned(),
        reason,
    });
}

/// What to do with the entry for `address`, a started create whose label is no longer in the
/// project, once nothing is bound at the address. `what` is the item the entry stands for. The cases
/// come in the order a person can follow without a run in between doing harm:
///
/// - The item is on Roblox and `rollout.yml` names it under another label now: bind that label,
///   then forget the old one. Between the two commands the entry is still there, so the section
///   still waits (no create is made in it), and the other label is bound, so a run updates it
///   rather than creating it. Cleared first, a run in between would find a label to create and
///   nothing to hold it, and make a second item.
/// - The item is on Roblox and the project should not have it: binding the old label puts it where
///   everything taken out of `rollout.yml` goes, and the next apply removes it.
/// - It is not on Roblox: clear the entry.
fn settle_a_gone_label(address: &str, what: &str) -> String {
    let section = address
        .split_once('.')
        .map_or("<section>", |(section, _)| section);
    format!(
        "If Roblox has {what} and rollout.yml names it under another label now: rollout state bind {section}.<that label> <id>, then rollout state unbind {address}, in that order. If Roblox has it and the project should not: rollout state bind {address} <id>, and the next apply removes it as it removes anything taken out of rollout.yml. If Roblox does not have it: rollout state unbind {address}."
    )
}

/// How to settle the entry for `address`, whose label is still in the project: adopt the item if
/// Roblox has it, or clear the entry if not. A bound address is a replacement that was started, and
/// then `bind` needs `--force` to replace the binding.
fn how_to_settle(address: &str, bound: Option<&str>, keeps_old: bool) -> String {
    match bound {
        None => format!(
            "Settle it: rollout state bind {address} <id> if Roblox has it, or rollout state unbind {address} if not."
        ),
        Some(old) if keeps_old => format!(
            "Settle it: rollout state bind {address} <id> --force if Roblox has the new item ({old}, which {address} is bound to now, is then recorded as {address}~old=<id>, which the next plan removes once the new item is approved), or rollout state bind {address} {old} if not."
        ),
        Some(old) => format!(
            "Settle it: rollout state bind {address} <id> --force if Roblox has the new item ({old}, which {address} is bound to now, then stays on Roblox, unmanaged), or rollout state bind {address} {old} if not."
        ),
    }
}

/// Every entry of state's pending creates that no resource of `resources` holds back, with what is
/// true of it: its label is gone from the project, the address is bound (a replacement was
/// started) and the plan does not replace it, or the plan makes no create for it now.
fn unsettled_creates(
    state: &State,
    resources: &[ResourcePlan],
    checked: &[Checked<'_>],
) -> Vec<UnsettledCreate> {
    state
        .pending
        .keys()
        .filter(|address| {
            !resources
                .iter()
                .any(|r| r.address == **address && r.is_held_for_pending_create())
        })
        .map(|address| {
            let bound = state.resource(address).map(|b| b.id.as_str());
            let keeps_old = bound.is_some()
                && state
                    .pending
                    .get(address)
                    .and_then(|entry| entry.replaces.as_deref())
                    == bound;
            let reason = match (labelled_in_project(address, checked), bound) {
                // The label is gone and nothing is bound: the advice that takes another label
                // into account.
                (false, None) => format!(
                    "a create was started by an earlier run and not settled; its label is no longer in rollout.yml. Settle it. {}",
                    settle_a_gone_label(address, "the item")
                ),
                // The label is gone and the old item is bound: this plan removes it, as it removes
                // anything taken out of the project, and forgets the binding. Advice to bind to it
                // would be advice to bind to an item the run has just removed.
                (false, Some(old)) => format!(
                    "a replacement was started by an earlier run and not settled, and its label is no longer in rollout.yml. This plan removes the old item {old}, as it removes anything taken out of rollout.yml, and {address} is not bound after that. The new item may exist on Roblox. Settle it once the apply has done that, not before: binding {address} to another ID now would leave {old} on Roblox, unmanaged, and not removed. {}",
                    settle_a_gone_label(address, "the new item")
                ),
                (true, Some(old)) => format!(
                    "a replacement was started by an earlier run and not settled: it may have made a new item, and {address} is still bound to {old}, the item it would replace. {}",
                    how_to_settle(address, bound, keeps_old)
                ),
                (true, None) => format!(
                    "a create was started by an earlier run and not settled; the plan makes no create for it now, but the item may exist on Roblox. {}",
                    how_to_settle(address, bound, keeps_old)
                ),
            };
            UnsettledCreate {
                address: address.clone(),
                reason,
            }
        })
        .collect()
}

/// Work out what would change. Reads from Roblox through `client`; writes nothing anywhere. A
/// sealed value has no environment here, so a secret to be created is skipped: see `plan_with`.
pub async fn plan<T: Transport, C: Clock>(
    client: &Client<T, C>,
    input: &PlanInput<'_>,
) -> Result<Plan, EngineError> {
    plan_with(client, input, &Sealing::none()).await
}

/// Read the state lock, for a plan to record what it saw ("Concurrent runs" in `docs/06`). The
/// caller has read the state before this, and reads Roblox after it: a run that is applying takes
/// the lock before its first save and holds it past its last write, so a plan made in that order
/// either sees its save in the state, or sees its lock here. Reads the lock; takes nothing. A lock
/// is expired only when the wall clock can be read and has reached its time plus the grace
/// ([`rollout_state::LOCK_GRACE_SECONDS`]): a lock past its expiry by less than that is held, as
/// it is for a takeover, because the run that holds it judges its lease by a clock that may be
/// behind this one's.
pub async fn see_lock<T: Transport, C: Clock, S: StateStore>(
    client: &Client<T, C>,
    store: &S,
) -> LockSeen {
    match store.read_lock().await {
        Ok(None) => LockSeen::Free,
        Ok(Some(lock)) => match client.wall_secs() {
            Some(wall) if lock.can_be_taken_over(wall) => LockSeen::Expired {
                owner: lock.owner,
                expires_at: lock.expires_at,
            },
            _ => LockSeen::Held {
                owner: lock.owner,
                expires_at: lock.expires_at,
            },
        },
        Err(StoreError::LockDamaged(_)) => LockSeen::Damaged,
        Err(other) => LockSeen::Unreadable(other.to_string()),
    }
}

/// As [`plan_with`], made under the engine's protection: the state lock is read first, before
/// Roblox is, and what was seen is recorded in the plan (`Plan::lock`). It never refuses: a
/// plan made while another run held the lock is returned as such, and `apply_plan_with` will not
/// carry it out. `rollout plan` uses it, and says what it saw.
pub async fn plan_guarded<T: Transport, C: Clock, S: StateStore>(
    client: &Client<T, C>,
    input: &PlanInput<'_>,
    store: &S,
    sealing: &Sealing<'_>,
) -> Result<Plan, EngineError> {
    let lock = see_lock(client, store).await;
    let mut plan = plan_with(client, input, sealing).await?;
    plan.lock = Some(lock);
    Ok(plan)
}

/// As [`plan_guarded`], for a plan that is going to be applied: when another run holds the lock,
/// or the lock cannot be read or is damaged, it fails before Roblox is read
/// ([`EngineError::Locked`], [`EngineError::LockDamaged`], or [`EngineError::State`]).
pub async fn plan_for_apply<T: Transport, C: Clock, S: StateStore>(
    client: &Client<T, C>,
    input: &PlanInput<'_>,
    store: &S,
    sealing: &Sealing<'_>,
) -> Result<Plan, EngineError> {
    let lock = see_lock(client, store).await;
    match &lock {
        LockSeen::Held { owner, expires_at } => {
            return Err(EngineError::Locked {
                holder: owner.clone(),
                expires_at: *expires_at,
            });
        }
        LockSeen::Damaged => return Err(EngineError::LockDamaged),
        LockSeen::Unreadable(reason) => {
            return Err(EngineError::State {
                message: format!("could not read the state lock: {reason}"),
            });
        }
        LockSeen::Free | LockSeen::Expired { .. } => {}
    }
    // What an observed kind would report is no part of a plan that is going to be applied: nothing is applied
    // for it, and its lists are not read for nothing.
    let mut plan = plan_inner(client, input, sealing, false).await?;
    plan.lock = Some(lock);
    Ok(plan)
}

/// As `plan`, with the environment sealed values are taken from and the `--rewrite` arguments
/// ("A sealed value" in `docs/13`). The plan holds the name of each variable and never its value.
pub async fn plan_with<T: Transport, C: Clock>(
    client: &Client<T, C>,
    input: &PlanInput<'_>,
    sealing: &Sealing<'_>,
) -> Result<Plan, EngineError> {
    plan_inner(client, input, sealing, true).await
}

/// As [`plan_with`], and `observing` says whether a kind that is only observed is read for the report.
async fn plan_inner<T: Transport, C: Clock>(
    client: &Client<T, C>,
    input: &PlanInput<'_>,
    sealing: &Sealing<'_>,
    observing: bool,
) -> Result<Plan, EngineError> {
    // An ID that state holds with its table in capitals is the ID with the table in small letters: the
    // plan compares and lists the one form ("A table written two ways is one table" in `docs/13`).
    if let Some(state) = canonical_state(input.definitions, input.state) {
        let canonical = PlanInput {
            definitions: input.definitions,
            sections: input.sections,
            state: &state,
            universe: input.universe,
            project_dir: input.project_dir,
            other_tables: input.other_tables,
            unknown_tables: input.unknown_tables,
        };
        return plan_checked(client, &canonical, sealing, observing).await;
    }
    plan_checked(client, input, sealing, observing).await
}

/// `state` with each ID of a kind whose list is made for each `uuid` written in its one form (lower case), or
/// `None` when every ID is already. Only the piece that holds the value is changed.
pub(crate) fn canonical_state(definitions: &[Definition], state: &State) -> Option<State> {
    let mut changed: Option<State> = None;
    for definition in definitions {
        if definition.singleton {
            continue;
        }
        let section = definition.section.as_deref().unwrap_or(&definition.kind);
        let prefix = format!("{section}.");
        for (address, bound) in &state.resources {
            if !address.starts_with(&prefix) {
                continue;
            }
            if let Some(id) = rollout_resources::canonical_id(definition, &bound.id) {
                let state = changed.get_or_insert_with(|| state.clone());
                if let Some(held) = state.resources.get_mut(address) {
                    held.id = id;
                }
            }
        }
    }
    changed
}

/// What `plan` judges of the project before it reads anything: the sections are known, each item's
/// values parse for its kind, and the sections that are only observed are left out. Returns the
/// sections `observe` asks to have read, and what each kind holds. `plan` runs it before its first
/// read; [`check_sections`] runs it alone, for `rollout doctor`.
fn check_project<'a>(
    definitions: &'a [Definition],
    sections: &'a Map<String, Value>,
) -> Result<(std::collections::BTreeSet<String>, Vec<Checked<'a>>), EngineError> {
    let known: Vec<&str> = definitions
        .iter()
        .map(|d| {
            if d.singleton {
                d.kind.as_str()
            } else {
                d.section.as_deref().unwrap_or(d.kind.as_str())
            }
        })
        .collect();
    // The sections the project asks to have read (`observe`), refused here when they are not kinds that are only
    // observed, before anything is read ("A kind that is only observed" in `docs/13`).
    let asked = crate::observed::observe_requests(definitions, Some(sections))?;
    for key in sections.keys() {
        if key != crate::project::OBSERVE_KEY && !known.contains(&key.as_str()) {
            return Err(EngineError::Invalid {
                location: key.clone(),
                message: format!("unknown section; known sections: {}", known.join(", ")),
            });
        }
    }

    // First pass: read and check the whole project. No call is made until every section is valid.
    let mut checked = Vec::with_capacity(definitions.len());
    for definition in definitions {
        let section_key = if definition.singleton {
            definition.kind.as_str()
        } else {
            definition.section.as_deref().unwrap_or(&definition.kind)
        };
        let section = sections.get(section_key).unwrap_or(&Value::Null);

        if definition.singleton {
            let desired = parse_desired(definition, section_key, section)?;
            checked.push((
                definition,
                section_key,
                vec![(String::new(), section_key.to_owned(), desired)],
            ));
            continue;
        }

        // A kind that is only observed is not named by the project: a section for it is a way to ask for a
        // write, and it is refused before anything is read ("A kind that is only observed" in `docs/13`).
        if definition.observed.is_some() {
            let empty = match section {
                Value::Null => true,
                Value::Object(map) => map.is_empty(),
                _ => false,
            };
            if !empty {
                return Err(EngineError::Invalid {
                    location: section_key.to_owned(),
                    message: format!(
                        "{section_key} is what Roblox reports of each {parent} rollout manages, and rollout never writes it: remove the section from rollout.yml (`rollout plan` shows the {kind} items it reads, and `rollout import` binds them in state)",
                        parent = definition.parent.as_deref().unwrap_or("item"),
                        kind = definition.kind,
                    ),
                });
            }
            checked.push((definition, section_key, Vec::new()));
            continue;
        }
        let labels: Vec<(&String, &Value)> = match section {
            Value::Null => Vec::new(),
            Value::Object(map) => map.iter().collect(),
            _ => {
                return Err(EngineError::Invalid {
                    location: section_key.to_owned(),
                    message: "expected a map from label to properties".to_owned(),
                });
            }
        };
        let mut parsed = Vec::new();
        for (label, value) in labels {
            // Before anything is read: an address with no label could be recorded as pending and
            // then named by no command.
            if label.trim().is_empty() {
                return Err(EngineError::Invalid {
                    location: format!("{section_key}.{label:?}"),
                    message: "a label cannot be empty".to_owned(),
                });
            }
            // The record of a replacement left half done is an address of the label with `~old` after it: no
            // label may hold the character, so a label and a record never meet.
            if label.contains(crate::leftover::RESERVED) {
                return Err(EngineError::Invalid {
                    location: format!("{section_key}.{label:?}"),
                    message: crate::leftover::reserved_label_message(section_key, label),
                });
            }
            let address = format!("{section_key}.{label}");
            let desired = parse_desired(definition, &address, value)?;
            parsed.push((label.clone(), address, desired));
        }
        checked.push((definition, section_key, parsed));
    }

    Ok((asked, checked))
}

/// Judges the project's values as `plan` does before its first read, and makes no request: an unknown
/// section, a property that is unknown, read-only or of the wrong kind, a value outside its choices. The
/// error is the one `plan` would give. `rollout doctor` calls this for each environment.
pub fn check_sections(
    definitions: &[Definition],
    sections: &Map<String, Value>,
) -> Result<(), EngineError> {
    check_project(definitions, sections).map(|_| ())
}

async fn plan_checked<T: Transport, C: Clock>(
    client: &Client<T, C>,
    input: &PlanInput<'_>,
    sealing: &Sealing<'_>,
    observing: bool,
) -> Result<Plan, EngineError> {
    let (asked, checked) = check_project(input.definitions, input.sections)?;

    // `--rewrite` is checked against the project before anything is read.
    let seals = Seals {
        sealing,
        rewrites: resolve_rewrites(&checked, sealing.rewrite)?,
    };

    // The creates an earlier run started whose label the project no longer has. Nothing in the
    // project names them, and a create made for another label of the same section may be the very
    // item one of them made.
    let label_gone: Vec<&str> = input
        .state
        .pending
        .keys()
        .map(String::as_str)
        .filter(|address| !labelled_in_project(address, &checked))
        .collect();

    // Second pass: read live values and compare.
    let mut warnings = Warnings::new();
    let mut resources = Vec::new();
    let mut orders = Vec::new();
    let mut contexts: Vec<(String, ContextValues)> = Vec::new();
    let mut versions: Vec<(String, i64)> = Vec::new();
    let mut observed: Vec<crate::observed::Observation> = Vec::new();
    for (definition, section_key, parsed) in &checked {
        let definition = *definition;
        let section_key = *section_key;
        let mut cache = ContextCache::new();
        // A kind that is only observed has no item of the project and none to remove: it is read for the report.
        if definition.observed.is_some() {
            if observing && crate::observed::is_observed_now(definition, &asked) {
                observed.extend(
                    crate::observed::observe_kind(
                        client,
                        input.definitions,
                        definition,
                        input.state,
                        input.universe,
                        &mut warnings,
                    )
                    .await,
                );
            }
            continue;
        }
        if definition.singleton {
            for (_, address, desired) in parsed {
                resources.push(
                    plan_existing(
                        client,
                        definition,
                        address,
                        input.universe,
                        desired,
                        input.state.resource(address),
                        &ItemRead::NotNeeded,
                        &mut cache,
                        input,
                        &mut warnings,
                        None,
                        &seals,
                    )
                    .await?
                    .plan,
                );
            }
            contexts.extend(cache.values().map(|v| (definition.kind.clone(), v)));
            versions.extend(cache.versions());
            continue;
        }

        // A list made for each value is made for the tables, say, the project names and the ones state's
        // items are in ("A list made for each value" in `docs/13`).
        if let Some(scope) = scope_for(definition, section_key, parsed, input.state) {
            cache.set_scope(scope);
        }
        // A kind whose properties read from the list is listed once, the first time one of
        // its resources needs it.
        let first = resources.len();
        let mut listed: Option<Listed> = None;
        // What each label would make of the ID of a new item, for a kind whose create says its ID
        // from the project's values: a create or a replacement is looked up by it.
        let made = made_ids(definition, parsed);
        let section = Section {
            key: section_key,
            made: &made,
            labels: parsed,
        };
        for (label, address, desired) in parsed {
            match input.state.resource(address) {
                // A kind that names its items: the label is the ID and Roblox says whether the item
                // exists, whatever state says (see `plan_named`).
                _ if definition.id_is_label() => {
                    let before = warnings.len();
                    let named = plan_named(
                        client,
                        definition,
                        (label, address, desired),
                        input,
                        &mut cache,
                        &mut warnings,
                        &mut listed,
                        &seals,
                    )
                    .await?;
                    resources.push(
                        refuse_unlisted(
                            client,
                            definition,
                            named,
                            (&mut cache, input),
                            &mut warnings,
                        )
                        .await,
                    );
                    // A source that failed is told once for the item, however many of its properties read it.
                    warnings.dedup_from(before);
                }
                None => {
                    let created =
                        plan_create(client, definition, address, desired, input, None, &seals)?;
                    let known = refuse_known_id(
                        client,
                        definition,
                        hold_for_pending(input.state, created),
                        &section,
                        (&mut cache, &mut listed, &mut warnings),
                        input,
                    )
                    .await;
                    resources.push(
                        refuse_unlisted(
                            client,
                            definition,
                            known,
                            (&mut cache, input),
                            &mut warnings,
                        )
                        .await,
                    );
                }
                Some(bound) => {
                    // An ID with another number of pieces than the kind's would be taken apart into the
                    // pieces of another item: nothing is read or sent for it.
                    if let Some(problem) =
                        rollout_resources::id_pieces_problem(definition, &bound.id)
                    {
                        resources.push(skipped_resource(
                            definition,
                            address,
                            Some(&bound.id),
                            desired,
                            vec![Skipped {
                                name: "(id)".to_owned(),
                                reason: format!(
                                    "{problem}. Nothing is sent for {address}: bind it to the ID of its entry (rollout state bind {address} <id> --force), or forget it with rollout state unbind {address}."
                                ),
                            }],
                        ));
                        continue;
                    }
                    let names: Vec<&str> = desired.iter().map(|(n, _)| n.as_str()).collect();
                    let (mut item, mut absent) = if reads_item(definition, Some(&names)) {
                        let listing = list_once(
                            client,
                            definition,
                            input,
                            &mut cache,
                            &mut warnings,
                            &mut listed,
                        )
                        .await;
                        let absent = matches!(
                            listing,
                            Ok(items) if !items.iter().any(|i| i.id == bound.id)
                        );
                        (ItemRead::from_list(listing, &bound.id), absent)
                    } else {
                        (ItemRead::NotNeeded, false)
                    };
                    // An item whose table could not be listed is neither shown nor shown to be gone:
                    // the others are planned as usual, and this one says why it was not read.
                    if let Some(why) = unlisted_reason(definition, &listed, &bound.id) {
                        absent = false;
                        if sources_needed(definition, Some(&names)).is_empty() {
                            resources.push(skipped_resource(
                                definition,
                                address,
                                Some(&bound.id),
                                desired,
                                vec![Skipped {
                                    name: "(list)".to_owned(),
                                    reason: could_not_tell(address, &why),
                                }],
                            ));
                            continue;
                        }
                        item = ItemRead::Missing(why);
                    }
                    // An item the list does not show, in a list whose response lacked its list of
                    // items, may be in the part that was not there: nothing says it is gone, so the
                    // plan says it could not tell, as it does for an item the project names, and the
                    // item is neither forgotten nor removed on that evidence.
                    if absent
                        && let Some(why) =
                            unknown_for_a_gap(definition, address, (&mut listed, &mut warnings))
                    {
                        // When every value the project sets is read from the list there is nothing
                        // else to plan; what is read from a source of its own is planned as it was.
                        if sources_needed(definition, Some(&names)).is_empty() {
                            resources.push(skipped_resource(
                                definition,
                                address,
                                Some(&bound.id),
                                desired,
                                vec![Skipped {
                                    name: "(list)".to_owned(),
                                    reason: why,
                                }],
                            ));
                            continue;
                        }
                        item = ItemRead::Missing(why);
                    }
                    // The read's warnings are held back: for an item the read shows is not there, nothing went
                    // wrong and they are dropped.
                    let mut read_warnings = Warnings::new();
                    let found = plan_existing(
                        client,
                        definition,
                        address,
                        &bound.id,
                        desired,
                        Some(bound),
                        &item,
                        &mut cache,
                        input,
                        &mut read_warnings,
                        None,
                        &seals,
                    )
                    .await;
                    let found = match found {
                        Ok(found) => found,
                        Err(error) => {
                            warnings.extend(read_warnings);
                            return Err(error);
                        }
                    };
                    // An item the kind's guard reads as gone (404, or a value `gone-when` names) is said to be
                    // gone, as one the list no longer shows is, for each value the project sets, and it is a note:
                    // the project names it and nothing can be written to it.
                    if let Some(why) = found.gone_reason {
                        resources
                            .push(gone_resource(definition, address, &bound.id, desired, &why));
                        continue;
                    }
                    warnings.extend(read_warnings);
                    let existing = found.plan;
                    // A replacement makes a new item, so its ID is looked up as a create's is.
                    let known = refuse_known_id(
                        client,
                        definition,
                        hold_for_pending(input.state, existing),
                        &section,
                        (&mut cache, &mut listed, &mut warnings),
                        input,
                    )
                    .await;
                    let mut planned = refuse_unlisted(
                        client,
                        definition,
                        known,
                        (&mut cache, input),
                        &mut warnings,
                    )
                    .await;
                    // The old item is deleted by a replacement as by a removal: a thumbnail the active
                    // configuration shows is said so here too.
                    if planned.action == Action::Replace
                        && let Some(text) = removal_warning(
                            client,
                            definition,
                            input,
                            (&mut cache, &mut warnings, &mut listed),
                            &bound.id,
                        )
                        .await
                    {
                        planned.notes.push(Note {
                            name: REPLACE_NOTE.to_owned(),
                            text: format!(
                                "the old item {} is removed by this replacement: {text}",
                                bound.id
                            ),
                        });
                    }
                    resources.push(planned);
                }
            }
        }
        let prefix = format!("{section_key}.");
        for (address, bound) in &input.state.resources {
            let Some(label) = address.strip_prefix(&prefix) else {
                continue;
            };
            if parsed.iter().any(|(l, _, _)| l == label) {
                continue;
            }
            // What is said under this removal.
            let mut notes: Vec<Note> = Vec::new();
            // A record of any kind is never removed while a label of the project is bound to its ID: removing
            // it would remove the item the project names. (The old item of a replacement that waits for the
            // list says more of its own, below.)
            let own_hold = definition
                .create
                .as_ref()
                .is_some_and(|create| create.replace_after_listed)
                && crate::leftover::leftover_of(address).is_some_and(|record| !record.refused);
            if crate::leftover::is_record(address)
                && !own_hold
                && let Some(holder) = parsed
                    .iter()
                    .find(|(_, held, _)| {
                        input
                            .state
                            .resource(held)
                            .is_some_and(|bound_to| bound_to.id == bound.id)
                    })
                    .map(|(_, held, _)| held.clone())
            {
                let id = &bound.id;
                let mut held = skipped_resource(
                    definition,
                    address,
                    Some(id),
                    &Vec::new(),
                    vec![Skipped {
                        name: "(remove)".to_owned(),
                        reason: format!(
                            "{address} is a record of {id}, and it is not removed: {holder} is bound to {id}, so removing the record would remove the item the project names. If {holder} is to keep {id}, forget the record with rollout state unbind {address} (the label keeps the item and the file record it has); if {id} is to go, bind {holder} to the item it should have with rollout state bind {holder} <id> --force, and the next plan judges the record again."
                        ),
                    }],
                );
                held.notes.push(Note {
                    name: HELD_RECORD_NOTE.to_owned(),
                    text: format!(
                        "{address} is held, and nothing removes {id} until a person settles it (see what the plan says under it)"
                    ),
                });
                resources.push(held);
                continue;
            }
            // A removal built from the pieces of an ID deletes only the entry the table lists: an ID
            // with another number of pieces names another one, and an entry of a table that could not
            // be listed is not removed on a guess.
            if let Some(problem) = rollout_resources::id_pieces_problem(definition, &bound.id) {
                resources.push(skipped_resource(
                    definition,
                    address,
                    Some(&bound.id),
                    &Vec::new(),
                    vec![Skipped {
                        name: "(id)".to_owned(),
                        reason: format!(
                            "{problem}. It is not removed: forget it with rollout state unbind {address}, or bind it to the ID of its entry (rollout state bind {address} <id> --force)."
                        ),
                    }],
                ));
                continue;
            }
            if definition
                .list
                .as_ref()
                .is_some_and(|list| list.pieces && list.scope.is_some())
            {
                let waiting = match list_once(
                    client,
                    definition,
                    input,
                    &mut cache,
                    &mut warnings,
                    &mut listed,
                )
                .await
                {
                    Ok(items) => leftover_new_entry(input.state, parsed, address).map(|wait| {
                        // A record kept because of a failure is judged through the label of the project it was
                        // made for, as state binds it now, and the entry that label binds is the one the table
                        // has to list: a later replacement may have made another and removed the first.
                        let now = if wait.refused {
                            judged_label(input.state, parsed, &wait)
                        } else {
                            None
                        };
                        let waits_for = match &now {
                            Some((_, entry)) => Some(entry.as_str()),
                            None => wait.new.as_deref(),
                        };
                        let shown =
                            waits_for.is_some_and(|new| items.iter().any(|item| item.id == new));
                        (wait, shown, now)
                    }),
                    Err(_) => None,
                };
                if let Some(why) = unlisted_reason(definition, &listed, &bound.id) {
                    resources.push(skipped_resource(
                        definition,
                        address,
                        Some(&bound.id),
                        &Vec::new(),
                        vec![Skipped {
                            name: "(remove)".to_owned(),
                            reason: format!(
                                "{why}, so {address} ({}) is not removed. If the table is gone for good, forget the entry with rollout state unbind {address}.",
                                bound.id
                            ),
                        }],
                    ));
                    continue;
                }
                // What a half-done replacement left is removed once the table lists the new entry, and not
                // before, whatever its label is now. A record kept because the create's answer listed a
                // failure waits too until the entry its label binds holds what the project sets: the table
                // lists it and the label's plan has no change and no skip (a skipped label has not been
                // judged). A label that names the old entry again is not judged at all: removing the record
                // would remove the entry the project names.
                if let Some((wait, shown, now)) = &waiting {
                    let label = match now {
                        Some((label, _)) => Some(label.clone()),
                        None => label_bound_to(input.state, parsed, wait.new.as_deref()),
                    };
                    let judged = now.as_ref().and_then(|(label, entry)| {
                        resources
                            .iter()
                            .find(|planned| planned.address == *label)
                            .map(|planned| {
                                let reverted = *entry == bound.id
                                    || matches!(
                                        rollout_resources::new_item_id(
                                            definition,
                                            &planned.desired
                                        ),
                                        Some(Ok(ref made)) if *made == bound.id
                                    );
                                let clean = planned.id.as_deref() == Some(entry.as_str())
                                    && planned.action == Action::None
                                    && planned.changes.is_empty()
                                    && planned.skipped.is_empty();
                                (reverted, clean)
                            })
                    });
                    let (reverted, clean) = judged.unwrap_or((false, false));
                    if !*shown || (wait.refused && (reverted || !clean)) {
                        let base_in_project = parsed.iter().any(|(_, held, _)| *held == wait.base);
                        let new = match now {
                            Some((_, entry)) => Some(entry.as_str()),
                            None => wait.new.as_deref(),
                        };
                        let reason = match (&label, wait.refused && reverted) {
                            (Some(label), true) => {
                                reverted_hold_reason(address, &bound.id, label, &wait.base)
                            }
                            _ => leftover_hold_reason(&LeftoverHold {
                                address,
                                old: &bound.id,
                                base: &wait.base,
                                section: section_key,
                                new,
                                shown: *shown,
                                refused: wait.refused,
                                label: label.as_deref(),
                                base_in_project,
                            }),
                        };
                        resources.push(skipped_resource(
                            definition,
                            address,
                            Some(&bound.id),
                            &Vec::new(),
                            vec![Skipped {
                                name: "(remove)".to_owned(),
                                reason,
                            }],
                        ));
                        continue;
                    }
                }
            }
            // What a replacement that waits for the list left (`replace-after-listed`) is removed once the
            // list shows the item the label is bound to, and Roblox's review has approved it where the kind
            // says so ("A replacement that waits for approval" in `docs/13`). It is judged through the label of
            // the project that stands for the new item: the label the replacement was made for while the
            // project has it and state binds it, and otherwise the label that state binds to the item the
            // replacement made (the label was renamed with `rollout state mv`). With no such label nothing
            // stands for the new item any more, and the old one is removed like any item the project no
            // longer has. A label that names the old item again (or any label of the section that is bound to
            // it) holds the record: removing it would remove the item the project names.
            if definition
                .create
                .as_ref()
                .is_some_and(|create| create.replace_after_listed)
                && let Some(record) = crate::leftover::leftover_of(address)
                && !record.refused
            {
                let old = &bound.id;
                let base = record.base;
                let wait = LeftoverWait {
                    base: base.to_owned(),
                    new: record.new.map(str::to_owned),
                    refused: false,
                };
                let judged = judged_label(input.state, parsed, &wait);
                let base_in_project = parsed.iter().any(|(_, held, _)| held == base);
                let holder = parsed
                    .iter()
                    .find(|(_, held, _)| {
                        input
                            .state
                            .resource(held)
                            .is_some_and(|bound_to| bound_to.id == *old)
                    })
                    .map(|(_, held, _)| held.clone());
                // The reason a record is held, and whether it stays held until a person settles it: a record that only waits for
                // Roblox's review is removed by a later plan, and one held for any other reason is not.
                let hold: Option<(String, bool)> = if let Some(holder) = holder {
                    Some((
                        format!(
                            "{address} records the item {old}, which is left from replacing {base}, and it is not removed: {holder} is bound to {old}, so removing the record would remove the item the project names. If {holder} is to keep {old}, forget the record with rollout state unbind {address} (the label keeps the file record it has; if the plan then wants to upload the project's image for {holder}, run rollout state bind {holder} {old} --file-is-current after that, which records the file the project names as {old}'s own and uploads nothing); if the replacement is to go on, bind {holder} to the item that replaced {old} with rollout state bind {holder} <id> --force --file-is-current, which records the file the project names as that item's own and uploads nothing: this record then waits for the item to be approved and removes {old}."
                        ),
                        true,
                    ))
                } else if let Some((_, entry)) = &judged {
                    let why = match list_once(
                        client,
                        definition,
                        input,
                        &mut cache,
                        &mut warnings,
                        &mut listed,
                    )
                    .await
                    {
                        Err(error) => {
                            Some((format!("the list could not be read ({error})"), false))
                        }
                        Ok(items) => match items.iter().find(|item| item.id == *entry) {
                            // Nothing the plan does brings the item back: only a person's command ends it.
                            None => Some((format!("the list does not show {entry}"), true)),
                            Some(item) => {
                                match crate::leftover::review_of(definition, &item.item) {
                                    crate::leftover::Review::Approved => None,
                                    // Review ends by itself, and a later plan sees the answer.
                                    crate::leftover::Review::Pending(status) => Some((
                                        format!(
                                            "the list shows {entry} as {status}, not approved yet"
                                        ),
                                        false,
                                    )),
                                    // A refusal is not undone by waiting: a person changes the image.
                                    crate::leftover::Review::Refused(status) => Some((
                                        format!(
                                            "the list shows {entry} as {status}, so Roblox refused it: change the image to make another replacement, and this item is removed once that one is approved"
                                        ),
                                        true,
                                    )),
                                }
                            }
                        },
                    };
                    why.map(|(why, needs_a_person)| (format!(
                        "{address} records the item {old}, which is left from replacing {base}, and it is not removed yet: {why}. The next plan removes it once the list shows the item {base} is bound to approved. To keep {old} on Roblox, unmanaged, forget the record with rollout state unbind {address}; to have it removed now, forget the record and bind {old} to a label the project does not have (rollout state bind {section_key}.<a label the project does not have> {old}): the next plan removes it."
                    ), needs_a_person))
                } else if base_in_project && input.state.is_pending(base) {
                    Some((
                        format!(
                            "{address} records the item {old}, which is left from replacing {base}, and it is not removed yet: a create for {base} that a run started is not settled, and the item it made may be the one that replaces {old}. Settle {base} first (rollout state bind {base} <id> --force, or rollout state unbind {base}), and the next plan judges this record."
                        ),
                        false,
                    ))
                } else if base_in_project {
                    // The label is the project's, and state binds it to nothing: nothing says which item
                    // replaced the old one, and the apply that follows uploads the label's image, which Roblox
                    // reviews. The old item is the only one the experience has for the label until that one is
                    // bound and approved, so it is kept: the record is judged through the label once it is bound.
                    Some((
                        format!(
                            "{address} records the item {old}, which is left from replacing {base}, and it is not removed: {base} is a label of the project but state binds it to nothing (and no label of the project is bound to the item that replaced {old}), so nothing says which item the experience shows for it, and removing {old} could leave it with only an image Roblox has not reviewed or has refused. The next plan judges this record once {base} is bound to an item (an apply that uploads the project's image for it binds it), and removes {old} once that item is approved. To keep {old} on Roblox, unmanaged, forget the record with rollout state unbind {address}; to give {base} the old thumbnail back, bind it with rollout state bind {base} {old}, which settles this record and puts back the file record {old} had; if the project names a different image, the plan then replaces it."
                        ),
                        true,
                    ))
                } else {
                    // The label it was left from is not in the project, and nothing else stands for the item the
                    // replacement made.
                    let said = format!(
                        "{base}, the label it was left from, is not in the project (and no label of the project is bound to the item that replaced {old}), so nothing waits for that item to be approved"
                    );
                    notes.push(Note {
                        name: "(remove)".to_owned(),
                        text: format!(
                            "{address} records {old}, the old item of a replacement of {base}: {said}, so {old} is removed like any item the project no longer has. To keep it on Roblox, unmanaged, forget the record first with rollout state unbind {address}"
                        ),
                    });
                    None
                };
                if let Some((reason, needs_a_person)) = hold {
                    let mut held = skipped_resource(
                        definition,
                        address,
                        Some(&bound.id),
                        &Vec::new(),
                        vec![Skipped {
                            name: "(remove)".to_owned(),
                            reason,
                        }],
                    );
                    if needs_a_person {
                        held.notes.push(Note {
                            name: HELD_RECORD_NOTE.to_owned(),
                            text: format!(
                                "{address} is held, and nothing removes {old} until a person settles it (see what the plan says under it)"
                            ),
                        });
                    }
                    resources.push(held);
                    continue;
                }
            }
            // The item the replacement made, which a label bound back to the old item left recorded: it is
            // removed like any item the project does not have, and the plan says why.
            if let Some(base) = crate::leftover::dropped_of(address) {
                // The kind's own word for what a replacement makes: a kind whose replacement waits for the list
                // makes items, one that makes entries of a table makes entries.
                let noun = if definition
                    .create
                    .as_ref()
                    .is_some_and(|create| create.replace_after_listed)
                {
                    "item"
                } else {
                    "entry"
                };
                notes.push(Note {
                    name: "(remove)".to_owned(),
                    text: format!(
                        "{address} records {id}, the {noun} that replaced the old one of {base} until {base} was bound back to the old {noun}: it is removed like any {noun} the project does not have. To keep it on Roblox, unmanaged, forget the record first with rollout state unbind {address}",
                        id = bound.id
                    ),
                });
            }
            // A kind that writes only an item in one state does not remove one in another, or one whose state
            // cannot be read: the removal is held, and the binding stays, and the hold is a note, since the
            // project asks for a removal that is not sent. An item that is not on Roblox (the read says 404, or
            // reads as gone) is only forgotten ("A write that waits for the item's state" in `docs/13`).
            match removal_verdict(
                client,
                definition,
                input,
                (&mut cache, &mut warnings),
                &bound.id,
            )
            .await
            {
                Verdict::Hold { reason, .. } => {
                    let mut held = skipped_resource(
                        definition,
                        address,
                        Some(&bound.id),
                        &Vec::new(),
                        vec![Skipped {
                            name: "(remove)".to_owned(),
                            reason: reason.clone(),
                        }],
                    );
                    held.notes.push(Note {
                        name: HELD_WRITE_NOTE.to_owned(),
                        text: reason,
                    });
                    resources.push(held);
                    continue;
                }
                Verdict::Gone(why) => notes.push(Note {
                    name: "(remove)".to_owned(),
                    text: format!(
                        "Roblox no longer has {id} ({why}): applying this only forgets {address}, and nothing is sent to Roblox for it",
                        id = bound.id
                    ),
                }),
                Verdict::Forget(why) => notes.push(Note {
                    name: FORGET_NOTE.to_owned(),
                    text: format!(
                        "Roblox keeps {id} ({why}): applying this only forgets {address}, and rollout stops managing it; nothing is sent to Roblox for it, and {id} stays there. {text}",
                        id = bound.id,
                        text = definition
                            .forget_when
                            .as_ref()
                            .map_or("", |forget| forget.text.as_str())
                    ),
                }),
                Verdict::Go => {}
            }
            // A thumbnail the active personalization configuration shows is said so under its removal.
            if let Some(text) = removal_warning(
                client,
                definition,
                input,
                (&mut cache, &mut warnings, &mut listed),
                &bound.id,
            )
            .await
            {
                notes.push(Note {
                    name: "(remove)".to_owned(),
                    text,
                });
            }
            resources.push(ResourcePlan {
                address: address.clone(),
                kind: definition.kind.clone(),
                id: Some(if definition.id_is_label() {
                    label.to_owned()
                } else {
                    bound.id.clone()
                }),
                action: Action::Remove,
                changes: Vec::new(),
                skipped: Vec::new(),
                notes,
                desired: Vec::new(),
                live: Vec::new(),
                defaulted: Vec::new(),
                sent_with: Vec::new(),
                uploads: Vec::new(),
                unjudged: Vec::new(),
            });
        }
        // No create, and no replacement, is made in a section while an entry whose label is gone
        // is unsettled: each makes a new item, which may be the item that entry stands for. An
        // update or a removal there goes on, and so does everything in another section.
        let waiting: Vec<&str> = label_gone
            .iter()
            .copied()
            .filter(|address| address.starts_with(&prefix))
            .collect();
        if !waiting.is_empty() {
            for resource in &mut resources[first..] {
                if matches!(resource.action, Action::Create | Action::Replace) {
                    hold_for_unsettled_label(resource, &waiting);
                }
            }
        }

        // An entry of a table another environment names is that environment's: nothing is done with it here. While another environment's
        // tables cannot be told, a removal and a replacement are held too.
        if crate::other_tables::is_tabled(definition) {
            for resource in &mut resources[first..] {
                crate::other_tables::hold_for_other_environment(
                    definition,
                    section_key,
                    resource,
                    input.other_tables,
                );
                crate::other_tables::hold_while_others_unknown(
                    section_key,
                    resource,
                    input.unknown_tables,
                );
            }
        }

        // An item whose group (a scoring configuration, say) is not one this experience's list returned is
        // held: the calls name the group in their paths, and a group this environment does not have is another
        // environment's. A list that cannot tell (it failed, or its response lacked its list of groups) holds
        // nothing here: the plan has said so for the items it cannot place.
        let places = rollout_resources::group_places(definition);
        if !places.is_empty()
            && resources[first..]
                .iter()
                .any(|resource| resource.action != Action::None)
        {
            let _ = list_once(
                client,
                definition,
                input,
                &mut cache,
                &mut warnings,
                &mut listed,
            )
            .await;
            if let Some(known) = &listed
                && known.items.is_ok()
                && !matches!(&known.gap, Some(gap) if gap.group.is_none())
            {
                for resource in &mut resources[first..] {
                    crate::groups::hold_for_unlisted_group(
                        definition,
                        section_key,
                        resource,
                        &places,
                        &known.groups,
                    );
                }
            }
        }

        if definition.order.is_some() && resources.len() > first {
            let labels: Vec<&str> = parsed.iter().map(|(l, _, _)| l.as_str()).collect();
            let listing = list_once(
                client,
                definition,
                input,
                &mut cache,
                &mut warnings,
                &mut listed,
            )
            .await;
            orders.extend(plan_order_entry(
                client,
                definition,
                section_key,
                &labels,
                listing,
                &resources[first..],
                input,
            ));
        }
        contexts.extend(cache.values().map(|v| (definition.kind.clone(), v)));
        versions.extend(cache.versions());
    }
    check_sent(input.definitions, &resources)?;
    refuse_sent(input.definitions, &resources)?;
    // A completion goes before the update of the config it frees, and a config that a running experiment would make
    // Roblox refuse is planned in part ("A write that is refused while another item runs" in `docs/13`).
    crate::blocked::judge_plan(
        client,
        input.definitions,
        (input.universe, input.state),
        &mut resources,
        &mut warnings,
    )
    .await;
    let unsettled = unsettled_creates(input.state, &resources, &checked);
    Ok(Plan {
        universe: input.universe.to_owned(),
        resources: removals_last(resources),
        orders,
        warnings,
        contexts,
        versions,
        lock: None,
        unsettled,
        observed,
    })
}

/// The resources in the order apply works through them ("The order apply works in" in `docs/13`):
/// every create, update and replacement first, in the order they were planned (the order of the kinds
/// and, within a kind, of the project), and then every removal, in the reverse of the order creates run
/// in: the last kind first and, within a kind, the item planned last first.
///
/// A kind's items come before the items of the kinds after it because they are what those need: a
/// custom signal needs its scoring configuration, and a scoring configuration is made before it. A
/// removal is the same turned round. Roblox refuses to delete a player attribute that a signal still
/// uses, and deletes a configuration's signals with it, so a removal that comes before the removal of
/// what depends on it is refused, or finds its item gone (seen live on 2026-12-02). A replacement is
/// not a removal: it makes the new item, records it and removes the old one, in its place.
fn removals_last(resources: Vec<ResourcePlan>) -> Vec<ResourcePlan> {
    let (mut removals, mut ordered): (Vec<ResourcePlan>, Vec<ResourcePlan>) = resources
        .into_iter()
        .partition(|resource| resource.action == Action::Remove);
    removals.reverse();
    ordered.extend(removals);
    ordered
}

/// Plan an item named by the project. Its ID is its label, so the plan reads it by that and lets
/// the answer say whether it exists ("Items named by the project" in `docs/13`).
///
/// In a kind with a `list`, the list decides, after its filters: the label is among the items or
/// it is not. A source under `read` then only feeds a context value or a property, and is not the
/// read that identifies the item. Without a `list`, the first source under `read` that is not
/// `optional` decides.
#[allow(clippy::too_many_arguments)]
async fn plan_named<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    (label, address, desired): (&String, &String, &Desired),
    input: &PlanInput<'_>,
    cache: &mut ContextCache,
    warnings: &mut Warnings,
    listed: &mut Option<Listed>,
    seals: &Seals<'_>,
) -> Result<ResourcePlan, EngineError> {
    let id = label.as_str();
    // The kind's list says whether the label is there. Only a kind that cannot be listed is told
    // apart by a read of the item.
    let by_list = definition.list.is_some();
    let identify = if by_list {
        None
    } else {
        identifying_source(definition)
    };
    let names: Vec<&str> = desired.iter().map(|(n, _)| n.as_str()).collect();
    let mut absent_from_list = false;
    let mut list_failure: Option<String> = None;
    let item = if by_list || reads_item(definition, Some(&names)) {
        let listing = list_once(client, definition, input, cache, warnings, listed).await;
        absent_from_list =
            by_list && matches!(listing, Ok(items) if !items.iter().any(|i| i.id == id));
        if by_list && let Err(reason) = listing {
            list_failure = Some(reason.clone());
        }
        ItemRead::from_list(listing, id)
    } else {
        ItemRead::NotNeeded
    };
    // An item the list does not show, in a list whose response lacked its list of items (a page, or
    // a group), may be in the part that was not there: nothing says it does not exist, so no create
    // is planned for it ("A list in groups" in `docs/13`). The gap is said once for the kind.
    if absent_from_list
        && let Some(why) = unknown_for_a_gap(definition, address, (listed, warnings))
    {
        return Ok(skipped_resource(
            definition,
            address,
            Some(id),
            desired,
            vec![Skipped {
                name: "(list)".to_owned(),
                reason: why,
            }],
        ));
    }
    // The read's warnings are held back: when the read says the item is not there, nothing went
    // wrong and they are dropped; any other outcome keeps them.
    let mut read_warnings = Warnings::new();
    let existing = plan_existing(
        client,
        definition,
        address,
        id,
        desired,
        input.state.resource(address),
        &item,
        cache,
        input,
        &mut read_warnings,
        identify,
        seals,
    )
    .await;
    let existing = match existing {
        Ok(existing) => existing,
        Err(error) => {
            warnings.extend(read_warnings);
            return Err(error);
        }
    };
    if !(existing.gone || absent_from_list) {
        warnings.extend(read_warnings);
        let mut plan = existing.plan;
        // With the list unreadable, nothing says whether the item exists, even when no property
        // of it was compared.
        if let Some(reason) = list_failure {
            let why = format!("could not tell whether {address} exists: {reason}");
            if !plan.changes.is_empty() {
                // A change settled by the project alone, such as a file with no upload on record,
                // needs no live read, but it is still a write to an item that may not be there.
                // Nothing is written until the list can be read.
                for change in std::mem::take(&mut plan.changes) {
                    plan.skipped.push(Skipped {
                        name: change.name,
                        reason: why.clone(),
                    });
                }
                plan.action = Action::None;
            } else if plan.skipped.is_empty() {
                plan.skipped.push(Skipped {
                    name: "(list)".to_owned(),
                    reason: why,
                });
            }
        }
        return Ok(plan);
    }
    seals.refuse_new_item(address)?;
    if definition.create.is_some() {
        return plan_create(client, definition, address, desired, input, Some(id), seals);
    }
    Ok(ResourcePlan {
        address: address.clone(),
        kind: definition.kind.clone(),
        id: None,
        action: Action::None,
        changes: Vec::new(),
        skipped: vec![Skipped {
            name: "(create)".to_owned(),
            reason: format!(
                "{id} does not exist on Roblox, and rollout cannot create a {}",
                definition.kind
            ),
        }],
        notes: Vec::new(),
        desired: desired.clone(),
        live: Vec::new(),
        defaulted: Vec::new(),
        sent_with: Vec::new(),
        uploads: Vec::new(),
        unjudged: Vec::new(),
    })
}

/// A kind with its section key and each item the project names: label, address and properties.
type Checked<'a> = (&'a Definition, &'a str, Vec<(String, String, Desired)>);

/// What each `--rewrite <address>.<property>` names, checked against the project: the item is one
/// the project has, the property is a sealed property of its kind, and the project sets it. The
/// item must also exist on Roblox, which the plan finds out as it reads.
fn resolve_rewrites(
    checked: &[Checked<'_>],
    rewrite: &[String],
) -> Result<Vec<(String, String)>, EngineError> {
    let mut out: Vec<(String, String)> = Vec::new();
    for argument in rewrite {
        let usage = |why: String| EngineError::Usage {
            message: format!("--rewrite {argument}: {why}"),
        };
        // The longest address the argument starts with, since a label may itself hold a dot.
        let mut found: Option<(&Definition, &String, &Desired, &str)> = None;
        let mut section_named = false;
        for (definition, section_key, parsed) in checked {
            if definition.singleton || !argument.starts_with(&format!("{section_key}.")) {
                continue;
            }
            section_named = true;
            for (_, address, desired) in parsed {
                let Some(property) = argument
                    .strip_prefix(address.as_str())
                    .and_then(|rest| rest.strip_prefix('.'))
                    .filter(|rest| !rest.is_empty())
                else {
                    continue;
                };
                if found.is_none_or(|(_, longest, _, _)| address.len() > longest.len()) {
                    found = Some((definition, address, desired, property));
                }
            }
        }
        let Some((definition, address, desired, property)) = found else {
            return Err(usage(if section_named {
                "no item of that name is in rollout.yml; write <section>.<label>.<property>, such as secrets.DISCORD.value".to_owned()
            } else {
                "write <section>.<label>.<property>, such as secrets.DISCORD.value".to_owned()
            }));
        };
        let Some(definition_property) = definition.property(property) else {
            return Err(usage(format!(
                "a {} has no property `{property}`",
                definition.kind
            )));
        };
        if !is_sealed(definition_property) {
            return Err(usage(format!(
                "`{property}` is not a sealed property; --rewrite sends a sealed value again, and nothing else"
            )));
        }
        if !desired.iter().any(|(name, _)| name == property) {
            return Err(usage(format!(
                "rollout.yml does not set {address}.{property}; add {property}: {{ env: NAME }}"
            )));
        }
        let entry = (address.clone(), property.to_owned());
        if !out.contains(&entry) {
            out.push(entry);
        }
    }
    Ok(out)
}

/// The values a kind's list is made for, when it is made for each value ("A list made for each value"
/// in `docs/13`): the project's value of the scope's property for each of its items, then the scope of each
/// ID state holds under the section. `None` for a list that is made once.
fn scope_for(
    definition: &Definition,
    section_key: &str,
    parsed: &[(String, String, Desired)],
    state: &State,
) -> Option<Vec<String>> {
    let list = definition.list.as_ref()?;
    let scope = list.scope.as_ref()?;
    let prefix = format!("{section_key}.");
    let values = parsed.iter().filter_map(|(_, _, desired)| {
        desired
            .iter()
            .find(|(name, _)| *name == scope.property)
            .map(|(_, value)| value)
    });
    let ids = state
        .resources
        .iter()
        .filter(|(address, _)| address.starts_with(&prefix))
        .map(|(_, bound)| bound.id.as_str());
    Some(scope_values(list, values, ids))
}

/// A kind's live items as a plan read them, once: the items, or why they could not be listed, and where
/// the response lacked its list of items when it did.
struct Listed {
    items: Result<Vec<LiveItem>, String>,
    /// The first page or group of the response that had no list of items. The items are those of the
    /// parts that were there, and an item that is not among them may be in the part that was not.
    gap: Option<Gap>,
    /// Why the read was not whole though every page had its list (a full page in the one-page form, an offset not
    /// proven against its total): the plan holds what the list does not show, as it does for a gap.
    partial: Option<String>,
    /// The plan has said so, once for the kind.
    warned: bool,
    /// The values of a list made for each value whose call failed, each with why: an item of such a value is
    /// neither shown nor shown to be gone ([`unlisted_reason`]).
    unlisted: Vec<(String, String)>,
    /// In a list in groups, what each group of the response keeps of itself: the places this experience has.
    groups: Vec<Vec<(String, Value)>>,
}

/// Why the table (the value) an item's ID names could not be listed, when it could not, said as a sentence
/// that begins with the value.
fn unlisted_reason(definition: &Definition, listed: &Option<Listed>, id: &str) -> Option<String> {
    let list = definition.list.as_ref()?;
    let scope = list.scope.as_ref()?;
    let value = list.scope_of_id(id)?;
    let listed = listed.as_ref()?;
    listed
        .unlisted
        .iter()
        .find(|(failed, _)| *failed == value)
        .map(|(failed, why)| format!("{} `{failed}` could not be listed: {why}", scope.property))
}

/// What a plan warns when the response of a list lacked its list of items: which field, and where.
fn gap_warning(definition: &Definition, gap: &Gap) -> rbx_web::lenient::Warning {
    rbx_web::lenient::Warning {
        context: format!("list {}", definition.kind),
        pointer: gap.pointer.clone(),
        expected: "the list of items".to_owned(),
        found: match gap.group {
            Some(group) => format!("missing in group {group}; the list is not complete"),
            None => "missing; the list is not complete".to_owned(),
        },
    }
}

/// Why a missing list of items leaves an item's existence open: Roblox leaves out an empty list, so
/// the gap proves nothing of an item the list does not show.
fn gap_reason(gap: &Gap) -> String {
    format!("{gap}, and a list with its items missing proves nothing of an item it does not show")
}

/// The kind's live items, listed the first time and then kept in `listed`.
async fn list_once<'l, T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    input: &PlanInput<'_>,
    cache: &mut ContextCache,
    warnings: &mut Warnings,
    listed: &'l mut Option<Listed>,
) -> &'l Result<Vec<LiveItem>, String> {
    if listed.is_none() {
        let context = ReadContext {
            experience_id: input.universe,
            parent_id: parent_id(definition, input),
        };
        let ctx = if listing_uses_context(definition) {
            cache
                .get(client, definition, None, &context, warnings)
                .await
                .clone()
        } else {
            cache.without_context()
        };
        *listed = Some(
            match list_items_noted(client, definition, &context, &ctx, warnings).await {
                Ok(listing) => Listed {
                    items: Ok(listing.items),
                    gap: listing.gap,
                    partial: listing.partial,
                    warned: false,
                    unlisted: listing.unlisted,
                    groups: listing.groups,
                },
                Err(error) => Listed {
                    items: Err(error.to_string()),
                    gap: None,
                    partial: None,
                    warned: false,
                    unlisted: Vec::new(),
                    groups: Vec::new(),
                },
            },
        );
    }
    &listed
        .get_or_insert_with(|| Listed {
            items: Err("the list was not read".to_owned()),
            gap: None,
            partial: None,
            warned: false,
            unlisted: Vec::new(),
            groups: Vec::new(),
        })
        .items
}

/// The order entry of one section of a kind with `order`: what its items are now, and what the
/// project says. `planned` are the resources planned for the section.
fn plan_order_entry<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    section_key: &str,
    labels: &[&str],
    listing: &Result<Vec<LiveItem>, String>,
    planned: &[ResourcePlan],
    input: &PlanInput<'_>,
) -> Option<OrderPlan> {
    // With no item left to put in order there is nothing to order, and no order call to make.
    if labels.is_empty() {
        return None;
    }
    let mut entry = OrderPlan {
        section: section_key.to_owned(),
        kind: definition.kind.clone(),
        from: Vec::new(),
        to: labels.iter().map(|l| (*l).to_owned()).collect(),
        skipped: None,
        note: None,
        live: Vec::new(),
    };
    let live = match listing {
        Ok(items) => items,
        Err(reason) => {
            entry.skipped = Some(format!(
                "the live order could not be read, so it was not compared: {reason}"
            ));
            return Some(entry);
        }
    };
    entry.live = live.iter().map(|i| i.id.clone()).collect();
    // The label of each managed item, by ID, then the live items in live order.
    // An item named by the project has its label for an ID, whatever state holds.
    let bound: Vec<(&str, &str)> = labels
        .iter()
        .filter_map(|label| {
            if definition.id_is_label() {
                return Some((*label, *label));
            }
            input
                .state
                .resource(&format!("{section_key}.{label}"))
                .map(|b| (*label, b.id.as_str()))
        })
        .collect();
    entry.from = live
        .iter()
        .filter_map(|item| {
            bound
                .iter()
                .find(|(_, id)| *id == item.id)
                .map(|(label, _)| (*label).to_owned())
        })
        .collect();
    let touched = planned
        .iter()
        .any(|r| matches!(r.action, Action::Create | Action::Replace | Action::Remove));
    if !touched && entry.from == entry.to {
        return None;
    }
    if let Some(order) = &definition.order
        && let Err(ClientError::NeedsCredential { reason, .. }) =
            client.check_credential(&order.op, &CallOptions::default())
    {
        entry.note = Some(format!("apply will skip this: {reason}"));
    }
    Some(entry)
}

#[cfg(test)]
mod tests;
