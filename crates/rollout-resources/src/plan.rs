//! Which calls an apply would make. Pure: no I/O, and file contents are not read.

use serde_json::{Map, Value};

use crate::definition::{Definition, ParamValue, PropertyDef, PropertyKind};
use crate::helpers::{ParamContext, resolve_params};
use crate::writes::{BodyKind, FixedValue, RemoveDef, TargetDef, WaitDef, WriteRef};

/// One call an apply would make.
#[derive(Debug, Clone, PartialEq)]
pub struct WriteCall {
    /// `create`, or an update target's name.
    pub target: String,
    pub op: String,
    /// Resolved parameters, including the mask parameter when there is one.
    pub params: Map<String, Value>,
    pub body: WriteBody,
    /// The properties this call writes, in definition order.
    pub properties: Vec<String>,
    pub costs_robux: bool,
    pub id_pointer: Option<String>,
    pub identity_pointer: Option<String>,
    /// How to wait for the operation this call starts, with its parameters resolved.
    pub wait: Option<WaitCall>,
}

/// How to wait for the operation a write call started ("Waiting for an operation" in `docs/13`).
#[derive(Debug, Clone, PartialEq)]
pub struct WaitCall {
    /// The operation that reports progress. A GET.
    pub op: String,
    /// Its resolved parameters, except the one that takes the operation's ID.
    pub params: Map<String, Value>,
    /// Pointer, in the write's response, to the operation's ID.
    pub operation: String,
    /// The parameter of `op` that takes that ID.
    pub param: String,
    /// Pointer that reads `true` when the operation has finished.
    pub done: String,
    /// Pointer to the reason, when the operation finished by failing.
    pub failed: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WriteBody {
    None,
    Json(Value),
    Multipart {
        fields: Vec<(String, String)>,
        files: Vec<FilePart>,
    },
    Raw {
        property: String,
        path: String,
    },
}

/// A file in a multipart form. `path` is the property's value: reading it is the engine's job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePart {
    pub field: String,
    pub property: String,
    pub path: String,
}

/// The value as the API spells it: an enum's `wire` value; everything else unchanged.
pub fn wire_value(property: &PropertyDef, canonical: &Value) -> Value {
    if let PropertyKind::Enum { values } = &property.kind
        && let Value::String(name) = canonical
        && let Some(found) = values.iter().find(|v| v.name == *name)
    {
        return Value::String(found.wire.clone());
    }
    canonical.clone()
}

/// One value to put in a body.
struct Entry<'a> {
    property: &'a str,
    definition: &'a PropertyDef,
    pointer: &'a str,
    /// Already in wire form; for a flag member, the boolean.
    value: Value,
}

fn unescape(segment: &str) -> String {
    segment.replace("~1", "/").replace("~0", "~")
}

fn segments(pointer: &str) -> Vec<String> {
    pointer.split('/').skip(1).map(unescape).collect::<Vec<_>>()
}

fn set_at(root: &mut Value, pointer: &str, value: Value) {
    set_in(root, &segments(pointer), value);
}

/// Set a value at a path of already unescaped segments, creating parents as needed.
fn set_in(root: &mut Value, path: &[String], value: Value) {
    let mut current = root;
    for segment in path {
        if !current.is_object() {
            *current = Value::Object(Map::new());
        }
        let Value::Object(map) = current else {
            return;
        };
        current = map.entry(segment.clone()).or_insert(Value::Null);
    }
    *current = value;
}

fn scalar_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => {
            if n.is_f64()
                && let Some(f) = n.as_f64()
                && let Some(canonical) = crate::desired::canonical_number(f)
            {
                return canonical.to_string();
            }
            n.to_string()
        }
        other => other.to_string(),
    }
}

fn target_refs<'a>(
    property: &'a PropertyDef,
    target: &str,
) -> impl Iterator<Item = &'a WriteRef> + 'a {
    let target = target.to_owned();
    property
        .write
        .iter()
        .chain(property.flag_writes.iter().map(|(_, r)| r))
        .filter(move |r| r.target == target)
}

