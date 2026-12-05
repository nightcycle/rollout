//! Values written in `rollout.yml`: checking, canonical form and comparison.

use serde_json::{Map, Number, Value};

use crate::definition::{AsList, PropertyDef, PropertyKind};
use crate::instant::parse_instant;
use crate::observe::Observed;

/// A number in canonical form: whole values become integers.
pub(crate) fn canonical_number(f: f64) -> Option<Value> {
    if !f.is_finite() {
        return None;
    }
    if f.fract() == 0.0 && f.abs() < 9.0e15 {
        return Some(Value::from(f as i64));
    }
    Number::from_f64(f).map(Value::Number)
}

/// Preserve a whole value's structure and spelling, canonicalizing only its numbers.
pub(crate) fn canonical_json(value: &Value) -> Value {
    match value {
        Value::Number(n) => n
            .as_f64()
            .and_then(canonical_number)
            .unwrap_or_else(|| value.clone()),
        Value::Array(items) => Value::Array(items.iter().map(canonical_json).collect()),
        Value::Object(members) => Value::Object(
            members
                .iter()
                .map(|(key, value)| (key.clone(), canonical_json(value)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

fn found(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() > 60 {
        let short: String = text.chars().take(60).collect();
        format!("{short}...")
    } else {
        text
    }
}

fn whole(value: &Value) -> Option<i64> {
    let Value::Number(n) = value else {
        return None;
    };
    if let Some(i) = n.as_i64() {
        return Some(i);
    }
    if n.is_u64() {
        return None;
    }
    let f = n.as_f64()?;
    if f.fract() == 0.0 && f.abs() < 9.0e15 {
        Some(f as i64)
    } else {
        None
    }
}

/// As [`normalize_desired`], for a value Roblox reads and the project may not be able to set: one that a guard names
/// or an order lists (`cancelled`, which Roblox sets and the project cannot write). Only the value is checked.
pub fn normalize_observed(
    name: &str,
    property: &PropertyDef,
    value: &Value,
) -> Result<Value, String> {
    let mut read = property.clone();
    read.write.clear();
    read.write_when.clear();
    read.flag_writes.clear();
    read.in_create_params = false;
    normalize_desired(name, &read, value)
}

/// Check a value from `rollout.yml` against the property's type and put it in canonical form.
///
/// `null` means "unset" for existing types; a `json` desired value must be non-null.
/// Nested nulls in `json` are preserved. `Err` is a message for the user.
pub fn normalize_desired(
    name: &str,
    property: &PropertyDef,
    value: &Value,
) -> Result<Value, String> {
    let _ = name;
    if let PropertyKind::Sealed { .. } = &property.kind {
        return normalize_sealed(value);
    }
    if value.is_null() {
        if matches!(property.kind, PropertyKind::Json) {
            return Err("expected a non-null JSON value; found null".to_owned());
        }
        return Ok(Value::Null);
    }
    match &property.kind {
        PropertyKind::String => match value {
            Value::String(_) => Ok(value.clone()),
            other => Err(format!("expected text; found {}", found(other))),
        },
        PropertyKind::Integer => whole(value)
            .map(Value::from)
            .ok_or_else(|| format!("expected a whole number; found {}", found(value))),
        PropertyKind::Number => match value {
            Value::Number(n) => n
                .as_f64()
                .and_then(canonical_number)
                .ok_or_else(|| format!("expected a number; found {}", found(value))),
            other => Err(format!("expected a number; found {}", found(other))),
        },
        PropertyKind::Boolean => match value {
            Value::Bool(_) => Ok(value.clone()),
            other => Err(format!("expected true or false; found {}", found(other))),
        },
        PropertyKind::Time => match value {
            Value::String(text) if parse_instant(text).is_some() => Ok(value.clone()),
            Value::String(_) => Err(format!(
                "expected an RFC 3339 date and time, like 2026-12-20T18:00:00Z; found {}",
                found(value)
            )),
            other => Err(format!(
                "expected an RFC 3339 date and time, like 2026-12-20T18:00:00Z; found {}",
                found(other)
            )),
        },
        PropertyKind::Uuid => match value {
            Value::String(text) => canonical_uuid(text).map(Value::String).ok_or_else(|| {
                format!(
                    "expected a UUID, like 3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10; found {}",
                    found(value)
                )
            }),
            other => Err(format!(
                "expected a UUID, like 3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10; found {}",
                found(other)
            )),
        },
        PropertyKind::Json if property.add_only && !value.is_array() => Err(format!(
            "expected a list, which Roblox can only add to; found {}",
            found(value)
        )),
        PropertyKind::Json if property.merge && !value.is_object() => Err(format!(
            "expected a map, which Roblox merges an update into; found {}",
            found(value)
        )),
        PropertyKind::Json if property.merge && property.as_list.is_some() => {
            normalize_keyed_map(property, value)
        }
        PropertyKind::Json if property.text_elements => normalize_text_list(value),
        PropertyKind::Json => Ok(canonical_json(value)),
        PropertyKind::Sealed { .. } => normalize_sealed(value),
        PropertyKind::Enum { values } => {
            let names: Vec<&str> = values.iter().map(|v| v.name.as_str()).collect();
            let Value::String(text) = value else {
                return Err(format!(
                    "expected one of {}; found {}",
                    names.join(", "),
                    found(value)
                ));
            };
            let chosen = values
                .iter()
                .find(|v| v.name == *text)
                .or_else(|| values.iter().find(|v| v.name.eq_ignore_ascii_case(text)))
                .ok_or_else(|| {
                    format!(
                        "expected one of {}; found {}",
                        names.join(", "),
                        found(value)
                    )
                })?;
            if chosen.read_only && property.is_written() {
                return Err(format!(
                    "{} is set by Roblox and cannot be written",
                    chosen.name
                ));
            }
            Ok(Value::String(chosen.name.clone()))
        }
        PropertyKind::Flags { members } => {
            let Value::Array(items) = value else {
                return Err(format!("expected a list of names; found {}", found(value)));
            };
            let names: Vec<&str> = members.iter().map(|(n, _)| n.as_str()).collect();
            let mut chosen: Vec<String> = Vec::new();
            for item in items {
                let Value::String(text) = item else {
                    return Err(format!("expected a name; found {}", found(item)));
                };
                if !names.contains(&text.as_str()) {
                    return Err(format!(
                        "unknown name \"{text}\"; expected any of {}",
                        names.join(", ")
                    ));
                }
                if chosen.contains(text) {
                    return Err(format!("\"{text}\" is listed more than once"));
                }
                chosen.push(text.clone());
            }
            chosen.sort();
            Ok(Value::Array(
                chosen.into_iter().map(Value::String).collect(),
            ))
        }
        PropertyKind::File { .. } => match value {
            Value::String(path) if !path.trim().is_empty() => Ok(value.clone()),
            Value::String(_) => Err("expected a path; found an empty string".to_owned()),
            other => Err(format!("expected a path; found {}", found(other))),
        },
    }
}

/// The text of one element of a list of text ("A list of text" in `docs/13`): text is itself, and
/// a whole number is its decimal digits, which is what YAML makes of an ID written without quotes.
/// Anything else has no text to be: a fraction, a map, a boolean, a null.
pub(crate) fn text_element(item: &Value) -> Option<String> {
    match item {
        Value::String(text) => Some(text.clone()),
        Value::Number(_) => whole(item).map(|number| number.to_string()),
        _ => None,
    }
}

/// A list of text as the project wrote it, with each whole number turned into its decimal text. A
/// value that is not a list, and an element that is not text or a whole number, is refused, the
/// element by its place in the list.
fn normalize_text_list(value: &Value) -> Result<Value, String> {
    let Value::Array(items) = value else {
        return Err(format!("expected a list of text; found {}", found(value)));
    };
    let mut out = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let Some(text) = text_element(item) else {
            return Err(format!(
                "element {index}: expected text or a whole number, which is sent as its digits; found {}",
                found(item)
            ));
        };
        out.push(Value::String(text));
    }
    Ok(Value::Array(out))
}

/// A map Roblox keeps as a list of objects ("A map kept as a list" in `docs/13`) as the project writes
/// it: each key is text that is not empty, and each value is text, or `null` when the property takes an
/// entry away that way. Anything else is refused, with the key it was written under.
fn normalize_keyed_map(property: &PropertyDef, value: &Value) -> Result<Value, String> {
    let Value::Object(map) = value else {
        return Err(format!(
            "expected a map, which Roblox merges an update into; found {}",
            found(value)
        ));
    };
    let deletes = property.as_list.as_ref().is_some_and(AsList::deletes);
    for (key, entry) in map {
        if key.is_empty() {
            return Err("an entry's key cannot be empty".to_owned());
        }
        match entry {
            Value::String(_) => {}
            Value::Null if deletes => {}
            other => {
                return Err(format!(
                    "`{key}`: expected text{}; found {}",
                    if deletes {
                        ", or null to take the entry away"
                    } else {
                        ""
                    },
                    found(other)
                ));
            }
        }
    }
    Ok(value.clone())
}

/// What the project says for a sealed value: `{ env: NAME }`. A literal is refused, and what it
/// was is not repeated: it may be the secret.
fn normalize_sealed(value: &Value) -> Result<Value, String> {
    match value {
        Value::Object(members) => match (members.len(), members.get("env")) {
            (1, Some(Value::String(name))) if is_variable_name(name) => Ok(value.clone()),
            (1, Some(Value::String(_))) => Err(
                "the environment variable's name is letters, digits and underscores, and does not start with a digit"
                    .to_owned(),
            ),
            _ => Err(
                "expected the environment variable that holds the value: value: { env: NAME }"
                    .to_owned(),
            ),
        },
        Value::Null => Err(
            "expected the environment variable that holds the value: value: { env: NAME }"
                .to_owned(),
        ),
        _ => Err(
            "a secret's value is not written in rollout.yml; name an environment variable: value: { env: NAME }"
                .to_owned(),
        ),
    }
}

/// Whether text can name an environment variable in `rollout.yml`.
pub fn is_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The environment variable a sealed value names, when `value` is one the project may hold.
pub fn sealed_variable(value: &Value) -> Option<&str> {
    value
        .get("env")
        .and_then(Value::as_str)
        .filter(|name| is_variable_name(name))
}

/// How many elements of the live list an add-only property's desired list does not list: what
/// Roblox holds that the project leaves out, and that Roblox cannot remove. Zero when either side
/// is not a list.
pub fn add_only_extra(desired: &Value, observed: &Observed) -> usize {
    let (Value::Array(wanted), Observed::Known(Value::Array(live))) = (desired, observed) else {
        return 0;
    };
    live.iter()
        .filter(|item| !wanted.iter().any(|w| value_eq(w, item)))
        .count()
}

/// An add-only list is the same when the live list contains every element the project lists, and
/// otherwise changes by the elements the live list lacks: the ones a write sends. A list Roblox
/// leaves out reads as empty; one it cannot read, or that is not a list, is unknown.
fn compare_add_only(wanted: &[Value], observed: &Observed) -> Difference {
    let (live, items): (Option<&Value>, &[Value]) = match observed {
        Observed::Unknown => return Difference::Unknown,
        Observed::Absent | Observed::Known(Value::Null) => (None, &[]),
        Observed::Known(list @ Value::Array(items)) => (Some(list), items.as_slice()),
        Observed::Known(_) => return Difference::Unknown,
    };
    let mut missing: Vec<Value> = Vec::new();
    for item in wanted {
        let held = items.iter().any(|have| value_eq(have, item));
        if !held && !missing.iter().any(|m| value_eq(m, item)) {
            missing.push(item.clone());
        }
    }
    if missing.is_empty() {
        Difference::Same
    } else {
        Difference::Changed {
            from: live.cloned(),
            to: Value::Array(missing),
        }
    }
}

/// How many entries of the live map a merged property's desired map does not set: what Roblox holds
/// that the project leaves out, and that an update does not take away. Zero when either side is not a
/// map.
pub fn merge_extra(desired: &Value, observed: &Observed) -> usize {
    let (Value::Object(wanted), Observed::Known(Value::Object(live))) = (desired, observed) else {
        return 0;
    };
    live.keys().filter(|key| !wanted.contains_key(*key)).count()
}

/// A map that Roblox merges into is the same when the live map has every entry the project sets, at
/// that value, whatever else it holds. Otherwise it changes by the entries that differ (missing, or
/// there at another value), in the project's order: the ones a write sends. `from` shows what the live
/// map has for them. A map Roblox leaves out reads as empty; one it cannot read, or that is not a
/// map, is unknown.
///
/// With `deletes` (a map kept as a list that has a flag to take an entry away, "A map kept as a list" in
/// `docs/13`), an entry the project sets to `null` says the entry is to be gone: it is the same when
/// the live map has no such entry, and otherwise a change to `null`, which a write sends as the flag.
fn compare_merge(wanted: &Map<String, Value>, observed: &Observed, deletes: bool) -> Difference {
    let live: Option<&Map<String, Value>> = match observed {
        Observed::Unknown => return Difference::Unknown,
        Observed::Absent | Observed::Known(Value::Null) => None,
        Observed::Known(Value::Object(map)) => Some(map),
        Observed::Known(_) => return Difference::Unknown,
    };
    let mut from = Map::new();
    let mut to = Map::new();
    for (key, value) in wanted {
        let held = live.and_then(|map| map.get(key));
        if deletes && value.is_null() {
            if let Some(held) = held.filter(|held| !held.is_null()) {
                from.insert(key.clone(), held.clone());
                to.insert(key.clone(), Value::Null);
            }
            continue;
        }
        match held {
            Some(held) if value_eq(held, value) => {}
            Some(held) => {
                from.insert(key.clone(), held.clone());
                to.insert(key.clone(), value.clone());
            }
            None => {
                to.insert(key.clone(), value.clone());
            }
        }
    }
    if to.is_empty() {
        Difference::Same
    } else {
        Difference::Changed {
            from: live.map(|_| Value::Object(from)),
            to: Value::Object(to),
        }
    }
}

/// The result of comparing a desired value with a live one.
#[derive(Debug, Clone, PartialEq)]
pub enum Difference {
    Same,
    /// `from` is `None` when the live value is absent. `to` is `null` for "unset".
    Changed {
        from: Option<Value>,
        to: Value,
    },
    Unknown,
}

/// Equality by value: numbers by value, objects by key, and arrays in order.
pub fn value_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_i64(), y.as_i64()) {
            (Some(i), Some(j)) => i == j,
            _ => match (x.as_f64(), y.as_f64()) {
                (Some(p), Some(q)) => p == q,
                _ => x == y,
            },
        },
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| value_eq(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(key, value)| y.get(key).is_some_and(|other| value_eq(value, other)))
        }
        _ => a == b,
    }
}

