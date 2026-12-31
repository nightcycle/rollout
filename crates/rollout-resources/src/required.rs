//! The fields Roblox's document marks as required ("What Roblox requires" in `docs/13`).
//!
//! One walk over a request schema serves three uses: the contract rule (`unwritten_required`),
//! the plan of a create and the check before a call is sent (`missing_required`). The schema is
//! read as plain JSON, a property at a time. A schema construct the walk does not understand is
//! passed over without a finding: when in doubt, it says nothing.

use rbx_web::spec::Spec;
use serde_json::Value;

use crate::plan::{WriteBody, WriteCall};
use crate::writes::{BodyKind, is_position};

/// A field Roblox's document requires and a call does not carry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingField {
    /// Pointer to the field in the body, such as `/name` or `/filter/0/dimension`. For a JSON
    /// document in a form, the form field comes first: `/request/assetId`.
    pub pointer: String,
}

/// The most levels of `allOf` the walk follows in one schema.
const COMPOSITION_DEPTH: usize = 8;

/// What one schema says, with `allOf` merged in. `oneOf`, `anyOf` and anything else are left out.
#[derive(Default)]
struct View<'a> {
    required: Vec<&'a str>,
    properties: Vec<(&'a str, &'a Value)>,
    items: Vec<&'a Value>,
}

impl<'a> View<'a> {
    fn of(spec: &'a Spec, schema: &'a Value) -> Self {
        let mut view = Self::default();
        view.collect(spec, schema, 0);
        view
    }

    fn collect(&mut self, spec: &'a Spec, schema: &'a Value, depth: usize) {
        if depth > COMPOSITION_DEPTH {
            return;
        }
        let schema = spec.resolve(schema);
        // A reference that could not be followed is not understood.
        if !schema.is_object() || schema.get("$ref").is_some() {
            return;
        }
        if let Some(required) = schema.get("required").and_then(Value::as_array) {
            for name in required.iter().filter_map(Value::as_str) {
                if !self.required.contains(&name) {
                    self.required.push(name);
                }
            }
        }
        if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
            self.properties.extend(
                properties
                    .iter()
                    .map(|(name, child)| (name.as_str(), child)),
            );
        }
        if let Some(items) = schema.get("items").filter(|items| items.is_object()) {
            self.items.push(items);
        }
        if let Some(parts) = schema.get("allOf").and_then(Value::as_array) {
            for part in parts {
                self.collect(spec, part, depth + 1);
            }
        }
    }

    /// Every schema this one gives a property, the name compared without regard to case.
    fn property(&self, name: &str) -> Vec<&'a Value> {
        self.properties
            .iter()
            .filter(|(known, _)| same_name(known, name))
            .map(|(_, schema)| *schema)
            .collect()
    }

    fn is_described(&self) -> bool {
        !self.required.is_empty() || !self.properties.is_empty() || !self.items.is_empty()
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a == b || a.to_lowercase() == b.to_lowercase()
}

fn escape(segment: &str) -> String {
    segment.replace('~', "~0").replace('/', "~1")
}

fn pointer_of(path: &[String]) -> String {
    path.iter().map(|s| format!("/{}", escape(s))).collect()
}

/// The schema of the request body an operation takes in the given form, the way the contract
/// check finds it: the transport that takes an API key, else the first. `None` when the operation
/// has no body schema of that kind.
pub(crate) fn request_schema<'a>(
    spec: &'a Spec,
    operation: &str,
    body: BodyKind,
) -> Option<&'a Value> {
    let op = spec.operation(operation)?;
    let transport = op
        .transports
        .iter()
        .find(|t| t.auth.api_key)
        .or_else(|| op.transports.first())?;
    let request = spec.resolve(spec.pointer(&transport.pointer)?.get("requestBody")?);
    let content = request.get("content")?.as_object()?;
    let find = |wanted: &dyn Fn(&str) -> bool| content.iter().find(|(kind, _)| wanted(kind));
    let media = match body {
        BodyKind::Json => find(&|kind| kind == "application/json")
            .or_else(|| find(&|kind| kind.contains("json")))?,
        BodyKind::Multipart => find(&|kind| kind.starts_with("multipart/"))?,
        BodyKind::Raw | BodyKind::None => return None,
    }
    .1;
    media.get("schema").map(|schema| spec.resolve(schema))
}

