//! Reading properties out of what the sources returned.

use std::collections::{BTreeMap, BTreeSet};

use rbx_web::lenient::{Lookup, Presence, Reader, Variant, Warning, Warnings};
use serde_json::Value;

use crate::definition::{Definition, PropertyDef, PropertyKind, ReadRef};
use crate::desired::{canonical_json, canonical_number, canonical_uuid, text_element};
use crate::instant::parse_instant;
use std::borrow::Cow;

use crate::helpers::{ContextValues, NO_ID, resolve_pointer_for};
use crate::member::{
    Walked, holder_lacks, presence_at, read_below, split_id_segment, walk_to_member,
};

/// What each source returned. A source that failed is recorded as failed, with a reason.
#[derive(Debug, Clone, Default)]
pub struct Sources {
    entries: BTreeMap<String, Result<Value, String>>,
    context: ContextValues,
    /// The ID of the item these sources were read for, for a selection step `[name=$id]`.
    item_id: Option<String>,
    /// Sources whose response is shared by every item of the kind (see `Definition::source_is_shared`).
    shared: BTreeSet<String>,
    /// Sources whose 404 was not believed (`absent-only-if`), and why.
    doubted: BTreeMap<String, AbsenceDoubt>,
}

/// Why a source's 404 was not believed: the second call of `absent-only-if` shows the item (`Shown`), or could not be read
/// (`Unreadable`, with the reason).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AbsenceDoubt {
    Shown,
    Unreadable(String),
}

impl Sources {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, name: &str, value: Value) {
        self.entries.insert(name.to_owned(), Ok(value));
    }

    pub fn insert_failure(&mut self, name: &str, reason: &str) {
        self.entries.insert(name.to_owned(), Err(reason.to_owned()));
    }

    /// Record that the 404 the source answered is not believed, and why. The source is a failure as well.
    pub fn doubt_absence(&mut self, name: &str, doubt: AbsenceDoubt) {
        self.doubted.insert(name.to_owned(), doubt);
    }

    /// Why the 404 of a source was not believed, if it was not.
    pub fn absence_doubt(&self, name: &str) -> Option<&AbsenceDoubt> {
        self.doubted.get(name)
    }

    /// The value of a source that succeeded.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.entries.get(name).and_then(|e| e.as_ref().ok())
    }

    /// Attach the definition's context values, so a pointer with a selection step by
    /// `$context.<name>` can be read from these sources.
    pub fn set_context(&mut self, context: ContextValues) {
        self.context = context;
    }

    /// Attach the ID of the item these sources are for, so a pointer with a selection step by
    /// `$id` can be read from them. Without it such a pointer cannot be read.
    pub fn set_item_id(&mut self, id: &str) {
        self.item_id = Some(id.to_owned());
    }

    /// A pointer with the `$context.<name>` and `$id` of its selection steps filled in. `Err` says
    /// which has no value.
    pub fn resolve<'p>(&self, pointer: &'p str) -> Result<Cow<'p, str>, String> {
        resolve_pointer_for(pointer, &self.context, self.item_id.as_deref())
    }

    /// Note that `name` is a source every item of the kind shares, so a warning about its failure
    /// names the source and not this item, and reads the same for every item.
    pub fn mark_shared(&mut self, name: &str) {
        self.shared.insert(name.to_owned());
    }

    /// The context values attached with `set_context`.
    pub fn context(&self) -> &[(String, Result<String, String>)] {
        &self.context
    }

    /// Copy what `other` holds under `name` (a value or a failure) into this set. False when
    /// `other` has nothing under that name.
    pub fn copy_entry(&mut self, other: &Sources, name: &str) -> bool {
        match other.entries.get(name) {
            Some(entry) => {
                self.entries.insert(name.to_owned(), entry.clone());
                true
            }
            None => false,
        }
    }

    /// The ID of the item these sources are for, when it was attached with `set_item_id`.
    pub fn item_id(&self) -> Option<&str> {
        self.item_id.as_deref()
    }

    /// What is at `pointer` in the response of source `name`, before any typing, with the context
    /// values and the item's ID filled in, following the same rules as the typed reads (a `$id`
    /// segment, "Reading a member of a map" in `docs/13`, included). `None` when the source is not
    /// there (it failed, or was not asked), or the pointer cannot be resolved. Records no warning.
    pub fn presence(&self, name: &str, pointer: &str) -> Option<Presence> {
        let root = self.get(name)?;
        let mut scratch = Warnings::new();
        match split_id_segment(pointer) {
            None => {
                let pointer = self.resolve(pointer).ok()?;
                Some(Reader::new(root, "presence", &mut scratch).presence(&pointer))
            }
            Some((before, after)) => {
                let id = self.item_id()?;
                let before = self.resolve(before).ok()?;
                let after = self.resolve(after).ok()?;
                Some(presence_at(root, (&before, &after), id, "presence"))
            }
        }
    }

    /// Why a source failed, if it did.
    pub fn failure(&self, name: &str) -> Option<&str> {
        self.entries
            .get(name)
            .and_then(|e| e.as_ref().err())
            .map(String::as_str)
    }
}

