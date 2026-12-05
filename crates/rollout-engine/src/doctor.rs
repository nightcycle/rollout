//! Checks what a project's definitions need from Roblox and whether the configured
//! credentials work.
//!
//! Everything here is read-only: the live checks (the two credentials, and the data store that holds
//! state) issue `GET` requests.
//! See `docs/04-api-client.md` and `docs/05-resources.md`.

use std::collections::{BTreeSet, HashMap, HashSet};

use rollout_client::{CallBody, CallOptions, Client, ClientError, CookiePolicy};
use rollout_http::{Clock, Transport};
use rollout_resources::{Definition, PropertyDef, PropertyKind};
use rollout_spec::{Operation, Spec};
use rollout_state::DataStoreNames;
use serde_json::{Map, Value, json};

use crate::project::leaves_for;

const API_KEY_CHECK_OP: &str = "GET apis/cloud/v2/universes/{universeId}";
const COOKIE_CHECK_OP: &str = "GET users/v1/users/authenticated";
/// The read of one entry of a data store, the one the state backend reads its entries with: the
/// first of the operations it lists.
const STATE_CHECK_OP: &str = rollout_state::DATA_STORE_OPERATIONS[0];

/// One operation a set of definitions would call, and what it needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationUse {
    /// Canonical operation ID from the spec, or the raw string when unknown.
    pub operation: String,
    /// Where the operation is used, e.g. `"pass (list)"`, `"pass.icon (import)"`,
    /// `"experience (source cloud)"`; sorted and de-duplicated.
    pub used_by: Vec<String>,
    pub auth: AuthNeed,
    /// Scopes of the transport that would be used with an API key; sorted.
    pub scopes: Vec<String>,
    /// `false` when the spec has no such operation.
    pub known: bool,
}

/// The best authentication mode an operation accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthNeed {
    /// Callable with an API key.
    Key,
    /// Callable with no credential.
    Public,
    /// Only a cookie works.
    Cookie,
}

impl AuthNeed {
    fn as_str(self) -> &'static str {
        match self {
            Self::Key => "key",
            Self::Public => "public",
            Self::Cookie => "cookie",
        }
    }
}

/// A property that cannot be read without a cookie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookieProperty {
    pub kind: String,
    pub property: String,
    pub operation: String,
}

/// A property that cannot be written without a cookie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookieWrite {
    pub kind: String,
    pub property: String,
    /// The cookie-only operation it is written through.
    pub operation: String,
    /// The update target's name, or `create`.
    pub target: String,
}

/// The outcome of one credential check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    Ok(String),
    Failed(String),
    NotRun(String),
}

impl Check {
    /// `{"status": "ok" | "failed" | "notRun", "message": ...}`.
    pub fn to_json(&self) -> Value {
        let (status, message) = match self {
            Self::Ok(message) => ("ok", message),
            Self::Failed(message) => ("failed", message),
            Self::NotRun(message) => ("notRun", message),
        };
        json!({
            "status": status,
            "message": message,
        })
    }
}

/// The results of checking the API key and cookie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialReport {
    pub api_key: Check,
    pub cookie: Check,
}

/// The complete doctor report for a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorReport {
    pub operations: Vec<OperationUse>,
    pub scopes: Vec<String>,
    pub cookie_properties: Vec<CookieProperty>,
    pub unknown_operations: Vec<String>,
    pub credentials: Option<CredentialReport>,
}

impl DoctorReport {
    /// True when nothing would stop the project: no unknown operation, no failed credential check,
    /// and no cookie property while `cookie_available` is false.
    pub fn healthy(&self, cookie_available: bool) -> bool {
        let has_unknown =
            !self.unknown_operations.is_empty() || self.operations.iter().any(|op| !op.known);
        let cred_failed = self.credentials.as_ref().is_some_and(|report| {
            matches!(report.api_key, Check::Failed(_)) || matches!(report.cookie, Check::Failed(_))
        });
        let blocked_by_cookie = !cookie_available && !self.cookie_properties.is_empty();
        !has_unknown && !cred_failed && !blocked_by_cookie
    }

