//! YAML merge patches for the spec and resource definitions, loaded offline.
//!
//! Within one overlay, `operations` patches resolve against the incoming index,
//! then `spec` patches the resulting document. The index is rebuilt once, and the
//! overlay is committed only after validation. Resource patches remain available
//! to the definition loader through [`Overlay::resource_patch`].

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use rollout_spec::{Operation, Spec, merge_patch};
use serde_json::{Map, Value};
use serde_yaml_ng::{Mapping, Value as Yaml};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Builtin,
    Project,
}

impl fmt::Display for Origin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Builtin => "built-in",
            Self::Project => "project",
        })
    }
}

#[derive(Debug, Clone)]
pub struct Overlay {
    pub name: String,
    pub origin: Origin,
    pub reason: String,
    pub verified: Option<String>,
    pub issue: Option<String>,
    source: String,
    operations: Option<Map<String, Value>>,
    spec: Option<Value>,
    resources: Option<Map<String, Value>>,
}

#[derive(Debug, Error)]
pub enum OverlayError {
    #[error("overlay {name}: invalid YAML: {message}")]
    Yaml { name: String, message: String },
    #[error("overlay {name} at {location}: {message}")]
    Invalid {
        name: String,
        location: String,
        message: String,
    },
    #[error("cannot read overlays at {path}: {message}")]
    Io { path: String, message: String },
    #[error("cannot apply overlay {name}: {message}")]
    Apply { name: String, message: String },
}

impl Overlay {
    pub fn from_yaml_str(name: &str, origin: Origin, text: &str) -> Result<Self, OverlayError> {
        let yaml: Yaml = serde_yaml_ng::from_str(text).map_err(|error| OverlayError::Yaml {
            name: name.to_owned(),
            message: error.to_string(),
        })?;
        let root = mapping(name, "$", &yaml)?;
        known_keys(
            name,
            "$",
            root,
            &["rollout-patch", "operations", "spec", "resources"],
        )?;
        let header = root
            .get("rollout-patch")
            .ok_or_else(|| invalid(name, "rollout-patch", "required header is missing"))?;
        let header = mapping(name, "rollout-patch", header)?;
        known_keys(
            name,
            "rollout-patch",
            header,
            &["reason", "verified", "issue"],
        )?;
        let reason = header
            .get("reason")
            .and_then(Yaml::as_str)
            .filter(|reason| !reason.trim().is_empty())
            .ok_or_else(|| invalid(name, "rollout-patch.reason", "must be a non-empty string"))?;
        if !["operations", "spec", "resources"]
            .iter()
            .any(|key| root.contains_key(*key))
        {
            return Err(invalid(
                name,
                "$",
                "at least one of operations, spec or resources is required",
            ));
        }
        Ok(Self {
            name: name.to_owned(),
            origin,
            reason: reason.to_owned(),
            verified: optional_string(name, header, "verified")?,
            issue: optional_string(name, header, "issue")?,
            source: name.to_owned(),
            operations: section_map(name, root, "operations")?,
            spec: root
                .get("spec")
                .map(|value| json_value(name, "spec", value))
                .transpose()?,
            resources: section_map(name, root, "resources")?,
        })
    }

    /// The merge patch held for this resource kind, without applying it.
    pub fn resource_patch(&self, kind: &str) -> Option<&Value> {
        self.resources.as_ref()?.get(kind)
    }

    /// True when either `operations` or `spec` is present, even if empty.
    pub fn touches_spec(&self) -> bool {
        self.operations.is_some() || self.spec.is_some()
    }

    fn apply_error(&self, message: impl Into<String>) -> OverlayError {
        OverlayError::Apply {
            name: self.source.clone(),
            message: message.into(),
        }
    }
}

fn invalid(name: &str, location: &str, message: impl Into<String>) -> OverlayError {
    OverlayError::Invalid {
        name: name.to_owned(),
        location: location.to_owned(),
        message: message.into(),
    }
}

