use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::{
    AuthSet, Method, Operation, ParamLocation, Parameter, RateLimit, SpecError, SpecWarning,
    Transport, resolve,
};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Index {
    pub operations: Vec<Operation>,
    pub ids: HashMap<String, usize>,
    pub aliases: HashMap<String, usize>,
    pub raw_operation_count: usize,
    pub warnings: Vec<SpecWarning>,
}

impl Index {
    pub fn build(document: &Value) -> Result<Self, SpecError> {
        if !document.is_object() {
            return Err(SpecError::DocumentNotObject);
        }
        let paths = document
            .get("paths")
            .and_then(Value::as_object)
            .ok_or(SpecError::MissingPaths)?;
        let mut index = Self {
            operations: Vec::new(),
            ids: HashMap::new(),
            aliases: HashMap::new(),
            raw_operation_count: 0,
            warnings: Vec::new(),
        };
        let mut groups: HashMap<String, Vec<Operation>> = HashMap::new();
        for (path, item) in paths {
            let path_pointer = format!("/paths/{}", escape_pointer(path));
            let Some(item) = item.as_object() else {
                warn(
                    &mut index.warnings,
                    &path_pointer,
                    "path item must be an object",
                );
                continue;
            };
            for (key, operation) in item {
                // OpenAPI path-item fields are case sensitive. The public
                // Method parser is deliberately more permissive for callers.
                let method = match key.as_str() {
                    "get" => Method::Get,
                    "post" => Method::Post,
                    "put" => Method::Put,
                    "patch" => Method::Patch,
                    "delete" => Method::Delete,
                    _ => continue,
                };
                index.raw_operation_count += 1;
                let pointer = format!("{path_pointer}/{key}");
                match parse_operation(document, item, operation, path, method, &pointer) {
                    Ok(operation) => groups
                        .entry(normalize_id(&operation.id))
                        .or_default()
                        .push(operation),
                    Err(message) => warn(&mut index.warnings, &pointer, message),
                }
            }
        }

        // Keep all aliases even if twins happen to advertise different ones.
        let mut merged = Vec::with_capacity(groups.len());
        for mut twins in groups.into_values() {
            let mut tags = Vec::new();
            for twin in &twins {
                for tag in &twin.tags {
                    if !tags.contains(tag) {
                        tags.push(tag.clone());
                    }
                }
            }
            twins.sort_by_key(|operation| {
                operation.transports.first().map(|transport| {
                    if transport.auth.api_key {
                        0
                    } else if transport.auth.is_public() {
                        1
                    } else {
                        // Includes OAuth-only transports if a future spec
                        // supplies them; never classify those as public.
                        2
                    }
                })
            });
            let aliases: Vec<_> = twins.iter().filter_map(|twin| twin.alias.clone()).collect();
            let mut twins = twins.into_iter();
            let Some(mut operation) = twins.next() else {
                continue;
            };
            operation.tags = tags;
            for twin in twins {
                operation.transports.extend(twin.transports);
                operation.alias = operation.alias.or(twin.alias);
                operation.summary = operation.summary.or(twin.summary);
                operation.stability = operation.stability.or(twin.stability);
                operation.deprecated |= twin.deprecated;
            }
            merged.push((operation, aliases));
        }
        merged.sort_by(|(left, _), (right, _)| left.id.cmp(&right.id));
        for (operation, aliases) in merged {
            let position = index.operations.len();
            index.ids.insert(normalize_id(&operation.id), position);
            for alias in aliases {
                // A duplicate alias deterministically selects the first ID.
                index.aliases.entry(alias).or_insert(position);
            }
            index.operations.push(operation);
        }
        Ok(index)
    }
}

fn parse_operation(
    document: &Value,
    item: &Map<String, Value>,
    value: &Value,
    path_key: &str,
    method: Method,
    pointer: &str,
) -> Result<Operation, &'static str> {
    let operation = value.as_object().ok_or("operation must be an object")?;
    let path = path_key.split_once('#').map_or(path_key, |(path, _)| path);
    if !path.starts_with('/') {
        return Err("operation path must start with '/'");
    }
    let url = operation
        .get("servers")
        .and_then(first_server_url)
        .or_else(|| item.get("servers").and_then(first_server_url))
        .or_else(|| document.get("servers").and_then(first_server_url))
        .ok_or("operation has no servers[0].url at any level")?;
    let service = service_from_url(url).ok_or("server URL must have an HTTP(S) DNS host")?;
    let (service, canonical_path) = canonical_identity(&service, path);
    let auth = parse_auth(operation.get("security"))?;
    let parameters = parameters(document, item, operation)?;
    let request_content_types = operation
        .get("requestBody")
        .map(|value| resolve(document, value))
        .and_then(|body| body.get("content"))
        .and_then(Value::as_object)
        .map(|content| content.keys().cloned().collect())
        .unwrap_or_default();
    let scopes = operation
        .get("x-roblox-scopes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|scope| scope.get("name").and_then(Value::as_str))
        .map(str::to_owned)
        .collect();
    Ok(Operation {
        id: format!("{method} {service}{canonical_path}"),
        method,
        service: service.to_owned(),
        path: canonical_path.to_owned(),
        transports: vec![Transport {
            base_url: url.trim_end_matches('/').to_owned(),
            path: path.to_owned(),
            auth,
            parameters,
            request_content_types,
            scopes,
            rate_limit: rate_limit(operation.get("x-roblox-rate-limits")),
            pointer: pointer.to_owned(),
        }],
        alias: string(operation, "operationId"),
        summary: string(operation, "summary"),
        tags: operation
            .get("tags")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        stability: string(operation, "x-roblox-stability"),
        deprecated: operation.get("deprecated").and_then(Value::as_bool) == Some(true)
            || operation.contains_key("x-roblox-deprecated"),
    })
}

