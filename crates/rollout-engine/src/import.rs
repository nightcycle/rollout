//! Builds the description of an existing experience: the sections for `rollout.yml`, the IDs
//! its labels are bound to, and the files it downloaded.
//!
//! Import only reads from Roblox. It writes downloaded files under the project directory and
//! nothing else; it does not write `rollout.yml` or state, it returns what to write.
//! See `docs/05-resources.md`.

use std::collections::BTreeSet;
use std::path::Path;

use rollout_client::{AuthOverride, CallBody, CallOptions, Client, ClientError};
use rollout_http::{Clock, Transport};
use rollout_lenient::{Reader, Warnings};
use rollout_resources::{
    Definition, Difference, ImportSource, Observed, ParamContext, PropertyKind, Sources, compare,
    importing_uses_context, labelling_uses_context, listing_uses_context, observe, read_failure,
    reading_uses_context, resolve_params, resolve_pointer, suggest_label,
};
use rollout_state::{FileBinding, State};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::project::set_path;
use crate::reader::{
    ContextRead, EngineError, LiveItem, ReadContext, list_items, read_context_full, read_sources,
};

/// Why import finds nothing of a kind that has no `list`.
const CANNOT_LIST_REASON: &str = "Roblox cannot list these; rollout knows only the ones in its state. Adopt one with rollout state bind.";

/// What to do with file properties.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportOptions {
    /// Download file properties. When false they are skipped with a reason.
    pub download_files: bool,
    /// Replace a file that already exists at the target path. When false such a file is left alone and the property is skipped.
    pub overwrite_files: bool,
}

/// What `import` needs.
pub struct ImportInput<'a> {
    pub definitions: &'a [Definition],
    pub universe: &'a str,
    pub project_dir: &'a Path,
    /// Existing state. A resource already bound to a label keeps that label.
    pub state: &'a State,
    pub options: ImportOptions,
}

/// What an import found.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportResult {
    /// `"experience": {…}, "places": { "start": {…} }, …` in definition order.
    pub sections: Map<String, Value>,
    pub bindings: Vec<Binding>,
    pub files: Vec<ImportedFile>,
    pub skipped: Vec<SkippedImport>,
    pub warnings: Warnings,
}

/// A label and the Roblox ID it stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// `experience` or `passes.vip`.
    pub address: String,
    pub id: String,
}

/// A file import downloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedFile {
    /// `passes.vip`
    pub address: String,
    /// `icon`
    pub property: String,
    /// Relative to the project directory, with forward slashes.
    pub path: String,
    pub sha256: String,
    /// The identity the property read.
    pub remote_id: String,
    pub lossy: bool,
    pub bytes: u64,
}

/// Something import could not bring in, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedImport {
    pub address: String,
    /// `None` when the whole resource was skipped.
    pub property: Option<String>,
    pub reason: String,
}

fn failure_reason(error: &ClientError) -> String {
    match error {
        ClientError::NeedsCredential { reason, .. } => reason.clone(),
        ClientError::Http {
            status, message, ..
        } => format!("HTTP {status}: {message}"),
        other => other.to_string(),
    }
}

fn hex_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Everything shared while importing one resource.
struct Resource<'a> {
    definition: &'a Definition,
    section: &'a str,
    /// `None` for the experience.
    label: Option<&'a str>,
    address: &'a str,
    id: &'a str,
    context: ReadContext<'a>,
    /// The kind's context values, read once.
    ctx: &'a ContextRead,
}

/// Import reads the list, every property, the label rules and every file download, so the
/// context is read only when one of them uses it.
fn needs_context(definition: &Definition) -> bool {
    listing_uses_context(definition)
        || labelling_uses_context(definition)
        || reading_uses_context(definition, None)
        || importing_uses_context(definition, None)
}

