//! Small helpers the engine needs: parameters, source selection and labels.

use std::borrow::Cow;
use std::collections::BTreeSet;

use rbx_web::lenient::{Lookup, Presence, Reader, Warning, Warnings};
use serde_json::{Map, Value};

use crate::definition::{
    Definition, ListDef, ParamValue, PropertyDef, PropertyKind, ReadRef, context_name,
};
use crate::desired::value_eq;
use crate::member::split_id_segment;
use crate::observe::Sources;

/// A context value as read: its name, and its text or the reason it could not be read.
pub type ContextValues = Vec<(String, Result<String, String>)>;

/// A value read afresh for `$read.<source>:/pointer`: where it was read, and the value or the
/// reason it could not be read.
#[derive(Debug, Clone, PartialEq)]
pub struct FreshValue {
    pub source: String,
    pub pointer: String,
    pub value: Result<Value, String>,
}

/// What the parameter expressions can be resolved against.
#[derive(Debug, Clone, Copy, Default)]
pub struct ParamContext<'a> {
    pub id: Option<&'a str>,
    pub experience_id: Option<&'a str>,
    pub parent_id: Option<&'a str>,
    pub value: Option<&'a Value>,
    /// The definition's context values, for `$context.<name>`.
    pub context: &'a [(String, Result<String, String>)],
    /// Values read afresh for `$read.<source>:/pointer`.
    pub fresh: &'a [FreshValue],
}

/// Turn parameter definitions into request values. `Err` names the expression that could not
/// be resolved.
pub fn resolve_params(
    params: &[(String, ParamValue)],
    context: &ParamContext<'_>,
) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    for (name, param) in params {
        let resolved = match param {
            ParamValue::Literal(v) => v.clone(),
            ParamValue::Id => text(context.id, "$id", name)?,
            ParamValue::IdPiece(index) => {
                let id = context.id.ok_or_else(|| {
                    format!(
                        "`$id.{index}` needs the item's ID, and the item has none yet (parameter `{name}`)"
                    )
                })?;
                Value::String(
                    crate::id_pieces::id_piece(id, *index)
                        .map_err(|e| format!("{e} (parameter `{name}`)"))?,
                )
            }
            ParamValue::ExperienceId => text(context.experience_id, "$experience.id", name)?,
            ParamValue::ParentId => text(context.parent_id, "$parent.id", name)?,
            ParamValue::Value => context
                .value
                .cloned()
                .ok_or_else(|| format!("$value has no value (parameter `{name}`)"))?,
            ParamValue::Context(wanted) => Value::String(context_text(context.context, wanted)?),
            ParamValue::Property(wanted) => Value::String(
                property_text(context.context, wanted)
                    .map_err(|e| format!("{e} (parameter `{name}`)"))?,
            ),
            ParamValue::Read(reference) => fresh_value(context.fresh, reference)
                .map_err(|e| format!("{e} (parameter `{name}`)"))?,
            ParamValue::Response(pointer) => {
                return Err(format!(
                    "$response:{pointer} is only available in a follow-up call (parameter `{name}`)"
                ));
            }
            ParamValue::Idempotency => {
                return Err(format!(
                    "$idempotency is made from a JSON body, so it needs a create with `body: json` (parameter `{name}`)"
                ));
            }
        };
        out.insert(name.clone(), resolved);
    }
    Ok(out)
}

/// The value read afresh for a `$read`, or the error that says why there is none. A null counts as
/// there being none.
pub(crate) fn fresh_value(fresh: &[FreshValue], reference: &ReadRef) -> Result<Value, String> {
    let name = format!("$read.{}:{}", reference.source, reference.pointer);
    match fresh
        .iter()
        .find(|f| f.source == reference.source && f.pointer == reference.pointer)
    {
        Some(FreshValue {
            value: Ok(Value::Null),
            ..
        }) => Err(format!("`{name}` is null")),
        Some(FreshValue { value: Ok(v), .. }) => Ok(v.clone()),
        Some(FreshValue {
            value: Err(why), ..
        }) => Err(format!("`{name}` could not be read: {why}")),
        None => Err(format!("`{name}` was not read")),
    }
}