/// Compare a canonical desired value with what was read.
///
/// A desired `null`, or a value equal to the property's default, means "not set on Roblox" and
/// equals an absent live value. Files are never comparable this way.
pub fn compare(property: &PropertyDef, desired: &Value, observed: &Observed) -> Difference {
    if matches!(
        property.kind,
        PropertyKind::File { .. } | PropertyKind::Sealed { .. }
    ) {
        return Difference::Unknown;
    }
    if property.add_only
        && let Value::Array(wanted) = desired
    {
        return compare_add_only(wanted, observed);
    }
    if property.merge
        && let Value::Object(wanted) = desired
    {
        let deletes = property.as_list.as_ref().is_some_and(AsList::deletes);
        return compare_merge(wanted, observed, deletes);
    }
    let live = match observed {
        Observed::Unknown => return Difference::Unknown,
        Observed::Absent => None,
        Observed::Known(v) if v.is_null() => None,
        Observed::Known(v) => Some(v),
    };
    let is_default = |v: &Value| property.default.as_ref().is_some_and(|d| value_eq(d, v));
    let desired_unset = desired.is_null() || is_default(desired);
    let live_unset = live.is_none_or(is_default);
    let same = if desired_unset || live_unset {
        desired_unset && live_unset
    } else {
        live.is_some_and(|l| match property.kind {
            PropertyKind::Time => times_eq(l, desired),
            PropertyKind::Json
                if !property.unset_is.is_empty() || !property.assigned.is_empty() =>
            {
                let kept = without_assigned(l, desired, &property.assigned);
                let wanted = without_null_members(desired, &kept, &property.unset_is);
                value_eq(&without_unset(&kept, &wanted, &property.unset_is), &wanted)
            }
            _ => value_eq(l, desired),
        })
    };
    if same {
        Difference::Same
    } else {
        Difference::Changed {
            from: live.cloned(),
            to: desired.clone(),
        }
    }
}