/// When the pointer of `reference` names a member by `$id` ("Reading a member of a map" in
/// `docs/13`) and the object that should hold it is there and has none, say so in words: `no member
/// of /placeScoringConfigurations is named 4242`. `None` for any other pointer, and for any other
/// reason it reads nothing. Records no warning.
pub fn member_miss(sources: &Sources, reference: &ReadRef) -> Option<String> {
    let (before, _) = split_id_segment(&reference.pointer)?;
    let id = sources.item_id()?;
    let root = sources.get(&reference.source)?;
    let before = sources.resolve(before).ok()?;
    if !holder_lacks(root, &before, id) {
        return None;
    }
    let place = if before.is_empty() {
        "the response"
    } else {
        &before
    };
    Some(format!("no member of {place} is named {id}"))
}

/// The result of reading one property, in the form `rollout.yml` uses.
#[derive(Debug, Clone, PartialEq)]
pub enum Observed {
    Known(Value),
    Absent,
    Unknown,
}

/// Read every property that can be read, in definition order.
///
/// `context` goes into warnings, for example `badges.firstCapture`. A failed source produces
/// one warning however many properties use it.
pub fn observe(
    definition: &Definition,
    sources: &Sources,
    context: &str,
    warnings: &mut Warnings,
) -> Vec<(String, Observed)> {
    let mut warned = BTreeSet::new();
    definition
        .properties
        .iter()
        .filter(|(_, p)| readable(p))
        .map(|(name, p)| {
            (
                name.clone(),
                observe_with(p, sources, context, warnings, &mut warned).0,
            )
        })
        .collect()
}

/// Read one property.
pub fn observe_property(
    name: &str,
    property: &PropertyDef,
    sources: &Sources,
    context: &str,
    warnings: &mut Warnings,
) -> Observed {
    let _ = name;
    observe_with(property, sources, context, warnings, &mut BTreeSet::new()).0
}

/// As [`observe_property`], and whether the value is the definition's `default`: Roblox returned
/// nothing for the property (it is absent), and the definition says what that means. A value
/// Roblox returned, even one equal to the default, is not.
pub fn observe_property_origin(
    property: &PropertyDef,
    sources: &Sources,
    context: &str,
    warnings: &mut Warnings,
) -> (Observed, bool) {
    observe_with(property, sources, context, warnings, &mut BTreeSet::new())
}

/// What Roblox has queued a property to become, and when ("A change Roblox applies later" in
/// `docs/13`).
#[derive(Debug, Clone, PartialEq)]
pub struct Scheduled {
    /// The value it is queued to take, in the form `rollout.yml` uses.
    pub value: Value,
    /// When it takes effect, as Roblox gave it, if the property says where to read that.
    pub at: Option<String>,
}

