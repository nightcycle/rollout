//! A kind that is only observed: a report of what Roblox lists, read by the plan and by import
//! ("A kind that is only observed" in `docs/13`).
//!
//! Nothing here writes. The plan shows the newest items and a count, and import binds the items shown (so that
//! `rollout outputs` lists them) without writing any to `rollout.yml`. A read is bounded (`observed.pages`), and one
//! that is not whole says so: the count is "at least" what was read.

use std::collections::BTreeSet;

use rbx_web::client::Client;
use rbx_web::http::{Clock, Transport};
use rbx_web::lenient::Warnings;
use rollout_resources::{
    Definition, Observed, Sources, instant_key, observe, scope_values, suggest_label,
};
use rollout_state::State;
use serde_json::Value;

use crate::project::OBSERVE_KEY;

use crate::reader::{
    ContextRead, EngineError, ListRead, LiveItem, ReadContext, Shortfall, list_read_per_scope,
    read_context_full,
};

/// What was found of an observed kind for one value of its list's scope (an asset's versions), or for the
/// whole list when it has no scope.
#[derive(Debug, Clone, PartialEq)]
pub struct Observation {
    /// The section, such as `assetVersions`.
    pub section: String,
    pub kind: String,
    /// The property and the value the list was made for (`asset`, `123`), or `None` for a list with no scope.
    pub place: Option<(String, String)>,
    /// How many items Roblox listed here, those not shown included.
    pub total: usize,
    /// The newest items, as many as the definition says to show, in the order shown.
    pub shown: Vec<ObservedItem>,
    /// Every item read, as the label it has (or would be given) and its ID, newest first: import binds the ones shown
    /// and, with `incomplete` empty, unbinds the others.
    pub items: Vec<(String, String)>,
    /// Why this place could not be listed. Then nothing else of it is known: `total` is 0 and no item is
    /// shown, and that says nothing of what Roblox has.
    pub failed: Option<String>,
    /// Why what was read is not the whole of what Roblox lists here, when it is not: a row with no usable ID, or
    /// the pages the kind may read used up. Then `total` is how many were read and counted, and "at least" is
    /// what it says of how many there are; the items shown are the newest of those read. `None` when every page
    /// was read to its end and every row counted.
    pub incomplete: Option<String>,
    /// The read is not whole, but only because a page was full or the pages it may read were used up, and the
    /// kind lists the newest items first (`observed.newest-first`): the items read, and so the ones shown, are the
    /// newest there are. The count still says "at least". For state they are as good as a whole read: import keeps
    /// the items shown and lets go of the others. False when the read was whole (then `incomplete` is `None`) and
    /// when anything else is wrong with it (a row with no ID, a page with no list, an offset not proven).
    pub newest_known: bool,
    /// The kind has `observed.sort`, so the items shown are the newest. Without it they are the first the read got,
    /// in the order Roblox lists them, and the report says "first", not "newest".
    pub ordered: bool,
}

/// One item of a report, with every value that can be read of it.
#[derive(Debug, Clone, PartialEq)]
pub struct ObservedItem {
    pub label: String,
    pub id: String,
    /// Every readable property, in the definition's order. A value that could not be used is `Unknown` (and a
    /// warning says why); one Roblox leaves out is `Absent`.
    pub values: Vec<(String, Observed)>,
}

impl Observation {
    /// A stable shape another program can read: the place, the count, and for each item shown its label, ID and
    /// the values that could be read (`values`, with a value Roblox leaves out as `null`) and the properties that
    /// could not (`unknown`).
    pub fn to_json(&self) -> Value {
        let place = self
            .place
            .as_ref()
            .map(|(property, value)| serde_json::json!({"property": property, "value": value}));
        let shown: Vec<Value> = self
            .shown
            .iter()
            .map(|item| {
                let mut values = serde_json::Map::new();
                let mut unknown = Vec::new();
                for (name, value) in &item.values {
                    match value {
                        Observed::Known(known) => {
                            values.insert(name.clone(), known.clone());
                        }
                        Observed::Absent => {
                            values.insert(name.clone(), Value::Null);
                        }
                        Observed::Unknown => unknown.push(name.clone()),
                    }
                }
                serde_json::json!({
                    "label": item.label,
                    "id": item.id,
                    "values": values,
                    "unknown": unknown,
                })
            })
            .collect();
        serde_json::json!({
            "section": self.section,
            "kind": self.kind,
            "place": place,
            "total": self.total,
            "shown": shown,
            "failed": self.failed,
            "incomplete": self.incomplete,
        })
    }

