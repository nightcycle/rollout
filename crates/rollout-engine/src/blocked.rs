//! A write that Roblox refuses while another item runs ("A write that is refused while another item runs" in
//! `docs/13`): a config repository cannot be overwritten while an in-game config experiment uses one of its keys, but a
//! partial update of the keys it does not use is accepted.
//!
//! What blocks, which entries it uses, which call is made instead and what is checked first are all data (`blocked-by`
//! in the kind's definition). This module reads the blocking items, shapes a change into the partial one, and reads the
//! draft the partial call merges into. The plan and the apply both use it, so they say the same.

use std::time::Duration;

use rbx_web::client::Client;
use rbx_web::http::{Clock, Transport};
use rbx_web::lenient::Warnings;
use rollout_resources::{
    BlockedBy, ContextValues, Definition, FreshValue, ReadRef, observe_property, sources_needed,
    update_targets_in, value_eq,
};
use rollout_state::State;
use serde_json::{Map, Value};

use crate::companions::{sent_values_with, whole_companions};
use crate::plan::{HELD_WRITE_NOTE, Note, PropertyChange, ResourcePlan, Skipped, name_list};
use crate::reader::{
    ContextRead, ReadContext, list_items_noted, read_sources, read_sources_status,
};

/// An experiment that blocks, and the keys of the entries it uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Blocker {
    pub id: String,
    pub name: Option<String>,
    pub keys: Vec<String>,
}

impl Blocker {
    /// `exp-1 (GreetingTest)`, or the ID alone when the name could not be read.
    pub(crate) fn label(&self) -> String {
        match &self.name {
            Some(name) => format!("{} ({name})", self.id),
            None => self.id.clone(),
        }
    }
}

/// The `blocked-by` of `definition`, when it applies to the item `id` (a label of one of its `repositories`).
pub(crate) fn applies<'d>(definition: &'d Definition, id: &str) -> Option<&'d BlockedBy> {
    definition
        .blocked_by
        .as_ref()
        .filter(|blocked| blocked.repositories.iter().any(|name| name == id))
}

/// A winner a completion rolled out, kept by `blocked-by.kept`: the finished experiment, the key one of its
/// non-baseline variants publishes, and the value it published there.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Kept {
    pub id: String,
    pub name: Option<String>,
    pub key: String,
    pub value: Value,
}

impl Kept {
    /// `exp-1 (GreetingTest)`, or the ID alone when the name could not be read.
    pub(crate) fn label(&self) -> String {
        match &self.name {
            Some(name) => format!("{} ({name})", self.id),
            None => self.id.clone(),
        }
    }
}

/// What the other kind's items say of a write to an item of this kind: the experiments that block it, and the winners a
/// finished experiment rollout's state holds has published.
#[derive(Debug, Clone, Default)]
pub(crate) struct Survey {
    pub blockers: Vec<Blocker>,
    pub kept: Vec<Kept>,
    /// The finished experiments rollout's state holds whose variants could not be read: whether they rolled out a winner
    /// cannot be told, so a change that might undo it is held ("A winner that cannot be judged" in `docs/13`).
    pub unjudged: Vec<Unjudged>,
}

/// A finished experiment whose winner could not be judged, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unjudged {
    pub id: String,
    pub why: String,
    /// The reason does not pass by waiting: the experiment's variants are read and have a shape rollout cannot take. Only
    /// a deliberate `rollout state unbind` of the experiment ends the hold ([`way_out`]).
    pub stays: bool,
}

/// The way out of a hold that waiting does not end: forget the experiment in rollout's state, on purpose, which drops
/// the protection of its winner. `address` is the experiment's address in the state.
pub(crate) fn way_out(address: &str) -> String {
    format!(
        "if the variants stay unreadable, the way out is deliberate: take the experiment out of rollout.yml and run `rollout state unbind {address}`, which drops rollout's protection of its winner"
    )
}

impl Survey {
    /// What could not be judged, as the ones concerned and why: `None` when every winner could be told. `address_of`
    /// gives the address an experiment has in rollout's state, for the way out of a hold that waiting does not end.
    pub(crate) fn cannot_tell(
        &self,
        address_of: &dyn Fn(&str) -> Option<String>,
    ) -> Option<(Vec<String>, String)> {
        if self.unjudged.is_empty() {
            return None;
        }
        Some((
            self.unjudged.iter().map(|u| u.id.clone()).collect(),
            self.unjudged
                .iter()
                .map(|u| match (u.stays, address_of(&u.id)) {
                    (true, Some(address)) => format!("{} ({})", u.why, way_out(&address)),
                    _ => u.why.clone(),
                })
                .collect::<Vec<_>>()
                .join("; "),
        ))
    }
}

/// The address rollout's state gives the item of the blocking kind `id`, when it holds one.
pub(crate) fn address_of(
    definitions: &[Definition],
    blocked: &BlockedBy,
    state: &State,
    id: &str,
) -> Option<String> {
    let section = definitions
        .iter()
        .find(|d| d.kind == blocked.kind)
        .and_then(|d| d.section.as_deref())?;
    let prefix = format!("{section}.");
    state
        .resources
        .iter()
        .find(|(address, bound)| address.starts_with(&prefix) && bound.id == id)
        .map(|(address, _)| address.clone())
}

/// The IDs of the items of the blocking kind that rollout's state holds (`blocked-by.kept` is about these): the
/// state's entries of the other kind's section. Empty when the kind keeps no winner or has no section.
pub(crate) fn held_ids(
    definitions: &[Definition],
    blocked: &BlockedBy,
    state: &State,
) -> Vec<String> {
    if blocked.kept.is_none() {
        return Vec::new();
    }
    let Some(section) = definitions
        .iter()
        .find(|d| d.kind == blocked.kind)
        .and_then(|d| d.section.as_deref())
    else {
        return Vec::new();
    };
    let prefix = format!("{section}.");
    state
        .resources
        .iter()
        .filter(|(address, _)| address.starts_with(&prefix))
        .map(|(_, bound)| bound.id.clone())
        .collect()
}

/// The elements of the properties `blocked.uses.from`, as Roblox's read of the item shows them. `Err` names the
/// property that could not be read.
fn variants_of(
    other: &Definition,
    blocked: &BlockedBy,
    sources: &rollout_resources::Sources,
    place: &str,
    warnings: &mut Warnings,
) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for property in &blocked.uses_from {
        let Some(def) = other.property(property) else {
            continue;
        };
        match observe_property(property, def, sources, place, warnings) {
            rollout_resources::Observed::Known(Value::Array(elements)) => out.extend(elements),
            rollout_resources::Observed::Known(Value::Null)
            | rollout_resources::Observed::Absent => {}
            _ => return Err(property.clone()),
        }
    }
    Ok(out)
}