/// What a property is queued to become: the value at its `scheduled` pointer, with the time at
/// `scheduled-at`. `None` when the property has no `scheduled` key, when Roblox reports nothing
/// queued (the field is missing or null, which is how it says so and is no warning), or when what
/// it reports cannot be read as the property's value (with a warning).
pub fn observe_scheduled(
    property: &PropertyDef,
    sources: &Sources,
    context: &str,
    warnings: &mut Warnings,
) -> Option<Scheduled> {
    let reference = property.scheduled.as_ref()?;
    // Read as the property is read, but from where Roblox reports the queued value, which it leaves
    // out while nothing is queued: a missing field is then nothing queued, and not unknown.
    let probe = |kind: &PropertyKind, reference: &ReadRef| {
        let mut probe = property.clone();
        probe.kind = kind.clone();
        probe.read = vec![reference.clone()];
        probe.default = None;
        probe.omitted_when_unset = true;
        probe.omitted_at = None;
        probe.each = None;
        probe.names_in = None;
        probe
    };
    let value = match observe_property(
        "scheduled",
        &probe(&property.kind, reference),
        sources,
        context,
        warnings,
    ) {
        Observed::Known(value) if !value.is_null() => value,
        _ => return None,
    };
    let at = property.scheduled_at.as_ref().and_then(|reference| {
        match observe_property(
            "scheduled-at",
            &probe(&PropertyKind::String, reference),
            sources,
            context,
            warnings,
        ) {
            Observed::Known(Value::String(text)) => Some(text),
            _ => None,
        }
    });
    Some(Scheduled { value, at })
}

fn readable(property: &PropertyDef) -> bool {
    !property.read.is_empty() || matches!(property.kind, PropertyKind::Flags { .. })
}

struct Ctx<'a> {
    sources: &'a Sources,
    context: &'a str,
    warnings: &'a mut Warnings,
    warned: &'a mut BTreeSet<String>,
}

fn observe_with(
    property: &PropertyDef,
    sources: &Sources,
    context: &str,
    warnings: &mut Warnings,
    warned: &mut BTreeSet<String>,
) -> (Observed, bool) {
    if !readable(property) {
        return (Observed::Unknown, false);
    }
    // An alternative that yields a value also supersedes earlier warnings. Commit
    // warning deduplication only when those warnings are actually reported.
    let mut pending_warnings = Warnings::new();
    let mut pending_warned = warned.clone();
    let mut ctx = Ctx {
        sources,
        context,
        warnings: &mut pending_warnings,
        warned: &mut pending_warned,
    };
    let lookup = match &property.kind {
        PropertyKind::Flags { members } => {
            read_flags(members, property.omitted_when_unset, &mut ctx)
        }
        kind => {
            let mut any_unknown = false;
            let mut any_null = false;
            let mut first_missing: Option<&ReadRef> = None;
            let mut found = None;
            for reference in &property.read {
                match read_ref(kind, reference, &mut ctx) {
                    Lookup::Known(v) => {
                        let each = apply_each(property, reference, v, &mut ctx);
                        let each =
                            each.and_then(|v| apply_as_list(property, reference, v, &mut ctx));
                        match each.and_then(|v| apply_text(property, reference, v, &mut ctx)) {
                            Some(v) => {
                                found = Some(v);
                                break;
                            }
                            None => any_unknown = true,
                        }
                    }
                    Lookup::Unknown => any_unknown = true,
                    Lookup::Absent => match presence(reference, &ctx) {
                        Some(Presence::Missing) => {
                            first_missing.get_or_insert(reference);
                        }
                        Some(_) => any_null = true,
                        None => {}
                    },
                }
            }
            match found {
                Some(v) => Lookup::Known(v),
                None if any_unknown => Lookup::Unknown,
                None => match first_missing {
                    Some(reference)
                        if !any_null
                            && !property.omitted_when_unset
                            && !omitted_here(property, reference, &ctx) =>
                    {
                        warn_missing(reference, &mut ctx);
                        Lookup::Unknown
                    }
                    _ => Lookup::Absent,
                },
            }
        }
    };
    let lookup = match lookup {
        Lookup::Known(Value::Array(items)) if property.names_in.is_some() => {
            Lookup::Known(Value::Array(keep_named(property, items, sources)))
        }
        other => other,
    };
    if !lookup.is_known() {
        warnings.extend(pending_warnings);
        *warned = pending_warned;
    }
    match lookup {
        Lookup::Known(v) => (Observed::Known(v), false),
        Lookup::Unknown => (Observed::Unknown, false),
        Lookup::Absent => match &property.default {
            Some(default) => (Observed::Known(default.clone()), true),
            None => (Observed::Absent, false),
        },
    }
}