    /// A stable JSON representation with camelCase keys and lower-case enum strings.
    pub fn to_json(&self) -> Value {
        let operations: Vec<Value> = self
            .operations
            .iter()
            .map(|op| {
                json!({
                    "operation": op.operation,
                    "usedBy": op.used_by,
                    "auth": op.auth.as_str(),
                    "scopes": op.scopes,
                    "known": op.known,
                })
            })
            .collect();
        let cookie_properties: Vec<Value> = self
            .cookie_properties
            .iter()
            .map(|prop| {
                json!({
                    "kind": prop.kind,
                    "property": prop.property,
                    "operation": prop.operation,
                })
            })
            .collect();
        let credentials = match &self.credentials {
            Some(report) => json!({
                "apiKey": report.api_key.to_json(),
                "cookie": report.cookie.to_json(),
            }),
            None => Value::Null,
        };
        json!({
            "operations": operations,
            "scopes": self.scopes,
            "cookieProperties": cookie_properties,
            "unknownOperations": self.unknown_operations,
            "credentials": credentials,
        })
    }
}

fn transport_auth(op: &Operation) -> (AuthNeed, Vec<String>) {
    if let Some(transport) = op.transports.iter().find(|t| t.auth.api_key) {
        let scopes: BTreeSet<String> = transport.scopes.iter().cloned().collect();
        return (AuthNeed::Key, scopes.into_iter().collect());
    }
    if op.transports.iter().any(|t| t.auth.is_public()) {
        return (AuthNeed::Public, Vec::new());
    }
    (AuthNeed::Cookie, Vec::new())
}

struct OperationEntry {
    operation: String,
    used_by: BTreeSet<String>,
    all_anonymous: bool,
    spec_auth: AuthNeed,
    spec_scopes: Vec<String>,
    known: bool,
}

fn record_operation(
    entries: &mut Vec<OperationEntry>,
    index_by_id: &mut HashMap<String, usize>,
    spec: &Spec,
    op_id: &str,
    anonymous: bool,
    used_by: String,
) {
    let (canonical, known, spec_auth, spec_scopes) = match spec.operation(op_id) {
        Some(op) => {
            let (auth, scopes) = transport_auth(op);
            (op.id.clone(), true, auth, scopes)
        }
        None => (op_id.to_owned(), false, AuthNeed::Cookie, Vec::new()),
    };

    if let Some(entry) = index_by_id
        .get(&canonical)
        .and_then(|&idx| entries.get_mut(idx))
    {
        entry.used_by.insert(used_by);
        entry.all_anonymous &= anonymous;
        return;
    }

    let idx = entries.len();
    let mut users = BTreeSet::new();
    users.insert(used_by);
    index_by_id.insert(canonical.clone(), idx);
    entries.push(OperationEntry {
        operation: canonical,
        used_by: users,
        all_anonymous: anonymous,
        spec_auth,
        spec_scopes,
        known,
    });
}

fn finish_operations(entries: Vec<OperationEntry>) -> Vec<OperationUse> {
    entries
        .into_iter()
        .map(|entry| {
            let (auth, scopes) = if entry.all_anonymous {
                (AuthNeed::Public, Vec::new())
            } else {
                (entry.spec_auth, entry.spec_scopes)
            };
            OperationUse {
                operation: entry.operation,
                used_by: entry.used_by.into_iter().collect(),
                auth,
                scopes,
                known: entry.known,
            }
        })
        .collect()
}