/// The experiments Roblox lists as running (whether or not the project manages them) that use at least one key, each
/// with its keys, and the winners of the finished ones among `held` (the experiments rollout's state holds). `Ok` with
/// none when the other kind has no definition here. `Err` says why Roblox's answer could not be read: the caller then
/// goes on as it did before, with the whole call, which Roblox refuses with its own message.
pub(crate) async fn survey<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definitions: &[Definition],
    blocked: &BlockedBy,
    (universe, held): (&str, &[String]),
    warnings: &mut Warnings,
) -> Result<Survey, String> {
    let Some(other) = definitions.iter().find(|d| d.kind == blocked.kind) else {
        return Ok(Survey::default());
    };
    let context = ReadContext {
        experience_id: universe,
        parent_id: (other.parent.as_deref() == Some("experience")).then_some(universe),
    };
    let mut listing = list_items_noted(client, other, &context, &ContextRead::default(), warnings)
        .await
        .map_err(|e| e.to_string())?;
    // A list that answers no experiment, while rollout's state holds one, is read once more after the wait, and the later list
    // is the one used: an empty answer would free the key a finished experiment's winner was published at
    // ("A read that answers empty" in `docs/13`). Where the state holds none there is no winner to protect, and no wait.
    if let Some(confirm) = other
        .list
        .as_ref()
        .and_then(|list| list.confirm_empty.as_ref())
        && !held.is_empty()
        && listing.items.is_empty()
    {
        client.sleep(Duration::from_secs(confirm.after)).await;
        listing = list_items_noted(client, other, &context, &ContextRead::default(), warnings)
            .await
            .map_err(|e| e.to_string())?;
    }
    // What the list does not prove whole: a page without its list, a page that did not page, a part that failed. An
    // experiment rollout's state holds that it does not show is not known to be gone.
    let mut shortfalls: Vec<String> = Vec::new();
    if let Some(gap) = &listing.gap {
        shortfalls.push(gap.to_string());
    }
    if let Some(partial) = &listing.partial {
        shortfalls.push(partial.clone());
    }
    for (value, why) in &listing.unlisted {
        shortfalls.push(format!("{value}: {why}"));
    }
    let not_whole = (!shortfalls.is_empty()).then(|| shortfalls.join("; "));
    let rows = listing.items;
    let mut wanted: Vec<&str> = blocked.uses_from.iter().map(String::as_str).collect();
    if other.property("name").is_some() {
        wanted.push("name");
    }
    let names = sources_needed(other, Some(&wanted));
    let mut out = Survey::default();
    let seen: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
    for row in rows {
        let state = row
            .item
            .pointer(&blocked.running_at)
            .and_then(Value::as_str);
        let is_running = state.is_some_and(|state| blocked.running_is.iter().any(|is| is == state));
        let finished = blocked.kept.as_ref().filter(|kept| {
            held.contains(&row.id)
                && row
                    .item
                    .pointer(&kept.completed_at)
                    .and_then(Value::as_str)
                    .is_some_and(|state| kept.completed_is.iter().any(|is| is == state))
        });
        if !is_running && finished.is_none() {
            // An experiment rollout's state holds whose state the row does not give cannot be told from a completed one.
            if let Some(kept) = &blocked.kept
                && held.contains(&row.id)
                && row
                    .item
                    .pointer(&kept.completed_at)
                    .and_then(Value::as_str)
                    .is_none()
            {
                out.unjudged.push(Unjudged {
                    id: row.id.clone(),
                    why: format!(
                        "the state of experiment {} could not be read from the list",
                        row.id
                    ),
                    stays: false,
                });
            }
            continue;
        }
        let sources = read_sources(
            client,
            other,
            &row.id,
            &context,
            &ContextRead::default(),
            Some(&row.item),
            &names,
            warnings,
        )
        .await;
        let place = format!("{} {}", other.kind, row.id);
        let variants = variants_of(other, blocked, &sources, &place, warnings);
        let name = other.property("name").and_then(|def| {
            match observe_property("name", def, &sources, &place, &mut Warnings::new()) {
                rollout_resources::Observed::Known(Value::String(name)) => Some(name),
                _ => None,
            }
        });
        if is_running {
            let elements = variants.as_ref().map_err(|property| {
                format!(
                    "experiment {} is running, and its {property} could not be read",
                    row.id
                )
            })?;
            let mut keys: Vec<String> = Vec::new();
            for element in elements {
                if let Some(key) = element
                    .pointer(&blocked.uses_key)
                    .and_then(Value::as_str)
                    .filter(|key| !key.is_empty())
                    && !keys.iter().any(|have| have == key)
                {
                    keys.push(key.to_owned());
                }
            }
            if !keys.is_empty() {
                out.blockers.push(Blocker {
                    id: row.id.clone(),
                    name: name.clone(),
                    keys,
                });
            }
        }
        if let Some(kept) = finished {
            match &variants {
                Ok(elements) => {
                    for element in elements {
                        let baseline = element
                            .pointer(&kept.baseline)
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let key = element
                            .pointer(&blocked.uses_key)
                            .and_then(Value::as_str)
                            .filter(|key| !key.is_empty());
                        let value = element.pointer(&kept.value).filter(|v| !v.is_null());
                        if let (false, Some(key), Some(value)) = (baseline, key, value) {
                            let winner = Kept {
                                id: row.id.clone(),
                                name: name.clone(),
                                key: key.to_owned(),
                                value: value.clone(),
                            };
                            if !out.kept.contains(&winner) {
                                out.kept.push(winner);
                            }
                        }
                    }
                }
                Err(property) => {
                    warnings.push(rbx_web::lenient::Warning {
                        context: place.clone(),
                        pointer: String::new(),
                        expected: format!("the {property} of a finished experiment to be readable"),
                        found: "the winner it rolled out, if any, could not be told, so a change to the entries is held".to_owned(),
                    });
                    out.unjudged.push(Unjudged {
                        id: row.id.clone(),
                        why: format!(
                            "the {property} of finished experiment {} could not be read",
                            row.id
                        ),
                        stays: true,
                    });
                }
            }
        }
    }
    // An experiment rollout's state holds that a list not proven whole does not show may have rolled out a winner.
    if let (Some(not_whole), Some(_)) = (&not_whole, &blocked.kept) {
        for id in held {
            if !seen.contains(id) && !out.unjudged.iter().any(|u| u.id == *id) {
                out.unjudged.push(Unjudged {
                    id: id.clone(),
                    why: format!(
                        "the experiment list was not read in full ({not_whole}), so it does not show experiment {id}"
                    ),
                    stays: false,
                });
            }
        }
    }
    Ok(out)
}

/// A change to a map in part: what is sent, what the live entries were for those keys, what the map reads as once it
/// is made, and the changed keys that are held.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shaped {
    /// The entries to send: a new or changed one with its value, a removed one as `null`.
    pub sets: Map<String, Value>,
    /// What the live map has for the keys in `sets` that it has.
    pub from: Map<String, Value>,
    /// The map as the read should show it afterwards: the project's, with each held key as Roblox has it.
    pub expected: Value,
    /// A changed key a running experiment uses, with the labels of the experiments that use it.
    pub held: Vec<(String, Vec<String>)>,
    /// A changed key that would undo the winner of a finished experiment, with the winners it would undo and what the
    /// project asks for the key (`null` for a key the project leaves out).
    pub kept_held: Vec<(String, Vec<Kept>, Value)>,
    /// A key the project sets that a finished experiment's winner was published at, which the read does not have at all:
    /// the key is not judged as free (Roblox requires a key to be published before an experiment uses it, so its absence
    /// is not evidence that the winner was undone), and is held, with the winners and what the project asks for the key.
    pub unseen: Vec<(String, Vec<Kept>, Value)>,
    /// The project's whole map with each key of `kept_held` as Roblox has it: what a whole call sends.
    pub whole: Map<String, Value>,
}

/// The map a whole call sends: the project's, without the members it names `null`. An overwrite replaces everything, so a
/// member it lacks is taken away; `null` is the removal of a partial call, not a value to send.
pub(crate) fn whole_map(desired: &Map<String, Value>) -> Map<String, Value> {
    desired
        .iter()
        .filter(|(_, member)| !member.is_null())
        .map(|(key, member)| (key.clone(), member.clone()))
        .collect()
}

/// The project's entries against the live ones, as a partial update: the project's map is the whole map (the overwrite
/// replaced everything), so a key it lacks is taken away, sent as `null`. A changed key that a blocker uses is held, and
/// so is one that would put another value where a kept winner's value is. An entry the project names as `null` is the
/// same as one that is absent.
pub(crate) fn shape(
    desired: &Map<String, Value>,
    live: Option<&Map<String, Value>>,
    (blockers, winners): (&[Blocker], &[Kept]),
) -> Shaped {
    let mut sets = Map::new();
    let mut from = Map::new();
    let mut expected = desired.clone();
    let mut whole = whole_map(desired);
    let mut held: Vec<(String, Vec<String>)> = Vec::new();
    let mut kept_held: Vec<(String, Vec<Kept>, Value)> = Vec::new();
    let mut unseen: Vec<(String, Vec<Kept>, Value)> = Vec::new();
    let mut changes: Vec<(&String, Option<&Value>, Value)> = Vec::new();
    for (key, value) in desired {
        let had = live.and_then(|map| map.get(key));
        if value.is_null() && had.is_none_or(Value::is_null) {
            // Asking for the entry to be gone, and it is.
            expected.remove(key);
            continue;
        }
        if !had.is_some_and(|had| value_eq(had, value)) {
            changes.push((key, had, value.clone()));
        }
    }
    for (key, had) in live.into_iter().flatten() {
        if !desired.contains_key(key) && !had.is_null() {
            changes.push((key, Some(had), Value::Null));
        }
    }
    for (key, had, value) in changes {
        let users: Vec<String> = blockers
            .iter()
            .filter(|blocker| blocker.keys.iter().any(|used| used == key))
            .map(Blocker::label)
            .collect();
        let undone: Vec<Kept> = winners
            .iter()
            .filter(|winner| {
                winner.key == *key
                    && had.is_some_and(|had| value_eq(had, &winner.value))
                    && !value_eq(&value, &winner.value)
            })
            .cloned()
            .collect();
        // A key the read lacks that a winner was published at, and the project sets: not free, and not judged.
        let missing: Vec<Kept> =
            if users.is_empty() && had.is_none_or(Value::is_null) && !value.is_null() {
                winners
                    .iter()
                    .filter(|winner| winner.key == *key)
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };
        if users.is_empty() && undone.is_empty() && missing.is_empty() {
            if let Some(had) = had {
                from.insert(key.clone(), had.clone());
            }
            if value.is_null() {
                expected.remove(key);
            }
            sets.insert(key.clone(), value);
            continue;
        }
        match had {
            Some(had) => {
                expected.insert(key.clone(), had.clone());
            }
            None => {
                expected.remove(key);
            }
        }
        if users.is_empty() {
            match had {
                Some(had) if !had.is_null() => {
                    whole.insert(key.clone(), had.clone());
                }
                // The whole call keeps the key as Roblox has it: not there.
                _ => {
                    whole.remove(key);
                }
            }
            if missing.is_empty() {
                kept_held.push((key.clone(), undone, value));
            } else {
                unseen.push((key.clone(), missing, value));
            }
        } else {
            // A running experiment holds the key, and a kept winner is judged all the same: the project's value would
            // undo it once the running experiment ends, so its experiment's forget is held beside the key's hold.
            if !undone.is_empty() {
                kept_held.push((key.clone(), undone, value));
            }
            held.push((key.clone(), users));
        }
    }
    Shaped {
        sets,
        from,
        expected: Value::Object(expected),
        held,
        kept_held,
        unseen,
        whole,
    }
}

fn keys_of(sets: &Map<String, Value>) -> (Vec<String>, Vec<String>) {
    let mut set = Vec::new();
    let mut gone = Vec::new();
    for (key, value) in sets {
        if value.is_null() {
            gone.push(key.clone());
        } else {
            set.push(key.clone());
        }
    }
    (set, gone)
}