/// The text of one context value, or the error that says why there is none.
pub(crate) fn context_text(
    context: &[(String, Result<String, String>)],
    name: &str,
) -> Result<String, String> {
    match context.iter().find(|(n, _)| n == name) {
        Some((_, Ok(text))) => Ok(text.clone()),
        Some((_, Err(reason))) => Err(unreadable(name, reason)),
        None => Err(unreadable(name, "there is no such context value")),
    }
}

fn unreadable(name: &str, reason: &str) -> String {
    format!("context value `{name}` could not be read: {reason}")
}

/// The name under which `ParamContext::context` holds the value `$property.<name>` takes. A context
/// value's name has no dot, so none can be mistaken for it.
fn property_key(name: &str) -> String {
    format!("property.{name}")
}

/// The text `$property.<name>` stands for, or why there is none.
pub(crate) fn property_text(
    context: &[(String, Result<String, String>)],
    name: &str,
) -> Result<String, String> {
    match context.iter().find(|(n, _)| *n == property_key(name)) {
        Some((_, Ok(text))) => Ok(text.clone()),
        Some((_, Err(reason))) => Err(format!("`$property.{name}` is not available: {reason}")),
        None => Err(format!("`$property.{name}` has no value")),
    }
}

/// The entry of `ParamContext::context` that gives `$property.<name>` the value of the property
/// `name` of `definition`: `value` as a parameter takes it, as text (an enum's value is the way the
/// API spells it), or the reason a parameter cannot take it ("A property's value in a parameter" in
/// `docs/13`). A call on a new item is given the project's value, and a call on an existing one
/// the value the item has.
pub fn property_value(
    definition: &Definition,
    name: &str,
    value: &Value,
) -> (String, Result<String, String>) {
    let text = match (definition.property(name), value) {
        (None, _) => Err(format!("the kind has no property `{name}`")),
        (Some(_), Value::Null) => Err("it has no value".to_owned()),
        (Some(property), value) => match crate::plan::wire_value(property, value) {
            Value::String(text) => Ok(text),
            number @ (Value::Number(_) | Value::Bool(_)) => Ok(crate::plan::scalar_text(&number)),
            _ => Err("a parameter takes text, a number or a boolean".to_owned()),
        },
    };
    (property_key(name), text)
}

/// The entry of `ParamContext::context` for `$property.<name>` when the value cannot be had, and why.
pub fn property_unavailable(name: &str, reason: &str) -> (String, Result<String, String>) {
    (property_key(name), Err(reason.to_owned()))
}

