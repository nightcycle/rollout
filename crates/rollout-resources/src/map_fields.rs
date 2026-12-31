//! The fields inside the members of the maps of a response schema.
//!
//! `rbx_web::spec::response_fields` flattens a response into its fields, and leaves out what the
//! schema says of a map's values (`additionalProperties`): they have no name to put in a path. A
//! pointer that names a member of a map by the item's ID (`$id`, "Reading a member of a map" in
//! `docs/13`), and a list over a map's members (`id: $key`, "A list over a map's members"), have
//! to be checked against those values. This walk finds them: each map's value is a member, written
//! `{}` in a path as an element of a list is written `[]`, and everything below it is a field of
//! the member, in the form `response_fields` uses.

use std::collections::BTreeMap;

use rbx_web::spec::{Spec, Transport};
use serde_json::Value;

/// How many levels the walk goes down, counted as `response_fields` counts them, so that what is
/// below a member is bounded as the rest of the response is.
const MAX_DEPTH: usize = 8;

/// The marker in a path for a member of a map.
pub(crate) const MEMBER: &str = "{}";

/// The fields below the members of every map in the 2xx responses of `transport`, as path to kind.
/// A map's own entry is `<path to the map>/{}`.
pub(crate) fn member_fields(spec: &Spec, transport: &Transport) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let Some(raw) = spec.pointer(&transport.pointer) else {
        return found;
    };
    let Some(responses) = raw.get("responses").and_then(Value::as_object) else {
        return found;
    };
    for (status, value) in responses {
        // OpenAPI permits both explicit status codes and 2XX ranges.
        if !(status == "2XX" || matches!(status.as_bytes(), [b'2', b'0'..=b'9', b'0'..=b'9'])) {
            continue;
        }
        let Some(content) = spec
            .resolve(value)
            .get("content")
            .and_then(Value::as_object)
        else {
            continue;
        };
        for schema in content.values().filter_map(|media| media.get("schema")) {
            walk(spec, schema, ("", 0, false), &mut Vec::new(), &mut found);
        }
    }
    found
}

/// `(path, depth, inside)`: where the schema is, how far down, and whether a map's value is among its
/// ancestors, which is when its fields are the ones this walk reports.
fn walk<'a>(
    spec: &'a Spec,
    schema: &'a Value,
    (path, depth, inside): (&str, usize, bool),
    ancestors: &mut Vec<&'a Value>,
    found: &mut BTreeMap<String, String>,
) {
    if depth > MAX_DEPTH {
        return;
    }
    let schema = spec.resolve(schema);
    if !schema.is_object() || schema.get("$ref").is_some() {
        return;
    }
    if inside && !path.is_empty() {
        found.entry(path.to_owned()).or_insert_with(|| kind(schema));
    }
    if ancestors
        .iter()
        .any(|ancestor| std::ptr::eq(*ancestor, schema))
    {
        return;
    }
    ancestors.push(schema);
    if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
        for (name, child) in properties {
            let name = name.replace('~', "~0").replace('/', "~1");
            walk(
                spec,
                child,
                (&format!("{path}/{name}"), depth + 1, inside),
                ancestors,
                found,
            );
        }
    }
    if let Some(items) = schema.get("items") {
        walk(
            spec,
            items,
            (&format!("{path}/[]"), depth + 1, inside),
            ancestors,
            found,
        );
    }
    // A schema for the values of a map: each value is a member.
    if let Some(values) = schema.get("additionalProperties").filter(|v| v.is_object()) {
        walk(
            spec,
            values,
            (&format!("{path}/{MEMBER}"), depth + 1, true),
            ancestors,
            found,
        );
    }
    for keyword in ["allOf", "oneOf", "anyOf"] {
        if let Some(branches) = schema.get(keyword).and_then(Value::as_array) {
            for branch in branches {
                walk(spec, branch, (path, depth + 1, inside), ancestors, found);
            }
        }
    }
    ancestors.pop();
}

/// What a schema is, in the words `response_fields` uses for a field: an enum with its values, a
/// type with its format, or `object`, `array` or `unknown`.
fn kind(schema: &Value) -> String {
    if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        let mut labels: Vec<_> = values
            .iter()
            .take(8)
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string())
            })
            .collect();
        if values.len() > 8 {
            labels.push("…".to_owned());
        }
        return format!("enum({})", labels.join("|"));
    }
    if let Some(kind) = schema.get("type").and_then(Value::as_str) {
        return match schema.get("format").and_then(Value::as_str) {
            Some(format) => format!("{kind}({format})"),
            None => kind.to_owned(),
        };
    }
    if schema.get("properties").is_some_and(Value::is_object) {
        "object"
    } else if schema.get("items").is_some_and(Value::is_object) {
        "array"
    } else {
        "unknown"
    }
    .to_owned()
}