/// What the plan says of a change made in part: which experiments force it, and what it sends.
pub(crate) fn partial_note(
    blocked: &BlockedBy,
    blockers: &[Blocker],
    sets: &Map<String, Value>,
) -> String {
    let who: Vec<String> = blockers.iter().map(Blocker::label).collect();
    let (set, gone) = keys_of(sets);
    let mut parts: Vec<String> = Vec::new();
    if !set.is_empty() {
        parts.push(format!("sets {}", name_list(&set)));
    }
    if !gone.is_empty() {
        parts.push(format!("takes away {}", name_list(&gone)));
    }
    format!(
        "updated in part, not overwritten, while {} {} running: {}; Roblox refuses the overwrite while a running experiment uses a key of the repository. {}",
        name_list(&who),
        if who.len() == 1 { "is" } else { "are" },
        parts.join(" and "),
        blocked.text
    )
}

/// Why a change to a key a running experiment uses is held.
pub(crate) fn held_key_reason(
    blocked: &BlockedBy,
    property: &str,
    key: &str,
    users: &[String],
) -> String {
    format!(
        "held: {property}.{key} is used by running experiment {}, and Roblox refuses a change to it until the experiment ends. {}",
        users.join(" and "),
        blocked.text
    )
}

/// What the project asks for a key, for a message: its value as JSON, or that it names no entry.
fn asked_text(asked: &Value) -> String {
    if asked.is_null() {
        "no entry for it".to_owned()
    } else {
        format!(
            "{} for it",
            serde_json::to_string(asked).unwrap_or_default()
        )
    }
}

/// The experiments whose winners a key would undo, and the value they rolled out: `exp-1 (Test) and exp-2`, `"2"`.
fn winners_text(winners: &[Kept]) -> (String, String) {
    let who: Vec<String> = winners.iter().map(Kept::label).collect();
    let value = winners
        .first()
        .map(|w| serde_json::to_string(&w.value).unwrap_or_default())
        .unwrap_or_default();
    (who.join(" and "), value)
}

/// Why a change to a key that would undo the winner of a finished experiment is held: the published config holds the
/// value the experiment's completion rolled out, and the project says another.
pub(crate) fn kept_key_reason(
    blocked: &BlockedBy,
    property: &str,
    (key, winners, asked): (&str, &[Kept], &Value),
) -> String {
    let (who, value) = winners_text(winners);
    let text = blocked.kept.as_ref().map_or("", |kept| kept.text.as_str());
    format!(
        "held: {property}.{key} is {value} on Roblox because the completion of experiment {who} rolled out its winner, and the project has {}: applying it would roll the winner back for every player. To keep the winner, set {key} to {value} in the project; to change {key}, first take the experiment out of the project once the config agrees with the winner, then change {key}. {text}",
        asked_text(asked)
    )
}

/// Why the forget of a finished experiment is held: the project's configs would undo its winner, so tidying the
/// experiment up must not carry the rollback through.
pub(crate) fn kept_forget_reason(blocked: &BlockedBy, winner: &Kept, asked: &Value) -> String {
    let text = blocked.kept.as_ref().map_or("", |kept| kept.text.as_str());
    let value = serde_json::to_string(&winner.value).unwrap_or_default();
    format!(
        "held: experiment {} is completed and rolled out {} = {value}, which the config on Roblox holds, and the project's configs have {} for {}: forgetting the experiment would leave that rollback to go through. To keep the winner, set {} to {value} in the project's configs, and the experiment is forgotten in the same run; to change {}, do that first, then change it. {text}",
        winner.label(),
        winner.key,
        asked_text(asked),
        winner.key,
        winner.key,
        winner.key
    )
}

/// Why a key the project sets is held because the read lacks it and a finished experiment's winner was published there
/// ("A winner a completion rolled out" in `docs/13`): a key is published before an experiment can use it, so its absence is
/// not evidence that the winner was undone, and the project's value would go over it whatever Roblox has.
pub(crate) fn unseen_key_reason(
    blocked: &BlockedBy,
    property: &str,
    (key, winners, asked): (&str, &[Kept], &Value),
) -> String {
    let (who, _) = winners_text(winners);
    let text = blocked.kept.as_ref().map_or("", |kept| kept.text.as_str());
    format!(
        "held: {property}.{key} is not in the config Roblox answered with, though the completion of experiment {who} published its winner there, and the project has {}: Roblox requires a key to be published before an experiment uses it, so its absence is not evidence that the winner was undone, and rollout cannot tell whether setting {key} would roll the winner back for every player. Nothing is sent for {key}. To end this hold, leave {key} out of the project's {property} (with the experiment in the project, or taken out of it too, as you like): a project that leaves the key out no longer asks for it, and the call goes without it; or run again when Roblox answers with the key. {text}",
        asked_text(asked)
    )
}

/// Why a whole call is held because the read it was shaped by lacks the key a finished experiment's winner was published at,
/// the project does not leave the key out, and the read made again after the wait did not agree (it shows the key, or could
/// not be read): a key missing at both reads is gone on Roblox, and the call goes without it ("The guard before every config
/// write" in `docs/13`). `why` says what the later read showed.
pub(crate) fn lost_key_reason(
    blocked: &BlockedBy,
    property: &str,
    (key, winners): (&str, &[Kept]),
    why: &str,
) -> String {
    let (who, _) = winners_text(winners);
    let text = blocked.kept.as_ref().map_or("", |kept| kept.text.as_str());
    format!(
        "held: {property}.{key} is not in the config Roblox answered with just before the write, though the completion of experiment {who} published its winner there, and the whole call would leave it out and take it away. {why} Nothing was sent; run again. To say yourself that {key} is to go, leave {key} out of the project's {property}. {text}"
    )
}

/// Why a whole call is held because the last read of the config before it differs from the read the call's carried values
/// were shaped from, in the properties `moved` names: the config changed on Roblox after rollout read it (during a survey, a
/// retry or a confirmation), and the overwrite, built from the earlier read, would take the change away.
pub(crate) fn changed_since_read_reason(blocked: &BlockedBy, id: &str, moved: &[String]) -> String {
    let text = blocked.kept.as_ref().map_or("", |kept| kept.text.as_str());
    format!(
        "held: the config {id} changed on Roblox after rollout read it; run again. The last read before the call differs from the read the call was shaped from in {}: the overwrite, built from the earlier read, would take away what changed. Nothing was sent. {text}",
        name_list(moved)
    )
}

/// Why a change is held when it cannot be told whether a finished experiment rolled out a winner: nothing is sent, so the
/// project's value never goes over a winner that cannot be seen.
pub(crate) fn unjudged_reason(
    blocked: &BlockedBy,
    property: &str,
    (ids, why): (&[String], &str),
) -> String {
    let text = blocked.kept.as_ref().map_or("", |kept| kept.text.as_str());
    format!(
        "held: {property} is not changed, because rollout could not tell whether {} rolled out a winner: {why}; nothing is sent; run again when Roblox answers. {text}",
        if ids.is_empty() {
            "an experiment".to_owned()
        } else {
            format!("experiment {}", ids.join(" and "))
        }
    )
}

/// Why the forget of a finished experiment is held when its winner could not be judged.
pub(crate) fn unjudged_forget_reason(blocked: &BlockedBy, id: &str, why: &str) -> String {
    let text = blocked.kept.as_ref().map_or("", |kept| kept.text.as_str());
    format!(
        "held: experiment {id} is not forgotten, because rollout could not tell whether it rolled out a winner: {why}; nothing is sent; run again when Roblox answers. {text}"
    )
}

/// Why a property the partial call does not carry is held while an experiment runs.
pub(crate) fn held_property_reason(
    blocked: &BlockedBy,
    property: &str,
    blockers: &[Blocker],
) -> String {
    let who: Vec<String> = blockers.iter().map(Blocker::label).collect();
    format!(
        "held: {property} is not changed while {} {} running: the update is made in part, and the partial call carries only {}. {}",
        name_list(&who),
        if who.len() == 1 { "is" } else { "are" },
        blocked.property,
        blocked.doubt
    )
}

/// Why the partial call is held for a draft that is not empty, or cannot be read.
pub(crate) fn draft_reason(blocked: &BlockedBy, id: &str, draft: &Draft) -> Option<String> {
    match &draft.unpublished {
        Err(why) => Some(format!(
            "held: the draft of {id} could not be read or compared ({why}), so rollout cannot tell whether it holds changes that are not published, and a partial update would publish them with the project's. {}",
            blocked.draft_text
        )),
        Ok(found) if found.is_empty() || draft.own => None,
        Ok(found) => Some(format!(
            "held: the draft of {id} exists and is not the whole published config (it differs at {}), so it may hold changes that are not published: a partial update merges into it and the publish would publish them too, so nothing is sent until the draft is published or deleted in the Creator Hub (or, once no experiment runs, the next overwrite replaces it; a draft a refused overwrite leaves is empty and stays until then). A draft made by a PATCH holds only the entries it touched, so a draft with fewer entries than the published config cannot be told from an overwrite that dropped some. {}",
            found.join(", "),
            blocked.draft_text
        )),
    }
}

/// What the draft read said: whether there is a draft, where it differs from the published config, and the values the
/// call quotes from it.
#[derive(Debug, Clone)]
pub(crate) struct Draft {
    /// The pointers (of `draft.compare`, the draft's) where the draft differs from the published config, or why that
    /// could not be told. A draft that does not exist differs nowhere.
    pub unpublished: Result<Vec<String>, String>,
    /// The values of `reads`, from this same read. With no draft, the values read as an empty text, and the
    /// fields of `draft.omit-when-absent` are left out of the call.
    pub fresh: Vec<FreshValue>,
    /// Roblox answered that there is no draft (`draft.absent-on`): nothing is pending, and there is no hash to quote.
    pub absent: bool,
    /// The published config as it was read for the comparison: what the call changes, and what the draft must be after.
    pub published: Option<Value>,
    /// The draft holds exactly what rollout is about to send: the entries of the call, each with rollout's value (a
    /// removal `null`), and no rules. Publishing it is publishing rollout's own change, so it is not someone else's.
    pub own: bool,
}