/// A UUID in its one form, lower case with its hyphens (8-4-4-4-12 hexadecimal digits), or `None` for text
/// that is not one.
pub fn canonical_uuid(text: &str) -> Option<String> {
    let groups: Vec<&str> = text.split('-').collect();
    let lengths = [8usize, 4, 4, 4, 12];
    let well_formed = groups.len() == lengths.len()
        && groups
            .iter()
            .zip(lengths)
            .all(|(group, len)| group.len() == len && group.chars().all(|c| c.is_ascii_hexdigit()));
    well_formed.then(|| text.to_ascii_lowercase())
}

/// Two times are equal when they are the same instant; text that is not a time is compared as text.
fn times_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::String(x), Value::String(y)) => match (parse_instant(x), parse_instant(y)) {
            (Some(p), Some(q)) => p == q,
            _ => x == y,
        },
        _ => value_eq(a, b),
    }
}

/// What Roblox gave, less the members Roblox assigns that the project leaves out ("Members Roblox assigns" in
/// `docs/13`): in a list as long as the project's, each element loses the members at the `assigned` paths that the
/// project's element lacks, whatever their values. Anything else is left as Roblox gave it.
fn without_assigned(live: &Value, desired: &Value, assigned: &[String]) -> Value {
    let (Value::Array(live_items), Value::Array(wanted_items)) = (live, desired) else {
        return live.clone();
    };
    if assigned.is_empty() || live_items.len() != wanted_items.len() {
        return live.clone();
    }
    Value::Array(
        live_items
            .iter()
            .zip(wanted_items)
            .map(|(item, wanted)| {
                let mut item = item.clone();
                for path in assigned {
                    let names: Vec<&str> = path.split('/').collect();
                    if !has_path(wanted, &names) {
                        remove_path(&mut item, &names);
                    }
                }
                item
            })
            .collect(),
    )
}