/// The properties `$property.<name>` names among these parameters, in order, each once.
pub fn param_properties(params: &[(String, ParamValue)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (_, value) in params {
        if let ParamValue::Property(name) = value
            && !out.contains(name)
        {
            out.push(name.clone());
        }
    }
    out
}

/// The properties the create names in its parameters, or makes the new item's ID of: the project's
/// value of each is in the path (or the query) of the create, or in the ID it records, and the project
/// must set them. Those of the parameters first, then the pieces of the ID that are not among them.
pub fn create_property_params(definition: &Definition) -> Vec<String> {
    let Some(create) = definition.create.as_ref() else {
        return Vec::new();
    };
    let mut names = param_properties(&create.params);
    for name in &create.id_from {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    names
}

/// The ID a create makes the new item's of the project's values (`id: [$property.a, $property.b]`, "A
/// create the list shows under another ID" in `docs/13`), as apply records it: the text of each property
/// the create names, as a parameter takes it, joined by `/` in the order written. `desired` is every value
/// the project sets for the item. The plan has this ID before anything is sent, and looks it up.
///
/// `None` when the create does not say its ID so (it is a pointer in the answer, or the kind has no
/// create); `Some(Err(..))` says which piece the project does not set, or has no text.
pub fn new_item_id(
    definition: &Definition,
    desired: &[(String, Value)],
) -> Option<Result<String, String>> {
    let create = definition
        .create
        .as_ref()
        .filter(|create| !create.id_from.is_empty())?;
    let held = create_property_values(definition, desired);
    let mut pieces = Vec::with_capacity(create.id_from.len());
    for name in &create.id_from {
        match property_text(&held, name) {
            Ok(text) => pieces.push(text),
            Err(reason) => return Some(Err(reason)),
        }
    }
    Some(Ok(crate::id_pieces::join_pieces(
        &pieces,
        definition.id_is_pieces(),
    )))
}

/// What a create takes of the project for each property it names, in its parameters or in the pieces of
/// the ID it makes (`$context` entries `property.<name>`, see [`property_value`]): the project's value;
/// and, for a piece of the ID of a kind with `id: pieces` that the project leaves out, the property's
/// default (an entry with no context has an empty one). A property the project does not set and that
/// nothing stands in for has no entry.
pub fn create_property_values(
    definition: &Definition,
    desired: &[(String, Value)],
) -> ContextValues {
    create_property_params(definition)
        .iter()
        .filter_map(|name| {
            desired
                .iter()
                .find(|(n, _)| n == name)
                .map(|(n, value)| property_value(definition, n, value))
                .or_else(|| piece_stand_in(definition, name))
        })
        .collect()
}

/// The properties a create names that the project does not set and nothing stands in for: the call
/// cannot be made without them ([`create_property_values`]).
pub fn create_params_unset(definition: &Definition, desired: &[(String, Value)]) -> Vec<String> {
    create_property_params(definition)
        .into_iter()
        .filter(|name| {
            !desired.iter().any(|(n, _)| n == name) && piece_stand_in(definition, name).is_none()
        })
        .collect()
}

/// The value that stands in for a piece of the ID that the project does not set: the property's default,
/// for a kind with `id: pieces` (an entry with no context has an empty one). A property the create takes in
/// a parameter is the project's to set, and nothing stands in for it.
fn piece_stand_in(definition: &Definition, name: &str) -> Option<(String, Result<String, String>)> {
    if !definition.id_is_pieces() {
        return None;
    }
    let create = definition.create.as_ref()?;
    if !create.id_from.iter().any(|n| n == name) || create_names_in_params(definition, name) {
        return None;
    }
    let default = definition.property(name)?.default.as_ref()?;
    Some(property_value(definition, name, default))
}

/// The values a list made for each value is made for ("A list made for each value" in `docs/13`): the
/// value the project gives the scope's property for each item that sets it (`values`), then the scope
/// each ID state holds carries (`ids`, each taken apart as the kind's `id: pieces` says), each value
/// once, in that order. A value that is not text, and an empty one, is left out: no call is made for it.
/// Empty for a list that has no scope.
pub fn scope_values<'a>(
    list: &ListDef,
    values: impl IntoIterator<Item = &'a Value>,
    ids: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if list.scope.is_none() {
        return out;
    }
    // A `uuid` scope is kept in one form (lower case) wherever its values come from, the project's included:
    // a table the project writes in capitals is the table state holds in small letters.
    let uuid = list.scope.as_ref().is_some_and(|scope| scope.uuid);
    let one_form = |value: String| {
        if uuid {
            crate::desired::canonical_uuid(&value).unwrap_or(value)
        } else {
            value
        }
    };
    let from_project = values
        .into_iter()
        .filter_map(|value| match value {
            Value::String(text) => Some(text.clone()),
            _ => None,
        })
        .map(one_form);
    // The IDs of the parent's items are the values themselves; the IDs of the kind's own items carry
    // theirs as a piece.
    let of_parent = list.scope.as_ref().is_some_and(|scope| scope.of_parent);
    let from_state = ids
        .into_iter()
        .filter_map(|id| {
            if of_parent {
                Some(id.to_owned())
            } else {
                list.scope_of_id(id)
            }
        })
        .map(one_form);
    for value in from_project.chain(from_state) {
        if !value.is_empty() && !out.contains(&value) {
            out.push(value);
        }
    }
    out
}

/// Whether the create takes the property's value in a parameter, as opposed to only making the new
/// item's ID of it ([`create_property_params`] holds both).
pub fn create_names_in_params(definition: &Definition, name: &str) -> bool {
    definition
        .create
        .as_ref()
        .is_some_and(|create| param_properties(&create.params).iter().any(|n| n == name))
}

/// The properties a call on an existing item names: in its parameters, where the item's value of
/// each is what the call is addressed by, and in the `fixed` of an update target, where it is a field
/// of the body ("A property's value in a parameter" in `docs/13`). `target` is an update target's
/// name, or `remove`.
pub fn item_property_params(definition: &Definition, target: &str) -> Vec<String> {
    let call = if target == "remove" {
        match &definition.remove {
            crate::writes::RemoveDef::Call(call) => Some(&**call),
            _ => None,
        }
    } else {
        definition
            .update
            .iter()
            .find(|(name, _)| name == target)
            .map(|(_, call)| call)
    };
    let Some(call) = call else {
        return Vec::new();
    };
    let mut out = param_properties(&call.params);
    for (_, fixed) in &call.fixed {
        if let ParamValue::Property(name) = &fixed.value
            && !out.contains(name)
        {
            out.push(name.clone());
        }
    }
    out
}

/// Why a pointer that names the item's ID (a selection step by `$id`, or a `$id` segment) cannot be
/// read when the item has no ID yet.
pub(crate) const NO_ID: &str = "`$id` is not known: the item has no ID yet";

/// A pointer with every `$context.<name>` in a selection step replaced by that value's text,
/// escaped as RFC 6901 needs. `Err` names the context value that has no text, and why. A `$id`
/// in a selection step has no item to stand for here, and is an `Err` as well.
///
/// Every place that walks a definition's read pointer through a response goes through this, or
/// through `resolve_pointer_for` when the item's ID is known.
pub fn resolve_pointer<'p>(
    pointer: &'p str,
    context: &[(String, Result<String, String>)],
) -> Result<Cow<'p, str>, String> {
    resolve_pointer_for(pointer, context, None)
}