/// Whether a value is nothing: absent, null, `{}` or `[]`.
fn is_nothing(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::Object(map)) => map.is_empty(),
        Some(Value::Array(items)) => items.is_empty(),
        Some(_) => false,
    }
}

/// A map the draft wraps each member of (`each`), as the bare map the published config has.
fn unwrapped(value: Option<&Value>, each: Option<&str>) -> Option<Value> {
    match (value, each) {
        (Some(Value::Object(map)), Some(each)) => Some(Value::Object(
            map.iter()
                .map(|(key, entry)| {
                    let inner = match entry {
                        Value::Object(_) => entry.pointer(each).cloned().unwrap_or(Value::Null),
                        other => other.clone(),
                    };
                    (key.clone(), inner)
                })
                .collect(),
        )),
        (other, _) => other.cloned(),
    }
}

/// Two values that are the same config: equal as values, or both nothing.
fn same_config(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (is_nothing(a), is_nothing(b)) {
        (true, true) => true,
        (false, false) => match (a, b) {
            (Some(a), Some(b)) => value_eq(a, b),
            _ => false,
        },
        _ => false,
    }
}

/// The draft's pointers (`draft.compare`) at which `draft` differs from `against`, the published config.
fn differences(blocked: &BlockedBy, draft: &Value, against: &Value) -> Vec<String> {
    blocked
        .draft_compare
        .iter()
        .filter(|compare| {
            let held = unwrapped(draft.pointer(&compare.draft), compare.each.as_deref());
            !same_config(held.as_ref(), against.pointer(&compare.published))
        })
        .map(|compare| compare.draft.clone())
        .collect()
}

/// The draft's pointers (`draft.compare`) at which `root` is not exactly what rollout's call makes of no draft at all: the
/// entries it sends (`sets`, a removal as `null`) with rollout's values, and no rules (`null` or absent, as a `PATCH` leaves
/// them, not `{}` or `[]`). Values only are compared.
fn exactly(blocked: &BlockedBy, root: &Value, sets: &Map<String, Value>) -> Vec<String> {
    blocked
        .draft_compare
        .iter()
        .filter(|compare| {
            let held = unwrapped(root.pointer(&compare.draft), compare.each.as_deref());
            let changed = compare
                .property
                .as_ref()
                .is_some_and(|property| *property == blocked.property);
            if changed {
                !held
                    .as_ref()
                    .is_some_and(|held| value_eq(held, &Value::Object(sets.clone())))
            } else {
                // A `PATCH` that carried no rules leaves them `null` (seen live on 2026-12-04); an overwrite's draft has
                // `{}` and `[]`, so it is not rollout's own change in the `PATCH`'s shape, whatever its entries hold.
                !held.as_ref().is_none_or(Value::is_null)
            }
        })
        .map(|compare| compare.draft.clone())
        .collect()
}

/// A map without its `null` members (a removed entry reads as `null` or is absent).
fn without_nulls(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(_, member)| !member.is_null())
                .map(|(key, member)| (key.clone(), member.clone()))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The published config's map as it is once the partial call's `sets` are made: a `null` takes the key away.
fn with_sets(published: Option<&Value>, sets: &Map<String, Value>) -> Value {
    let mut map = match published {
        Some(Value::Object(map)) => map.clone(),
        _ => Map::new(),
    };
    for (key, value) in sets {
        if value.is_null() {
            map.remove(key);
        } else {
            map.insert(key.clone(), value.clone());
        }
    }
    Value::Object(map)
}

/// Read the draft once, for the partial call: whether it exists, where it differs from the published config (read in
/// the same step), and the values the call quotes.
pub(crate) async fn read_draft<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    blocked: &BlockedBy,
    (id, universe): (&str, &str),
    (reads, context_values): (&[ReadRef], &ContextValues),
    sets: &Map<String, Value>,
    warnings: &mut Warnings,
) -> Draft {
    let context = ReadContext {
        experience_id: universe,
        parent_id: None,
    };
    let again = ContextRead {
        values: context_values.clone(),
        ..ContextRead::default()
    };
    let names = [blocked.draft_source.clone(), blocked.draft_against.clone()];
    let (sources, statuses) = read_sources_status(
        client, definition, id, &context, &again, None, &names, warnings,
    )
    .await;
    let draft_failure = sources.failure(&blocked.draft_source).map(str::to_owned);
    let absent = draft_failure.is_some()
        && statuses.iter().any(|(name, status)| {
            *name == blocked.draft_source && blocked.draft_absent_on.contains(status)
        });
    let drafted = |value: &dyn Fn(&ReadRef) -> Result<Value, String>| -> Vec<FreshValue> {
        reads
            .iter()
            .filter(|read| read.source == blocked.draft_source)
            .map(|read| FreshValue {
                source: read.source.clone(),
                pointer: read.pointer.clone(),
                value: value(read),
            })
            .collect()
    };
    if let (Some(reason), false) = (&draft_failure, absent) {
        return Draft {
            fresh: drafted(&|_| Err(reason.clone())),
            unpublished: Err(reason.clone()),
            absent: false,
            published: None,
            own: false,
        };
    }
    let published = sources.get(&blocked.draft_against).cloned();
    let Some(published_root) = &published else {
        let why = sources.failure(&blocked.draft_against).map_or_else(
            || format!("source `{}` was not read", blocked.draft_against),
            str::to_owned,
        );
        let why = format!("the published config could not be read: {why}");
        return Draft {
            fresh: drafted(&|_| Err(why.clone())),
            unpublished: Err(why),
            absent,
            published: None,
            own: false,
        };
    };
    if absent {
        return Draft {
            // Nothing is there to quote: the call's `omit-when-absent` fields are taken out once it is built.
            fresh: drafted(&|_| Ok(Value::String(String::new()))),
            unpublished: Ok(Vec::new()),
            absent: true,
            published,
            own: false,
        };
    }
    let Some(root) = sources.get(&blocked.draft_source) else {
        let why = format!("source `{}` was not read", blocked.draft_source);
        return Draft {
            unpublished: Err(why.clone()),
            fresh: Vec::new(),
            absent: false,
            published,
            own: false,
        };
    };
    let found = differences(blocked, root, published_root);
    let fresh = drafted(&|read| match root.pointer(&read.pointer) {
        Some(value) if !value.is_null() => Ok(value.clone()),
        _ => Err(format!(
            "the field `{}` is not in the response",
            read.pointer
        )),
    });
    let own = !found.is_empty() && exactly(blocked, root, sets).is_empty();
    Draft {
        unpublished: Ok(found),
        fresh,
        absent: false,
        published,
        own,
    }
}

/// After the partial call and before the publish: read the draft again, and check that it is what rollout's call makes
/// of the draft before it, and nothing else: with no draft before (`no_draft_before`), only the entries rollout sent
/// (`sets`, a removal as `null`) and no rules; with the whole published config before, that config as it was read
/// (`published`) with rollout's changes. `Err` is the whole message for the
/// item: the draft now holds changes that are not rollout's (or could not be read), and nothing was published.
pub(crate) async fn check_after_call<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    blocked: &BlockedBy,
    (id, universe): (&str, &str),
    (published, sets): (&Value, &Map<String, Value>),
    no_draft_before: bool,
    warnings: &mut Warnings,
) -> Result<(), String> {
    let context = ReadContext {
        experience_id: universe,
        parent_id: None,
    };
    let (sources, statuses) = read_sources_status(
        client,
        definition,
        id,
        &context,
        &ContextRead::default(),
        None,
        std::slice::from_ref(&blocked.draft_source),
        warnings,
    )
    .await;
    let what_to_do = "To go on, look at the draft in the Creator Hub: publish it there if it is right, or reset it, then run rollout again.";
    let Some(root) = sources.get(&blocked.draft_source) else {
        let reason = sources
            .failure(&blocked.draft_source)
            .unwrap_or("it was not read")
            .to_owned();
        let absent = statuses.iter().any(|(name, status)| {
            *name == blocked.draft_source && blocked.draft_absent_on.contains(status)
        });
        return Err(if absent {
            format!(
                "the draft of {id} does not exist after rollout's update of it ({reason}), so it is not what rollout sent, and nothing was published. {what_to_do}"
            )
        } else {
            format!(
                "the draft of {id} could not be read after rollout's update of it ({reason}), so rollout cannot tell whether it holds changes that are not rollout's, and nothing was published. {what_to_do}"
            )
        });
    };
    let differs: Vec<String> = blocked
        .draft_compare
        .iter()
        .filter(|compare| {
            let held = unwrapped(root.pointer(&compare.draft), compare.each.as_deref());
            let before = published.pointer(&compare.published);
            let changed = compare
                .property
                .as_ref()
                .is_some_and(|property| *property == blocked.property);
            match (no_draft_before, changed) {
                // No draft before: the PATCH made one that holds only what it sent, a removal as `null`.
                (true, true) => !held
                    .as_ref()
                    .is_some_and(|held| value_eq(held, &Value::Object(sets.clone()))),
                // No draft before: nothing else is in the draft the PATCH made.
                (true, false) => !same_config(held.as_ref(), None),
                // The whole published config before: that config with rollout's changes, a removed entry `null`
                // or absent.
                (false, true) => {
                    let held = held.as_ref().map(without_nulls);
                    let expected = without_nulls(&with_sets(before, sets));
                    !same_config(held.as_ref(), Some(&expected))
                }
                (false, false) => !same_config(held.as_ref(), before),
            }
        })
        .map(|compare| compare.draft.clone())
        .collect();
    if differs.is_empty() {
        return Ok(());
    }
    Err(format!(
        "the draft of {id} now holds changes that are not rollout's as well as rollout's (at {}): someone started a draft between rollout's read and its update, and the update merged into it. Nothing was published, and the draft is as it is. {what_to_do} {}",
        differs.join(", "),
        blocked.draft_text
    ))
}