    /// The report as lines of text, each already indented: where it is (`asset 123`), how many there are, and for
    /// each item shown its label and the values that are set. A value that is the item's own ID or the place's
    /// value is left out, since the line says it already.
    pub fn lines(&self) -> Vec<String> {
        let place = self.place.as_ref().map_or_else(
            || self.section.clone(),
            |(property, value)| format!("{property} {value}"),
        );
        if let Some(why) = &self.failed {
            return vec![format!("  {place}: could not be listed: {why}")];
        }
        // A read that was not whole is never given as a whole count: it says "at least", and why.
        let mut head = match (&self.incomplete, self.total) {
            (None, 0) => format!("  {place}: none"),
            (None, n) => format!("  {place}: {n} in all"),
            (Some(why), 0) => format!("  {place}: none read ({why})"),
            (Some(why), n) => format!("  {place}: at least {n} in all ({why})"),
        };
        if self.total > self.shown.len() {
            let of = if self.incomplete.is_some() {
                " of those read"
            } else {
                ""
            };
            let which = if self.ordered { "newest" } else { "first" };
            head.push_str(&format!(", the {which} {}{of} shown", self.shown.len()));
        }
        let mut lines = vec![head];
        let here = self.place.as_ref().map(|(_, value)| value.as_str());
        for item in &self.shown {
            let mut parts = Vec::new();
            for (name, value) in &item.values {
                match value {
                    Observed::Known(Value::String(text))
                        if *text == item.id || Some(text.as_str()) == here => {}
                    Observed::Known(Value::String(text)) => parts.push(format!("{name}: {text}")),
                    Observed::Known(other) => parts.push(format!("{name}: {other}")),
                    Observed::Absent => {}
                    Observed::Unknown => parts.push(format!("{name}: unknown")),
                }
            }
            lines.push(format!(
                "    {} ({}): {}",
                item.label,
                item.id,
                parts.join(", ")
            ));
        }
        lines
    }
}

/// The values the list of an observed kind is made for: the IDs state binds under the section of the kind's
/// parent. `None` when the kind's list has no scope that comes from its parent.
pub fn observed_values(
    definitions: &[Definition],
    definition: &Definition,
    state: &State,
) -> Option<Vec<String>> {
    let list = definition.list.as_ref()?;
    let section = definition.parent_section(definitions)?;
    let prefix = format!("{section}.");
    let ids: Vec<&str> = state
        .resources
        .iter()
        .filter(|(address, _)| address.starts_with(&prefix) && !crate::leftover::is_record(address))
        .map(|(_, bound)| bound.id.as_str())
        .collect();
    Some(scope_values(list, Vec::<&Value>::new(), ids))
}