fn mapping<'a>(name: &str, location: &str, value: &'a Yaml) -> Result<&'a Mapping, OverlayError> {
    value
        .as_mapping()
        .ok_or_else(|| invalid(name, location, "must be a mapping"))
}

fn known_keys(
    name: &str,
    location: &str,
    map: &Mapping,
    allowed: &[&str],
) -> Result<(), OverlayError> {
    for key in map.keys() {
        let key = key
            .as_str()
            .ok_or_else(|| invalid(name, location, "keys must be strings"))?;
        if !allowed.contains(&key) {
            let location = if location == "$" {
                key.to_owned()
            } else {
                format!("{location}.{key}")
            };
            return Err(invalid(name, &location, format!("unknown key `{key}`")));
        }
    }
    Ok(())
}

fn optional_string(
    name: &str,
    header: &Mapping,
    key: &str,
) -> Result<Option<String>, OverlayError> {
    header
        .get(key)
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| invalid(name, &format!("rollout-patch.{key}"), "must be a string"))
        })
        .transpose()
}

fn json_value(name: &str, location: &str, value: &Yaml) -> Result<Value, OverlayError> {
    serde_json::to_value(value)
        .map_err(|error| invalid(name, location, format!("must be JSON-compatible: {error}")))
}

fn section_map(
    name: &str,
    root: &Mapping,
    section: &str,
) -> Result<Option<Map<String, Value>>, OverlayError> {
    root.get(section)
        .map(|value| {
            let map = mapping(name, section, value)?;
            map.iter()
                .map(|(key, value)| {
                    let key = key
                        .as_str()
                        .filter(|key| !key.trim().is_empty())
                        .ok_or_else(|| invalid(name, section, "keys must be non-empty strings"))?;
                    let location = format!("{section}.{key}");
                    if section == "operations" {
                        let (id, host) = selector(key);
                        if id.is_empty() || host.is_some_and(str::is_empty) {
                            return Err(invalid(
                                name,
                                &location,
                                "expected an operation ID, optionally followed by ` @ host`",
                            ));
                        }
                    }
                    Ok((key.to_owned(), json_value(name, &location, value)?))
                })
                .collect()
        })
        .transpose()
}

// One file and one entry here is all a new built-in overlay needs.
const BUILTIN: &[(&str, &str)] = &[
    (
        "analytics-alert-create-required.yml",
        include_str!("../../../overlays/analytics-alert-create-required.yml"),
    ),
    (
        "asset-create-required.yml",
        include_str!("../../../overlays/asset-create-required.yml"),
    ),
    (
        "asset-scopes-are-alternatives.yml",
        include_str!("../../../overlays/asset-scopes-are-alternatives.yml"),
    ),
    (
        "config-revision-skip-does-not-page.yml",
        include_str!("../../../overlays/config-revision-skip-does-not-page.yml"),
    ),
    (
        "conditional-rule-empty-is-dropped.yml",
        include_str!("../../../overlays/conditional-rule-empty-is-dropped.yml"),
    ),
    (
        "event-create-required.yml",
        include_str!("../../../overlays/event-create-required.yml"),
    ),
    (
        "experiment-state-filter-not-deleted.yml",
        include_str!("../../../overlays/experiment-state-filter-not-deleted.yml"),
    ),
    (
        "legacy-settings-text.yml",
        include_str!("../../../overlays/legacy-settings-text.yml"),
    ),
    (
        "localization-reads-cookie.yml",
        include_str!("../../../overlays/localization-reads-cookie.yml"),
    ),
    (
        "localization-scope-not-offered.yml",
        include_str!("../../../overlays/localization-scope-not-offered.yml"),
    ),
    (
        "log-rule-list-status.yml",
        include_str!("../../../overlays/log-rule-list-status.yml"),
    ),
    (
        "place-list-items.yml",
        include_str!("../../../overlays/place-list-items.yml"),
    ),
    (
        "public-reads.yml",
        include_str!("../../../overlays/public-reads.yml"),
    ),
    (
        "repository-names-roblox-allows.yml",
        include_str!("../../../overlays/repository-names-roblox-allows.yml"),
    ),
    (
        "target-languages-read-cookie.yml",
        include_str!("../../../overlays/target-languages-read-cookie.yml"),
    ),
    (
        "translation-quota-refresh-text.yml",
        include_str!("../../../overlays/translation-quota-refresh-text.yml"),
    ),
];