/// As `resolve_pointer`, with `id`, the item's own ID, for a selection step `[name=$id]`. `None`
/// means the item has no ID yet, and a pointer that selects by it cannot be read.
pub fn resolve_pointer_for<'p>(
    pointer: &'p str,
    context: &[(String, Result<String, String>)],
    id: Option<&str>,
) -> Result<Cow<'p, str>, String> {
    // A `$id` segment is the member the item's ID names, and is read in two parts (`crate::member`),
    // so it stays as it is; what is checked here is that the item has an ID to name it by.
    if id.is_none() && split_id_segment(pointer).is_some() {
        return Err(NO_ID.to_owned());
    }
    if !pointer.contains("$context.") && !pointer.contains("=$id]") {
        return Ok(Cow::Borrowed(pointer));
    }
    let escape = |text: &str| text.replace('~', "~0").replace('/', "~1");
    let mut out = String::with_capacity(pointer.len());
    for (i, segment) in pointer.split('/').enumerate() {
        if i > 0 {
            out.push('/');
        }
        let selection = segment
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .and_then(|s| s.split_once('='));
        let Some((member, wanted)) = selection else {
            out.push_str(segment);
            continue;
        };
        let text = if wanted == "$id" {
            match id {
                Some(id) => id.to_owned(),
                None => return Err(NO_ID.to_owned()),
            }
        } else if let Some(name) = wanted.strip_prefix("$context.") {
            context_text(context, name)?
        } else {
            out.push_str(segment);
            continue;
        };
        out.push('[');
        out.push_str(member);
        out.push('=');
        out.push_str(&escape(&text));
        out.push(']');
    }
    Ok(Cow::Owned(out))
}