/// Every operation these definitions name, in order of first use: `list`, each `read` source,
/// each file `import` source.
///
/// A source or import marked `anonymous: true` is `Public` whatever the spec says.
pub fn operations_used(definitions: &[Definition], spec: &Spec) -> Vec<OperationUse> {
    let mut entries = Vec::new();
    let mut index_by_id = HashMap::new();

    for definition in definitions {
        let kind = &definition.kind;
        if let Some(list) = &definition.list {
            record_operation(
                &mut entries,
                &mut index_by_id,
                spec,
                &list.op,
                list.anonymous,
                format!("{kind} (list)"),
            );
        }
        for (source_name, source) in &definition.read {
            record_operation(
                &mut entries,
                &mut index_by_id,
                spec,
                &source.op,
                source.anonymous,
                format!("{kind} (source {source_name})"),
            );
        }
        for (prop_name, property) in &definition.properties {
            if let PropertyKind::File { import, .. } = &property.kind {
                for source in import {
                    // An entry that downloads a URL the item already carries makes no call.
                    if source.url.is_some() {
                        continue;
                    }
                    record_operation(
                        &mut entries,
                        &mut index_by_id,
                        spec,
                        &source.op,
                        source.anonymous,
                        format!("{kind}.{prop_name} (import)"),
                    );
                }
            }
        }
    }

    finish_operations(entries)
}

/// Every operation these definitions would call to write, in order of first use: `create`,
/// then each update target. `used_by` reads like `"pass (create)"` and `"experience (update cloud)"`.
/// The result has the same shape and the same rules as `operations_used`.
///
/// The API key scopes needed to write are `scopes_needed(&write_operations_used(..))`.
pub fn write_operations_used(definitions: &[Definition], spec: &Spec) -> Vec<OperationUse> {
    let mut entries = Vec::new();
    let mut index_by_id = HashMap::new();

    for definition in definitions {
        let kind = &definition.kind;
        if let Some(create) = &definition.create {
            record_operation(
                &mut entries,
                &mut index_by_id,
                spec,
                &create.op,
                false,
                format!("{kind} (create)"),
            );
        }
        for (target_name, target) in &definition.update {
            record_operation(
                &mut entries,
                &mut index_by_id,
                spec,
                &target.op,
                false,
                format!("{kind} (update {target_name})"),
            );
        }
        // A follow-up call is a write too, and needs its own credential.
        let follow_ups = definition
            .create
            .iter()
            .map(|t| ("create".to_owned(), t))
            .chain(
                definition
                    .update
                    .iter()
                    .map(|(name, t)| (format!("update {name}"), t)),
            );
        for (label, target) in follow_ups {
            if let Some(then) = &target.then {
                record_operation(
                    &mut entries,
                    &mut index_by_id,
                    spec,
                    &then.op,
                    false,
                    format!("{kind} ({label}, then)"),
                );
                if let Some(reset) = then
                    .nothing_to_publish
                    .as_ref()
                    .and_then(|nothing| nothing.reset.as_ref())
                {
                    record_operation(
                        &mut entries,
                        &mut index_by_id,
                        spec,
                        &reset.op,
                        false,
                        format!("{kind} ({label}, reset after an empty publish)"),
                    );
                }
            }
        }
    }

    finish_operations(entries)
}

/// The API key scopes needed to read everything these definitions read, sorted and de-duplicated.
pub fn scopes_needed(uses: &[OperationUse]) -> Vec<String> {
    let mut scopes = BTreeSet::new();
    for op_use in uses {
        if op_use.auth == AuthNeed::Key {
            scopes.extend(op_use.scopes.iter().cloned());
        }
    }
    scopes.into_iter().collect()
}

fn cookie_only_operation(
    definition: &Definition,
    source_name: &str,
    spec: &Spec,
) -> Option<String> {
    let (op_id, anonymous) = if source_name == "item" {
        let list = definition.list.as_ref()?;
        (list.op.as_str(), list.anonymous)
    } else {
        let source = definition.source(source_name)?;
        (source.op.as_str(), source.anonymous)
    };
    if anonymous {
        return None;
    }
    let op = spec.operation(op_id)?;
    let (auth, _) = transport_auth(op);
    (auth == AuthNeed::Cookie).then(|| op.id.clone())
}