fn add_held_note(notes: &mut Vec<Note>, reason: &str) {
    if !notes
        .iter()
        .any(|n| n.name == HELD_WRITE_NOTE && n.text == reason)
    {
        notes.push(Note {
            name: HELD_WRITE_NOTE.to_owned(),
            text: reason.to_owned(),
        });
    }
}

/// The experiment IDs a plan's changes end the block of: resources of the blocking kind that move to one of the values
/// `freed-by` names.
fn freed_ids(blocked: &BlockedBy, resources: &[ResourcePlan]) -> Vec<String> {
    resources
        .iter()
        .filter(|resource| {
            resource.kind == blocked.kind && resource.action == crate::plan::Action::Update
        })
        .filter(|resource| {
            resource.changes.iter().any(|change| {
                change.name == blocked.freed_property
                    && blocked.freed_is.iter().any(|is| value_eq(is, &change.to))
            })
        })
        .filter_map(|resource| resource.id.clone())
        .collect()
}

/// Put the item of the blocking kind that a plan's change ends the block of (a completion) before the first update of
/// this kind: apply then writes the config after the experiment has stopped.
fn order_before(blocked: &BlockedBy, resources: &mut Vec<ResourcePlan>, kind: &str) {
    let first = resources
        .iter()
        .position(|r| r.kind == kind && r.action == crate::plan::Action::Update);
    let Some(first) = first else {
        return;
    };
    let freeing: Vec<usize> = resources
        .iter()
        .enumerate()
        .filter(|(index, resource)| {
            *index > first
                && resource.kind == blocked.kind
                && resource.action == crate::plan::Action::Update
                && resource.changes.iter().any(|change| {
                    change.name == blocked.freed_property
                        && blocked.freed_is.iter().any(|is| value_eq(is, &change.to))
                })
        })
        .map(|(index, _)| index)
        .collect();
    if freeing.is_empty() {
        return;
    }
    let mut moved: Vec<ResourcePlan> = Vec::new();
    for index in freeing.iter().rev() {
        moved.push(resources.remove(*index));
    }
    moved.reverse();
    for (offset, resource) in moved.into_iter().enumerate() {
        resources.insert(first + offset, resource);
    }
}

/// The published entries a resource's change was planned against, as a map (`None` when there are none).
fn live_entries(change: &PropertyChange) -> Option<Map<String, Value>> {
    match &change.from {
        Some(Value::Object(map)) => Some(map.clone()),
        _ => None,
    }
}

/// Order the plan for what blocks, and judge each update of a blocked kind: a completion goes before the update it
/// frees, and an update that a running experiment would make Roblox refuse is made in part, with a change to a key the
/// experiment uses held ("A write that is refused while another item runs" in `docs/13`). A change that would undo the
/// winner a completion rolled out of an experiment rollout's state holds is held too, and so is the forget of that
/// experiment ("A winner a completion rolled out" in `docs/13`).
pub(crate) async fn judge_plan<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definitions: &[Definition],
    (universe, state): (&str, &State),
    resources: &mut Vec<ResourcePlan>,
    warnings: &mut Warnings,
) {
    for definition in definitions {
        let Some(blocked) = &definition.blocked_by else {
            continue;
        };
        order_before(blocked, resources, &definition.kind);
        let freed = freed_ids(blocked, resources);
        let made = completions_published(definitions, (definition, blocked), resources);
        let held = held_ids(definitions, blocked, state);
        let indexes: Vec<usize> = resources
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                r.kind == definition.kind
                    && r.action == crate::plan::Action::Update
                    && !r.changes.is_empty()
                    && r.id
                        .as_deref()
                        .is_some_and(|id| applies(definition, id).is_some())
            })
            .map(|(index, _)| index)
            .collect();
        // The winners the project's configs would undo, each with what the project asks for the key.
        let mut undone: Vec<(Kept, Value)> = Vec::new();
        // The experiments whose winners could not be judged, each with the reason the forget is held.
        let mut unjudged: Vec<(String, String)> = Vec::new();
        for index in indexes {
            let found = survey(client, definitions, blocked, (universe, &held), warnings).await;
            let (blockers, winners, closed): Judged = match found {
                Ok(list) => {
                    let closed =
                        list.cannot_tell(&|id| address_of(definitions, blocked, state, id));
                    (
                        list.blockers
                            .into_iter()
                            .filter(|b| !freed.contains(&b.id))
                            .collect(),
                        list.kept,
                        closed,
                    )
                }
                // Roblox's own refusal backs up a running experiment, but a winner it already rolled out is
                // undone with no word: with experiments of this kind in the state, nothing is sent.
                Err(why) if !held.is_empty() => (Vec::new(), Vec::new(), Some((held.clone(), why))),
                Err(why) => {
                    warnings.push(rbx_web::lenient::Warning {
                            context: format!("{} blocked-by", definition.kind),
                            pointer: String::new(),
                            expected: "the experiments that are running to be readable".to_owned(),
                            found: format!(
                                "{why}: the update is planned as if none were running, and Roblox refuses it if one is"
                            ),
                        });
                    continue;
                }
            };
            let Some(resource) = resources.get_mut(index) else {
                continue;
            };
            if let Some((ids, why)) = closed {
                let held_it = hold_unjudged(definition, blocked, resource, (&ids, &why));
                for id in &ids {
                    if !unjudged.iter().any(|(have, _)| have == id) {
                        unjudged.push((id.clone(), unjudged_forget_reason(blocked, id, &why)));
                    }
                }
                if held_it {
                    continue;
                }
                // Nothing of the entries changes, so there is nothing to hold: the rest of the item is judged as it would be
                // without the unjudged experiment (a rules change a running experiment blocks is held, with its note).
            }
            if blockers.is_empty() && winners.is_empty() {
                continue;
            }
            plan_in_part(
                client,
                (definition, blocked, universe),
                (&blockers, &winners),
                resource,
                (&mut undone, &made),
                warnings,
            )
            .await;
        }
        say_carried(definitions, (definition, blocked), resources);
        let forgets: Vec<(String, String)> = undone
            .iter()
            .map(|(winner, asked)| {
                (
                    winner.id.clone(),
                    kept_forget_reason(blocked, winner, asked),
                )
            })
            .collect();
        hold_forgets(blocked, resources, &forgets, false);
        hold_forgets(blocked, resources, &unjudged, true);
        // The forget of a finished experiment that is still offered goes only after every config of the project was read and
        // judged: the ones this judgement did not (an item with no update, or one that could not be read) are read and
        // judged now, whatever their action is.
        let candidates: Vec<String> = resources
            .iter()
            .filter(|r| {
                r.kind == blocked.kind
                    && r.action == crate::plan::Action::Remove
                    && r.notes.iter().any(|n| n.name == crate::plan::FORGET_NOTE)
            })
            .filter_map(|r| r.id.clone())
            .filter(|id| held.contains(id))
            .collect();
        let judged: Vec<ResourcePlan> = resources
            .iter()
            .filter(|r| {
                r.kind == definition.kind
                    && r.action != crate::plan::Action::Remove
                    && (r.action != crate::plan::Action::Update || r.changes.is_empty())
                    && r.id
                        .as_deref()
                        .is_some_and(|id| applies(definition, id).is_some())
            })
            .cloned()
            .collect();
        let configs: Vec<&ResourcePlan> = judged.iter().collect();
        let reasons = judge_forgets(
            client,
            definitions,
            (definition, blocked),
            (universe, state),
            (&candidates, &configs, &made),
            warnings,
        )
        .await;
        hold_forgets(blocked, resources, &reasons, true);
    }
}

/// What a survey says: the experiments that block, the winners kept, and (when the winners cannot be judged) the
/// experiments concerned and why.
type Judged = (Vec<Blocker>, Vec<Kept>, Option<(Vec<String>, String)>);