/// A list of names read from Roblox, less each name that names nothing in the same response ("A name with nothing behind
/// it" in `docs/13`): the members of the object at the property's `names-in` pointer are what the names must be among,
/// and a pointer that reaches nothing or `null` is an object with no members. An element that is not text is kept as it
/// is. When the object cannot be read (its source failed, or what is there is not an object) the list is kept as Roblox
/// gave it: that is the object's own property to warn of, and one damaged field makes only its own property unknown.
fn keep_named(property: &PropertyDef, items: Vec<Value>, sources: &Sources) -> Vec<Value> {
    let Some(reference) = &property.names_in else {
        return items;
    };
    let (Some(root), Ok(pointer)) = (
        sources.get(&reference.source),
        sources.resolve(&reference.pointer),
    ) else {
        return items;
    };
    match root.pointer(&pointer) {
        None | Some(Value::Null) => items.into_iter().filter(|v| !v.is_string()).collect(),
        Some(Value::Object(map)) => items
            .into_iter()
            .filter(|item| item.as_str().is_none_or(|name| map.contains_key(name)))
            .collect(),
        Some(_) => items,
    }
}

/// The project's value for a list of names under `names-in`, less each name that names no rule on the project's own side
/// (`names-in` is symmetric: "A name with nothing behind it" in `docs/13`), so that a project order naming a rule it
/// lacks is compared as Roblox's own order is. The names must be among the members of the project's value of the
/// property the pointer reads (`desired`), or, when the project leaves that property out, of what Roblox has of it
/// (`sources`). An element that is not text is kept as it is. A value that is not a list, a property with no `names-in`,
/// and a side that cannot be told (what Roblox has of the rules cannot be read, or the project's is not a map) give the
/// value as it was.
pub fn keep_named_desired(
    definition: &Definition,
    name: &str,
    value: &Value,
    (desired, sources): (&[(String, Value)], &Sources),
) -> Value {
    let (Some(property), Value::Array(items)) = (definition.property(name), value) else {
        return value.clone();
    };
    let Some(reference) = &property.names_in else {
        return value.clone();
    };
    let Some(owner) = definition
        .properties
        .iter()
        .find(|(other, p)| other != name && p.read.contains(reference))
    else {
        return value.clone();
    };
    let members: Vec<String> = match desired.iter().find(|(n, _)| n == &owner.0) {
        Some((_, Value::Object(map))) => map.keys().cloned().collect(),
        Some((_, Value::Null)) => Vec::new(),
        Some(_) => return value.clone(),
        None => match observe_property(&owner.0, &owner.1, sources, "", &mut Warnings::new()) {
            Observed::Known(Value::Object(map)) => map.keys().cloned().collect(),
            Observed::Known(Value::Null) | Observed::Absent => Vec::new(),
            _ => return value.clone(),
        },
    };
    Value::Array(
        items
            .iter()
            .filter(|item| item.as_str().is_none_or(|n| members.iter().any(|m| m == n)))
            .cloned()
            .collect(),
    )
}

/// Whether the pointer form of `omitted-when-unset` says a missing field at `reference` is "not
/// set": the named field's parent is there, as an object, and the field is missing from it or
/// null. Anything else that reaches nothing is not enough.
fn omitted_here(property: &PropertyDef, reference: &ReadRef, ctx: &Ctx<'_>) -> bool {
    let Some(at) = &property.omitted_at else {
        return false;
    };
    let Some(root) = ctx.sources.get(&reference.source) else {
        return false;
    };
    // A `$id` segment is the item's ID, as the key of the member it names.
    let at: Cow<'_, str> = match (split_id_segment(at), ctx.sources.item_id()) {
        (None, _) => Cow::Borrowed(at.as_str()),
        (Some((before, after)), Some(id)) => {
            Cow::Owned(format!("{before}/{}{after}", escape_key(id)))
        }
        (Some(_), None) => return false,
    };
    let Some((parent, field)) = at.rsplit_once('/') else {
        return false;
    };
    let field = field.replace("~1", "/").replace("~0", "~");
    match root.pointer(parent) {
        Some(Value::Object(map)) => map.get(&field).is_none_or(Value::is_null),
        _ => false,
    }
}

