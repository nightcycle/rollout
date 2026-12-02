//! Structural comparison of indexed operations. Reports are deterministic and
//! schema traversal is bounded; malformed schema fragments are ignored.

mod report;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use serde_json::Value;

use crate::{AuthSet, Operation, ParamLocation, RateLimit, Spec, Transport, index::normalize_id};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpecDiff {
    /// Operations present only in the new spec, sorted by display ID.
    pub added: Vec<OperationSummary>,
    /// Operations present only in the old spec, sorted by display ID.
    pub removed: Vec<OperationSummary>,
    /// Operations with at least one structural change, sorted by display ID.
    pub changed: Vec<OperationChange>,
    /// Operations in both whose only differences are in text that does not affect behaviour.
    pub text_only: usize,
}

impl SpecDiff {
    /// Whether no structural changes were found, even if text edits were counted.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationSummary {
    pub id: String,
    /// Union across all transports.
    pub auth: AuthSet,
    pub stability: Option<String>,
    pub summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationChange {
    pub id: String,
    pub changes: Vec<Change>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Auth {
        before: AuthSet,
        after: AuthSet,
    },
    TransportAdded {
        base_url: String,
        path: String,
    },
    TransportRemoved {
        base_url: String,
        path: String,
    },
    Stability {
        before: Option<String>,
        after: Option<String>,
    },
    /// Newly deprecated, with metadata from `x-roblox-deprecated` when present.
    Deprecated {
        date: Option<String>,
        note: Option<String>,
    },
    Undeprecated,
    ParameterAdded {
        name: String,
        location: ParamLocation,
        required: bool,
    },
    ParameterRemoved {
        name: String,
        location: ParamLocation,
    },
    ParameterRequiredChanged {
        name: String,
        location: ParamLocation,
        required: bool,
    },
    RequestFieldAdded {
        field: String,
        kind: String,
    },
    RequestFieldRemoved {
        field: String,
        kind: String,
    },
    RequestFieldRetyped {
        field: String,
        before: String,
        after: String,
    },
    ResponseFieldAdded {
        field: String,
        kind: String,
    },
    ResponseFieldRemoved {
        field: String,
        kind: String,
    },
    ResponseFieldRetyped {
        field: String,
        before: String,
        after: String,
    },
    Scopes {
        before: Vec<String>,
        after: Vec<String>,
    },
    RateLimit {
        before: Option<RateLimit>,
        after: Option<RateLimit>,
    },
}

/// Compare indexed operations by the index's normalized identity, ignoring
/// aliases. Summaries retain the index's display IDs; changes use the new ID.
///
/// Path parameters match by placeholder position; other parameters match by
/// name and location. A union parameter is required if any transport requires
/// it. Field paths use JSON Pointer escaping and `[]` for array items. If a
/// field has multiple kinds across schemas, its sorted, distinct kinds are
/// joined with ` | ` so branch/content-type order cannot affect the diff.
pub fn diff(old: &Spec, new: &Spec) -> SpecDiff {
    let old_ops: BTreeMap<_, _> = old
        .operations()
        .map(|op| (normalize_id(&op.id), op))
        .collect();
    let new_ops: BTreeMap<_, _> = new
        .operations()
        .map(|op| (normalize_id(&op.id), op))
        .collect();
    let mut result = SpecDiff::default();
    for (key, op) in &old_ops {
        if !new_ops.contains_key(key) {
            result.removed.push(summary(op));
        }
    }
    for (key, after) in &new_ops {
        if let Some(before) = old_ops.get(key) {
            let changes = compare_operation(old, before, new, after);
            if !changes.is_empty() {
                result.changed.push(OperationChange {
                    id: after.id.clone(),
                    changes,
                });
            } else if !same_operation_objects(old, before, new, after) {
                result.text_only += 1;
            }
        } else {
            result.added.push(summary(after));
        }
    }
    result.added.sort_by(|a, b| a.id.cmp(&b.id));
    result.removed.sort_by(|a, b| a.id.cmp(&b.id));
    result.changed.sort_by(|a, b| a.id.cmp(&b.id));
    result
}

fn summary(op: &Operation) -> OperationSummary {
    OperationSummary {
        id: op.id.clone(),
        auth: auth(op),
        stability: op.stability.clone(),
        summary: op.summary.clone(),
    }
}

fn auth(op: &Operation) -> AuthSet {
    op.transports
        .iter()
        .fold(AuthSet::default(), |mut union, transport| {
            union.api_key |= transport.auth.api_key;
            union.cookie |= transport.auth.cookie;
            union.oauth2 |= transport.auth.oauth2;
            union
        })
}

// Unlike operation identities, transport URLs and literal path segments remain
// case sensitive. Only placeholder names are normalized here.
fn normalized_path(path: &str) -> String {
    let mut result = String::new();
    let mut rest = path;
    while let Some((prefix, parameter)) = rest.split_once('{') {
        let Some((_, suffix)) = parameter.split_once('}') else {
            break;
        };
        result.push_str(prefix);
        result.push_str("{}");
        rest = suffix;
    }
    result.push_str(rest);
    result
}

fn transports(op: &Operation) -> BTreeMap<(String, String), &Transport> {
    op.transports
        .iter()
        .map(|t| ((t.base_url.clone(), normalized_path(&t.path)), t))
        .collect()
}

type OperationObjects<'a> = BTreeMap<(String, String), Vec<&'a Value>>;

fn operation_objects<'a>(spec: &'a Spec, op: &Operation) -> OperationObjects<'a> {
    let mut result = OperationObjects::new();
    for transport in &op.transports {
        if let Some(raw) = spec.pointer(&transport.pointer) {
            result
                .entry((transport.base_url.clone(), normalized_path(&transport.path)))
                .or_default()
                .push(raw);
        }
    }
    result
}