/// Why a property could not be read, when a source it reads from failed or a context value its
/// pointers need could not be read. `None` when neither is the case.
pub fn read_failure(property: &PropertyDef, sources: &Sources) -> Option<String> {
    property.read_refs().find_map(|reference| {
        if let Some(reason) = sources.failure(&reference.source) {
            return Some(reason.to_owned());
        }
        sources.resolve(&reference.pointer).err()
    })
}

fn params_use_context(params: &[(String, ParamValue)]) -> bool {
    params
        .iter()
        .any(|(_, p)| matches!(p, ParamValue::Context(_)))
}

fn pointer_uses_context(pointer: &str) -> bool {
    pointer.contains("$context.")
}

fn target_uses_context(definition: &Definition, target: &crate::writes::TargetDef) -> bool {
    let fixed_uses = |fixed: &[(String, crate::writes::FixedValue)]| {
        fixed
            .iter()
            .any(|(_, f)| matches!(f.value, ParamValue::Context(_)))
    };
    // A `$read` calls one of the kind's sources again, and that source may need context.
    let reads_use_context = |value: &ParamValue| {
        matches!(value, ParamValue::Read(r)
            if definition.source(&r.source).is_some_and(|s| params_use_context(&s.params)))
    };
    params_use_context(&target.params)
        || target
            .wait
            .as_ref()
            .is_some_and(|w| params_use_context(&w.params))
        || fixed_uses(&target.fixed)
        || target.params.iter().any(|(_, v)| reads_use_context(v))
        || target
            .fixed
            .iter()
            .any(|(_, f)| reads_use_context(&f.value))
        || target.then.as_ref().is_some_and(|t| {
            params_use_context(&t.params)
                || fixed_uses(&t.fixed)
                || t.params.iter().any(|(_, v)| reads_use_context(v))
                || t.fixed.iter().any(|(_, f)| reads_use_context(&f.value))
        })
}

/// True when the kind's `list` uses a context value, in its parameters, its `items` pointer or a
/// value in `where` or `except`.
pub fn listing_uses_context(definition: &Definition) -> bool {
    definition.list.as_ref().is_some_and(|l| {
        params_use_context(&l.params)
            || pointer_uses_context(&l.items)
            || l.filters
                .iter()
                .chain(l.except.iter())
                .any(|(_, wanted)| wanted.as_str().is_some_and(|w| context_name(w).is_some()))
    })
}

/// True when the kind's label rules read through a context value.
pub fn labelling_uses_context(definition: &Definition) -> bool {
    definition.label.as_ref().is_some_and(|label| {
        label
            .fixed
            .iter()
            .map(|f| &f.when)
            .chain(label.sources())
            .any(|r| pointer_uses_context(&r.pointer))
    })
}

/// True when reading these properties (all when `names` is `None`) uses a context value: a
/// pointer selects by one, a source they read takes one in its parameters, or they read `item`
/// and the list uses one.
pub fn reading_uses_context(definition: &Definition, names: Option<&[&str]>) -> bool {
    definition
        .properties
        .iter()
        .filter(|(name, _)| names.is_none_or(|n| n.contains(&name.as_str())))
        .flat_map(|(_, p)| p.read_refs())
        .any(|r| {
            pointer_uses_context(&r.pointer)
                || if r.source == "item" {
                    listing_uses_context(definition)
                } else {
                    definition
                        .source(&r.source)
                        .is_some_and(|s| params_use_context(&s.params))
                }
        })
}

/// True when an `import` entry of one of these file properties (all when `names` is `None`)
/// uses a context value, in its parameters or its `location`.
pub fn importing_uses_context(definition: &Definition, names: Option<&[&str]>) -> bool {
    definition
        .properties
        .iter()
        .filter(|(name, _)| names.is_none_or(|n| n.contains(&name.as_str())))
        .any(|(_, p)| match &p.kind {
            crate::definition::PropertyKind::File { import, .. } => import.iter().any(|i| {
                params_use_context(&i.params)
                    || i.location.as_deref().is_some_and(pointer_uses_context)
                    || i.url
                        .as_ref()
                        .is_some_and(|u| pointer_uses_context(&u.pointer))
            }),
            _ => false,
        })
}