/// The other properties that must be sent whenever `name` is written.
///
/// A masked update names top-level fields. When several properties write into one such field,
/// as a social link's title and address do, the field is replaced as a whole, so sending one
/// property without the others could clear them. The companions of a property are the
/// properties that share the first pointer segment with it on an update target that has a
/// `mask`. Returned in definition order, without `name` itself.
pub fn written_together(definition: &Definition, name: &str) -> Vec<String> {
    let Some(property) = definition.property(name) else {
        return Vec::new();
    };
    let first = |reference: &WriteRef| segments(&reference.pointer).into_iter().next();
    let mut out: Vec<String> = Vec::new();
    for (target_name, target) in &definition.update {
        if target.mask.is_none() {
            continue;
        }
        let mine: Vec<String> = target_refs(property, target_name)
            .filter_map(first)
            .collect();
        if mine.is_empty() {
            continue;
        }
        for (other_name, other) in &definition.properties {
            if other_name == name || out.contains(other_name) {
                continue;
            }
            if target_refs(other, target_name)
                .filter_map(first)
                .any(|segment| mine.contains(&segment))
            {
                out.push(other_name.clone());
            }
        }
    }
    out
}

fn flag_on(desired: &Value, member: &str) -> bool {
    matches!(desired, Value::Array(items) if items.iter().any(|i| i.as_str() == Some(member)))
}

/// The entries target `name` gets from the given properties, in definition order.
fn entries_for<'a>(
    definition: &'a Definition,
    values: &'a [(String, Value)],
    name: &str,
) -> Vec<Entry<'a>> {
    let mut out = Vec::new();
    for (property_name, property) in &definition.properties {
        let Some((_, desired)) = values.iter().find(|(n, _)| n == property_name) else {
            continue;
        };
        for reference in &property.write {
            if reference.target == name {
                out.push(Entry {
                    property: property_name,
                    definition: property,
                    pointer: &reference.pointer,
                    value: wire_value(property, desired),
                });
            }
        }
        for (member, reference) in &property.flag_writes {
            if reference.target == name {
                out.push(Entry {
                    property: property_name,
                    definition: property,
                    pointer: &reference.pointer,
                    value: Value::Bool(flag_on(desired, member)),
                });
            }
        }
    }
    out
}

/// A fixed value as it goes in a body. `text_only` is for a form, where everything is text.
fn resolve_fixed(
    pointer: &str,
    fixed: &FixedValue,
    context: &ParamContext<'_>,
    text_only: bool,
) -> Result<Value, String> {
    let mut resolved = resolve_params(&[(pointer.to_owned(), fixed.value.clone())], context)
        .map_err(|e| format!("fixed `{pointer}`: {e}"))?;
    let value = resolved.remove(pointer).unwrap_or(Value::Null);
    if !fixed.integer || text_only {
        return Ok(value);
    }
    match &value {
        Value::String(text) if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) => text
            .parse::<u64>()
            .map(Value::from)
            .map_err(|_| format!("fixed `{pointer}`: `{text}` is too large for a number")),
        other => Err(format!(
            "fixed `{pointer}`: expected an ID of digits to send as a number, found {other}"
        )),
    }
}