fn same_operation_objects(old: &Spec, before: &Operation, new: &Spec, after: &Operation) -> bool {
    let old = operation_objects(old, before);
    let mut new = operation_objects(new, after);
    if old.len() != new.len() {
        return false;
    }
    for (key, objects) in old {
        let Some(candidates) = new.get_mut(&key) else {
            return false;
        };
        if objects.len() != candidates.len() {
            return false;
        }
        // A fragment suffix can give several raw operations the same transport
        // identity. Compare all of them as an unordered multiset, not just the
        // last object or serialized JSON text.
        for object in objects {
            let Some(position) = candidates.iter().position(|candidate| *candidate == object)
            else {
                return false;
            };
            candidates.swap_remove(position);
        }
    }
    true
}

fn compare_operation(old: &Spec, before: &Operation, new: &Spec, after: &Operation) -> Vec<Change> {
    let mut changes = Vec::new();
    let before_auth = auth(before);
    let after_auth = auth(after);
    if before_auth != after_auth {
        changes.push(Change::Auth {
            before: before_auth,
            after: after_auth,
        });
    }
    let old_transports = transports(before);
    let new_transports = transports(after);
    for (key, transport) in &old_transports {
        if !new_transports.contains_key(key) {
            changes.push(Change::TransportRemoved {
                base_url: transport.base_url.clone(),
                path: transport.path.clone(),
            });
        }
    }
    for (key, transport) in &new_transports {
        if !old_transports.contains_key(key) {
            changes.push(Change::TransportAdded {
                base_url: transport.base_url.clone(),
                path: transport.path.clone(),
            });
        }
    }
    if before.stability != after.stability {
        changes.push(Change::Stability {
            before: before.stability.clone(),
            after: after.stability.clone(),
        });
    }
    if before.deprecated != after.deprecated {
        changes.push(if after.deprecated {
            let metadata = after
                .transports
                .iter()
                .filter_map(|t| new.pointer(&t.pointer))
                .filter_map(|raw| raw.get("x-roblox-deprecated"))
                .find(|value| value.is_object());
            Change::Deprecated {
                date: metadata
                    .and_then(|v| v.get("deprecatedDate"))
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                note: metadata
                    .and_then(|v| v.get("description"))
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            }
        } else {
            Change::Undeprecated
        });
    }
    compare_parameters(before, after, &mut changes);
    for response in [false, true] {
        compare_fields(
            &fields(old, before, response),
            &fields(new, after, response),
            response,
            &mut changes,
        );
    }
    let api_before = before.transports.iter().find(|t| t.auth.api_key);
    let api_after = after.transports.iter().find(|t| t.auth.api_key);
    let scopes_before = api_before.map(|t| t.scopes.clone()).unwrap_or_default();
    let scopes_after = api_after.map(|t| t.scopes.clone()).unwrap_or_default();
    if scopes_before != scopes_after {
        changes.push(Change::Scopes {
            before: scopes_before,
            after: scopes_after,
        });
    }
    let rate_before = api_before.and_then(|t| t.rate_limit);
    let rate_after = api_after.and_then(|t| t.rate_limit);
    if rate_before != rate_after {
        changes.push(Change::RateLimit {
            before: rate_before,
            after: rate_after,
        });
    }
    changes
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ParameterName {
    Literal(String),
    PathPosition(usize),
}

// The display name is retained separately from the comparison key. A required
// occurrence on any transport makes the union required.
fn parameters(
    op: &Operation,
) -> BTreeMap<(ParameterName, &'static str), (String, ParamLocation, bool)> {
    let mut result = BTreeMap::new();
    for transport in &op.transports {
        for parameter in &transport.parameters {
            let position = (parameter.location == ParamLocation::Path)
                .then(|| {
                    transport
                        .path
                        .split('{')
                        .skip(1)
                        .filter_map(|part| part.split_once('}').map(|(name, _)| name))
                        .position(|name| name == parameter.name)
                })
                .flatten();
            let key = position
                .map(ParameterName::PathPosition)
                .unwrap_or_else(|| ParameterName::Literal(parameter.name.clone()));
            let entry = result
                .entry((key, location_name(parameter.location)))
                .or_insert((parameter.name.clone(), parameter.location, false));
            entry.2 |= parameter.required;
        }
    }
    result
}

fn compare_parameters(before: &Operation, after: &Operation, changes: &mut Vec<Change>) {
    let old = parameters(before);
    let new = parameters(after);
    for (key, (name, location, _)) in &old {
        if !new.contains_key(key) {
            changes.push(Change::ParameterRemoved {
                name: name.clone(),
                location: *location,
            });
        }
    }
    for (key, (name, location, required)) in &new {
        match old.get(key) {
            None => changes.push(Change::ParameterAdded {
                name: name.clone(),
                location: *location,
                required: *required,
            }),
            Some((_, _, before)) if before != required => {
                changes.push(Change::ParameterRequiredChanged {
                    name: name.clone(),
                    location: *location,
                    required: *required,
                })
            }
            _ => {}
        }
    }
}

fn location_name(location: ParamLocation) -> &'static str {
    match location {
        ParamLocation::Path => "path",
        ParamLocation::Query => "query",
        ParamLocation::Header => "header",
        ParamLocation::Cookie => "cookie",
    }
}