/// Hold the change to the entries (and what goes in the whole call with them) of an item whose finished experiments cannot
/// be judged: nothing is sent for them, so the project's value never goes over a winner that cannot be seen. A project that
/// does not change the entries has nothing to hold: `false`, and the item is judged as it would be without them.
fn hold_unjudged(
    definition: &Definition,
    blocked: &BlockedBy,
    resource: &mut ResourcePlan,
    (ids, why): (&[String], &str),
) -> bool {
    if !resource.changes.iter().any(|c| c.name == blocked.property) {
        return false;
    }
    let companions = whole_companions(definition, &blocked.property);
    let changes = std::mem::take(&mut resource.changes);
    for change in changes {
        if change.name == blocked.property || companions.contains(&change.name) {
            let reason = unjudged_reason(blocked, &change.name, (ids, why));
            add_held_note(&mut resource.notes, &reason);
            resource.skipped.push(Skipped {
                name: change.name,
                reason,
            });
        } else {
            resource.changes.push(change);
        }
    }
    resource.sent_with.clear();
    if resource.changes.is_empty() {
        resource.action = crate::plan::Action::None;
    } else {
        resource.sent_with = sent_values_with(definition, resource, &[]);
    }
    true
}
/// Hold the forget of each experiment whose winner the plan's change to the configs would undo, or whose winner could not
/// be judged: the experiment is only tidied up when the project holds what it rolled out. Each is an experiment ID and the
/// reason. With `only_a_forget`, a removal that is not the forget of a finished experiment (the discard of a draft, which
/// never ran and rolled out nothing) is left as it is.
fn hold_forgets(
    blocked: &BlockedBy,
    resources: &mut [ResourcePlan],
    forgets: &[(String, String)],
    only_a_forget: bool,
) {
    for (id, reason) in forgets {
        let Some(resource) = resources.iter_mut().find(|r| {
            r.kind == blocked.kind
                && r.action == crate::plan::Action::Remove
                && r.id.as_deref() == Some(id.as_str())
                && (!only_a_forget || r.notes.iter().any(|n| n.name == crate::plan::FORGET_NOTE))
        }) else {
            continue;
        };
        resource.action = crate::plan::Action::None;
        resource
            .notes
            .retain(|n| n.name != crate::plan::FORGET_NOTE);
        add_held_note(&mut resource.notes, reason);
        resource.skipped.push(Skipped {
            name: "(remove)".to_owned(),
            reason: reason.clone(),
        });
    }
}

/// Change a resource's plan: with a running experiment, into the partial update (the entries that change, held ones
/// left out, the rest held); with only a winner to keep, the whole call with the winner's key as Roblox has it.
async fn plan_in_part<T: Transport, C: Clock>(
    client: &Client<T, C>,
    (definition, blocked, universe): (&Definition, &BlockedBy, &str),
    (blockers, winners): (&[Blocker], &[Kept]),
    resource: &mut ResourcePlan,
    (undone, made): (&mut Vec<(Kept, Value)>, &[Published]),
    warnings: &mut Warnings,
) {
    let id = resource.id.clone().unwrap_or_default();
    let partial = !blockers.is_empty();
    let changes = std::mem::take(&mut resource.changes);
    let mut kept: Vec<PropertyChange> = Vec::new();
    let mut holds: Vec<(String, String)> = Vec::new();
    // What a whole call sends for the property when a key of it is held: the companions of another change take this.
    let mut safe: Vec<(String, Value)> = Vec::new();
    for change in changes {
        if change.name != blocked.property {
            let carried = !partial
                || update_targets_in(
                    definition,
                    &[(change.name.clone(), change.to.clone())],
                    true,
                )
                .is_ok_and(|(targets, _)| !targets.is_empty());
            if carried {
                kept.push(change);
            } else {
                holds.push((
                    change.name.clone(),
                    held_property_reason(blocked, &change.name, blockers),
                ));
            }
            continue;
        }
        let desired = resource
            .desired
            .iter()
            .find(|(name, _)| *name == blocked.property)
            .and_then(|(_, value)| value.as_object());
        let Some(desired) = desired else {
            kept.push(change);
            continue;
        };
        // A completion in this plan goes first, so the winners are judged against the map once it has published.
        let live = after_completions(live_entries(&change), &id, made);
        let shaped = shape(desired, live.as_ref(), (blockers, winners));
        for (key, users) in &shaped.held {
            holds.push((
                blocked.property.clone(),
                held_key_reason(blocked, &blocked.property, key, users),
            ));
        }
        for (key, undoing, asked) in &shaped.kept_held {
            holds.push((
                blocked.property.clone(),
                kept_key_reason(blocked, &blocked.property, (key, undoing, asked)),
            ));
            for winner in undoing {
                if !undone.iter().any(|(have, _)| have == winner) {
                    undone.push((winner.clone(), asked.clone()));
                }
            }
        }
        // A key the read lacks that a winner was published at: not judged as free, held, and the experiment's forget is
        // not (the project takes the experiment out to change the key).
        for (key, winners_here, asked) in &shaped.unseen {
            holds.push((
                blocked.property.clone(),
                unseen_key_reason(blocked, &blocked.property, (key, winners_here, asked)),
            ));
        }
        if !partial {
            // Nothing runs: the whole call goes with every key the project asks for, except that a key that would undo
            // a winner stays as Roblox has it. Whatever else goes in that call takes the same map.
            let key_held = !shaped.kept_held.is_empty() || !shaped.unseen.is_empty();
            if key_held {
                safe.push((
                    blocked.property.clone(),
                    Value::Object(shaped.whole.clone()),
                ));
            }
            if !shaped.sets.is_empty() {
                kept.push(PropertyChange {
                    name: change.name,
                    from: change.from,
                    to: Value::Object(shaped.whole),
                    note: (!shaped.kept_held.is_empty()).then(|| {
                        "sent whole, with the winner's value kept for the key held below".to_owned()
                    }),
                });
            }
            continue;
        }
        if shaped.sets.is_empty() {
            continue;
        }
        let draft = read_draft(
            client,
            definition,
            blocked,
            (&id, universe),
            (&[], &Vec::new()),
            &shaped.sets,
            warnings,
        )
        .await;
        if let Some(reason) = draft_reason(blocked, &id, &draft) {
            holds.push((blocked.property.clone(), reason));
            continue;
        }
        resource.notes.push(Note {
            name: blocked.property.clone(),
            text: partial_note(blocked, blockers, &shaped.sets),
        });
        if draft.own {
            resource.notes.push(Note {
                name: blocked.property.clone(),
                text: own_draft_note(&id),
            });
        }
        kept.push(PropertyChange {
            name: change.name,
            from: (!shaped.from.is_empty()).then(|| Value::Object(shaped.from)),
            to: Value::Object(shaped.sets),
            note: Some("sent in part: only these entries".to_owned()),
        });
    }
    for (name, reason) in holds {
        add_held_note(&mut resource.notes, &reason);
        resource.skipped.push(Skipped { name, reason });
    }
    resource.changes = kept;
    resource.sent_with.clear();
    if resource.changes.is_empty() {
        resource.action = crate::plan::Action::None;
    } else if !partial {
        // The whole call carries what it always did; the plan keeps saying so.
        resource.sent_with = sent_values_with(definition, resource, &safe);
    }
}

/// What the plan says of a draft that holds exactly rollout's change.
pub(crate) fn own_draft_note(id: &str) -> String {
    format!(
        "a draft holding exactly this change is pending on {id}, perhaps left by an earlier run whose publish failed; it is published with the update, so nothing of anyone else's goes with it"
    )
}

/// The first sentence of a hold, for a message that says which holds changed.
fn first_sentence(reason: &str) -> &str {
    reason
        .split_once(". ")
        .map_or(reason, |(first, _)| first)
        .trim_end_matches('.')
}

/// What changed between the holds of the plan the person approved and the holds the judgement just before the call
/// finds. `None` when the plan held nothing of the item (nothing was approved as held) or the holds are the same;
/// otherwise the whole message for the item: nothing is sent for it, so that a key the person was told is held is never
/// sent, and nothing the plan did not show is sent in its place ("A plan's hold that changed by apply" in `docs/13`).
pub(crate) fn changed_since_plan(planned: &[String], now: &[String]) -> Option<String> {
    if planned.is_empty() {
        return None;
    }
    let gone: Vec<&str> = planned
        .iter()
        .filter(|reason| !now.contains(reason))
        .map(|reason| first_sentence(reason))
        .collect();
    let new: Vec<&str> = now
        .iter()
        .filter(|reason| !planned.contains(reason))
        .map(|reason| first_sentence(reason))
        .collect();
    if gone.is_empty() && new.is_empty() {
        return None;
    }
    let mut what: Vec<String> = Vec::new();
    for reason in gone {
        what.push(format!("no longer held: {reason}"));
    }
    for reason in new {
        what.push(format!("now held: {reason}"));
    }
    Some(format!(
        "changed on Roblox since the plan ({}); run plan again. The plan held part of this item, so nothing was sent for it: what is held now is not what was approved.",
        what.join("; ")
    ))
}

/// An entry a completion made earlier in this apply published to the map ("A write that is refused while another item
/// runs" in `docs/13`): Roblox set the key to the winner's value, whatever the plan read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Made {
    /// The kind and label of the item that holds the map, and the property that is the map.
    pub kind: String,
    pub label: String,
    pub property: String,
    pub key: String,
    /// The winner's value; `None` for a variant with none of its own, which publishes nothing to compare.
    pub value: Option<Value>,
    /// The completion, as the address of the item that was completed.
    pub by: String,
}

/// A key of the map that no write may change from what Roblox holds, and why.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Protection {
    pub key: String,
    pub why: String,
    /// A completion made in this apply published this value here: the fresh read must show it before anything is sent.
    pub shows: Option<(String, Value)>,
}

/// The keys a write to the map must leave as Roblox has them, from the read just before it: each key a running experiment
/// uses, each key that holds the value a kept winner rolled out, and each key a completion made earlier in this apply
/// published.
pub(crate) fn protections(
    (blockers, winners, made): (&[Blocker], &[Kept], &[&Made]),
    fresh: &Map<String, Value>,
) -> Vec<Protection> {
    let mut out: Vec<Protection> = Vec::new();
    for blocker in blockers {
        for key in &blocker.keys {
            out.push(Protection {
                key: key.clone(),
                why: format!("running experiment {} uses it", blocker.label()),
                shows: None,
            });
        }
    }
    for winner in winners {
        if fresh
            .get(&winner.key)
            .is_some_and(|have| value_eq(have, &winner.value))
        {
            out.push(Protection {
                key: winner.key.clone(),
                why: format!(
                    "the completion of experiment {} rolled out its winner there",
                    winner.label()
                ),
                shows: None,
            });
        }
    }
    for made in made {
        // A publication with no value (a baseline winner, which "defers to the one published") puts nothing in the map:
        // there is nothing to keep, and nothing for the read to show.
        if made.value.is_none() {
            continue;
        }
        out.push(Protection {
            key: made.key.clone(),
            why: format!("the completion of {} in this run published it", made.by),
            shows: made.value.clone().map(|value| (made.by.clone(), value)),
        });
    }
    out
}