/// Properties all of whose read alternatives sit on cookie-only sources. In definition order.
///
/// `only`, when given, restricts the result to these `(kind, property)` pairs: the ones a project
/// actually sets.
pub fn cookie_properties(
    definitions: &[Definition],
    spec: &Spec,
    only: Option<&[(String, String)]>,
) -> Vec<CookieProperty> {
    let mut out = Vec::new();
    for definition in definitions {
        for (prop_name, property) in &definition.properties {
            if let Some(allowed) = only
                && !allowed
                    .iter()
                    .any(|(kind, prop)| kind == &definition.kind && prop == prop_name)
            {
                continue;
            }
            let operation = match &property.kind {
                PropertyKind::Flags { members } => members.iter().find_map(|(_, read_ref)| {
                    cookie_only_operation(definition, &read_ref.source, spec)
                }),
                _ if property.read.is_empty() => None,
                _ => {
                    let mut first_op = None;
                    let mut all_cookie = true;
                    for read_ref in &property.read {
                        if let Some(op) = cookie_only_operation(definition, &read_ref.source, spec)
                        {
                            if first_op.is_none() {
                                first_op = Some(op);
                            }
                        } else {
                            all_cookie = false;
                            break;
                        }
                    }
                    if all_cookie { first_op } else { None }
                }
            };
            if let Some(operation) = operation {
                out.push(CookieProperty {
                    kind: definition.kind.clone(),
                    property: prop_name.clone(),
                    operation,
                });
            }
        }
    }
    out
}

fn property_write_targets(property: &PropertyDef) -> Vec<&str> {
    let mut targets = Vec::new();
    let all = property
        .write
        .iter()
        .map(|w| w.target.as_str())
        .chain(property.write_when.iter().map(|(_, w)| w.target.as_str()))
        .chain(property.flag_writes.iter().map(|(_, w)| w.target.as_str()))
        // The call that takes the property's value away.
        .chain(property.unset.as_deref())
        // The create takes the property's value in one of its parameters.
        .chain(property.in_create_params.then_some("create"));
    for target in all {
        if !targets.contains(&target) {
            targets.push(target);
        }
    }
    targets
}

fn target_op<'a>(definition: &'a Definition, target_name: &str) -> Option<&'a str> {
    if target_name == "create" {
        definition.create.as_ref().map(|target| target.op.as_str())
    } else {
        definition
            .update
            .iter()
            .find(|(name, _)| name == target_name)
            .map(|(_, target)| target.op.as_str())
    }
}

fn cookie_only_target_operation(
    definition: &Definition,
    target_name: &str,
    spec: &Spec,
) -> Option<String> {
    let op_id = target_op(definition, target_name)?;
    let op = spec.operation(op_id)?;
    let (auth, _) = transport_auth(op);
    (auth == AuthNeed::Cookie).then(|| op.id.clone())
}

/// Properties with at least one write that goes to a cookie-only operation. In definition
/// order; one entry per property and target.
///
/// `only`, when given, restricts the result to these `(kind, property)` pairs: the ones a
/// project actually sets.
pub fn cookie_writes(
    definitions: &[Definition],
    spec: &Spec,
    only: Option<&[(String, String)]>,
) -> Vec<CookieWrite> {
    let mut out = Vec::new();
    for definition in definitions {
        for (prop_name, property) in &definition.properties {
            if let Some(allowed) = only
                && !allowed
                    .iter()
                    .any(|(kind, prop)| kind == &definition.kind && prop == prop_name)
            {
                continue;
            }
            for target in property_write_targets(property) {
                if let Some(operation) = cookie_only_target_operation(definition, target, spec) {
                    out.push(CookieWrite {
                        kind: definition.kind.clone(),
                        property: prop_name.clone(),
                        operation,
                        target: target.to_owned(),
                    });
                }
            }
        }
    }
    out
}