type Fields = BTreeMap<String, String>;
type FieldKinds = BTreeMap<String, std::collections::BTreeSet<String>>;

fn fields(spec: &Spec, op: &Operation, response: bool) -> Fields {
    let mut result = FieldKinds::new();
    for raw in op
        .transports
        .iter()
        .filter_map(|t| spec.pointer(&t.pointer))
    {
        add_fields(spec, raw, response, &mut result);
    }
    join_kinds(result)
}

fn join_kinds(result: FieldKinds) -> Fields {
    result
        .into_iter()
        .map(|(field, kinds)| (field, kinds.into_iter().collect::<Vec<_>>().join(" | ")))
        .collect()
}

fn add_fields(spec: &Spec, raw: &Value, response: bool, result: &mut FieldKinds) {
    if response {
        if let Some(responses) = raw.get("responses").and_then(Value::as_object) {
            for (status, value) in responses {
                // OpenAPI permits both explicit status codes and 2XX ranges.
                if status == "2XX" || matches!(status.as_bytes(), [b'2', b'0'..=b'9', b'0'..=b'9'])
                {
                    flatten_content(spec, value, result);
                }
            }
        }
    } else if let Some(body) = raw.get("requestBody") {
        flatten_content(spec, body, result);
    }
}

/// The flattened fields of one transport's 2xx responses, as field path to kind.
///
/// Paths use JSON Pointer escaping and `[]` for array items, exactly as [`diff`]
/// reports them. Empty when the transport is unknown or has no response schema.
pub fn response_fields(spec: &Spec, transport: &Transport) -> BTreeMap<String, String> {
    transport_fields(spec, transport, true)
}