/// Whether `value` has a member at the path of `names`.
fn has_path(value: &Value, names: &[&str]) -> bool {
    match names.split_first() {
        None => true,
        Some((first, rest)) => value
            .as_object()
            .and_then(|map| map.get(*first))
            .is_some_and(|inner| has_path(inner, rest)),
    }
}

/// Take the member at the path of `names` out of `value`, if it has one.
fn remove_path(value: &mut Value, names: &[&str]) {
    let Some((first, rest)) = names.split_first() else {
        return;
    };
    let Some(map) = value.as_object_mut() else {
        return;
    };
    if rest.is_empty() {
        map.remove(*first);
    } else if let Some(inner) = map.get_mut(*first) {
        remove_path(inner, rest);
    }
}

/// What the project asks for, less the members it sets to `null` that Roblox does not have, when `null` is one of the
/// values Roblox gives for an unset member (`unset-is`): a member named `null` is the same as an absent one, so a
/// removed entry is not offered again every run. A member Roblox has is looked into, and anything else is left as the
/// project gave it.
fn without_null_members(desired: &Value, live: &Value, unset: &[Value]) -> Value {
    if !unset.iter().any(Value::is_null) {
        return desired.clone();
    }
    match (desired, live) {
        (Value::Object(wanted), Value::Object(live)) => Value::Object(
            wanted
                .iter()
                .filter(|(key, value)| !value.is_null() || live.contains_key(key.as_str()))
                .map(|(key, value)| {
                    let inner = match live.get(key) {
                        Some(live) => without_null_members(value, live, unset),
                        None => value.clone(),
                    };
                    (key.clone(), inner)
                })
                .collect(),
        ),
        _ => desired.clone(),
    }
}