fn first_server_url(servers: &Value) -> Option<&str> {
    servers.as_array()?.first()?.get("url")?.as_str()
}

fn service_from_url(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || url.chars().any(char::is_whitespace)
        || url.contains(['?', '#'])
    {
        return None;
    }
    let authority = rest.split('/').next()?;
    let host = authority.split(':').next()?;
    if host.is_empty()
        || !host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.')
    {
        return None;
    }
    let label = host.split('.').next()?;
    if label.is_empty() {
        return None;
    }
    Some(label.to_ascii_lowercase())
}

fn canonical_identity<'a>(service: &'a str, path: &'a str) -> (String, &'a str) {
    if service == "apis"
        && let Some(legacy) = path.strip_prefix("/legacy-")
        && let Some((service, _)) = legacy.split_once('/')
        && !service.is_empty()
        && service
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && let Some(path) = legacy.strip_prefix(service)
    {
        return (service.replace('-', ""), path);
    }
    (service.to_owned(), path)
}

fn parse_auth(security: Option<&Value>) -> Result<AuthSet, &'static str> {
    let mut auth = AuthSet::default();
    let Some(security) = security else {
        return Ok(auth);
    };
    let security = security.as_array().ok_or("security must be an array")?;
    for requirement in security {
        let requirement = requirement
            .as_object()
            .ok_or("security requirements must be objects")?;
        for (scheme, scopes) in requirement {
            match scheme.as_str() {
                "roblox-api-key" | "roblox-legacy-cookie" | "roblox-oauth2" => {
                    if !scopes
                        .as_array()
                        .is_some_and(|scopes| scopes.iter().all(Value::is_string))
                    {
                        return Err("known security scheme scopes must be an array of strings");
                    }
                    match scheme.as_str() {
                        "roblox-api-key" => auth.api_key = true,
                        "roblox-legacy-cookie" => auth.cookie = true,
                        "roblox-oauth2" => auth.oauth2 = true,
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
    Ok(auth)
}

fn parameters(
    document: &Value,
    item: &Map<String, Value>,
    operation: &Map<String, Value>,
) -> Result<Vec<Parameter>, &'static str> {
    let mut result: Vec<Parameter> = Vec::new();
    // Operation parameters come first and override path parameters by name/in.
    for owner in [operation, item] {
        let Some(parameters) = owner.get("parameters") else {
            continue;
        };
        let parameters = parameters.as_array().ok_or("parameters must be an array")?;
        for parameter in parameters {
            let parameter = resolve(document, parameter);
            let name = parameter
                .get("name")
                .and_then(Value::as_str)
                .ok_or("parameter must have a string name and a resolvable local reference")?;
            let location = match parameter.get("in").and_then(Value::as_str) {
                Some("path") => ParamLocation::Path,
                Some("query") => ParamLocation::Query,
                Some("header") => ParamLocation::Header,
                Some("cookie") => ParamLocation::Cookie,
                _ => return Err("parameter must have a recognized in location"),
            };
            if !result
                .iter()
                .any(|existing| existing.name == name && existing.location == location)
            {
                result.push(Parameter {
                    name: name.to_owned(),
                    location,
                    required: parameter.get("required").and_then(Value::as_bool) == Some(true),
                });
            }
        }
    }
    Ok(result)
}

fn rate_limit(value: Option<&Value>) -> Option<RateLimit> {
    let limit = value?.get("perApiKeyOwner")?;
    Some(RateLimit {
        max: limit.get("maxInPeriod")?.as_u64()?,
        period: limit.get("period")?.as_str()?.parse().ok()?,
    })
}

fn string(object: &Map<String, Value>, key: &str) -> Option<String> {
    object.get(key)?.as_str().map(str::to_owned)
}

fn escape_pointer(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

pub(super) fn normalize_id(id: &str) -> String {
    let normalized = id
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let mut rest = normalized.as_str();
    let mut result = String::with_capacity(rest.len());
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

fn warn(warnings: &mut Vec<SpecWarning>, pointer: &str, message: &str) {
    warnings.push(SpecWarning {
        pointer: pointer.to_owned(),
        message: message.to_owned(),
    });
}