/// The flattened fields of one transport's request body, in the form of [`response_fields`].
pub fn request_fields(spec: &Spec, transport: &Transport) -> BTreeMap<String, String> {
    transport_fields(spec, transport, false)
}

fn transport_fields(spec: &Spec, transport: &Transport, response: bool) -> Fields {
    let mut result = FieldKinds::new();
    if let Some(raw) = spec.pointer(&transport.pointer) {
        add_fields(spec, raw, response, &mut result);
    }
    join_kinds(result)
}

fn flatten_content(spec: &Spec, value: &Value, result: &mut FieldKinds) {
    if let Some(content) = spec
        .resolve(value)
        .get("content")
        .and_then(Value::as_object)
    {
        for schema in content.values().filter_map(|media| media.get("schema")) {
            flatten(spec, schema, "", 0, &mut Vec::new(), result);
        }
    }
}

// The root is level zero; fields through level eight are included. References
// are resolved without consuming a field level. Composition branches consume a
// level to bound pathological nesting as well. A repeated resolved schema is
// recorded at the cycle edge, but its children are not visited again.
fn flatten<'a>(
    spec: &'a Spec,
    schema: &'a Value,
    path: &str,
    depth: usize,
    ancestors: &mut Vec<&'a Value>,
    result: &mut FieldKinds,
) {
    if depth > 8 {
        return;
    }
    let schema = spec.resolve(schema);
    if !schema.is_object() || schema.get("$ref").is_some() {
        return;
    }
    if !path.is_empty() {
        result
            .entry(path.to_owned())
            .or_default()
            .insert(kind(schema));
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
            flatten(
                spec,
                child,
                &format!("{path}/{name}"),
                depth + 1,
                ancestors,
                result,
            );
        }
    }
    if let Some(items) = schema.get("items") {
        flatten(
            spec,
            items,
            &format!("{path}/[]"),
            depth + 1,
            ancestors,
            result,
        );
    }
    for keyword in ["allOf", "oneOf", "anyOf"] {
        if let Some(branches) = schema.get(keyword).and_then(Value::as_array) {
            for branch in branches {
                flatten(spec, branch, path, depth + 1, ancestors, result);
            }
        }
    }
    ancestors.pop();
}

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

fn compare_fields(old: &Fields, new: &Fields, response: bool, changes: &mut Vec<Change>) {
    for (field, kind) in old {
        if !new.contains_key(field) {
            changes.push(if response {
                Change::ResponseFieldRemoved {
                    field: field.clone(),
                    kind: kind.clone(),
                }
            } else {
                Change::RequestFieldRemoved {
                    field: field.clone(),
                    kind: kind.clone(),
                }
            });
        }
    }
    for (field, kind) in new {
        match old.get(field) {
            None => changes.push(if response {
                Change::ResponseFieldAdded {
                    field: field.clone(),
                    kind: kind.clone(),
                }
            } else {
                Change::RequestFieldAdded {
                    field: field.clone(),
                    kind: kind.clone(),
                }
            }),
            Some(before) if before != kind => changes.push(if response {
                Change::ResponseFieldRetyped {
                    field: field.clone(),
                    before: before.clone(),
                    after: kind.clone(),
                }
            } else {
                Change::RequestFieldRetyped {
                    field: field.clone(),
                    before: before.clone(),
                    after: kind.clone(),
                }
            }),
            _ => {}
        }
    }
}