/// What Roblox gave, less the members it added that the project leaves out and that hold one of `unset` ("Empty
/// values Roblox adds" in `docs/13`): in a map, a member the project's map lacks and whose value is one of `unset`
/// goes, and the members both have are looked into; in a list as long as the project's, each element is looked into
/// beside the one at its place. Anything else is left as Roblox gave it.
fn without_unset(live: &Value, desired: &Value, unset: &[Value]) -> Value {
    match (live, desired) {
        (Value::Object(live), Value::Object(wanted)) => Value::Object(
            live.iter()
                .filter(|(key, value)| {
                    wanted.contains_key(key.as_str()) || !unset.iter().any(|u| value_eq(u, value))
                })
                .map(|(key, value)| {
                    let kept = match wanted.get(key) {
                        Some(wanted) => without_unset(value, wanted, unset),
                        None => value.clone(),
                    };
                    (key.clone(), kept)
                })
                .collect(),
        ),
        (Value::Array(live), Value::Array(wanted)) if live.len() == wanted.len() => Value::Array(
            live.iter()
                .zip(wanted)
                .map(|(live, wanted)| without_unset(live, wanted, unset))
                .collect(),
        ),
        _ => live.clone(),
    }
}

/// The members of a project's map that have nothing at the property's `members-need` pointer ("A rule with nothing in
/// it" in `docs/13`), in the map's order: a missing, `null`, empty (text, list or mapping) value there is nothing. Empty
/// when the property has no such need, or the value is not a map.
pub fn hollow_members(property: &PropertyDef, value: &Value) -> Vec<String> {
    let (Some(need), Value::Object(map)) = (&property.members_need, value) else {
        return Vec::new();
    };
    map.iter()
        .filter(|(_, member)| match member.pointer(&need.at) {
            None | Some(Value::Null) => true,
            Some(Value::String(text)) => text.is_empty(),
            Some(Value::Array(items)) => items.is_empty(),
            Some(Value::Object(inner)) => inner.is_empty(),
            Some(_) => false,
        })
        .map(|(name, _)| name.clone())
        .collect()
}

