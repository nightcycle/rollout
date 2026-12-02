//! Loads Roblox's OpenAPI document, indexes its operations and applies patches.
//!
//! The original JSON remains available through [`Spec::document`] and operation
//! pointers. Malformed operations are skipped with warnings; optional metadata
//! is read leniently. Loading and patching never perform network requests.

mod diff;
mod index;

pub use diff::{
    Change, OperationChange, OperationSummary, SpecDiff, diff, request_fields, response_fields,
};

use std::{collections::HashSet, fmt, str::FromStr};

use serde_json::Value;
use thiserror::Error;

/// A document and its rebuilt, owned operation index.
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    document: Value,
    index: index::Index,
}

impl Spec {
    /// Load the pinned snapshot compiled into the binary.
    pub fn embedded() -> Result<Self, SpecError> {
        Self::from_json_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../spec/openapi.json"
        )))
    }

    pub fn from_json_str(text: &str) -> Result<Self, SpecError> {
        Self::from_value(serde_json::from_str(text)?)
    }

    /// Only an invalid document root or missing `paths` object fails the load.
    /// Individual malformed operations are recorded in [`Self::warnings`].
    pub fn from_value(document: Value) -> Result<Self, SpecError> {
        let index = index::Index::build(&document)?;
        Ok(Self { document, index })
    }

    pub fn document(&self) -> &Value {
        &self.document
    }

    /// Distinct operations after merging twins, sorted by `id`.
    pub fn operations(&self) -> impl Iterator<Item = &Operation> {
        self.index.operations.iter()
    }

    pub fn len(&self) -> usize {
        self.index.operations.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.operations.is_empty()
    }

    /// Method-on-path entries before merging, including skipped operations.
    pub fn raw_operation_count(&self) -> usize {
        self.index.raw_operation_count
    }

    /// Find a normalized ID (case, whitespace and parameter names ignored),
    /// or an exact Roblox `operationId` from any of the operation's transports.
    pub fn operation(&self, id: &str) -> Option<&Operation> {
        let position = self
            .index
            .aliases
            .get(id)
            .or_else(|| self.index.ids.get(&index::normalize_id(id)))?;
        self.index.operations.get(*position)
    }

    pub fn warnings(&self) -> &[SpecWarning] {
        &self.index.warnings
    }

    /// Look up an RFC 6901 pointer in the original document.
    pub fn pointer(&self, pointer: &str) -> Option<&Value> {
        self.document.pointer(pointer)
    }

    /// Follow only local `#/...` references. On a missing target, unsupported
    /// reference or cycle, return the last value reached without following it.
    pub fn resolve<'a>(&'a self, value: &'a Value) -> &'a Value {
        resolve(&self.document, value)
    }

    /// Apply a merge patch and rebuild the index. If the patched root is not
    /// a valid spec, return an error and leave this spec entirely unchanged.
    pub fn apply_patch(&mut self, patch: &Value) -> Result<(), SpecError> {
        let mut document = self.document.clone();
        merge_patch(&mut document, patch);
        let updated = Self::from_value(document).map_err(|source| SpecError::InvalidPatch {
            source: Box::new(source),
        })?;
        *self = updated;
        Ok(())
    }
}

/// Supported operation methods. Other path-item keys are not operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}

impl FromStr for Method {
    type Err = ParseMethodError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.to_ascii_uppercase().as_str() {
            "GET" => Ok(Self::Get),
            "POST" => Ok(Self::Post),
            "PUT" => Ok(Self::Put),
            "PATCH" => Ok(Self::Patch),
            "DELETE" => Ok(Self::Delete),
            _ => Err(ParseMethodError(value.to_owned())),
        }
    }
}

impl fmt::Display for Method {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unsupported operation method: {0}")]
pub struct ParseMethodError(String);

/// One logical endpoint, possibly available through multiple hosts.
///
/// Path spelling, alias, summary and stability prefer the first transport with
/// the relevant metadata, in transport preference order. Tags retain their
/// first appearance in document order. Deprecation is combined across twins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    pub id: String,
    pub method: Method,
    pub service: String,
    pub path: String,
    pub transports: Vec<Transport>,
    pub alias: Option<String>,
    pub summary: Option<String>,
    pub tags: Vec<String>,
    pub stability: Option<String>,
    pub deprecated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transport {
    pub base_url: String,
    pub path: String,
    pub auth: AuthSet,
    pub parameters: Vec<Parameter>,
    pub request_content_types: Vec<String>,
    pub scopes: Vec<String>,
    pub rate_limit: Option<RateLimit>,
    pub pointer: String,
}

/// Recognized authentication schemes advertised by one transport.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AuthSet {
    pub api_key: bool,
    pub cookie: bool,
    pub oauth2: bool,
}

impl AuthSet {
    pub fn is_public(&self) -> bool {
        !self.api_key && !self.cookie && !self.oauth2
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    pub name: String,
    pub location: ParamLocation,
    pub required: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParamLocation {
    Path,
    Query,
    Header,
    Cookie,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimit {
    pub max: u64,
    pub period: Period,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    Second,
    Minute,
    Hour,
    Day,
}

impl FromStr for Period {
    type Err = ParsePeriodError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.to_ascii_uppercase().as_str() {
            "SECOND" => Ok(Self::Second),
            "MINUTE" => Ok(Self::Minute),
            "HOUR" => Ok(Self::Hour),
            "DAY" => Ok(Self::Day),
            _ => Err(ParsePeriodError(value.to_owned())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unsupported rate-limit period: {0}")]
pub struct ParsePeriodError(String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecWarning {
    pub pointer: String,
    pub message: String,
}

#[derive(Debug, Error)]
pub enum SpecError {
    #[error("invalid spec JSON: {0}")]
    InvalidJson(#[from] serde_json::Error),
    #[error("spec document must be an object")]
    DocumentNotObject,
    #[error("spec document must contain a paths object")]
    MissingPaths,
    #[error("merge patch would produce an invalid spec: {source}")]
    InvalidPatch {
        #[source]
        source: Box<SpecError>,
    },
}

/// RFC 7386 JSON Merge Patch: objects merge recursively, null object members
/// delete keys, and other values replace the target (including arrays).
pub fn merge_patch(target: &mut Value, patch: &Value) {
    let Value::Object(patch) = patch else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = Value::Object(serde_json::Map::new());
    }
    if let Value::Object(target) = target {
        for (key, value) in patch {
            if value.is_null() {
                // `remove` swaps the final member into the removed slot with
                // preserve_order enabled, which would reorder transports.
                target.shift_remove(key);
            } else {
                merge_patch(target.entry(key.clone()).or_insert(Value::Null), value);
            }
        }
    }
}

fn resolve<'a>(document: &'a Value, mut value: &'a Value) -> &'a Value {
    let mut visited = HashSet::new();
    while let Some(reference) = value.get("$ref").and_then(Value::as_str) {
        if !reference.starts_with("#/") || !visited.insert(reference) {
            break;
        }
        let Some(pointer) = reference.strip_prefix('#') else {
            break;
        };
        let Some(target) = document.pointer(pointer) else {
            break;
        };
        value = target;
    }
    value
}

#[cfg(test)]
mod tests;