/// The overlays compiled into the binary, in file-name order.
pub fn builtin() -> Result<Vec<Overlay>, OverlayError> {
    let mut files = BUILTIN.to_vec();
    files.sort_by_key(|(name, _)| *name);
    files
        .into_iter()
        .map(|(name, text)| from_file(Path::new(name), Origin::Builtin, text))
        .collect()
}

fn io_error(path: &Path, error: impl fmt::Display) -> OverlayError {
    OverlayError::Io {
        path: path.display().to_string(),
        message: error.to_string(),
    }
}

fn from_file(path: &Path, origin: Origin, text: &str) -> Result<Overlay, OverlayError> {
    let mut overlay = Overlay::from_yaml_str(&path.display().to_string(), origin, text)?;
    overlay.name = path
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io_error(path, "file name must be valid Unicode"))?
        .to_owned();
    Ok(overlay)
}

/// Load `.yml` and `.yaml` files directly inside a directory, in file-name order.
/// A missing directory is an empty list. Other I/O errors are returned.
pub fn load_dir(directory: &Path, origin: Origin) -> Result<Vec<Overlay>, OverlayError> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io_error(directory, error)),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| io_error(directory, error))?;
        let path = entry.path();
        if matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("yml" | "yaml")
        ) && std::fs::metadata(&path)
            .map_err(|error| io_error(&path, error))?
            .is_file()
        {
            paths.push(path);
        }
    }
    paths.sort_by(|left, right| left.file_name().cmp(&right.file_name()));
    paths
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path).map_err(|error| io_error(&path, error))?;
            from_file(&path, origin, &text)
        })
        .collect()
}

/// What applying one overlay to the spec did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub name: String,
    pub origin: Origin,
    /// Whether the spec document actually changed. Use `is_stale`, rather than
    /// this flag alone: resource-only overlays do not attempt a spec change.
    pub changed: bool,
    /// False for resource-only overlays, whose staleness cannot be checked here.
    pub touches_spec: bool,
    pub added_operations: Vec<String>,
    /// Includes removed operations; newly added operations appear only above.
    pub changed_operations: Vec<String>,
}

impl Applied {
    /// Resource-only overlays are never classified as stale by the spec loader.
    pub fn is_stale(&self) -> bool {
        self.touches_spec && !self.changed
    }
}

fn selector(key: &str) -> (&str, Option<&str>) {
    key.rsplit_once(" @ ")
        .map_or((key.trim(), None), |(id, host)| {
            (id.trim(), Some(host.trim()))
        })
}

// Spec only indexes HTTP(S) DNS authorities. Match the whole host, ignoring
// case and excluding any port and base path, never a substring of the URL.
fn host(base_url: &str) -> Option<&str> {
    base_url
        .split_once("://")?
        .1
        .split('/')
        .next()?
        .split(':')
        .next()
}

fn operation_objects<'a>(
    spec: &'a Spec,
    operation: &'a Operation,
) -> BTreeMap<&'a str, Option<&'a Value>> {
    operation
        .transports
        .iter()
        .map(|transport| (transport.pointer.as_str(), spec.pointer(&transport.pointer)))
        .collect()
}