fn build_call(
    name: &str,
    target: &TargetDef,
    entries: &[Entry<'_>],
    context: &ParamContext<'_>,
) -> Result<WriteCall, String> {
    let mut params =
        resolve_params(&target.params, context).map_err(|e| format!("target `{name}`: {e}"))?;
    let mut properties: Vec<String> = Vec::new();
    for entry in entries {
        if !properties.iter().any(|p| p == entry.property) {
            properties.push(entry.property.to_owned());
        }
    }
    let body = match target.body {
        BodyKind::None => WriteBody::None,
        BodyKind::Json => {
            let mut root = Value::Object(Map::new());
            for (pointer, fixed) in &target.fixed {
                let value = resolve_fixed(pointer, fixed, context, false)
                    .map_err(|e| format!("target `{name}`: {e}"))?;
                set_at(&mut root, pointer, value);
            }
            let mut mask: Vec<String> = Vec::new();
            for entry in entries {
                set_at(&mut root, entry.pointer, entry.value.clone());
                if let Some(first) = segments(entry.pointer).into_iter().next()
                    && !mask.contains(&first)
                {
                    mask.push(first);
                }
            }
            if let Some(param) = &target.mask {
                params.insert(param.clone(), Value::String(mask.join(",")));
            }
            WriteBody::Json(root)
        }
        BodyKind::Multipart => {
            let mut form = Form::default();
            for (pointer, fixed) in &target.fixed {
                let path = segments(pointer);
                // Inside a JSON document a value keeps its type; a plain field is text.
                let value = resolve_fixed(pointer, fixed, context, path.len() < 2)
                    .map_err(|e| format!("target `{name}`: {e}"))?;
                if !value.is_null() {
                    form.put(&path, value, name)?;
                }
            }
            let mut files = Vec::new();
            let mut mask: Vec<String> = Vec::new();
            for entry in entries {
                if entry.value.is_null() {
                    continue;
                }
                let path = segments(entry.pointer);
                let field = path.first().cloned().unwrap_or_default();
                if matches!(entry.definition.kind, PropertyKind::File { .. }) {
                    if let Value::String(file_path) = &entry.value {
                        files.push(FilePart {
                            field,
                            property: entry.property.to_owned(),
                            path: file_path.clone(),
                        });
                    }
                    continue;
                }
                form.put(&path, entry.value.clone(), name)?;
                if path.len() > 1 {
                    let inner = path[1..].join(".");
                    if !mask.contains(&inner) {
                        mask.push(inner);
                    }
                }
            }
            if let Some(param) = &target.mask {
                params.insert(param.clone(), Value::String(mask.join(",")));
            }
            WriteBody::Multipart {
                fields: form.finish(),
                files,
            }
        }
        BodyKind::Raw => {
            let found = entries.iter().find_map(|e| match &e.value {
                Value::String(path) => Some((e.property, path)),
                _ => None,
            });
            let Some((property, path)) = found else {
                return Err(format!(
                    "target `{name}` sends a raw file, and no property gives it a path"
                ));
            };
            WriteBody::Raw {
                property: property.to_owned(),
                path: path.clone(),
            }
        }
    };
    Ok(WriteCall {
        target: name.to_owned(),
        op: target.op.clone(),
        params,
        body,
        properties,
        costs_robux: target.costs_robux,
        id_pointer: target.id.clone(),
        identity_pointer: target.identity.clone(),
        wait: match &target.wait {
            Some(wait) => Some(resolve_wait(name, wait, context)?),
            None => None,
        },
    })
}

fn resolve_wait(
    name: &str,
    wait: &WaitDef,
    context: &ParamContext<'_>,
) -> Result<WaitCall, String> {
    let params =
        resolve_params(&wait.params, context).map_err(|e| format!("target `{name}`, wait: {e}"))?;
    Ok(WaitCall {
        op: wait.op.clone(),
        params,
        operation: wait.operation.clone(),
        param: wait.param.clone(),
        done: wait.done.clone(),
        failed: wait.failed.clone(),
    })
}

/// The text fields of a form being built. A field is plain text, or a JSON document built from
/// every value whose pointer starts with the field's name and goes deeper.
#[derive(Default)]
struct Form {
    slots: Vec<(String, Slot)>,
}

enum Slot {
    Text(String),
    Document(Value),
}

impl Form {
    fn put(&mut self, path: &[String], value: Value, target: &str) -> Result<(), String> {
        let field = path.first().cloned().unwrap_or_default();
        let found = self.slots.iter().position(|(name, _)| *name == field);
        if path.len() < 2 {
            return match found {
                Some(i) if matches!(self.slots[i].1, Slot::Document(_)) => {
                    Err(clash(target, &field))
                }
                _ => {
                    self.slots.push((field, Slot::Text(scalar_text(&value))));
                    Ok(())
                }
            };
        }
        let index = match found {
            Some(i) => i,
            None => {
                self.slots
                    .push((field.clone(), Slot::Document(Value::Object(Map::new()))));
                self.slots.len() - 1
            }
        };
        match &mut self.slots[index].1 {
            Slot::Document(root) => {
                set_in(root, &path[1..], value);
                Ok(())
            }
            Slot::Text(_) => Err(clash(target, &field)),
        }
    }

    fn finish(self) -> Vec<(String, String)> {
        self.slots
            .into_iter()
            .map(|(name, slot)| match slot {
                Slot::Text(text) => (name, text),
                Slot::Document(value) => (name, value.to_string()),
            })
            .collect()
    }
}

fn clash(target: &str, field: &str) -> String {
    format!(
        "target `{target}`: the form field `{field}` is written both as a plain field and as a JSON document"
    )
}

fn check_names(definition: &Definition, values: &[(String, Value)]) -> Result<(), String> {
    for (name, _) in values {
        if definition.property(name).is_none() {
            return Err(format!("`{}` has no property `{name}`", definition.kind));
        }
    }
    Ok(())
}

/// The call that creates a resource from these desired values, and the names of the desired
/// properties it could not carry, which must be written by update targets afterwards.
///
/// `desired` holds canonical values (as `normalize_desired` returns them), in any order.
/// `Err` when the definition has no `create`, a property is unknown, or a parameter cannot be
/// resolved.
pub fn plan_create(
    definition: &Definition,
    desired: &[(String, Value)],
    context: &ParamContext<'_>,
) -> Result<(WriteCall, Vec<String>), String> {
    let Some(create) = &definition.create else {
        return Err(format!("`{}` has no `create`", definition.kind));
    };
    check_names(definition, desired)?;
    let entries = entries_for(definition, desired, "create");
    let call = build_call("create", create, &entries, context)?;
    let left = definition
        .properties
        .iter()
        .filter(|(name, property)| {
            desired.iter().any(|(n, _)| n == name)
                && target_refs(property, "create").next().is_none()
        })
        .map(|(name, _)| name.clone())
        .collect();
    Ok((call, left))
}

/// The call that removes a resource, when its definition removes by calling an operation.
///
/// `Ok(None)` for `RemoveDef::None` and `RemoveDef::Set`. The call's `target` is `"remove"`,
/// and its `properties` are empty.
pub fn plan_remove(
    definition: &Definition,
    context: &ParamContext<'_>,
) -> Result<Option<WriteCall>, String> {
    match &definition.remove {
        RemoveDef::Call(target) => build_call("remove", target, &[], context).map(Some),
        RemoveDef::None | RemoveDef::Set(_) => Ok(None),
    }
}

/// The call that writes the order of a kind's items. `ids` are in the order to write.
///
/// `Ok(None)` when the kind has no `order`. The body is the `fixed` fields plus the array of IDs
/// at `ids`: numbers when the definition says `type: integer`, text otherwise. The call's `target`
/// is `"order"` and its `properties` are empty. `Err` when a parameter cannot be resolved, or an
/// ID that must be a number is not all digits.
pub fn plan_order(
    definition: &Definition,
    ids: &[String],
    context: &ParamContext<'_>,
) -> Result<Option<WriteCall>, String> {
    let Some(order) = &definition.order else {
        return Ok(None);
    };
    let params =
        resolve_params(&order.params, context).map_err(|e| format!("target `order`: {e}"))?;
    let mut root = Value::Object(Map::new());
    for (pointer, fixed) in &order.fixed {
        let value = resolve_fixed(pointer, fixed, context, false)
            .map_err(|e| format!("target `order`: {e}"))?;
        set_at(&mut root, pointer, value);
    }
    let mut sent = Vec::with_capacity(ids.len());
    for id in ids {
        if !order.integer {
            sent.push(Value::String(id.clone()));
            continue;
        }
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!(
                "target `order`: the ID `{id}` is not all digits, so it cannot be sent as a number"
            ));
        }
        let number = id.parse::<u64>().map_err(|_| {
            format!("target `order`: the ID `{id}` is too large to send as a number")
        })?;
        sent.push(Value::from(number));
    }
    set_at(&mut root, &order.ids, Value::Array(sent));
    Ok(Some(WriteCall {
        target: "order".to_owned(),
        op: order.op.clone(),
        params,
        body: WriteBody::Json(root),
        properties: Vec::new(),
        costs_robux: false,
        id_pointer: None,
        identity_pointer: None,
        wait: None,
    }))
}