/// Read an observed kind: one list for each value of its scope, grouped by the value, each place with its
/// newest items and its count. A place whose list failed is an observation with a reason, and the others are
/// read as usual. Empty when there is nothing to read: the kind has no `observed` key, or its scope has no
/// values (no parent is bound).
pub async fn observe_kind<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definitions: &[Definition],
    definition: &Definition,
    state: &State,
    experience: &str,
    warnings: &mut Warnings,
) -> Vec<Observation> {
    let (Some(list), Some(observed)) = (&definition.list, &definition.observed) else {
        return Vec::new();
    };
    let section = definition
        .section
        .as_deref()
        .unwrap_or(&definition.kind)
        .to_owned();
    let place_of = |value: &str| {
        list.scope
            .as_ref()
            .map(|scope| (scope.property.clone(), value.to_owned()))
    };
    let failed = |value: Option<&str>, why: String| Observation {
        section: section.clone(),
        kind: definition.kind.clone(),
        place: value.and_then(place_of),
        total: 0,
        shown: Vec::new(),
        items: Vec::new(),
        failed: Some(why),
        incomplete: None,
        newest_known: false,
        ordered: observed.sort.is_some(),
    };
    let mut ctx = ContextRead::default();
    let mut places: Vec<String> = Vec::new();
    if let Some(scope) = &list.scope {
        if scope.of_parent {
            let Some(values) = observed_values(definitions, definition, state) else {
                return vec![failed(
                    None,
                    format!(
                        "the kind's parent `{}` is not among the definitions (or is a singleton, which has no items), so there are no values to list for",
                        definition.parent.as_deref().unwrap_or("")
                    ),
                )];
            };
            places = values;
        }
        if places.is_empty() {
            return Vec::new();
        }
        ctx.scope = Some(places.clone());
    }
    let context = ReadContext {
        experience_id: experience,
        parent_id: None,
    };
    // A kind whose list is addressed by a value another call returns (the owner of the experience, for the asset
    // quotas) reads it once, here. A value that cannot be read leaves the list not made, with the reason.
    if !definition.context.is_empty() {
        let read = read_context_full(client, definition, None, &context, warnings).await;
        ctx.values = read.values;
        ctx.sources = read.sources;
    }
    let read = match list_read_per_scope(client, definition, &context, &ctx, warnings).await {
        Ok(read) => read,
        Err(error) => {
            let why = match error {
                EngineError::List { message, .. } => message,
                other => other.to_string(),
            };
            if places.is_empty() {
                return vec![failed(None, why)];
            }
            return places
                .iter()
                .map(|value| failed(Some(value), why.clone()))
                .collect();
        }
    };
    let prefix = format!("{section}.");
    let mut taken: BTreeSet<String> = state
        .resources
        .keys()
        .filter_map(|address| address.strip_prefix(&prefix))
        .map(str::to_owned)
        .collect();
    let mut out = Vec::new();
    // A list with no scope is one place.
    let wanted: Vec<Option<&str>> = if places.is_empty() {
        vec![None]
    } else {
        places.iter().map(|value| Some(value.as_str())).collect()
    };
    for value in wanted {
        if let Some(value) = value
            && let Some((_, why)) = read.unlisted.iter().find(|(unlisted, _)| unlisted == value)
        {
            out.push(failed(Some(value), why.clone()));
            continue;
        }
        let mut here: Vec<&LiveItem> = read
            .items
            .iter()
            .filter(|item| match (value, &list.scope) {
                (Some(value), Some(scope)) => {
                    item.item.get(&scope.property).and_then(Value::as_str) == Some(value)
                }
                _ => true,
            })
            .collect();
        // Newest first, by the time the definition names. An item with no time that can be read comes after
        // every item that has one, and the rest stay in the order Roblox listed them.
        let key = |item: &LiveItem| {
            observed
                .sort
                .as_deref()
                .and_then(|pointer| item.item.pointer(pointer))
                .and_then(Value::as_str)
                .and_then(instant_key)
        };
        here.sort_by_key(|item| std::cmp::Reverse(key(item)));
        let mut items = Vec::new();
        let mut shown = Vec::new();
        for (position, item) in here.iter().enumerate() {
            let label = label_for(definition, state, &prefix, &mut taken, item);
            if position < observed.show {
                let mut sources = Sources::new();
                sources.insert("item", item.item.clone());
                sources.set_item_id(&item.id);
                let values = observe(definition, &sources, &format!("{prefix}{label}"), warnings);
                shown.push(ObservedItem {
                    label: label.clone(),
                    id: item.id.clone(),
                    values,
                });
            }
            items.push((label, item.id.clone()));
        }
        out.push(Observation {
            section: section.clone(),
            kind: definition.kind.clone(),
            place: value.and_then(place_of),
            total: here.len(),
            shown,
            items,
            failed: None,
            incomplete: incomplete_of(&read, value.unwrap_or("")),
            newest_known: observed.newest_first && newest_known_of(&read, value.unwrap_or("")),
            ordered: observed.sort.is_some(),
        });
    }
    out
}

/// The label an item has: the one state binds its ID under, else the one the label rule gives it, numbered
/// when another item has it already. The label is remembered in `taken`.
fn label_for(
    definition: &Definition,
    state: &State,
    prefix: &str,
    taken: &mut BTreeSet<String>,
    item: &LiveItem,
) -> String {
    let bound = state
        .resources
        .iter()
        .find(|(address, bound)| {
            address.starts_with(prefix)
                && bound.id == item.id
                && !crate::leftover::is_record(address)
        })
        .and_then(|(address, _)| address.strip_prefix(prefix));
    if let Some(label) = bound {
        return label.to_owned();
    }
    let mut sources = Sources::new();
    sources.insert("item", item.item.clone());
    sources.set_item_id(&item.id);
    let label = suggest_label(definition, &sources, taken);
    taken.insert(label.clone());
    label
}