/// True when the calls that writing these properties would make use a context value: `create`
/// (when `creating`), the `remove` call (when `removing`), and every update target that at least
/// one of the properties writes to, by `write`, `write-when` or a flag member.
pub fn writing_uses_context(
    definition: &Definition,
    names: &[&str],
    creating: bool,
    removing: bool,
) -> bool {
    // A sealed value is encrypted to a key that a context value reads.
    if definition
        .properties
        .iter()
        .filter(|(name, _)| names.contains(&name.as_str()))
        .any(|(_, p)| {
            matches!(
                p.kind,
                PropertyKind::Sealed {
                    seal: ParamValue::Context(_)
                }
            )
        })
    {
        return true;
    }
    if creating
        && definition
            .create
            .as_ref()
            .is_some_and(|t| target_uses_context(definition, t))
    {
        return true;
    }
    if removing
        && let crate::writes::RemoveDef::Call(target) = &definition.remove
        && target_uses_context(definition, target)
    {
        return true;
    }
    definition.update.iter().any(|(target_name, target)| {
        target_uses_context(definition, target)
            && definition
                .properties
                .iter()
                .filter(|(name, _)| names.contains(&name.as_str()))
                .any(|(_, p)| {
                    p.write
                        .iter()
                        .chain(p.flag_writes.iter().map(|(_, r)| r))
                        .any(|r| r.target == *target_name)
                        || p.write_when.iter().any(|(_, r)| r.target == *target_name)
                })
    })
}

/// The names of the sources the definition's context values read from, in `read` order.
pub fn context_sources(definition: &Definition) -> Vec<String> {
    definition
        .read
        .iter()
        .filter(|(name, _)| definition.context.iter().any(|(_, r)| r.source == *name))
        .map(|(name, _)| name.clone())
        .collect()
}

/// Read every context value out of sources that were already called. A value that is missing,
/// null, not text or a number, or whose source failed, is an `Err` with the reason, and a warning
/// is recorded for all but a failed source (which already has its reason).
pub fn resolve_context(
    definition: &Definition,
    sources: &Sources,
    warnings: &mut Warnings,
) -> ContextValues {
    let mut out = Vec::new();
    for (name, reference) in &definition.context {
        out.push((
            name.clone(),
            read_context_value(
                name,
                reference,
                definition.context_strip_of(name),
                sources,
                warnings,
            ),
        ));
    }
    out
}

fn read_context_value(
    name: &str,
    reference: &ReadRef,
    strip: Option<&str>,
    sources: &Sources,
    warnings: &mut Warnings,
) -> Result<String, String> {
    if let Some(reason) = sources.failure(&reference.source) {
        return Err(reason.to_owned());
    }
    let Some(root) = sources.get(&reference.source) else {
        return Err(format!("source `{}` was not read", reference.source));
    };
    let place = format!("context {name}");
    let pointer = reference.pointer.as_str();
    let mut warn = |expected: &str, found: &str| {
        warnings.push(Warning {
            context: place.clone(),
            pointer: pointer.to_owned(),
            expected: expected.to_owned(),
            found: found.to_owned(),
        });
    };
    let mut scratch = Warnings::new();
    let mut reader = Reader::new(root, place.clone(), &mut scratch);
    let found = reader.value(pointer);
    if let (Some(prefix), Lookup::Known(Value::String(_) | Value::Number(_))) = (strip, &found) {
        let text = match &found {
            Lookup::Known(Value::String(text)) => text.clone(),
            Lookup::Known(other) => other.to_string(),
            _ => String::new(),
        };
        return match text.strip_prefix(prefix) {
            Some(rest) if !rest.is_empty() => Ok(rest.to_owned()),
            Some(_) => {
                warn(&format!("text with something after `{prefix}`"), "nothing");
                Err(format!(
                    "the value at `{pointer}` is `{text}`, and nothing follows `{prefix}`"
                ))
            }
            None => {
                warn(
                    &format!("text that starts with `{prefix}`"),
                    "text that starts another way",
                );
                Err(format!(
                    "the value at `{pointer}` is `{text}`, which does not start with `{prefix}`"
                ))
            }
        };
    }
    match found {
        Lookup::Known(Value::String(text)) => Ok(text.clone()),
        Lookup::Known(Value::Number(number)) => Ok(number.to_string()),
        Lookup::Known(other) => {
            let kind = match other {
                Value::Bool(_) => "boolean",
                Value::Array(_) => "array",
                _ => "object",
            };
            warn("text or a number", kind);
            Err(format!(
                "expected text or a number at `{pointer}`, found {kind}"
            ))
        }
        Lookup::Absent => {
            if reader.presence(pointer) == Presence::Null {
                warn("text or a number", "null");
                Err(format!("the field `{pointer}` is null"))
            } else {
                warn("the field to be in the response", "no such field");
                Err(format!("the field `{pointer}` is not in the response"))
            }
        }
        Lookup::Unknown => {
            warn("text or a number", "something that could not be read");
            Err(format!("the response could not be read at `{pointer}`"))
        }
    }
}