fn matches_key(key: &Value, desired: &Value) -> bool {
    scalar_text(key) == scalar_text(desired)
}

/// The calls that write these properties to an existing resource: one per update target that at
/// least one of them writes to, and the calls a property's value chooses with `write-when`, all in
/// the order the targets appear under `update` in the definition. Properties that no call carries
/// are returned as the second value.
pub fn plan_update(
    definition: &Definition,
    changed: &[(String, Value)],
    context: &ParamContext<'_>,
) -> Result<(Vec<WriteCall>, Vec<String>), String> {
    check_names(definition, changed)?;
    let mut calls = Vec::new();
    let mut carried: Vec<&str> = Vec::new();
    for (name, target) in &definition.update {
        let entries = entries_for(definition, changed, name);
        if entries.is_empty() {
            continue;
        }
        carried.extend(entries.iter().map(|e| e.property));
        // A target that takes the new value in its parameters gets it as text.
        let value_text = if target
            .params
            .iter()
            .any(|(_, p)| matches!(p, ParamValue::Value))
        {
            let first = entries.first().map(|e| &e.value);
            match first {
                Some(value) if !value.is_null() => Some(Value::String(scalar_text(value))),
                _ => {
                    return Err(format!("target `{name}`: `$value` has no value to send"));
                }
            }
        } else {
            None
        };
        let call_context = ParamContext {
            value: value_text.as_ref().or(context.value),
            ..*context
        };
        calls.push(build_call(name, target, &entries, &call_context)?);
    }
    for (property_name, property) in &definition.properties {
        let Some((_, desired)) = changed.iter().find(|(n, _)| n == property_name) else {
            continue;
        };
        let Some((_, target_name)) = property
            .write_when
            .iter()
            .find(|(key, _)| matches_key(key, desired))
        else {
            continue;
        };
        carried.push(property_name);
        if let Some(existing) = calls.iter_mut().find(|c| c.target == *target_name) {
            if !existing.properties.contains(property_name) {
                existing.properties.push(property_name.clone());
            }
            continue;
        }
        let Some((_, target)) = definition.update.iter().find(|(n, _)| n == target_name) else {
            return Err(format!(
                "`{property_name}` writes to `{target_name}`, which is not an update target"
            ));
        };
        let mut call = build_call(target_name, target, &[], context)?;
        call.properties.push(property_name.clone());
        calls.push(call);
    }
    // However a call was chosen, it runs where its target stands under `update`, so the author of
    // a definition controls the order by where each target is written. The sort is stable.
    calls.sort_by_key(|call| {
        definition
            .update
            .iter()
            .position(|(name, _)| *name == call.target)
            .unwrap_or(usize::MAX)
    });
    let left = definition
        .properties
        .iter()
        .filter(|(name, _)| {
            changed.iter().any(|(n, _)| n == name) && !carried.contains(&name.as_str())
        })
        .map(|(name, _)| name.clone())
        .collect();
    Ok((calls, left))
}
