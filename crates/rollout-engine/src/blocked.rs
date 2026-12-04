//! A write that Roblox refuses while another item runs ("A write that is refused while another item runs" in
//! `docs/13`): a config repository cannot be overwritten while an in-game config experiment uses one of its keys, but a
//! partial update of the keys it does not use is accepted.
//!
//! What blocks, which entries it uses, which call is made instead and what is checked first are all data (`blocked-by`
//! in the kind's definition). This module reads the blocking items, shapes a change into the partial one, and reads the
//! draft the partial call merges into. The plan and the apply both use it, so they say the same.

use rollout_client::Client;
use rollout_http::{Clock, Transport};
use rollout_lenient::Warnings;
use rollout_resources::{
    BlockedBy, ContextValues, Definition, FreshValue, ReadRef, observe_property, sources_needed,
    update_targets_in, value_eq,
};
use serde_json::{Map, Value};

use crate::plan::{HELD_WRITE_NOTE, Note, PropertyChange, ResourcePlan, Skipped, name_list};
use crate::reader::{
    ContextRead, ReadContext, list_items_whole, read_sources, read_sources_status,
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

/// The experiments Roblox lists as running (whether or not the project manages them) that use at least one key, each
/// with its keys. `Ok` with none when the other kind has no definition here. `Err` says why Roblox's answer could not
/// be read: the caller then goes on as it did before, with the whole call, which Roblox refuses with its own message.
pub(crate) async fn running<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definitions: &[Definition],
    blocked: &BlockedBy,
    universe: &str,
    warnings: &mut Warnings,
) -> Result<Vec<Blocker>, String> {
    let Some(other) = definitions.iter().find(|d| d.kind == blocked.kind) else {
        return Ok(Vec::new());
    };
    let context = ReadContext {
        experience_id: universe,
        parent_id: (other.parent.as_deref() == Some("experience")).then_some(universe),
    };
    let rows = list_items_whole(client, other, &context, &ContextRead::default(), warnings)
        .await
        .map_err(|e| e.to_string())?;
    let mut wanted: Vec<&str> = blocked.uses_from.iter().map(String::as_str).collect();
    if other.property("name").is_some() {
        wanted.push("name");
    }
    let names = sources_needed(other, Some(&wanted));
    let mut out = Vec::new();
    for row in rows {
        let at = row.item.pointer(&blocked.running_at);
        let is_running = at
            .and_then(Value::as_str)
            .is_some_and(|state| blocked.running_is.iter().any(|is| is == state));
        if !is_running {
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
        let mut keys: Vec<String> = Vec::new();
        for property in &blocked.uses_from {
            let Some(def) = other.property(property) else {
                continue;
            };
            match observe_property(property, def, &sources, &place, warnings) {
                rollout_resources::Observed::Known(Value::Array(elements)) => {
                    for element in &elements {
                        if let Some(key) = element
                            .pointer(&blocked.uses_key)
                            .and_then(Value::as_str)
                            .filter(|key| !key.is_empty())
                            && !keys.iter().any(|have| have == key)
                        {
                            keys.push(key.to_owned());
                        }
                    }
                }
                rollout_resources::Observed::Known(Value::Null)
                | rollout_resources::Observed::Absent => {}
                _ => {
                    return Err(format!(
                        "experiment {} is running, and its {property} could not be read",
                        row.id
                    ));
                }
            }
        }
        if keys.is_empty() {
            continue;
        }
        let name = other.property("name").and_then(|def| {
            match observe_property("name", def, &sources, &place, &mut Warnings::new()) {
                rollout_resources::Observed::Known(Value::String(name)) => Some(name),
                _ => None,
            }
        });
        out.push(Blocker {
            id: row.id.clone(),
            name,
            keys,
        });
    }
    Ok(out)
}

/// A change to a map in part: what is sent, what the live entries were for those keys, what the map reads as once it
/// is made, and the changed keys the experiments hold.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shaped {
    /// The entries to send: a new or changed one with its value, a removed one as `null`.
    pub sets: Map<String, Value>,
    /// What the live map has for the keys in `sets` that it has.
    pub from: Map<String, Value>,
    /// The map as the read should show it afterwards: the project's, with each held key as Roblox has it.
    pub expected: Value,
    /// A changed key a blocker uses, with the labels of the experiments that use it.
    pub held: Vec<(String, Vec<String>)>,
}