/// Read an existing experience. Reads only; see the module documentation.
pub async fn import<T: Transport, C: Clock>(
    client: &Client<T, C>,
    input: &ImportInput<'_>,
) -> Result<ImportResult, EngineError> {
    let mut result = ImportResult {
        sections: Map::new(),
        bindings: Vec::new(),
        files: Vec::new(),
        skipped: Vec::new(),
        warnings: Warnings::new(),
    };
    for definition in input.definitions {
        let names: Vec<String> = definition.read.iter().map(|(n, _)| n.clone()).collect();
        if definition.singleton {
            let section = definition.kind.as_str();
            let context = ReadContext {
                experience_id: input.universe,
                parent_id: None,
            };
            let ctx = if needs_context(definition) {
                read_context_full(
                    client,
                    definition,
                    Some(input.universe),
                    &context,
                    &mut result.warnings,
                )
                .await
            } else {
                ContextRead::default()
            };
            let sources = read_sources(
                client,
                definition,
                input.universe,
                &context,
                &ctx,
                None,
                &names,
                &mut result.warnings,
            )
            .await;
            let resource = Resource {
                definition,
                section,
                label: None,
                address: section,
                id: input.universe,
                context,
                ctx: &ctx,
            };
            let value = import_resource(client, input, &resource, &sources, &mut result).await;
            result.bindings.push(Binding {
                address: section.to_owned(),
                id: input.universe.to_owned(),
            });
            result.sections.insert(section.to_owned(), value);
            continue;
        }

        let section = definition.section.as_deref().unwrap_or(&definition.kind);
        let context = ReadContext {
            experience_id: input.universe,
            parent_id: match definition.parent.as_deref() {
                Some("experience") => Some(input.universe),
                _ => None,
            },
        };
        // A kind that cannot be listed is left out, with the reason: a key without that scope
        // should not stop everything else from being imported.
        let ctx = if needs_context(definition) {
            read_context_full(client, definition, None, &context, &mut result.warnings).await
        } else {
            ContextRead::default()
        };
        // Each item with the label it must keep, when state already gives it one.
        let mut found: Vec<(Option<String>, LiveItem)> = Vec::new();
        if definition.list.is_none() {
            // Roblox cannot list these, so nothing is discovered: only the items already bound
            // in state are read, each by its ID.
            for (address, bound) in &input.state.resources {
                if let Some(label) = address.strip_prefix(&format!("{section}.")) {
                    found.push((
                        Some(label.to_owned()),
                        LiveItem {
                            id: bound.id.clone(),
                            item: Value::Null,
                        },
                    ));
                }
            }
            result.skipped.push(SkippedImport {
                address: section.to_owned(),
                property: None,
                reason: CANNOT_LIST_REASON.to_owned(),
            });
        } else {
            // A kind that cannot be listed is left out, with the reason: a key without that scope
            // should not stop everything else from being imported.
            match list_items(client, definition, &context, &ctx, &mut result.warnings).await {
                Ok(items) => found.extend(items.into_iter().map(|item| (None, item))),
                Err(EngineError::List { message, .. }) => {
                    result.skipped.push(SkippedImport {
                        address: section.to_owned(),
                        property: None,
                        reason: format!("could not be listed: {message}"),
                    });
                    continue;
                }
                Err(other) => return Err(other),
            }
        }
        if found.is_empty() {
            continue;
        }
        let prefix = format!("{section}.");
        let mut taken: BTreeSet<String> = input
            .state
            .resources
            .keys()
            .filter_map(|address| address.strip_prefix(&prefix))
            .map(str::to_owned)
            .collect();
        let mut labelled = Map::new();
        for (kept, LiveItem { id, item }) in found {
            let sources = read_sources(
                client,
                definition,
                &id,
                &context,
                &ctx,
                Some(&item),
                &names,
                &mut result.warnings,
            )
            .await;
            let label = kept
                .or_else(|| {
                    bound_label(input.state, &prefix, &id)
                        .filter(|label| !labelled.contains_key(label))
                })
                .unwrap_or_else(|| suggest_label(definition, &sources, &taken));
            taken.insert(label.clone());
            let address = format!("{prefix}{label}");
            result.bindings.push(Binding {
                address: address.clone(),
                id: id.clone(),
            });
            let resource = Resource {
                definition,
                section,
                label: Some(&label),
                address: &address,
                id: &id,
                context,
                ctx: &ctx,
            };
            let value = import_resource(client, input, &resource, &sources, &mut result).await;
            labelled.insert(label, value);
        }
        result
            .sections
            .insert(section.to_owned(), Value::Object(labelled));
    }
    Ok(result)
}

/// The label state already gives this ID within a section.
fn bound_label(state: &State, prefix: &str, id: &str) -> Option<String> {
    state
        .resources
        .iter()
        .find(|(address, bound)| address.starts_with(prefix) && bound.id == id)
        .and_then(|(address, _)| address.strip_prefix(prefix))
        .map(str::to_owned)
}