/// Every key as protected, for a write whose protection cannot be told (an experiment's winner or a list that cannot be
/// judged): the map must go as Roblox has it, `why` being the reason.
pub(crate) fn everything_protected(
    fresh: &Map<String, Value>,
    sent: Option<&Value>,
    why: &str,
) -> Vec<Protection> {
    let mut keys: Vec<String> = fresh.keys().cloned().collect();
    if let Some(Value::Object(map)) = sent {
        for key in map.keys() {
            if !keys.contains(key) {
                keys.push(key.clone());
            }
        }
    }
    keys.into_iter()
        .map(|key| Protection {
            key,
            why: why.to_owned(),
            shows: None,
        })
        .collect()
}

/// What the guard just before a write to the map found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Guarded {
    /// No protected key is sent with another value than Roblox's.
    Clear,
    /// A completion made in this apply is not seen in the read yet: the item is held for this run.
    Held(String),
    /// The body would put another value over a protected key: nothing is sent, and the item fails with this.
    Breaks(String),
}

fn shown(value: Option<&Value>) -> String {
    value.map_or_else(
        || "no entry".to_owned(),
        |value| serde_json::to_string(value).unwrap_or_default(),
    )
}

/// The last judgement before a write that carries the map: for every protected key, the value the body sends (its absence
/// from a whole call, or a `null`, is a removal) must be what `fresh` holds, and a completion made in this apply must be
/// seen in `fresh`. `sent` is the map as the body carries it (`None` when the body has none); `whole` says the call
/// replaces everything, so a key it lacks is taken away, where a partial call leaves a key it lacks as it is.
pub(crate) fn guard_entries(
    protected: &[Protection],
    fresh: &Map<String, Value>,
    (sent, whole): (Option<&Value>, bool),
    id: &str,
) -> Guarded {
    let mut not_yet: Vec<String> = Vec::new();
    for protection in protected {
        if let Some((by, wanted)) = &protection.shows {
            let have = fresh.get(&protection.key).filter(|v| !v.is_null());
            if !have.is_some_and(|have| value_eq(have, wanted)) {
                not_yet.push(format!(
                    "the completion of {by} is not yet seen on Roblox: {} is {} there and the winner's value is {}",
                    protection.key,
                    shown(have),
                    shown(Some(wanted))
                ));
            }
        }
    }
    if !not_yet.is_empty() {
        return Guarded::Held(format!(
            "held: {}; nothing was sent for {id}; run again.",
            not_yet.join("; ")
        ));
    }
    let broken = broken_keys(protected, fresh, (sent, whole));
    if broken.is_empty() {
        return Guarded::Clear;
    }
    Guarded::Breaks(format!(
        "the write to {id} would have sent {}; nothing was sent. Roblox's value stands for a key a running experiment uses or a winner a completion rolled out; run plan again to see what the project holds.",
        broken.join("; and ")
    ))
}

/// The keys a finished experiment's winner was published at that the fresh read lacks and the body would send with a value:
/// each is not judged as free (round 52), so the write is held. A partial call that does not name the key, or names it
/// `null`, sends nothing for it. Each is the key, the winners published there, and what the body sends for it.
pub(crate) fn unseen_winner_keys(
    winners: &[Kept],
    fresh: &Map<String, Value>,
    sent: Option<&Value>,
) -> Vec<(String, Vec<Kept>, Value)> {
    let Some(sent_map) = sent.and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut out: Vec<(String, Vec<Kept>, Value)> = Vec::new();
    for winner in winners {
        if fresh.get(&winner.key).is_some_and(|have| !have.is_null()) {
            continue;
        }
        let Some(asked) = sent_map.get(&winner.key).filter(|value| !value.is_null()) else {
            continue;
        };
        match out.iter_mut().find(|(key, _, _)| *key == winner.key) {
            Some((_, found, _)) => found.push(winner.clone()),
            None => out.push((winner.key.clone(), vec![winner.clone()], asked.clone())),
        }
    }
    out
}

/// The keys a finished experiment's winner was published at that the fresh read lacks, and a whole call's body leaves out
/// (absent or `null`), where the project does not ask for that: `asked` is the project's map of entries (`None` when it sets
/// none), and a key it lacks or names `null` is one it asks to be gone. A key the body sets is `unseen_winner_keys`'s.
/// Each is the key and the winners published there.
pub(crate) fn lost_winner_keys(
    winners: &[Kept],
    fresh: &Map<String, Value>,
    sent: Option<&Value>,
    asked: Option<&Map<String, Value>>,
) -> Vec<(String, Vec<Kept>)> {
    let sent_map = sent.and_then(Value::as_object);
    let mut out: Vec<(String, Vec<Kept>)> = Vec::new();
    for winner in winners {
        if fresh.get(&winner.key).is_some_and(|have| !have.is_null()) {
            continue;
        }
        if sent_map
            .and_then(|map| map.get(&winner.key))
            .is_some_and(|value| !value.is_null())
        {
            continue;
        }
        if asked.is_some_and(|map| map.get(&winner.key).is_none_or(Value::is_null)) {
            continue;
        }
        match out.iter_mut().find(|(key, _)| *key == winner.key) {
            Some((_, found)) => found.push(winner.clone()),
            None => out.push((winner.key.clone(), vec![winner.clone()])),
        }
    }
    out
}

/// Each protected key the body would send with another value than `fresh` holds, as a clause saying so (`key (why) as
/// the value where Roblox has the other`). A key a partial call does not name is left as it is.
pub(crate) fn broken_keys(
    protected: &[Protection],
    fresh: &Map<String, Value>,
    (sent, whole): (Option<&Value>, bool),
) -> Vec<String> {
    let sent_map = sent.and_then(Value::as_object);
    let mut broken: Vec<String> = Vec::new();
    for protection in protected {
        let in_body = sent_map.and_then(|map| map.get(&protection.key));
        // A partial call that does not name the key leaves it as it is.
        if in_body.is_none() && !whole {
            continue;
        }
        let sends = in_body.filter(|value| !value.is_null());
        let has = fresh.get(&protection.key).filter(|value| !value.is_null());
        let same = match (sends, has) {
            (None, None) => true,
            (Some(sends), Some(has)) => value_eq(sends, has),
            _ => false,
        };
        if !same {
            broken.push(format!(
                "{} ({}) as {} where Roblox has {}",
                protection.key,
                protection.why,
                shown(sends),
                shown(has)
            ));
        }
    }
    broken
}

/// The keys of a whole call's body whose value comes from Roblox and not from the project, and differs from `fresh`, the last
/// read of the map before the call. A key's value is the project's when the project sets it and the body sends what it sets;
/// any other value in the body (a key held for a kept winner or a running experiment, a key the project sets that the body
/// leaves out because the read lacks it, every key of a map the project does not manage) is what an earlier read showed, and
/// must be what `fresh` shows: a change made on Roblox since is not in the body, and the overwrite would take it away
/// ("The guard before every config write" in `docs/13`). `sent` is the map as the body carries it (`None` when it carries
/// none, which is nothing to compare), `asked` the project's map of entries (`None` when it sets none, so the whole map is
/// Roblox's). A key the project asks to be gone (absent or `null`) that the body leaves out is the project's.
pub(crate) fn body_differs_from_read(
    sent: Option<&Value>,
    asked: Option<&Map<String, Value>>,
    fresh: &Map<String, Value>,
) -> Vec<String> {
    let Some(sent_map) = sent.and_then(Value::as_object) else {
        return Vec::new();
    };
    let present = |value: Option<&Value>| value.filter(|value| !value.is_null()).cloned();
    let mut keys: Vec<&String> = sent_map.keys().collect();
    match asked {
        Some(asked) => keys.extend(asked.keys().filter(|key| !sent_map.contains_key(*key))),
        None => keys.extend(fresh.keys().filter(|key| !sent_map.contains_key(*key))),
    }
    let mut differs: Vec<String> = Vec::new();
    for key in keys {
        let body = present(sent_map.get(key));
        if let Some(asked) = asked {
            let wanted = present(asked.get(key));
            let project_s = match (&body, &wanted) {
                (Some(body), Some(wanted)) => value_eq(body, wanted),
                // The project asks for the key to be gone, and the body leaves it out.
                (None, None) => true,
                _ => false,
            };
            if project_s {
                continue;
            }
        }
        let has = present(fresh.get(key));
        let same = match (&body, &has) {
            (None, None) => true,
            (Some(body), Some(has)) => value_eq(body, has),
            _ => false,
        };
        if !same {
            differs.push(key.clone());
        }
    }
    differs
}

/// What a completion in this plan publishes into a config's map: the label of the config, the address of the experiment that
/// is completed, the key and the value it sets there (`None` for a variant with none of its own, which publishes nothing).
pub(crate) type Published = (String, String, String, Option<Value>);