/// The value of a `json` property with an `each` pointer: what the pointer finds in every value of
/// the map the property read (every element, for a list). `None`, with a warning, when the read is
/// neither, or the pointer reaches nothing in one of them.
fn apply_each(
    property: &PropertyDef,
    reference: &ReadRef,
    value: Value,
    ctx: &mut Ctx<'_>,
) -> Option<Value> {
    let Some(each) = &property.each else {
        return Some(value);
    };
    let mut warn = |pointer: String, expected: &str, found: String| {
        ctx.warnings.push(Warning {
            context: ctx.context.to_owned(),
            pointer,
            expected: expected.to_owned(),
            found,
        });
    };
    let find = |inner: &Value| inner.pointer(each).filter(|v| !v.is_null()).cloned();
    match &value {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, inner) in map {
                let Some(found) = find(inner) else {
                    warn(
                        format!("{}/{}{each}", reference.pointer, escape_key(key)),
                        "a value at the `each` pointer of every entry",
                        format!("nothing at `{each}` in the entry `{key}`"),
                    );
                    return None;
                };
                out.insert(key.clone(), found);
            }
            Some(canonical_json(&Value::Object(out)))
        }
        Value::Array(items) => {
            let mut out = Vec::new();
            for (index, inner) in items.iter().enumerate() {
                let Some(found) = find(inner) else {
                    warn(
                        format!("{}/{index}{each}", reference.pointer),
                        "a value at the `each` pointer of every element",
                        format!("nothing at `{each}` in element {index}"),
                    );
                    return None;
                };
                out.push(found);
            }
            Some(Value::Array(out))
        }
        other => {
            warn(
                reference.pointer.clone(),
                "a map or a list, to read `each` entry from",
                crate::definition::describe(other),
            );
            None
        }
    }
}

/// The value of a map that Roblox keeps as a list of objects (`as-list`, "A map kept as a list" in
/// `docs/13`): each object is an entry, with its key and its text at the pointers the property says. An
/// object with no text (missing or null) is an entry that is not there: Roblox lists a translation
/// that has none as nothing. `None`, with a warning, when the value is not a list, an element is not
/// an object, a key is not text that is not empty, a text is something other than text, or two
/// objects have one key: the property is unknown, and nothing is guessed.
fn apply_as_list(
    property: &PropertyDef,
    reference: &ReadRef,
    value: Value,
    ctx: &mut Ctx<'_>,
) -> Option<Value> {
    let Some(form) = &property.as_list else {
        return Some(value);
    };
    let mut warn = |pointer: String, expected: &str, found: String| {
        ctx.warnings.push(Warning {
            context: ctx.context.to_owned(),
            pointer,
            expected: expected.to_owned(),
            found,
        });
    };
    let Value::Array(items) = &value else {
        warn(
            reference.pointer.clone(),
            "a list of objects, to read the map from",
            crate::definition::describe(&value),
        );
        return None;
    };
    let mut out = serde_json::Map::new();
    for (index, item) in items.iter().enumerate() {
        let here = format!("{}/{index}", reference.pointer);
        if !item.is_object() {
            warn(
                here,
                "an object with a key and a value",
                crate::definition::describe(item),
            );
            return None;
        }
        let key = match item.pointer(&form.key) {
            Some(Value::String(key)) if !key.is_empty() => key.clone(),
            other => {
                warn(
                    format!("{here}{}", form.key),
                    "the entry's key, as text that is not empty",
                    other.map_or_else(|| "missing".to_owned(), crate::definition::describe),
                );
                return None;
            }
        };
        let text = match item.pointer(&form.value) {
            None | Some(Value::Null) => continue,
            Some(Value::String(text)) => Value::String(text.clone()),
            Some(other) => {
                warn(
                    format!("{here}{}", form.value),
                    "the entry's value, as text",
                    crate::definition::describe(other),
                );
                return None;
            }
        };
        if out.insert(key.clone(), text).is_some() {
            warn(
                format!("{here}{}", form.key),
                "one entry for each key",
                format!("`{key}` is listed twice"),
            );
            return None;
        }
    }
    Some(Value::Object(out))
}