async fn import_resource<T: Transport, C: Clock>(
    client: &Client<T, C>,
    input: &ImportInput<'_>,
    resource: &Resource<'_>,
    sources: &Sources,
    result: &mut ImportResult,
) -> Value {
    let mut value = Value::Object(Map::new());
    let observed = observe(
        resource.definition,
        sources,
        resource.address,
        &mut result.warnings,
    );
    for (name, observed) in observed {
        let Some(property) = resource.definition.property(&name) else {
            continue;
        };
        if property.read_only {
            continue;
        }
        let known = match observed {
            Observed::Absent => continue,
            Observed::Unknown => {
                let reason = read_failure(property, sources)
                    .unwrap_or_else(|| "the live value could not be read".to_owned());
                result.skipped.push(SkippedImport {
                    address: resource.address.to_owned(),
                    property: Some(name),
                    reason,
                });
                continue;
            }
            Observed::Known(known) => known,
        };
        let written = match &property.kind {
            PropertyKind::File { extension, import } => {
                import_file(
                    client,
                    input,
                    resource,
                    &name,
                    (extension.as_deref(), import),
                    (&known, sources),
                    result,
                )
                .await
            }
            _ => {
                let is_default = property.default.as_ref().is_some_and(|d| {
                    compare(property, d, &Observed::Known(known.clone())) == Difference::Same
                });
                (!is_default).then_some(known)
            }
        };
        if let Some(written) = written {
            set_path(&mut value, &name, written);
        }
    }
    value
}

fn skip(result: &mut ImportResult, resource: &Resource<'_>, property: &str, reason: String) {
    result.skipped.push(SkippedImport {
        address: resource.address.to_owned(),
        property: Some(property.to_owned()),
        reason,
    });
}

/// Download one file property. Returns the value to write, which is the relative path.
async fn import_file<T: Transport, C: Clock>(
    client: &Client<T, C>,
    input: &ImportInput<'_>,
    resource: &Resource<'_>,
    name: &str,
    (extension, entries): (Option<&str>, &[ImportSource]),
    (identity, read): (&Value, &Sources),
    result: &mut ImportResult,
) -> Option<Value> {
    let Value::String(remote_id) = identity else {
        skip(
            result,
            resource,
            name,
            "the file's identity is not an ID".to_owned(),
        );
        return None;
    };
    if !input.options.download_files {
        skip(result, resource, name, "downloads are off".to_owned());
        return None;
    }
    let extension = extension.unwrap_or("bin");
    let path = match resource.label {
        Some(label) => format!("assets/{}/{label}/{name}.{extension}", resource.section),
        None => format!("assets/{}/{name}.{extension}", resource.section),
    };
    let target = input.project_dir.join(&path);
    if target.exists() && !input.options.overwrite_files {
        skip(
            result,
            resource,
            name,
            format!("a file already exists at {path}"),
        );
        return None;
    }

    let mut failures = Vec::new();
    let mut found = None;
    for source in entries {
        match fetch_source(client, resource, source, identity, read).await {
            Ok(bytes) => {
                found = Some((bytes, source.lossy));
                break;
            }
            Err(reason) => {
                let name = if source.url.is_some() {
                    "url"
                } else {
                    source.op.as_str()
                };
                failures.push(format!("{name}: {reason}"));
            }
        }
    }
    let Some((bytes, lossy)) = found else {
        let reason = if failures.is_empty() {
            "the property has no import source".to_owned()
        } else {
            format!("every import source failed; {}", failures.join("; "))
        };
        skip(result, resource, name, reason);
        return None;
    };

    let write = || -> std::io::Result<()> {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target, &bytes)
    };
    if let Err(error) = write() {
        skip(
            result,
            resource,
            name,
            format!("could not write {path}: {error}"),
        );
        return None;
    }
    result.files.push(ImportedFile {
        address: resource.address.to_owned(),
        property: name.to_owned(),
        path: path.clone(),
        sha256: hex_sha256(&bytes),
        remote_id: remote_id.clone(),
        lossy,
        bytes: bytes.len() as u64,
    });
    Some(Value::String(path))
}