/// What the completions in this plan publish to the map `blocked` names, by the label of the item that holds it. A completion
/// the plan holds has no change left, and publishes nothing.
pub(crate) fn completions_published(
    definitions: &[Definition],
    (definition, blocked): (&Definition, &BlockedBy),
    resources: &[ResourcePlan],
) -> Vec<Published> {
    let mut published: Vec<Published> = Vec::new();
    let Some(other) = definitions.iter().find(|d| d.kind == blocked.kind) else {
        return published;
    };
    for resource in resources {
        if resource.kind != blocked.kind || resource.action != crate::plan::Action::Update {
            continue;
        }
        for change in &resource.changes {
            for found in crate::plan::publications(
                other,
                (&change.name, &change.to),
                (&resource.desired, &resource.live),
            ) {
                if found.publishes.kind == definition.kind
                    && found.publishes.property == blocked.property
                {
                    published.push((
                        found.publishes.label,
                        resource.address.clone(),
                        found.key,
                        found.value,
                    ));
                }
            }
        }
    }
    published
}

/// The map as it will be once the completions of this plan have gone: `live`, with each value a completion publishes to the
/// config `label` at its key. A winner kept at a key such a completion publishes at is judged against that value, which the
/// config holds when the update is made (the completion goes first), and not against the value the plan read.
fn after_completions(
    live: Option<Map<String, Value>>,
    label: &str,
    made: &[Published],
) -> Option<Map<String, Value>> {
    let mut live = live;
    for (config, _, key, value) in made {
        if let (true, Some(value)) = (config == label, value) {
            live.get_or_insert_with(Map::new)
                .insert(key.clone(), value.clone());
        }
    }
    live
}

/// Say, for each update of the blocked kind whose whole call carries the entries without the project setting them (a
/// config managed for its rules only), that the call carries them as Roblox has them just before it, and what a completion
/// in the same plan publishes into them: the plan read is not what is sent.
fn say_carried(
    definitions: &[Definition],
    (definition, blocked): (&Definition, &BlockedBy),
    resources: &mut [ResourcePlan],
) {
    let published = completions_published(definitions, (definition, blocked), resources);
    for resource in resources.iter_mut() {
        if resource.kind != definition.kind
            || resource.action != crate::plan::Action::Update
            || resource
                .id
                .as_deref()
                .is_none_or(|id| applies(definition, id).is_none())
        {
            continue;
        }
        let carried = resource.sent_with.iter().any(|(_, along)| {
            along.iter().any(|with| {
                with.name == blocked.property && with.from == crate::companions::Origin::Roblox
            })
        });
        if !carried {
            continue;
        }
        let id = resource.id.clone().unwrap_or_default();
        let mut text = format!(
            "{} is not set by the project, so the call carries it as Roblox has it just before the call, read then and not as this plan read it",
            blocked.property
        );
        for (label, by, key, value) in &published {
            if *label != id {
                continue;
            }
            match value {
                Some(value) => text.push_str(&format!(
                    "; completing {by} publishes {key} = {} into it, and the call is held for this run until the read shows that value",
                    serde_json::to_string(value).unwrap_or_default()
                )),
                None => text.push_str(&format!(
                    "; completing {by} publishes nothing for {key} (the variant has no value of its own)"
                )),
            }
        }
        resource.notes.push(Note {
            name: blocked.property.clone(),
            text,
        });
    }
}

/// Why the forget of a finished experiment is held when a config of the project that `blocked-by` applies to was not read and
/// judged in this run: the project's configs may undo the winner the experiment rolled out, and rollout cannot tell.
pub(crate) fn unread_forget_reason(
    blocked: &BlockedBy,
    id: &str,
    address: &str,
    why: &str,
) -> String {
    let text = blocked.kept.as_ref().map_or("", |kept| kept.text.as_str());
    format!(
        "held: experiment {id} is not forgotten, because {address} was not read and judged in this run ({why}), so rollout cannot tell whether the project's configs would undo the winner the experiment rolled out: forgetting it now could leave the next run to put the project's value over the winner; nothing is sent; run again when Roblox answers. {text}"
    )
}

/// What a config's published entries read as, for judging a winner: the map (an empty one for a read that shows none), or
/// why the config was not read and judged: it could not be read, the read was doubted, or it was believed absent, which a
/// finished experiment's winner (published there before the experiment could use its key) contradicts.
async fn read_entries<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    blocked: &BlockedBy,
    (universe, label, address): (&str, &str, &str),
    warnings: &mut Warnings,
) -> Result<Map<String, Value>, String> {
    let Some(property) = definition.property(&blocked.property) else {
        return Err(format!(
            "the definition has no property `{}`",
            blocked.property
        ));
    };
    let names = sources_needed(definition, Some(&[blocked.property.as_str()]));
    let context = ReadContext {
        experience_id: universe,
        parent_id: (definition.parent.as_deref() == Some("experience")).then_some(universe),
    };
    let (sources, statuses) = read_sources_status(
        client,
        definition,
        label,
        &context,
        &ContextRead::default(),
        None,
        &names,
        warnings,
    )
    .await;
    if let Some(source) = crate::plan::identifying_source(definition) {
        if let Some(doubt) = sources.absence_doubt(source) {
            return Err(crate::plan::absent_doubt_reason(address, doubt));
        }
        if statuses
            .iter()
            .any(|(name, status)| name == source && *status == 404)
        {
            return Err(format!(
                "Roblox answered 404 for {address} and its revision list agrees, but a finished experiment's winner was published there, so the answer contradicts what rollout's state holds"
            ));
        }
        if let Some(why) = sources.failure(source) {
            return Err(format!("it could not be read: {why}"));
        }
    }
    match observe_property(
        &blocked.property,
        property,
        &sources,
        address,
        &mut Warnings::new(),
    ) {
        rollout_resources::Observed::Known(Value::Object(map)) => Ok(map),
        rollout_resources::Observed::Known(Value::Null) | rollout_resources::Observed::Absent => {
            Ok(Map::new())
        }
        _ => Err(format!("its {} could not be read", blocked.property)),
    }
}

/// The experiments among `ids` (finished ones rollout's state holds, each about to be forgotten) whose forget is held, each
/// with the reason: the forget goes only after every config of the project that `blocked-by` applies to (`configs`, the ones
/// the plan's own judgement did not already judge) was read and judged in this run, whatever its action is. A config is
/// judged when the winner is kept by the project's value, or the project leaves the key out and the config has no value
/// there. The forget is held when a config could not be read, was doubted, or was believed absent, when the experiment's
/// outcome could not be told, and when a config would undo the winner ("A finished experiment is forgotten once its configs
/// are judged" in `docs/13`). An experiment that rolled out no winner needs no config judged.
pub(crate) async fn judge_forgets<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definitions: &[Definition],
    (definition, blocked): (&Definition, &BlockedBy),
    (universe, state): (&str, &State),
    (ids, configs, made): (&[String], &[&ResourcePlan], &[Published]),
    warnings: &mut Warnings,
) -> Vec<(String, String)> {
    if ids.is_empty() || configs.is_empty() || blocked.kept.is_none() {
        return Vec::new();
    }
    let held = held_ids(definitions, blocked, state);
    let surveyed = match survey(client, definitions, blocked, (universe, &held), warnings).await {
        Ok(surveyed) => surveyed,
        Err(why) => {
            return ids
                .iter()
                .map(|id| (id.clone(), unjudged_forget_reason(blocked, id, &why)))
                .collect();
        }
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for id in ids {
        if let Some(unjudged) = surveyed.unjudged.iter().find(|u| u.id == *id) {
            out.push((
                id.clone(),
                unjudged_forget_reason(blocked, id, &unjudged.why),
            ));
        }
    }
    let concerned: Vec<&String> = ids
        .iter()
        .filter(|id| {
            !out.iter().any(|(held, _)| held == *id) && surveyed.kept.iter().any(|w| w.id == **id)
        })
        .collect();
    if concerned.is_empty() {
        return out;
    }
    let mut reads: Vec<Result<Map<String, Value>, String>> = Vec::new();
    for config in configs {
        let read = match config.id.as_deref() {
            Some(label) => {
                read_entries(
                    client,
                    definition,
                    blocked,
                    (universe, label, &config.address),
                    warnings,
                )
                .await
            }
            None => Err("the plan has no ID for it".to_owned()),
        };
        reads.push(read);
    }
    for id in concerned {
        let reason = configs.iter().zip(&reads).find_map(|(config, read)| {
            let live = match read {
                Ok(live) => live,
                Err(why) => {
                    return Some(unread_forget_reason(blocked, id, &config.address, why));
                }
            };
            // The completions of this plan go first: the config holds what they publish once they have gone.
            let live =
                &after_completions(Some(live.clone()), config.id.as_deref().unwrap_or(""), made)
                    .unwrap_or_default();
            // A project that sets no `entries` carries them whole, as Roblox has them, so it cannot undo a winner
            // ("A finished experiment is forgotten once its configs are judged" in `docs/13`).
            let asked_map = config
                .desired
                .iter()
                .find(|(name, _)| *name == blocked.property)
                .and_then(|(_, value)| value.as_object())?;
            // Judged as the config's own update is (`shape`): a possible winner counts only where the live config holds its
            // value at its key, and it is undone when the project would put another value there, or take the key away.
            surveyed
                .kept
                .iter()
                .filter(|winner| winner.id == *id)
                .find_map(|winner| {
                    let held = live
                        .get(&winner.key)
                        .is_some_and(|have| value_eq(have, &winner.value));
                    let asked = asked_map.get(&winner.key).cloned().unwrap_or(Value::Null);
                    (held && !value_eq(&asked, &winner.value))
                        .then(|| kept_forget_reason(blocked, winner, &asked))
                })
        });
        if let Some(reason) = reason {
            out.push((id.clone(), reason));
        }
    }
    out
}