fn text(value: Option<&str>, expression: &str, name: &str) -> Result<Value, String> {
    value
        .map(|v| Value::String(v.to_owned()))
        .ok_or_else(|| format!("{expression} is not available (parameter `{name}`)"))
}

/// The source names needed to read these properties (all properties when `names` is `None`),
/// in `read` order, without `item`. Names that are not properties are ignored.
pub fn sources_needed(definition: &Definition, names: Option<&[&str]>) -> Vec<String> {
    let mut needed: BTreeSet<&str> = BTreeSet::new();
    for (name, property) in &definition.properties {
        if names.is_some_and(|n| !n.contains(&name.as_str())) {
            continue;
        }
        for reference in property.read_refs() {
            needed.insert(&reference.source);
        }
    }
    definition
        .read
        .iter()
        .filter(|(name, _)| needed.contains(name.as_str()))
        .map(|(name, _)| name.clone())
        .collect()
}

/// True when reading any of these properties (all properties when `names` is `None`) needs
/// the list item: at least one of them has a read on `item`.
pub fn reads_item(definition: &Definition, names: Option<&[&str]>) -> bool {
    definition
        .properties
        .iter()
        .filter(|(name, _)| names.is_none_or(|n| n.contains(&name.as_str())))
        .any(|(_, property)| property.read_refs().any(|r| r.source == "item"))
}

/// Lower camel case, letters and digits only, starting with a letter.
///
/// `"First Capture!"` becomes `"firstCapture"`. Returns an empty string when nothing is left.
pub fn to_label(text: &str) -> String {
    let mut out = String::new();
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        let mut chars = word.chars();
        let Some(first) = chars.next() else {
            continue;
        };
        let rest = chars.as_str();
        // Keep the case inside a mixed-case word ("firstCapture"); lower an all-caps one.
        let keep = rest.chars().any(char::is_lowercase);
        if out.is_empty() {
            out.extend(first.to_lowercase());
        } else {
            out.extend(first.to_uppercase());
        }
        if keep {
            out.push_str(rest);
        } else {
            out.extend(rest.chars().flat_map(char::to_lowercase));
        }
    }
    out.trim_start_matches(|c: char| !c.is_alphabetic())
        .to_owned()
}