/// Try one import source. `Err` is a reason, without secrets.
async fn fetch_source<T: Transport, C: Clock>(
    client: &Client<T, C>,
    resource: &Resource<'_>,
    source: &ImportSource,
    identity: &Value,
    read: &Sources,
) -> Result<Vec<u8>, String> {
    // An entry that gives `url` makes no call: the item (or a source) already carries the URL.
    if let Some(reference) = &source.url {
        let resolved = resolve_pointer(&reference.pointer, &resource.ctx.values)?;
        let mut scratch = Warnings::new();
        let url = read
            .get(&reference.source)
            .and_then(|json| {
                Reader::new(json, "import", &mut scratch)
                    .value(&resolved)
                    .known()
            })
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
            .ok_or_else(|| format!("no URL at `{}:{}`", reference.source, reference.pointer))?;
        let bytes = client.fetch_url(url).await.map_err(|e| e.to_string())?;
        if bytes.is_empty() {
            return Err("the download was empty".to_owned());
        }
        return Ok(bytes);
    }
    let context = ParamContext {
        id: Some(resource.id),
        experience_id: Some(resource.context.experience_id),
        parent_id: resource.context.parent_id,
        value: Some(identity),
        context: &resource.ctx.values,
    };
    let params = resolve_params(&source.params, &context)?;
    let options = CallOptions {
        auth: if source.anonymous {
            AuthOverride::Anonymous
        } else {
            AuthOverride::Auto
        },
    };
    let outcome = client
        .call(&source.op, &params, CallBody::None, &options)
        .await
        .map_err(|e| failure_reason(&e))?;
    let bytes = if let Some(pointer) = &source.location {
        let resolved = resolve_pointer(pointer, &resource.ctx.values)?;
        let mut scratch = Warnings::new();
        let url = outcome
            .json
            .as_ref()
            .and_then(|json| {
                Reader::new(json, "import", &mut scratch)
                    .value(&resolved)
                    .known()
            })
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
            .ok_or_else(|| format!("the response has no URL at `{pointer}`"))?;
        client.fetch_url(url).await.map_err(|e| e.to_string())?
    } else if source.body {
        outcome.body
    } else {
        return Err("the import source names neither `location` nor `body`".to_owned());
    };
    if bytes.is_empty() {
        return Err("the download was empty".to_owned());
    }
    Ok(bytes)
}

/// Record an import in state: bind every address to its ID and every imported file to its hash and identity.
pub fn apply_to_state(state: &mut State, result: &ImportResult) {
    for binding in &result.bindings {
        state.bind(&binding.address, &binding.id);
    }
    for file in &result.files {
        state.bind_file(
            &file.address,
            &file.property,
            FileBinding::new(&file.sha256, &file.remote_id, file.lossy),
        );
    }
}

/// Put imported sections into a project's sections. Values already in the project win: import only fills in what is missing.
/// Returns the dotted paths it added, e.g. "passes.vip.price".
///
/// This knows no definitions, so it treats every map as a map of properties. Use
/// [`merge_into_sections_for`] when a property may hold a whole map.
pub fn merge_into_sections(
    sections: &mut Map<String, Value>,
    imported: &Map<String, Value>,
) -> Vec<String> {
    merge_into_sections_for(&[], sections, imported)
}

/// As [`merge_into_sections`], knowing the definitions: a property of type `json` is one value,
/// even when it is a map. A project that already sets it keeps its own value whole, and import
/// never adds keys inside it; one it does not set is added whole, and counted as one path.
pub fn merge_into_sections_for(
    definitions: &[Definition],
    sections: &mut Map<String, Value>,
    imported: &Map<String, Value>,
) -> Vec<String> {
    let whole = |path: &str| is_whole_value(definitions, path);
    let mut added = Vec::new();
    merge_map(sections, imported, "", &whole, &mut added);
    added
}

/// Whether a dotted path from the project's root, such as `thumbnails.hero.filters`, names a
/// property of type `json`.
fn is_whole_value(definitions: &[Definition], path: &str) -> bool {
    definitions.iter().any(|definition| {
        let key = if definition.singleton {
            definition.kind.as_str()
        } else {
            definition.section.as_deref().unwrap_or(&definition.kind)
        };
        let Some(rest) = path
            .strip_prefix(key)
            .and_then(|rest| rest.strip_prefix('.'))
        else {
            return false;
        };
        let property = if definition.singleton {
            rest
        } else {
            match rest.split_once('.') {
                Some((_, property)) => property,
                None => return false,
            }
        };
        definition
            .property(property)
            .is_some_and(|p| matches!(p.kind, PropertyKind::Json))
    })
}

/// The dotted paths of the leaves of a value that was added whole. A `json` property and an
/// empty map are one leaf each.
fn added_paths(value: &Value, path: &str, whole: &dyn Fn(&str) -> bool, out: &mut Vec<String>) {
    match value {
        Value::Object(map) if !map.is_empty() && !whole(path) => {
            for (key, child) in map {
                added_paths(child, &format!("{path}.{key}"), whole, out);
            }
        }
        _ => out.push(path.to_owned()),
    }
}

fn merge_map(
    target: &mut Map<String, Value>,
    imported: &Map<String, Value>,
    prefix: &str,
    whole: &dyn Fn(&str) -> bool,
    added: &mut Vec<String>,
) {
    for (key, value) in imported {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        match target.get_mut(key) {
            None => {
                target.insert(key.clone(), value.clone());
                added_paths(value, &path, whole, added);
            }
            Some(Value::Object(existing)) => {
                if let Value::Object(more) = value
                    && !whole(&path)
                {
                    merge_map(existing, more, &path, whole, added);
                }
            }
            Some(_) => {}
        }
    }
}

#[cfg(test)]
mod tests;