/// The operations a project's own settings would be written through: `write_operations_used`,
/// keeping an update target only when at least one property in `only` writes to it, and
/// `create` only when at least one property of that kind is in `only`.
pub fn write_operations_for(
    definitions: &[Definition],
    spec: &Spec,
    only: &[(String, String)],
) -> Vec<OperationUse> {
    let mut entries = Vec::new();
    let mut index_by_id = HashMap::new();

    for definition in definitions {
        let mut has_property = false;
        let mut used_targets = HashSet::new();
        for (prop_name, property) in &definition.properties {
            if !only
                .iter()
                .any(|(kind, prop)| kind == &definition.kind && prop == prop_name)
            {
                continue;
            }
            has_property = true;
            for target in property_write_targets(property) {
                used_targets.insert(target);
            }
        }

        let kind = &definition.kind;
        if has_property && let Some(create) = &definition.create {
            record_operation(
                &mut entries,
                &mut index_by_id,
                spec,
                &create.op,
                false,
                format!("{kind} (create)"),
            );
        }
        for (target_name, target) in &definition.update {
            if used_targets.contains(target_name.as_str()) {
                record_operation(
                    &mut entries,
                    &mut index_by_id,
                    spec,
                    &target.op,
                    false,
                    format!("{kind} (update {target_name})"),
                );
            }
        }
    }

    finish_operations(entries)
}

fn collect_section_properties(
    definition: &Definition,
    value: &Value,
    seen: &mut HashSet<(String, String)>,
    out: &mut Vec<(String, String)>,
) {
    for (path, _) in leaves_for(definition, value) {
        if definition.property(&path).is_none() {
            continue;
        }
        let pair = (definition.kind.clone(), path);
        if seen.insert(pair.clone()) {
            out.push(pair);
        }
    }
}

/// The `(kind, property)` pairs a project's sections set, for the `only` argument of
/// [`cookie_properties`].
///
/// Singletons: the leaves of the section named by the kind. Other kinds: the leaves under each
/// label of the section. Leaves that match no property are ignored here;
/// validating them is the plan's job.
pub fn properties_set(
    definitions: &[Definition],
    sections: &Map<String, Value>,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for definition in definitions {
        let section_key = if definition.singleton {
            definition.kind.as_str()
        } else {
            definition.section.as_deref().unwrap_or(&definition.kind)
        };
        let Some(section) = sections.get(section_key) else {
            continue;
        };
        if definition.singleton {
            collect_section_properties(definition, section, &mut seen, &mut out);
        } else if let Some(labels) = section.as_object() {
            for item in labels.values() {
                collect_section_properties(definition, item, &mut seen, &mut out);
            }
        }
    }

    out
}

async fn check_api_key<T: Transport, C: Clock>(
    client: &Client<T, C>,
    universe: &str,
    has_api_key: bool,
) -> Check {
    if !has_api_key {
        return Check::NotRun("ROLLOUT_API_KEY is not set".to_owned());
    }
    let mut params = Map::new();
    params.insert("universeId".to_owned(), Value::String(universe.to_owned()));
    match client
        .call(
            API_KEY_CHECK_OP,
            &params,
            CallBody::None,
            &CallOptions {
                no_fallback: true,
                ..CallOptions::default()
            },
        )
        .await
    {
        Ok(_) => Check::Ok(format!("experience {universe} is readable")),
        Err(ClientError::Http { status: 401, .. }) => {
            Check::Failed("API key is not valid (HTTP 401)".to_owned())
        }
        Err(ClientError::Http {
            status: status @ (403 | 404),
            ..
        }) => Check::Failed(format!(
            "API key works, but cannot see experience {universe} (HTTP {status})"
        )),
        Err(other) => Check::Failed(other.to_string()),
    }
}