/// Name an existing item: a matching `fixed` rule, else the `from` value, else the kind's name.
/// A label in `taken` gets a number appended (`vip`, `vip2`).
pub fn suggest_label(
    definition: &Definition,
    sources: &Sources,
    taken: &BTreeSet<String>,
) -> String {
    let mut base = None;
    if let Some(rule) = &definition.label {
        for fixed in &rule.fixed {
            if let Some(v) = read_value(sources, &fixed.when)
                && value_eq(&v, &fixed.equals)
            {
                base = Some(fixed.label.clone());
                break;
            }
        }
        // `from` is one field or several: the label is made of the texts of all of them, in order, and of none
        // when one cannot be read. A number is taken as its digits.
        if base.is_none() && rule.from.is_some() {
            let texts: Option<Vec<String>> = rule
                .sources()
                .map(|from| read_value(sources, from).and_then(|value| label_text(&value)))
                .collect();
            let label = to_label(&texts.unwrap_or_default().join(" "));
            if !label.is_empty() {
                base = Some(label);
            }
        }
    }
    let base = base.unwrap_or_else(|| {
        let label = to_label(&definition.kind);
        if label.is_empty() {
            "item".to_owned()
        } else {
            label
        }
    });
    if !taken.contains(&base) {
        return base;
    }
    (2u64..)
        .map(|n| format!("{base}{n}"))
        .find(|candidate| !taken.contains(candidate))
        .unwrap_or(base)
}

/// What a value says to a label: its text, or a whole number as its digits. Anything else says nothing.
fn label_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => number
            .as_i64()
            .map(|n| n.to_string())
            .or_else(|| number.as_u64().map(|n| n.to_string())),
        _ => None,
    }
}

fn read_value(sources: &Sources, reference: &ReadRef) -> Option<Value> {
    let root = sources.get(&reference.source)?;
    let pointer = sources.resolve(&reference.pointer).ok()?;
    let mut scratch = Warnings::new();
    let mut reader = Reader::new(root, "label", &mut scratch);
    match reader.value(&pointer) {
        Lookup::Known(v) => Some(v.clone()),
        _ => None,
    }
}

/// A property of a kind whose items sit in groups that names the group an item is in, and that the calls address
/// the item by ("A list in groups" in `docs/13`): a scoring configuration's ID, say, which a custom signal's calls
/// name in their paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupPlace {
    /// The property that holds the group's value.
    pub property: String,
    /// The position of the group's value among the pieces of an item's ID.
    pub index: usize,
    /// The name the group's value is kept under (`list.keep`), which each group the list returned has.
    pub member: String,
    /// How many pieces an item's ID has, and whether they are escaped (`id: pieces`) or only joined by `/`.
    pieces: usize,
    escaped: bool,
}

impl GroupPlace {
    /// The group's value in an item's ID. `None` when the ID does not split into the kind's number of pieces:
    /// with pieces that are only joined, a piece that holds `/` cannot be told from two.
    pub fn value_in(&self, id: &str) -> Option<String> {
        let found: Vec<String> = if self.escaped {
            crate::id_pieces::split_pieces(id)
        } else {
            id.split('/').map(str::to_owned).collect()
        };
        (found.len() == self.pieces)
            .then(|| found.into_iter().nth(self.index))
            .flatten()
    }
}

/// The properties of the kind that say which group of its list an item is in, as [`GroupPlace`]s: a piece of the
/// ID the create makes that is a member the list keeps from its group (not the key of a member), where the
/// create names the property in its parameters. Empty for a kind whose list is not in groups or whose create does
/// not name the group.
pub fn group_places(definition: &Definition) -> Vec<GroupPlace> {
    let (Some(list), Some(create)) = (&definition.list, &definition.create) else {
        return Vec::new();
    };
    if list.groups.is_none() {
        return Vec::new();
    }
    let parts = list.id.parts();
    parts
        .iter()
        .zip(&create.id_from)
        .enumerate()
        .filter_map(|(index, (part, property))| {
            let crate::definition::IdPart::Pointer(pointer) = part else {
                return None;
            };
            let member = pointer.trim_start_matches('/');
            let kept = list
                .keep
                .iter()
                .any(|(kept, from)| kept == member && from != crate::definition::KEY_ID);
            (kept && create_names_in_params(definition, property)).then(|| GroupPlace {
                property: property.clone(),
                index,
                member: member.to_owned(),
                pieces: parts.len(),
                escaped: list.pieces,
            })
        })
        .collect()
}