/// The required fields missing from a call's body, in the order the schema lists them.
///
/// Every object the body holds is checked against the request schema of the call's operation:
/// the body itself, each element of a list, each property the body has and the document in a
/// form field. A field is there when the body has the key, whatever its value. The top level of
/// what a `mask` describes is exempt. `allOf` is the union of its parts; `oneOf`, `anyOf` and
/// anything else not understood are skipped. A call with no request schema, or with no body or a
/// raw one, has nothing checked.
pub fn missing_required(call: &WriteCall, spec: &Spec) -> Vec<MissingField> {
    let mut found: Vec<MissingField> = Vec::new();
    match &call.body {
        WriteBody::None | WriteBody::Raw { .. } => {}
        // A body that is one value, such as `true`, has no fields to require.
        WriteBody::Json(Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)) => {}
        WriteBody::Json(body) => {
            if let Some(schema) = request_schema(spec, &call.op, BodyKind::Json) {
                walk(spec, body, schema, "", call.masked, &mut found);
            }
        }
        WriteBody::Multipart { fields, files } => {
            let Some(schema) = request_schema(spec, &call.op, BodyKind::Multipart) else {
                return found;
            };
            let view = View::of(spec, schema);
            let present = |name: &str| {
                fields.iter().any(|(field, _)| same_name(field, name))
                    || files.iter().any(|file| same_name(&file.field, name))
            };
            for name in &view.required {
                if !present(name) {
                    push(&mut found, format!("/{}", escape(name)));
                }
            }
            for (field, text) in fields {
                for schema in view.property(field) {
                    if !View::of(spec, schema).is_described() {
                        continue;
                    }
                    if let Ok(document @ (Value::Object(_) | Value::Array(_))) =
                        serde_json::from_str::<Value>(text)
                    {
                        let at = format!("/{}", escape(field));
                        walk(spec, &document, schema, &at, call.masked, &mut found);
                    }
                }
            }
        }
    }
    found
}

fn push(found: &mut Vec<MissingField>, pointer: String) {
    if !found.iter().any(|m| m.pointer == pointer) {
        found.push(MissingField { pointer });
    }
}

/// Check `value` against `schema`. `exempt` leaves out the required fields of this object only.
fn walk(
    spec: &Spec,
    value: &Value,
    schema: &Value,
    pointer: &str,
    exempt: bool,
    found: &mut Vec<MissingField>,
) {
    let view = View::of(spec, schema);
    match value {
        Value::Object(map) => {
            if !exempt {
                for name in &view.required {
                    if !map.keys().any(|key| same_name(key, name)) {
                        push(found, format!("{pointer}/{}", escape(name)));
                    }
                }
            }
            for (name, child) in &view.properties {
                if let Some((key, inner)) = map.iter().find(|(key, _)| same_name(key, name)) {
                    let at = format!("{pointer}/{}", escape(key));
                    walk(spec, inner, child, &at, false, found);
                }
            }
        }
        Value::Array(elements) => {
            for (position, element) in elements.iter().enumerate() {
                for item in &view.items {
                    walk(
                        spec,
                        element,
                        item,
                        &format!("{pointer}/{position}"),
                        false,
                        found,
                    );
                }
            }
        }
        _ => {}
    }
}

/// The schemas at a place in a body, found by following a path of unescaped segments: a name goes
/// to a property, a position to the elements of a list. Empty when the schema does not say.
fn schemas_at<'a>(spec: &'a Spec, root: &'a Value, path: &[String]) -> Vec<&'a Value> {
    let mut current = vec![root];
    for segment in path {
        let mut next: Vec<&'a Value> = Vec::new();
        for schema in current {
            let view = View::of(spec, schema);
            if is_position(segment) {
                next.extend(view.items);
            } else {
                next.extend(view.property(segment));
            }
        }
        if next.is_empty() {
            return next;
        }
        current = next;
    }
    current
}

/// The required fields that no write of a target can ever supply, as pointers in the body.
///
/// `paths` are the unescaped segments of every pointer the target writes, by a property or by
/// `fixed`: a pointer supplies everything beneath it. The places checked are the body's top level
/// and each object some pointer passes through. `masked` exempts the top level of what the mask
/// describes: the body itself in a `json` body, each document in a form.
pub(crate) fn unwritten_required(
    spec: &Spec,
    operation: &str,
    body: BodyKind,
    masked: bool,
    paths: &[Vec<String>],
) -> Vec<String> {
    let Some(root) = request_schema(spec, operation, body) else {
        return Vec::new();
    };
    // A whole body written at once supplies everything.
    if paths
        .iter()
        .any(|p| p.is_empty() || (p.len() == 1 && p[0].is_empty()))
    {
        return Vec::new();
    }
    let mut places: Vec<Vec<String>> = vec![Vec::new()];
    for path in paths {
        for length in 1..path.len() {
            let place = path[..length].to_vec();
            if !places.contains(&place) {
                places.push(place);
            }
        }
    }
    let mut out = Vec::new();
    for place in places {
        let exempt = masked
            && match body {
                BodyKind::Multipart => place.len() == 1,
                _ => place.is_empty(),
            };
        if exempt {
            continue;
        }
        let mut required: Vec<&str> = Vec::new();
        for schema in schemas_at(spec, root, &place) {
            for name in View::of(spec, schema).required {
                if !required.contains(&name) {
                    required.push(name);
                }
            }
        }
        for name in required {
            let supplied = paths.iter().any(|path| {
                path.len() > place.len()
                    && path[..place.len()] == place[..]
                    && same_name(&path[place.len()], name)
            });
            if !supplied {
                let mut at = place.clone();
                at.push(name.to_owned());
                out.push(pointer_of(&at));
            }
        }
    }
    out
}