async fn check_cookie<T: Transport, C: Clock>(
    client: &Client<T, C>,
    has_cookie: bool,
    policy: CookiePolicy,
) -> Check {
    if policy == CookiePolicy::KeyOnly {
        return Check::NotRun("cookie auth is disabled (key-only)".to_owned());
    }
    if !has_cookie {
        return Check::NotRun("ROBLOSECURITY is not set".to_owned());
    }
    let params = Map::new();
    match client
        .call(
            COOKIE_CHECK_OP,
            &params,
            CallBody::None,
            &CallOptions {
                no_fallback: true,
                ..CallOptions::default()
            },
        )
        .await
    {
        Ok(_) => Check::Ok("cookie is valid".to_owned()),
        Err(ClientError::Http { status: 401, .. }) => {
            Check::Failed("cookie is not valid or has expired (HTTP 401)".to_owned())
        }
        Err(other) => Check::Failed(other.to_string()),
    }
}

/// What to do when the API key cannot use the data store that holds the project's state. Doctor
/// says it, and so does every command that reads state, so it is one sentence in one place.
pub const STATE_STORE_ADVICE: &str = "grant the key read and write on the experience's data stores, or add `state: local` to rollout.yml to keep state in the project folder";

/// Can the API key reach the data store that holds the project's state?
///
/// One read of the state entry, with the key and nothing else (no other credential is tried, so
/// the answer is the key's own). `Ok` says the entry can be read, or that there is none yet: a
/// project's first run finds the data store empty, and a 404 is that, not a refusal. A 401 or 403
/// is a refusal, and says what to do about it. Any other failure is told in its own words.
/// `Failed` without a key, since state in a data store cannot be reached without one.
///
/// This is a read only, and it asks only whether the key is let in: it does not show what the entry
/// holds, and does not prove that the key may write. The scopes for writing are listed by doctor.
pub async fn check_state_store<T: Transport, C: Clock>(
    client: &Client<T, C>,
    universe: &str,
    names: &DataStoreNames,
    has_api_key: bool,
) -> Check {
    if !has_api_key {
        return Check::Failed(format!(
            "ROLLOUT_API_KEY is not set, and state in a data store needs it: set it and {STATE_STORE_ADVICE}"
        ));
    }
    let store = &names.data_store;
    let mut params = Map::new();
    params.insert("universe_id".to_owned(), Value::String(universe.to_owned()));
    params.insert("data_store_id".to_owned(), Value::String(store.clone()));
    params.insert(
        "entry_id".to_owned(),
        Value::String(names.state_entry.clone()),
    );
    match client
        .call(
            STATE_CHECK_OP,
            &params,
            CallBody::None,
            &CallOptions {
                no_fallback: true,
                ..CallOptions::default()
            },
        )
        .await
    {
        Ok(_) => Check::Ok(format!(
            "data store `{store}` in universe {universe} is readable and holds state"
        )),
        Err(ClientError::Http { status: 404, .. }) => Check::Ok(format!(
            "data store `{store}` in universe {universe} is readable; it holds no state yet"
        )),
        Err(ClientError::Http {
            status: status @ (401 | 403),
            ..
        }) => Check::Failed(format!(
            "the API key was refused for data store `{store}` in universe {universe} (HTTP {status}): {STATE_STORE_ADVICE}"
        )),
        Err(other) => Check::Failed(other.to_string()),
    }
}

/// Try the credentials with one harmless read each.
///
/// - API key: `GET apis/cloud/v2/universes/{universeId}` for `universe`. `Ok` says the experience
///   is readable. A 401 says the key is not valid. A 403 or 404 says the key works but cannot see
///   this experience. `NotRun` when no key is set.
/// - Cookie: `GET users/v1/users/authenticated`. `Ok` says the cookie is valid, without including
///   the user's name or ID. A 401 says it is not valid or has expired. `NotRun` when no cookie is
///   set or the policy is key-only.
///
/// Other failures become `Failed` with the client error's display text.
pub async fn check_credentials<T: Transport, C: Clock>(
    client: &Client<T, C>,
    universe: &str,
    has_api_key: bool,
    has_cookie: bool,
    policy: CookiePolicy,
) -> CredentialReport {
    let api_key = check_api_key(client, universe, has_api_key).await;
    let cookie = check_cookie(client, has_cookie, policy).await;
    CredentialReport { api_key, cookie }
}

#[cfg(test)]
mod tests;