/// The value of a list of text (`text-elements`) as the project writes it: an element Roblox
/// returns as a whole number is its decimal text, as the project's is turned into when it is
/// loaded, so that the two compare as equal. `None`, with a warning, when an element is neither text
/// nor a whole number. A value that is not a list is left as it is, for the comparison to say.
fn apply_text(
    property: &PropertyDef,
    reference: &ReadRef,
    value: Value,
    ctx: &mut Ctx<'_>,
) -> Option<Value> {
    if !property.text_elements {
        return Some(value);
    }
    let Value::Array(items) = &value else {
        return Some(value);
    };
    let mut out = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let Some(text) = text_element(item) else {
            ctx.warnings.push(Warning {
                context: ctx.context.to_owned(),
                pointer: format!("{}/{index}", reference.pointer),
                expected: "text or a whole number".to_owned(),
                found: crate::definition::describe(item),
            });
            return None;
        };
        out.push(Value::String(text));
    }
    Some(Value::Array(out))
}

/// A map key as a pointer segment.
fn escape_key(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

fn read_flags(
    members: &[(String, ReadRef)],
    omitted_when_unset: bool,
    ctx: &mut Ctx<'_>,
) -> Lookup<Value> {
    let mut on = Vec::new();
    let mut unknown = false;
    for (name, reference) in members {
        match read_ref(&PropertyKind::Boolean, reference, ctx) {
            Lookup::Known(Value::Bool(true)) => on.push(name.clone()),
            Lookup::Unknown => unknown = true,
            Lookup::Absent => {
                if !omitted_when_unset && presence(reference, ctx) == Some(Presence::Missing) {
                    warn_missing(reference, ctx);
                    unknown = true;
                }
            }
            Lookup::Known(_) => {}
        }
    }
    if unknown {
        return Lookup::Unknown;
    }
    on.sort();
    Lookup::Known(Value::Array(on.into_iter().map(Value::String).collect()))
}

/// Say once that a pointer could not be resolved, because a context value or the item's ID that it
/// needs is not known.
fn warn_unresolved(reference: &ReadRef, reason: String, ctx: &mut Ctx<'_>) {
    if ctx.warned.insert(reason.clone()) {
        ctx.warnings.push(Warning {
            context: ctx.context.to_owned(),
            pointer: reference.pointer.clone(),
            expected: "a context value that could be read".to_owned(),
            found: reason,
        });
    }
}

/// A time that is not RFC 3339 is unknown, with a warning that names the pointer it was read at.
fn checked_time(
    kind: &PropertyKind,
    lookup: Lookup<Value>,
    pointer: &str,
    ctx: &mut Ctx<'_>,
) -> Lookup<Value> {
    if matches!(kind, PropertyKind::Time)
        && let Lookup::Known(Value::String(text)) = &lookup
        && parse_instant(text).is_none()
    {
        ctx.warnings.push(Warning {
            context: ctx.context.to_owned(),
            pointer: pointer.to_owned(),
            expected: "an RFC 3339 date and time".to_owned(),
            found: format!("string \"{}\"", clip(text)),
        });
        return Lookup::Unknown;
    }
    lookup
}

/// Read a pointer with a `$id` segment: the member of an object that the item's ID names, then the
/// rest of the pointer below it ("Reading a member of a map" in `docs/13`). An object with no such
/// member reads nothing, as a missing field does.
fn read_member(
    kind: &PropertyKind,
    reference: &ReadRef,
    (before, after): (&str, &str),
    root: &Value,
    ctx: &mut Ctx<'_>,
) -> Lookup<Value> {
    let resolved = match ctx.sources.item_id() {
        None => Err(NO_ID.to_owned()),
        Some(id) => ctx
            .sources
            .resolve(before)
            .and_then(|before| Ok((before, ctx.sources.resolve(after)?, id))),
    };
    let (before, after, id) = match resolved {
        Ok(found) => found,
        Err(reason) => {
            warn_unresolved(reference, reason, ctx);
            return Lookup::Unknown;
        }
    };
    match walk_to_member(root, &before, id, ctx.context, ctx.warnings) {
        Walked::Member(member) => {
            let lookup = read_below(
                member,
                (&before, &after),
                id,
                ctx.context,
                ctx.warnings,
                |reader, below| read_typed(kind, reader, below),
            );
            let pointer = format!("{before}/{}{after}", escape_key(id));
            checked_time(kind, lookup, &pointer, ctx)
        }
        Walked::Null | Walked::Missing => Lookup::Absent,
        Walked::WrongShape => Lookup::Unknown,
    }
}

fn read_ref(kind: &PropertyKind, reference: &ReadRef, ctx: &mut Ctx<'_>) -> Lookup<Value> {
    match ctx.sources.get(&reference.source) {
        Some(root) => {
            if let Some(split) = split_id_segment(&reference.pointer) {
                return read_member(kind, reference, split, root, ctx);
            }
            let pointer = match ctx.sources.resolve(&reference.pointer) {
                Ok(pointer) => pointer,
                Err(reason) => {
                    warn_unresolved(reference, reason, ctx);
                    return Lookup::Unknown;
                }
            };
            let mut reader = Reader::new(root, ctx.context, ctx.warnings);
            let lookup = read_typed(kind, &mut reader, &pointer);
            checked_time(kind, lookup, &pointer, ctx)
        }
        None => {
            if let Some(reason) = ctx.sources.failure(&reference.source) {
                if ctx.warned.insert(reference.source.clone()) {
                    let context = if ctx.sources.shared.contains(&reference.source) {
                        format!("read {}", reference.source)
                    } else {
                        ctx.context.to_owned()
                    };
                    ctx.warnings.push(Warning {
                        context,
                        pointer: format!("{}:", reference.source),
                        expected: "a successful read".to_owned(),
                        found: reason.to_owned(),
                    });
                }
                Lookup::Unknown
            } else {
                Lookup::Absent
            }
        }
    }
}

/// What is at a reference, or `None` when its source is not there (it failed, or was not asked).
fn presence(reference: &ReadRef, ctx: &Ctx<'_>) -> Option<Presence> {
    ctx.sources.presence(&reference.source, &reference.pointer)
}

fn warn_missing(reference: &ReadRef, ctx: &mut Ctx<'_>) {
    ctx.warnings.push(Warning {
        context: ctx.context.to_owned(),
        pointer: reference.pointer.clone(),
        expected: "the field to be in the response".to_owned(),
        found: "no such field".to_owned(),
    });
}

fn read_typed(kind: &PropertyKind, reader: &mut Reader<'_, '_>, pointer: &str) -> Lookup<Value> {
    match kind {
        PropertyKind::String | PropertyKind::Time => reader.string(pointer).map(Value::String),
        PropertyKind::Uuid => reader
            .string(pointer)
            .map(|text| Value::String(canonical_uuid(&text).unwrap_or(text))),
        PropertyKind::Json => reader.value(pointer).map(canonical_json),
        PropertyKind::File { .. } => reader.id(pointer).map(Value::String),
        PropertyKind::Integer => reader.integer(pointer).map(Value::from),
        PropertyKind::Number => match reader.number(pointer) {
            Lookup::Known(f) => match canonical_number(f) {
                Some(v) => Lookup::Known(v),
                None => Lookup::Unknown,
            },
            Lookup::Absent => Lookup::Absent,
            Lookup::Unknown => Lookup::Unknown,
        },
        PropertyKind::Boolean => reader.boolean(pointer).map(Value::Bool),
        PropertyKind::Enum { values } => {
            match reader.value(pointer) {
                Lookup::Known(Value::String(text)) => {
                    let text = text.trim();
                    if let Some(v) = values.iter().find(|v| v.wire.eq_ignore_ascii_case(text)) {
                        return Lookup::Known(Value::String(v.name.clone()));
                    }
                }
                Lookup::Known(_) => {}
                Lookup::Absent => return Lookup::Absent,
                Lookup::Unknown => return Lookup::Unknown,
            }
            let variants: Vec<Variant<'_>> = values
                .iter()
                .map(|v| Variant {
                    name: &v.name,
                    number: v.number,
                })
                .collect();
            reader.enumeration(pointer, &variants).map(Value::String)
        }
        // Flags are read member by member, never through this function.
        PropertyKind::Flags { .. } => Lookup::Unknown,
        // A sealed value has no read: Roblox never returns it.
        PropertyKind::Sealed { .. } => Lookup::Unknown,
    }
}

/// The start of a long text, so a warning stays short.
fn clip(text: &str) -> String {
    let short: String = text.chars().take(60).collect();
    if short.len() < text.len() {
        format!("{short}...")
    } else {
        short
    }
}