/// Judge a value the project sets against the property's `check` ("A rule a value must meet" in `docs/13`):
/// `Err` is the message, which says what is wrong with the value and gives the rule's own reason. A `null` is no
/// value, so it is never refused, and a value of a kind the rule is not about is left to the normalizing that
/// came before.
pub fn check_desired(name: &str, property: &PropertyDef, value: &Value) -> Result<(), String> {
    let Some(rule) = &property.check else {
        return Ok(());
    };
    let refuse = |detail: String| Err(format!("{detail}. The rule: {}", rule.text));
    match value {
        Value::String(text) => {
            let length = text.chars().count() as u64;
            if !rule.first.is_empty() {
                let wanted: Vec<String> = rule.first.iter().map(|c| c.words(false)).collect();
                match text.chars().next() {
                    Some(c) if rule.first.iter().any(|class| class.holds(c)) => {}
                    Some(c) => {
                        return refuse(format!(
                            "{name} starts with '{c}', and its first character must be {}",
                            wanted.join(" or ")
                        ));
                    }
                    None => {
                        return refuse(format!(
                            "{name} is empty, and its first character must be {}",
                            wanted.join(" or ")
                        ));
                    }
                }
            }
            if !rule.only.is_empty()
                && let Some((at, c)) = text
                    .chars()
                    .enumerate()
                    .find(|(_, c)| !rule.only.iter().any(|class| class.holds(*c)))
            {
                let allowed: Vec<String> = rule.only.iter().map(|c| c.words(true)).collect();
                return refuse(format!(
                    "{name} has '{c}' at position {}, and may hold only {}",
                    at + 1,
                    allowed.join(", ")
                ));
            }
            if let Some(most) = rule.max_length
                && length > most
            {
                return refuse(format!(
                    "{name} has {length} characters, and at most {most} characters are allowed"
                ));
            }
            if let Some(least) = rule.min_length
                && length < least
            {
                return refuse(format!(
                    "{name} has {length} characters, and at least {least} characters are required"
                ));
            }
            Ok(())
        }
        Value::Number(number) => {
            let Some(found) = number.as_f64() else {
                return Ok(());
            };
            if let Some(least) = rule.min
                && found < least
            {
                return refuse(format!(
                    "{name} is {number}, and it must be at least {least}"
                ));
            }
            if let Some(most) = rule.max
                && found > most
            {
                return refuse(format!("{name} is {number}, and it must be at most {most}"));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