fn apply_one(before: &Spec, overlay: &Overlay) -> Result<(Spec, Applied), OverlayError> {
    let mut document = before.document().clone();
    if let Some(operations) = &overlay.operations {
        for (key, patch) in operations {
            let (id, selected_host) = selector(key);
            let operation = before.operation(id).ok_or_else(|| {
                overlay.apply_error(format!("operations.{key}: unknown operation `{id}`"))
            })?;
            let transports: Vec<_> = operation
                .transports
                .iter()
                .filter(|transport| {
                    selected_host.is_none_or(|selected| {
                        host(&transport.base_url)
                            .is_some_and(|host| host.eq_ignore_ascii_case(selected))
                    })
                })
                .collect();
            if transports.is_empty() {
                return Err(overlay.apply_error(format!(
                    "operations.{key}: no transport has the requested host"
                )));
            }
            for transport in transports {
                let target = document.pointer_mut(&transport.pointer).ok_or_else(|| {
                    overlay.apply_error(format!(
                        "operations.{key}: missing operation object at {}",
                        transport.pointer
                    ))
                })?;
                merge_patch(target, patch);
            }
        }
    }
    if let Some(patch) = &overlay.spec {
        merge_patch(&mut document, patch);
    }
    let after =
        Spec::from_value(document).map_err(|error| overlay.apply_error(error.to_string()))?;
    let mut added_operations = Vec::new();
    for operation in after.operations() {
        if before.operation(&operation.id).is_none() {
            for transport in &operation.transports {
                if after
                    .pointer(&transport.pointer)
                    .and_then(|object| object.get("x-rollout-source"))
                    .and_then(Value::as_str)
                    != Some("undocumented")
                {
                    return Err(overlay.apply_error(format!(
                        "new operation `{}` at {} must carry x-rollout-source: undocumented",
                        operation.id, transport.pointer
                    )));
                }
            }
            added_operations.push(operation.id.clone());
        }
    }
    let mut changed_operations = Vec::new();
    for operation in before.operations() {
        match after.operation(&operation.id) {
            Some(updated)
                if operation != updated
                    || operation_objects(before, operation)
                        != operation_objects(&after, updated) =>
            {
                changed_operations.push(updated.id.clone())
            }
            None => changed_operations.push(operation.id.clone()),
            _ => {}
        }
    }
    changed_operations.sort();
    let applied = Applied {
        name: overlay.name.clone(),
        origin: overlay.origin,
        changed: before.document() != after.document(),
        touches_spec: overlay.touches_spec(),
        added_operations,
        changed_operations,
    };
    Ok((after, applied))
}

/// Apply overlays in order. A failure preserves earlier overlays and rolls back
/// every change made by the failing overlay. Resource-only overlays also get an
/// `Applied` record, with `touches_spec: false`, `changed: false`, and never stale.
pub fn apply_to_spec(spec: &mut Spec, overlays: &[Overlay]) -> Result<Vec<Applied>, OverlayError> {
    let mut applied = Vec::with_capacity(overlays.len());
    for overlay in overlays {
        let (updated, report) = apply_one(spec, overlay)?;
        *spec = updated;
        applied.push(report);
    }
    Ok(applied)
}

#[derive(Debug)]
pub struct LoadedSpec {
    pub spec: Spec,
    pub applied: Vec<Applied>,
    pub overlays: Vec<Overlay>,
}

/// Load the pinned spec, built-ins, then the optional project's overlays.
pub fn load_spec(project_patches: Option<&Path>) -> Result<LoadedSpec, OverlayError> {
    let mut spec = Spec::embedded().map_err(|error| OverlayError::Apply {
        name: "embedded spec".to_owned(),
        message: error.to_string(),
    })?;
    let mut overlays = builtin()?;
    if let Some(directory) = project_patches {
        overlays.extend(load_dir(directory, Origin::Project)?);
    }
    let applied = apply_to_spec(&mut spec, &overlays)?;
    Ok(LoadedSpec {
        spec,
        applied,
        overlays,
    })
}

#[cfg(test)]
mod tests;