/// The read of one place stopped short, and only because a page was full or the pages it may read were used up:
/// nothing else is missing from what was read there ([`ListRead::shortfalls`]). Only a kind that lists the newest
/// items first may take what was read for the newest there are.
fn newest_known_of(read: &ListRead, place: &str) -> bool {
    let here: Vec<&Shortfall> = read
        .shortfalls
        .iter()
        .filter(|(at, _)| at == place)
        .map(|(_, shortfall)| shortfall)
        .collect();
    !here.is_empty()
        && here.iter().all(|shortfall| {
            matches!(
                shortfall,
                Shortfall::PageFull { .. } | Shortfall::PageLimit(_)
            )
        })
        && read.gap.is_none()
}

/// Why a read of one place is not the whole of what Roblox lists there, from what the read fell short of
/// ([`ListRead::shortfalls`], where a list with no scope is the place `""`). `None` when it was whole.
fn incomplete_of(read: &ListRead, place: &str) -> Option<String> {
    let reasons: Vec<String> = read
        .shortfalls
        .iter()
        .filter(|(at, _)| at == place)
        .map(|(_, shortfall)| shortfall.describe())
        .collect();
    (!reasons.is_empty()).then(|| reasons.join("; "))
}

/// The sections the project asks to have read: its top-level `observe` list, as the sections map carries it
/// (`Project::resolved_sections`). Refused, with the location, when `observe` is not a list of names, when a name is
/// not the section of any kind, or when it is the section of a kind that is not only observed: there is nothing for
/// the project to ask of a kind it writes. A kind that is observed but not `on-request` may be named, and is read as
/// it is when it is not.
pub fn observe_requests(
    definitions: &[Definition],
    sections: Option<&serde_json::Map<String, Value>>,
) -> Result<BTreeSet<String>, EngineError> {
    let Some(value) = sections.and_then(|sections| sections.get(OBSERVE_KEY)) else {
        return Ok(BTreeSet::new());
    };
    let section_of = |definition: &Definition| {
        if definition.singleton {
            definition.kind.clone()
        } else {
            definition
                .section
                .clone()
                .unwrap_or_else(|| definition.kind.clone())
        }
    };
    let Value::Array(names) = value else {
        return Err(EngineError::Invalid {
            location: OBSERVE_KEY.to_owned(),
            message: "expected a list of section names, such as `[videoThumbnails]`".to_owned(),
        });
    };
    let observable = || {
        definitions
            .iter()
            .filter(|definition| definition.observed.is_some())
            .map(section_of)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut asked = BTreeSet::new();
    for (position, name) in names.iter().enumerate() {
        let location = format!("{OBSERVE_KEY}[{position}]");
        let Value::String(name) = name else {
            return Err(EngineError::Invalid {
                location,
                message: "expected a section name".to_owned(),
            });
        };
        match definitions
            .iter()
            .find(|definition| section_of(definition) == *name)
        {
            None => {
                return Err(EngineError::Invalid {
                    location,
                    message: format!(
                        "`{name}` is not a section of any kind; the sections rollout can observe are: {}",
                        observable()
                    ),
                });
            }
            Some(definition) if definition.observed.is_none() => {
                return Err(EngineError::Invalid {
                    location,
                    message: format!(
                        "`{name}` is a section rollout manages, not one it only observes, so there is nothing to ask for: remove it from `observe` (the sections rollout can observe are: {})",
                        observable()
                    ),
                });
            }
            Some(_) => {
                asked.insert(name.clone());
            }
        }
    }
    Ok(asked)
}

/// Whether `plan` and `import` read this kind that is only observed: always, unless it is read on request
/// (`observed.on-request`) and the project did not ask for its section.
pub fn is_observed_now(definition: &Definition, asked: &BTreeSet<String>) -> bool {
    let Some(observed) = &definition.observed else {
        return false;
    };
    !observed.on_request
        || asked.contains(
            definition
                .section
                .as_deref()
                .unwrap_or(definition.kind.as_str()),
        )
}