/// The project's entries against the live ones, as a partial update: the project's map is the whole map (the overwrite
/// replaced everything), so a key it lacks is taken away, sent as `null`. A changed key that a blocker uses is held.
pub(crate) fn shape(
    desired: &Map<String, Value>,
    live: Option<&Map<String, Value>>,
    blockers: &[Blocker],
) -> Shaped {
    let mut sets = Map::new();
    let mut from = Map::new();
    let mut expected = desired.clone();
    let mut held: Vec<(String, Vec<String>)> = Vec::new();
    let mut changes: Vec<(&String, Option<&Value>, Value)> = Vec::new();
    for (key, value) in desired {
        let had = live.and_then(|map| map.get(key));
        if !had.is_some_and(|had| value_eq(had, value)) {
            changes.push((key, had, value.clone()));
        }
    }
    for (key, had) in live.into_iter().flatten() {
        if !desired.contains_key(key) {
            changes.push((key, Some(had), Value::Null));
        }
    }
    for (key, had, value) in changes {
        let users: Vec<String> = blockers
            .iter()
            .filter(|blocker| blocker.keys.iter().any(|used| used == key))
            .map(Blocker::label)
            .collect();
        if users.is_empty() {
            if let Some(had) = had {
                from.insert(key.clone(), had.clone());
            }
            if value.is_null() {
                expected.remove(key);
            }
            sets.insert(key.clone(), value);
        } else {
            match had {
                Some(had) => {
                    expected.insert(key.clone(), had.clone());
                }
                None => {
                    expected.remove(key);
                }
            }
            held.push((key.clone(), users));
        }
    }
    Shaped {
        sets,
        from,
        expected: Value::Object(expected),
        held,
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
        Ok(found) if found.is_empty() => None,
        Ok(found) => Some(format!(
            "held: the draft of {id} exists and is not the whole published config (it differs at {}), so it may hold changes that are not published: a partial update merges into it and the publish would publish them too, so nothing is sent until the draft is published or reset in the Creator Hub. A draft made by a PATCH holds only the entries it touched, so a draft with fewer entries than the published config cannot be told from an overwrite that dropped some. {}",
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
    id: &str,
    universe: &str,
    (reads, context_values): (&[ReadRef], &ContextValues),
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
        };
    };
    if absent {
        return Draft {
            // Nothing is there to quote: the call's `omit-when-absent` fields are taken out once it is built.
            fresh: drafted(&|_| Ok(Value::String(String::new()))),
            unpublished: Ok(Vec::new()),
            absent: true,
            published,
        };
    }
    let Some(root) = sources.get(&blocked.draft_source) else {
        let why = format!("source `{}` was not read", blocked.draft_source);
        return Draft {
            unpublished: Err(why.clone()),
            fresh: Vec::new(),
            absent: false,
            published,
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
    Draft {
        unpublished: Ok(found),
        fresh,
        absent: false,
        published,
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
/// experiment uses held ("A write that is refused while another item runs" in `docs/13`).
pub(crate) async fn judge_plan<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definitions: &[Definition],
    universe: &str,
    resources: &mut Vec<ResourcePlan>,
    warnings: &mut Warnings,
) {
    for definition in definitions {
        let Some(blocked) = &definition.blocked_by else {
            continue;
        };
        order_before(blocked, resources, &definition.kind);
        let freed = freed_ids(blocked, resources);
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
        for index in indexes {
            let found = running(client, definitions, blocked, universe, warnings).await;
            let blockers: Vec<Blocker> = match found {
                Ok(list) => list
                    .into_iter()
                    .filter(|b| !freed.contains(&b.id))
                    .collect(),
                Err(why) => {
                    warnings.push(rollout_lenient::Warning {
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
            if blockers.is_empty() {
                continue;
            }
            let Some(resource) = resources.get_mut(index) else {
                continue;
            };
            plan_in_part(
                client, definition, blocked, universe, &blockers, resource, warnings,
            )
            .await;
        }
    }
}

/// Change a resource's plan into the partial update: the entries that change (held ones left out), the rest held.
async fn plan_in_part<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    blocked: &BlockedBy,
    universe: &str,
    blockers: &[Blocker],
    resource: &mut ResourcePlan,
    warnings: &mut Warnings,
) {
    let id = resource.id.clone().unwrap_or_default();
    let changes = std::mem::take(&mut resource.changes);
    let mut kept: Vec<PropertyChange> = Vec::new();
    let mut holds: Vec<(String, String)> = Vec::new();
    for change in changes {
        if change.name != blocked.property {
            let carried = update_targets_in(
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
        let live = live_entries(&change);
        let shaped = shape(desired, live.as_ref(), blockers);
        for (key, users) in &shaped.held {
            holds.push((
                blocked.property.clone(),
                held_key_reason(blocked, &blocked.property, key, users),
            ));
        }
        if shaped.sets.is_empty() {
            continue;
        }
        let draft = read_draft(
            client,
            definition,
            blocked,
            &id,
            universe,
            (&[], &Vec::new()),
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
    }
}
