//! Builds the description of an existing experience: the sections for `rollout.yml`, the IDs
//! its labels are bound to, and the files it downloaded.
//!
//! Import only reads from Roblox. It writes downloaded files under the project directory (or, for
//! [`import_staged`], into a staging folder the caller moves them out of, see [`crate::staging`])
//! and nothing else; it does not write `rollout.yml` or state, it returns what to write.
//! See `docs/05-resources.md`.

use std::collections::BTreeSet;
use std::path::Path;

use rbx_web::client::{AuthOverride, CallBody, CallOptions, Client, ClientError};
use rbx_web::http::{Clock, Transport};
use rbx_web::lenient::{Reader, Warning, Warnings};
use rollout_resources::{
    Definition, Difference, ImportSource, Observed, ParamContext, PropertyDef, PropertyKind,
    Sources, check_desired, compare, context_sources, importing_uses_context,
    labelling_uses_context, listing_uses_context, normalize_desired, observe, observe_property,
    observe_scheduled, reading_uses_context, resolve_params, resolve_pointer, resolve_pointer_for,
    scope_values, sources_needed, suggest_label, value_eq,
};
use rollout_state::{FileBinding, State};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::apply::show_value;
use crate::observed::{observe_kind, observed_values};
use crate::plan::identifying_source;
use crate::project::{
    Environment, INCLUDE_KEY, JSON_KEY, Origins, Project, get_path, groups_of, leaves_for, merge,
    remove_path, set_path,
};
use crate::reader::{
    ContextRead, EngineError, LiveItem, ReadContext, list_read, read_context_full, read_sources,
    read_sources_status, unread_reason,
};
use crate::staging::Staging;

/// Why import finds nothing of a kind that has no `list`.
const CANNOT_LIST_REASON: &str = "Roblox cannot list these; rollout knows only the ones in its state. Adopt one with rollout state bind.";

/// Why import finds nothing of a kind whose list is made for each value the project names (`list.scope`,
/// "A list made for each value" in `docs/13`) when the project names none: Roblox offers no list of the
/// values to discover. `property` is the property whose values the list is made for. The report of
/// `rollout import` says this as a line of its own, not among the skips.
pub fn unnamed_scope_reason(section: &str, property: &str) -> String {
    format!(
        "Roblox lists these a {property} at a time and offers no list of them: name a {property} in rollout.yml (an item of `{section}` that sets `{property}`), and rollout import reads its items"
    )
}

/// The same, for a kind whose items the project names: naming one is enough.
const CANNOT_LIST_NAMED_REASON: &str =
    "Roblox cannot list these. Name one in rollout.yml, and rollout import reads it.";

/// What import says of a kind whose values Roblox never returns.
const SEALED_NOTE: &str =
    "values cannot be read; add value: { env: NAME } to create or rewrite one";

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
    /// The tables other environments of the project name, each with the environment: import binds no
    /// entry of such a table ("One environment never changes another's table" in `docs/13`).
    pub other_tables: &'a [(String, String)],
    /// The addresses of the entries whose table in another environment cannot be told ([`crate::OtherTables::unknown`]): while there are any, a removal and a replacement's deletion in a table another environment might name are held.
    pub unknown_tables: &'a [String],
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
    /// What import did that is worth saying and is not a skip: the value it wrote is not the one
    /// Roblox reports now. See [`ImportNote`].
    pub notes: Vec<ImportNote>,
    /// What was found of each kind that is only observed: the items shown are bound (in `bindings`) and none
    /// is in `sections`. See [`crate::observed`].
    pub observed: Vec<crate::observed::Observation>,
    /// The addresses of a kind that is only observed that state binds and import found no longer shown, or no longer
    /// listed: [`apply_to_state`] unbinds each, so that state holds what the plan shows and no more.
    pub unbound: Vec<String>,
    pub warnings: Warnings,
}

/// A value import wrote that is not the one Roblox reports now: Roblox has another value queued
/// for the property, and the project gets that one ("A change Roblox applies later" in
/// `docs/13`). Unlike a [`SkippedImport`], the property is brought in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportNote {
    /// `adCampaigns.summerSale`
    pub address: String,
    /// `budget.amountMicros`
    pub property: String,
    /// What to tell the person, without the address and the property: they come before it.
    pub text: String,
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
    /// The bytes are in the import's staging folder ([`Staging`]), at `path` in the layout of the
    /// project, and [`Staging::place`] moves them to the project. False for a file written in
    /// place (what `import` does), and for one the project already has under another name, which
    /// is not written at all.
    pub staged: bool,
}

/// What an additional import knows about the project: which environment it is for, and what the
/// project already says for that environment (the shared sections with its overrides applied).
/// See [`is_additional_import`].
#[derive(Debug, Clone, Copy)]
pub struct AdditionalImport<'a> {
    pub environment: &'a str,
    pub sections: &'a Map<String, Value>,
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
    /// Set for an additional import: files go under the environment's own folder.
    additional: Option<&'a AdditionalImport<'a>>,
    /// Where a downloaded file is put until the import is sure it will write; `None` writes it in
    /// the project at once.
    staging: Option<&'a Staging>,
    /// What the project already says: a file the project names for the same label and holds the same
    /// bytes is the file import records, and no second copy is written.
    project: Option<&'a Map<String, Value>>,
    /// The files of the item that were downloaded already, while import chose its label: they are not
    /// downloaded again.
    served: &'a [Served],
}

/// A file of an item as Roblox serves it, downloaded once while import chose the item's label.
struct Served {
    property: String,
    bytes: Vec<u8>,
    lossy: bool,
}

/// A label of the project that state does not bind, with the bytes of the files it names: an item whose
/// file Roblox serves with the same bytes is the item that label stands for ("Import names a thumbnail by
/// its image" in `docs/13`).
struct FileLabel {
    label: String,
    files: Vec<(String, Vec<u8>)>,
}

/// The labels of the project in `section` that state does not bind and that name a file the project
/// has, for a kind whose identity is a file (`create.identity`), in the project's order. A file that is
/// not there, or is not a path, is no evidence.
fn project_file_labels(
    definition: &Definition,
    section: &str,
    project: Option<&Map<String, Value>>,
    project_dir: &Path,
    taken: &BTreeSet<String>,
) -> Vec<FileLabel> {
    if definition
        .create
        .as_ref()
        .is_none_or(|create| create.identity.is_none())
    {
        return Vec::new();
    }
    let names: Vec<&str> = definition
        .properties
        .iter()
        .filter(|(_, property)| matches!(property.kind, PropertyKind::File { .. }))
        .map(|(name, _)| name.as_str())
        .collect();
    let Some(Value::Object(items)) = project.and_then(|sections| sections.get(section)) else {
        return Vec::new();
    };
    items
        .iter()
        .filter(|(label, _)| !taken.contains(*label))
        .filter_map(|(label, item)| {
            let files: Vec<(String, Vec<u8>)> = names
                .iter()
                .filter_map(|name| {
                    let path = get_path(item, name)?.as_str()?;
                    let bytes = std::fs::read(project_dir.join(path)).ok()?;
                    (!bytes.is_empty()).then(|| ((*name).to_owned(), bytes))
                })
                .collect();
            (!files.is_empty()).then(|| FileLabel {
                label: label.clone(),
                files,
            })
        })
        .collect()
}

/// Download each file property of the item `resource` is, once, so that its label can be chosen by what
/// it holds. A file that cannot be downloaded is left out: import says why when it comes to it.
async fn served_files<T: Transport, C: Clock>(
    client: &Client<T, C>,
    resource: &Resource<'_>,
    sources: &Sources,
) -> Vec<Served> {
    let mut out = Vec::new();
    for (name, property) in &resource.definition.properties {
        let PropertyKind::File { import, .. } = &property.kind else {
            continue;
        };
        let mut scratch = Warnings::new();
        let Observed::Known(identity) =
            observe_property(name, property, sources, resource.address, &mut scratch)
        else {
            continue;
        };
        for source in import {
            if let Ok(bytes) = fetch_source(client, resource, source, &identity, sources).await {
                out.push(Served {
                    property: name.clone(),
                    bytes,
                    lossy: source.lossy,
                });
                break;
            }
        }
    }
    out
}

/// Import reads the list, every property, the label rules and every file download, so the
/// context is read only when one of them uses it.
fn needs_context(definition: &Definition) -> bool {
    listing_uses_context(definition)
        || labelling_uses_context(definition)
        || reading_uses_context(definition, None)
        || importing_uses_context(definition, None)
}

/// Read an existing experience. Reads only, apart from the files it downloads, which it writes in
/// the project at once; see the module documentation, and [`import_staged`] for an import that puts
/// nothing in the project until the caller says so.
pub async fn import<T: Transport, C: Clock>(
    client: &Client<T, C>,
    input: &ImportInput<'_>,
) -> Result<ImportResult, EngineError> {
    import_with(client, input, None, None, None).await
}

/// As [`import`], into a project that already exists. `sections` are the project's sections: for a
/// kind that is named by the project and cannot be listed, each item named there is read, as well
/// as each one state binds.
pub async fn import_in_project<T: Transport, C: Clock>(
    client: &Client<T, C>,
    input: &ImportInput<'_>,
    sections: &Map<String, Value>,
) -> Result<ImportResult, EngineError> {
    import_with(client, input, None, Some(sections), None).await
}

/// As [`import`], for an additional import (see [`is_additional_import`]): a downloaded file goes
/// to `assets/<environment>/<section>/<label>/<property>.<ext>`, and one whose bytes equal the
/// file the project already names for that property is not kept twice: the value read is that
/// existing path.
pub async fn import_additional<T: Transport, C: Clock>(
    client: &Client<T, C>,
    input: &ImportInput<'_>,
    additional: &AdditionalImport<'_>,
) -> Result<ImportResult, EngineError> {
    import_with(
        client,
        input,
        Some(additional),
        Some(additional.sections),
        None,
    )
    .await
}

/// As [`import`], [`import_in_project`] and [`import_additional`] in one, with every download put
/// in `staging` instead of the project: the project is not written at all. Each file the result
/// lists as `staged` goes to its place with [`Staging::place`], once the caller has checked that it
/// is still right to write, and nothing of the import is left on disk when the [`Staging`] is
/// dropped without that. `project_sections` are the project's sections, when it has any (see
/// [`import_in_project`]); `additional` makes it an additional import, whose `sections` are the
/// ones to pass here too.
pub async fn import_staged<T: Transport, C: Clock>(
    client: &Client<T, C>,
    input: &ImportInput<'_>,
    project_sections: Option<&Map<String, Value>>,
    additional: Option<&AdditionalImport<'_>>,
    staging: &Staging,
) -> Result<ImportResult, EngineError> {
    import_with(client, input, additional, project_sections, Some(staging)).await
}

async fn import_with<T: Transport, C: Clock>(
    client: &Client<T, C>,
    input: &ImportInput<'_>,
    additional: Option<&AdditionalImport<'_>>,
    project_sections: Option<&Map<String, Value>>,
    staging: Option<&Staging>,
) -> Result<ImportResult, EngineError> {
    // An ID that state holds with its table in capitals is the one with the table in small letters: the
    // tables are listed once and an entry is found under one ID ("A table written two ways is one table").
    if let Some(state) = crate::plan::canonical_state(input.definitions, input.state) {
        let canonical = ImportInput {
            definitions: input.definitions,
            universe: input.universe,
            project_dir: input.project_dir,
            other_tables: input.other_tables,
            unknown_tables: input.unknown_tables,
            state: &state,
            options: input.options,
        };
        return import_checked(client, &canonical, additional, project_sections, staging).await;
    }
    import_checked(client, input, additional, project_sections, staging).await
}

async fn import_checked<T: Transport, C: Clock>(
    client: &Client<T, C>,
    input: &ImportInput<'_>,
    additional: Option<&AdditionalImport<'_>>,
    project_sections: Option<&Map<String, Value>>,
    staging: Option<&Staging>,
) -> Result<ImportResult, EngineError> {
    let mut result = ImportResult {
        sections: Map::new(),
        bindings: Vec::new(),
        files: Vec::new(),
        skipped: Vec::new(),
        notes: Vec::new(),
        observed: Vec::new(),
        unbound: Vec::new(),
        warnings: Warnings::new(),
    };
    // The kinds the project asks to have read are refused here when they are not kinds that are only observed.
    let asked = crate::observed::observe_requests(input.definitions, project_sections)?;
    for definition in input.definitions {
        // A source that only a context value comes from, and that import has no use for, is not
        // called for the items (the key a secret is sealed to).
        let read_by_properties = sources_needed(definition, None);
        let for_context = context_sources(definition);
        let uses_context = needs_context(definition);
        let names: Vec<String> = definition
            .read
            .iter()
            .map(|(n, _)| n.clone())
            .filter(|n| uses_context || read_by_properties.contains(n) || !for_context.contains(n))
            .collect();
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
                additional,
                staging,
                project: project_sections,
                served: &[],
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
        // A kind that is only observed is bound and reported, and never written to the project.
        if definition.observed.is_some() {
            if crate::observed::is_observed_now(definition, &asked) {
                import_observed(client, input, definition, section, &mut result).await;
            } else {
                // A kind read on request that the project does not ask for (any more) is not read, and what an
                // earlier import bound for it is let go: `rollout outputs` must not list it as if it were current.
                let prefix = format!("{section}.");
                result.unbound.extend(
                    input
                        .state
                        .resources
                        .keys()
                        .filter(|address| {
                            address.starts_with(&prefix) && !crate::leftover::is_record(address)
                        })
                        .cloned(),
                );
            }
            continue;
        }
        let context = ReadContext {
            experience_id: input.universe,
            parent_id: match definition.parent.as_deref() {
                Some("experience") => Some(input.universe),
                _ => None,
            },
        };
        // A kind that cannot be listed is left out, with the reason: a key without that scope
        // should not stop everything else from being imported.
        let mut ctx = if needs_context(definition) {
            read_context_full(client, definition, None, &context, &mut result.warnings).await
        } else {
            ContextRead::default()
        };
        // A list made for each value is made for the values the project names and the ones state's
        // items carry: Roblox offers no list of them to discover ("A list made for each value" in
        // `docs/13`).
        if let Some(list) = &definition.list
            && let Some(scope) = &list.scope
        {
            // While another environment's tables cannot be told, any table may be one it names: nothing is bound.
            if crate::other_tables::is_tabled(definition)
                && crate::other_tables::unknown_in(section, input.unknown_tables)
            {
                result.skipped.push(SkippedImport {
                    address: section.to_owned(),
                    property: None,
                    reason: format!(
                        "Import does not list the tables of {section} or bind any of their entries: {}",
                        crate::other_tables::unknown_reason(input.unknown_tables)
                    ),
                });
                continue;
            }
            let prefix = format!("{section}.");
            let named = match project_sections.and_then(|sections| sections.get(section)) {
                Some(Value::Object(items)) => items
                    .values()
                    .filter_map(|item| item.get(&scope.property))
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            };
            let ids = input
                .state
                .resources
                .iter()
                .filter(|(address, _)| address.starts_with(&prefix))
                .map(|(_, bound)| bound.id.as_str());
            let mut values = scope_values(list, named, ids);
            // A table another environment names is not listed here, and none of its entries is bound: an
            // environment never changes another's table ("One environment never changes another's table"
            // in `docs/13`).
            let mut held_any = false;
            if crate::other_tables::is_tabled(definition) {
                values.retain(|table| {
                    let Some(owner) = crate::other_tables::owner_of(input.other_tables, table)
                    else {
                        return true;
                    };
                    held_any = true;
                    result.skipped.push(SkippedImport {
                        address: section.to_owned(),
                        property: None,
                        reason: crate::other_tables::held_reason(
                            section,
                            &scope.property,
                            &format!(
                                "Import does not list the table {table} or bind any of its entries"
                            ),
                            owner,
                        ),
                    });
                    false
                });
            }
            if values.is_empty() && held_any {
                continue;
            }
            if values.is_empty() {
                result.skipped.push(SkippedImport {
                    address: section.to_owned(),
                    property: None,
                    reason: unnamed_scope_reason(section, &scope.property),
                });
                continue;
            }
            ctx.scope = Some(values);
        }
        // Each item with the label it must keep, when state already gives it one.
        let mut found: Vec<(Option<String>, LiveItem)> = Vec::new();
        // What each group Roblox listed keeps of itself (the scoring configurations of a list in groups): the
        // places this environment has, whether or not anything is in them.
        let mut listed_groups: Vec<Vec<(String, Value)>> = Vec::new();
        if definition.list.is_none() {
            // Roblox cannot list these, so nothing is discovered: only the items already bound
            // in state are read, each by its ID. An item named by the project has its label for
            // an ID, and the project's own items are read too.
            let named = definition.id_is_label();
            let mut labels: BTreeSet<String> = BTreeSet::new();
            for (address, bound) in &input.state.resources {
                if let Some(label) = address.strip_prefix(&format!("{section}.")) {
                    if named {
                        labels.insert(label.to_owned());
                    } else {
                        found.push((
                            Some(label.to_owned()),
                            LiveItem {
                                id: bound.id.clone(),
                                item: Value::Null,
                            },
                        ));
                    }
                }
            }
            if named
                && let Some(Value::Object(items)) = project_sections.and_then(|s| s.get(section))
            {
                labels.extend(items.keys().cloned());
            }
            found.extend(labels.into_iter().map(|label| {
                (
                    Some(label.clone()),
                    LiveItem {
                        id: label,
                        item: Value::Null,
                    },
                )
            }));
            result.skipped.push(SkippedImport {
                address: section.to_owned(),
                property: None,
                reason: if named {
                    CANNOT_LIST_NAMED_REASON
                } else {
                    CANNOT_LIST_REASON
                }
                .to_owned(),
            });
        } else {
            // A kind that cannot be listed is left out, with the reason: a key without that scope
            // should not stop everything else from being imported.
            match list_read(client, definition, &context, &ctx, &mut result.warnings).await {
                Ok(read) => {
                    listed_groups = read.groups;
                    found.extend(read.items.into_iter().map(|item| (None, item)));
                }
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
        // A sealed value is never returned, so the project gets none: say so once for the kind.
        if definition
            .properties
            .iter()
            .any(|(_, p)| matches!(p.kind, PropertyKind::Sealed { .. }))
        {
            result.skipped.push(SkippedImport {
                address: section.to_owned(),
                property: None,
                reason: SEALED_NOTE.to_owned(),
            });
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
        // The labels the project has in this section that state does not bind, each with the ID its values
        // make, for a kind whose create makes its ID from the project's values: a found item may take such a
        // label only when it is that item, and must not be given one that names another ("A label import
        // never takes for another item" in `docs/13`).
        let unbound =
            project_labels_unbound(definition, section, &prefix, project_sections, &taken);
        // A create of this section that an earlier run started and nobody has settled, whose address
        // is bound to nothing, may have made any item here that state gives no label: while one
        // is there, import binds no new item in the section, whatever label it would get
        // (`pendingCreates` in `docs/06`), and so is a started replacement, and a started create of a kind
        // whose items have no ID made from the project ([`unsettled_creates`]). An item named by the
        // project (`id_is_label`) has no entry to be mistaken for, and no label to choose.
        let unsettled = unsettled_creates(definition, input.state, &prefix);
        // For a kind whose identity is a file: the labels of the project whose files a found item may hold.
        let file_labels = project_file_labels(
            definition,
            section,
            project_sections,
            input.project_dir,
            &taken,
        );
        let mut left_out: Vec<(String, Option<String>)> = Vec::new();
        // The places this environment lists: a label whose own place is one of them is never taken for an item
        // of another place. The tables a list made for each value was made for, and each group of a list in
        // groups, whether or not an item is in it.
        let mut listed_places: Vec<(String, String)> = Vec::new();
        if let (Some(scope), Some(values)) = (
            definition
                .list
                .as_ref()
                .and_then(|list| list.scope.as_ref()),
            &ctx.scope,
        ) {
            listed_places.extend(
                values
                    .iter()
                    .map(|value| (scope.property.clone(), value.to_lowercase())),
            );
        }
        for group in &listed_groups {
            for (name, value) in group {
                if let Some(text) = value.as_str() {
                    listed_places.push((name.clone(), text.to_lowercase()));
                }
            }
        }
        // In an additional import a found item may take a label of the project by substitution, only when it is
        // certain which.
        let substitution = if additional.is_some() {
            Substitution::of(definition, &unbound, &found, &listed_places)
        } else {
            Substitution::none(found.len())
        };
        for (position, (kept, LiveItem { id, item })) in found.into_iter().enumerate() {
            // An item named by the project, read by its label, may not exist yet: the first
            // source that is not optional says so with a 404, and then nothing is imported.
            let identify = (definition.list.is_none() && definition.id_is_label())
                .then(|| identifying_source(definition))
                .flatten();
            let mut read_warnings = Warnings::new();
            let (sources, statuses) = read_sources_status(
                client,
                definition,
                &id,
                &context,
                &ctx,
                Some(&item),
                &names,
                &mut read_warnings,
            )
            .await;
            if identify.is_some_and(|source| {
                statuses
                    .iter()
                    .any(|(name, status)| name == source && *status == 404)
            }) {
                result.skipped.push(SkippedImport {
                    address: format!("{prefix}{id}"),
                    property: None,
                    reason: format!("{id} is not on Roblox yet; the project is left as it is"),
                });
                continue;
            }
            result.warnings.extend(read_warnings);
            // An item named by the project is known by its ID, as it is: no rule, no renaming and
            // no numbering.
            let mut ambiguity: Option<String> = None;
            let mut served: Vec<Served> = Vec::new();
            let label = if definition.id_is_label() {
                id.clone()
            } else {
                let known = kept.or_else(|| {
                    bound_label(input.state, &prefix, &id)
                        .filter(|label| !labelled.contains_key(label))
                });
                // A record state keeps for an item no label stands for (the old entry of a replacement left half
                // done, an item a label was bound back from, any kind of record) is not an item of the project: it
                // is left as it is and given no label there.
                if let Some(label) = &known
                    && crate::leftover::is_record(&format!("{prefix}{label}"))
                {
                    let address = format!("{prefix}{label}");
                    // What the record waits for is what the kind's replacement waits for.
                    let create = definition.create.as_ref();
                    let replace_after_listed = create.is_some_and(|c| c.replace_after_listed);
                    let approval = create.is_some_and(|c| c.approved_when.is_some());
                    let noun = if replace_after_listed {
                        "item"
                    } else {
                        "entry"
                    };
                    let reason = if crate::leftover::leftover_of(&address).is_some() {
                        format!(
                            "{id} is the old {noun} of a replacement that was left half done: it stays recorded as {address}, is not written to rollout.yml, and the next plan removes it {waits}",
                            waits = match (replace_after_listed, approval) {
                                (true, true) =>
                                    "once the list shows the item the label is bound to approved by Roblox's review",
                                (true, false) => "once the list shows the new item",
                                (false, _) => "once the table lists the new entry",
                            },
                        )
                    } else {
                        format!(
                            "{id} is recorded as {address}, a record of an {noun} that no label of the project stands for: it stays recorded, is not written to rollout.yml, and the next plan decides what becomes of it"
                        )
                    };
                    result.skipped.push(SkippedImport {
                        address,
                        property: None,
                        reason,
                    });
                    continue;
                }
                match known {
                    Some(label) => label,
                    // A new item, which state gives no label. Binding one ends the pending create of
                    // an address (the item found may be the very item the entry stands for, whatever
                    // label import would give it), so while the section waits it is left alone:
                    // nothing is bound for it, the project gets no label for it, and none of its
                    // files is downloaded. (An address that is already bound to the item found keeps
                    // its entry when it is bound again: see `note_pending_creates`.)
                    None if !unsettled.is_empty() => {
                        left_out.push((id, item_name(definition, &sources)));
                        continue;
                    }
                    // The label whose values make the item's ID as they are comes first; a label that does so
                    // once the item's place is put in only when it is the one label that could be the item.
                    None => match unbound
                        .iter()
                        .find(|candidate| {
                            !labelled.contains_key(&candidate.label)
                                && candidate.made.as_deref() == Some(id.as_str())
                        })
                        .or_else(|| {
                            substitution
                                .takes
                                .get(position)
                                .copied()
                                .flatten()
                                .and_then(|at| unbound.get(at))
                                .filter(|candidate| !labelled.contains_key(&candidate.label))
                        }) {
                        Some(candidate) => candidate.label.clone(),
                        None => {
                            // A label of the project whose file holds the bytes Roblox serves for the item
                            // is the item's label, whatever its place in the list: the list's order is
                            // Roblox's, and a label the project renamed is still the one. The files are
                            // downloaded once, and kept for the item's own import.
                            let by_file = if file_labels.iter().any(|c| {
                                !taken.contains(&c.label) && !labelled.contains_key(&c.label)
                            }) {
                                let fetching = Resource {
                                    definition,
                                    section,
                                    label: None,
                                    address: &prefix,
                                    id: &id,
                                    context,
                                    ctx: &ctx,
                                    additional,
                                    staging,
                                    project: project_sections,
                                    served: &[],
                                };
                                served = served_files(client, &fetching, &sources).await;
                                file_labels
                                    .iter()
                                    .filter(|c| {
                                        !taken.contains(&c.label)
                                            && !labelled.contains_key(&c.label)
                                    })
                                    .find(|c| {
                                        c.files.iter().any(|(property, bytes)| {
                                            served.iter().any(|s| {
                                                s.property == *property && s.bytes == *bytes
                                            })
                                        })
                                    })
                                    .map(|c| c.label.clone())
                            } else {
                                None
                            };
                            match by_file {
                                Some(label) => label,
                                None => {
                                    ambiguity = substitution.said.get(position).cloned().flatten();
                                    let mut avoid = taken.clone();
                                    avoid.extend(
                                        unbound.iter().map(|candidate| candidate.label.clone()),
                                    );
                                    suggest_label(definition, &sources, &avoid)
                                }
                            }
                        }
                    },
                }
            };
            taken.insert(label.clone());
            let address = format!("{prefix}{label}");
            if let Some(why) = ambiguity {
                // What the next plan does with the labels this item could have taken, which stay unbound here: a
                // kind whose calls name a group this environment may not have holds each create, and any other
                // kind creates each in the place the project names.
                let next = if rollout_resources::group_places(definition).is_empty() {
                    "Until then the next plan creates each label that stays unbound from the project's values, in the place the project names for it"
                } else {
                    "Until then the next plan holds the create of each label that stays unbound whose place the project names and this environment does not list (it would otherwise create it there, in another environment's place), and says to give the label its own place as an override"
                };
                result.notes.push(ImportNote {
                    address: address.clone(),
                    property: "(label)".to_owned(),
                    text: format!("{id} is given a label of its own: {why}. {next}. To make a label of the project stand for it, run rollout state bind <label> {id} and write the place it differs in as that label's override (environments.<environment>.overrides.{section}.<label>)"),
                });
            }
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
                additional,
                staging,
                project: project_sections,
                served: &served,
            };
            let value = import_resource(client, input, &resource, &sources, &mut result).await;
            labelled.insert(label, value);
        }
        // A label of the project that names a file and stays unbound: the next plan uploads the file. Import
        // does not match an item to it (Roblox re-encodes an image, so the bytes it serves are never the
        // file's), so it says how to adopt one without a second upload ("Adopting a thumbnail" in `docs/13`).
        let found_here: Vec<(String, String)> = result
            .bindings
            .iter()
            .filter(|binding| input.state.resource(&binding.address).is_none())
            .filter_map(|binding| {
                let label = binding.address.strip_prefix(&prefix)?;
                Some((label.to_owned(), binding.id.clone()))
            })
            .collect();
        for (label, properties) in unadopted_file_labels(
            definition,
            section,
            project_sections,
            input.state,
            &found_here,
        ) {
            result.notes.push(ImportNote {
                address: format!("{prefix}{label}"),
                property: properties.join(", "),
                text: unadopted_file_text(section, &label, &found_here),
            });
        }
        // Said once for the section, whatever number of items it left out.
        if !left_out.is_empty() {
            result.skipped.push(SkippedImport {
                address: section.to_owned(),
                property: None,
                reason: held_section_reason(&unsettled, &left_out),
            });
        }
        if !labelled.is_empty() {
            result
                .sections
                .insert(section.to_owned(), Value::Object(labelled));
        }
    }
    note_pending_creates(input.state, &mut result);
    Ok(result)
}

/// A label of the project that state does not bind, with the values the project sets for it and the ID those
/// make of the item (`new_item_id`), for a kind whose create says its ID so.
struct UnboundLabel {
    label: String,
    desired: Option<Vec<(String, Value)>>,
    made: Option<String>,
}

impl UnboundLabel {
    /// Whether the label's own place (the table or the configuration its values name) is one this environment
    /// lists: `listed` has each place it lists, as the name of the property and the value in lower case. A label
    /// whose place the environment has is the item there that its values make, or none: it never stands for an
    /// item of another place.
    fn place_is_listed(&self, places: &[String], listed: &[(String, String)]) -> bool {
        let Some(desired) = &self.desired else {
            return false;
        };
        places.iter().any(|place| {
            desired
                .iter()
                .find(|(name, _)| name == place)
                .and_then(|(_, value)| value.as_str())
                .is_some_and(|value| {
                    listed
                        .iter()
                        .any(|(name, held)| name == place && *held == value.to_lowercase())
                })
        })
    }

    /// Whether the label's values make the item's ID once the item's own place is put in for the pieces that
    /// say where the item is, which the import writes into the environment's overrides (a second environment's
    /// own table or scoring configuration): the shared label then stands for each environment's item, and no
    /// other piece may differ ("A label import never takes for another item" in `docs/13`).
    fn makes_id_in_place(
        &self,
        definition: &Definition,
        id: &str,
        found: &[(String, Value)],
    ) -> bool {
        let Some(desired) = &self.desired else {
            return false;
        };
        let mut desired = desired.clone();
        for (place, value) in found {
            match desired.iter_mut().find(|(name, _)| name == place) {
                Some((_, held)) => *held = value.clone(),
                None => desired.push((place.clone(), value.clone())),
            }
        }
        rollout_resources::new_item_id(definition, &desired)
            .and_then(Result::ok)
            .as_deref()
            == Some(id)
    }
}

/// The labels of the project in `section` that state binds to nothing and this import gave no item (`found`
/// has each item it bound to a label of its own, with its ID), that name a file, for a kind whose identity is a
/// file: the next plan uploads each of them. Each comes with the names of its file properties. Empty when the
/// import found no item to adopt for them: there is nothing to say.
fn unadopted_file_labels(
    definition: &Definition,
    section: &str,
    project: Option<&Map<String, Value>>,
    state: &State,
    found: &[(String, String)],
) -> Vec<(String, Vec<String>)> {
    if found.is_empty()
        || definition
            .create
            .as_ref()
            .is_none_or(|create| create.identity.is_none())
    {
        return Vec::new();
    }
    let names: Vec<&str> = definition
        .properties
        .iter()
        .filter(|(_, property)| matches!(property.kind, PropertyKind::File { .. }))
        .map(|(name, _)| name.as_str())
        .collect();
    let Some(Value::Object(items)) = project.and_then(|sections| sections.get(section)) else {
        return Vec::new();
    };
    items
        .iter()
        .filter(|(label, _)| {
            state.resource(&format!("{section}.{label}")).is_none()
                && !found.iter().any(|(bound, _)| bound == *label)
        })
        .filter_map(|(label, item)| {
            let properties: Vec<String> = names
                .iter()
                .filter(|name| get_path(item, name).is_some_and(Value::is_string))
                .map(|name| (*name).to_owned())
                .collect();
            (!properties.is_empty()).then(|| (label.clone(), properties))
        })
        .collect()
}

/// What import says of a label that names a file and stays unbound: what the next plan does, why import did not
/// choose an item, and the commands that adopt one without uploading.
fn unadopted_file_text(section: &str, label: &str, found: &[(String, String)]) -> String {
    let address = format!("{section}.{label}");
    let how = match found {
        [(made, id)] => format!(
            "If the experience's item {id} is the one this label is for, adopt it: rollout state mv {section}.{made} {address}, then rollout state bind {address} {id} --file-is-current, and take {made} out of rollout.yml. Nothing is uploaded, and the next plan has no change for it"
        ),
        several => {
            let items = several
                .iter()
                .map(|(made, id)| format!("{section}.{made} is {id}"))
                .collect::<Vec<_>>()
                .join("; ");
            format!(
                "If one of the items import found is the one this label is for ({items}), adopt it: rollout state mv {section}.<its label> {address}, then rollout state bind {address} <its ID> --file-is-current, and take its label out of rollout.yml. Nothing is uploaded, and the next plan has no change for it"
            )
        }
    };
    format!(
        "no item is bound to this label, so the next plan uploads its file as a new item. Import does not choose an item for it: Roblox re-encodes an image it is given, so the image it serves is never the bytes of the file the project holds, and rollout cannot tell which item holds which file. {how}",
    )
}

/// The values of the pieces that say where an item is (`places`, see [`place_pieces`]) that the item found has.
fn found_places(
    definition: &Definition,
    places: &[String],
    live: &LiveItem,
) -> Vec<(String, Value)> {
    let mut sources = Sources::new();
    sources.insert("item", live.item.clone());
    sources.set_item_id(&live.id);
    places
        .iter()
        .filter_map(|name| {
            let property = definition.property(name)?;
            match observe_property(name, property, &sources, "", &mut Warnings::new()) {
                Observed::Known(value) => Some((name.clone(), value)),
                _ => None,
            }
        })
        .collect()
}

/// Which label of the project, if any, may stand for each item an additional import found, when no label makes
/// the item's ID as it is ("A label import never takes for another item" in `docs/13`). An item found takes a
/// label by substitution only when it is certain: the label's own place is not one this environment lists, its
/// values make the item's ID once the item's place is put in, and no other label could be that item, and no
/// other item that label. Where more than one could, none is taken: the item is given a label of its own, and
/// the import says which labels it could have been.
struct Substitution {
    /// For each item found, in order, the position among the unbound labels of the label that takes it.
    takes: Vec<Option<usize>>,
    /// For each item found, why it takes none when more than one label could be it, or its one label could be
    /// more than one item.
    said: Vec<Option<String>>,
}

impl Substitution {
    fn none(items: usize) -> Self {
        Self {
            takes: vec![None; items],
            said: vec![None; items],
        }
    }

    fn of(
        definition: &Definition,
        unbound: &[UnboundLabel],
        found: &[(Option<String>, LiveItem)],
        listed: &[(String, String)],
    ) -> Self {
        let mut out = Self::none(found.len());
        let places = place_pieces(definition);
        if places.is_empty() || unbound.is_empty() {
            return out;
        }
        // For each item, the labels that could be it. An item state labels, or that a label makes exactly, is
        // not a candidate, and neither is a label whose place the environment lists.
        let could: Vec<Vec<usize>> = found
            .iter()
            .map(|(kept, live)| {
                if kept.is_some() || unbound.iter().any(|l| l.made.as_deref() == Some(&live.id)) {
                    return Vec::new();
                }
                let here = found_places(definition, &places, live);
                unbound
                    .iter()
                    .enumerate()
                    .filter(|(_, label)| {
                        !label.place_is_listed(&places, listed)
                            && label.makes_id_in_place(definition, &live.id, &here)
                    })
                    .map(|(at, _)| at)
                    .collect()
            })
            .collect();
        for (item, labels) in could.iter().enumerate() {
            let [only] = labels.as_slice() else {
                if labels.len() > 1 {
                    let names: Vec<String> =
                        labels.iter().map(|at| unbound[*at].label.clone()).collect();
                    out.said[item] = Some(format!(
                        "more than one label could take it: {}. Import takes none of them, so that no label is bound to an entry it may not be",
                        join_with_and(&names)
                    ));
                }
                continue;
            };
            let items: Vec<usize> = could
                .iter()
                .enumerate()
                .filter(|(_, labels)| labels.contains(only))
                .map(|(at, _)| at)
                .collect();
            if items.len() == 1 {
                out.takes[item] = Some(*only);
            } else {
                out.said[item] = Some(format!(
                    "the label {} could take it, and could as well take {} other {} found here. Import takes it for none of them, so that no label is bound to an entry it may not be",
                    unbound[*only].label,
                    items.len() - 1,
                    if items.len() == 2 { "entry" } else { "entries" }
                ));
            }
        }
        out
    }
}

/// The properties that make a piece of a create's ID and say where the item is, as opposed to which item it
/// is: the property a list made for each value is made for (a table), and a value the list keeps from the
/// group the item sits in (a scoring configuration). These differ between environments that each have their
/// own; the others (a key, a name) are the item's own.
fn place_pieces(definition: &Definition) -> Vec<String> {
    let (Some(list), Some(create)) = (&definition.list, &definition.create) else {
        return Vec::new();
    };
    let place = |pointer: &str| {
        let name = pointer.trim_start_matches('/');
        list.scope
            .as_ref()
            .is_some_and(|scope| scope.property == name)
            || list.keep.iter().any(|(kept, _)| kept == name)
    };
    list.id
        .parts()
        .iter()
        .zip(&create.id_from)
        .filter_map(|(part, property)| match part {
            rollout_resources::IdPart::Pointer(pointer) if place(pointer) => Some(property.clone()),
            _ => None,
        })
        .collect()
}

/// The labels of the project in one section that state does not bind, each with the ID the project's values
/// make of the item (`new_item_id`), for a kind whose create says its ID so. Nothing for any other kind: a
/// found item is labelled as it always was.
fn project_labels_unbound(
    definition: &Definition,
    section: &str,
    prefix: &str,
    project_sections: Option<&Map<String, Value>>,
    bound: &BTreeSet<String>,
) -> Vec<UnboundLabel> {
    if definition
        .create
        .as_ref()
        .is_none_or(|create| create.id_from.is_empty())
    {
        return Vec::new();
    }
    let Some(Value::Object(items)) = project_sections.and_then(|sections| sections.get(section))
    else {
        return Vec::new();
    };
    items
        .iter()
        .filter(|(label, _)| !bound.contains(*label))
        .map(|(label, value)| {
            let desired =
                crate::plan::parse_desired(definition, &format!("{prefix}{label}"), value).ok();
            let made = desired
                .as_ref()
                .and_then(|desired| rollout_resources::new_item_id(definition, desired))
                .and_then(Result::ok);
            UnboundLabel {
                label: label.clone(),
                desired,
                made,
            }
        })
        .collect()
}

/// The addresses of one section (`prefix` is `<section>.`) that have a create an earlier run started
/// and never recorded, and whose new item import could not tell from any other item of the section.
/// That is a create that state binds to nothing (what it made may be any item Roblox has that state
/// gives no label), a replacement (the entry has `replaces`: the old item is known, and the new one is
/// not), and any create of a kind whose items have no ID made from the project (no `id: label`, no ID
/// the create makes from the project's values, see [`rollout_resources::new_item_id`]), whether or not
/// the address is bound. Only a kind that names its items by the project (`id: label`) has none to hold.
pub(crate) fn unsettled_creates(
    definition: &Definition,
    state: &State,
    prefix: &str,
) -> Vec<String> {
    if definition.id_is_label() {
        return Vec::new();
    }
    let ids_from_project = definition
        .create
        .as_ref()
        .is_some_and(|create| !create.id_from.is_empty());
    state
        .pending
        .iter()
        .filter(|(address, entry)| {
            address.starts_with(prefix)
                && (state.resource(address).is_none()
                    || entry.replaces.is_some()
                    || !ids_from_project)
        })
        .map(|(address, _)| address.clone())
        .collect()
}

/// What import says of a section whose new items it did not bind because a create there is
/// unsettled: which entries hold it, and the items it left out, so that a person can look for the
/// one the create made. `unsettled` is not empty.
fn held_section_reason(unsettled: &[String], left_out: &[(String, Option<String>)]) -> String {
    // The words that follow the number of entries.
    let (entries, a_create, are, made, settle) = match unsettled {
        [only] => (
            only.clone(),
            "a create",
            "is",
            "the item it made",
            "Settle it",
        ),
        several => (
            join_with_and(several),
            "creates",
            "are",
            "the items they made",
            "Settle them",
        ),
    };
    format!(
        "no new item imported while {entries}, {a_create} an earlier run started, {are} unsettled: {made} may be among the items left out: {}. {settle} as rollout plan says, then import again.",
        items_left_out(left_out)
    )
}

/// The items import left out, as `id ("name")`, the first five and then how many more.
fn items_left_out(items: &[(String, Option<String>)]) -> String {
    const SHOWN: usize = 5;
    let shown: Vec<String> = items
        .iter()
        .take(SHOWN)
        .map(|(id, name)| match name {
            Some(name) => format!("{id} (\"{name}\")"),
            None => id.clone(),
        })
        .collect();
    match items.len().saturating_sub(SHOWN) {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

/// `a`, `a and b`, `a, b and c`.
fn join_with_and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// What a person knows the item by: the text the kind's label rule reads from it, when it reads
/// one and the item has it.
/// Why import finds nothing of a kind that is only observed when state binds none of its parent's items: its
/// list is made for each of them (`list.scope.of-parent`).
pub fn no_parent_bound_reason(section: &str, parent: &str) -> String {
    format!(
        "no {parent} is bound in state, so there is nothing to list {section} for: adopt one with rollout state bind (or create one with rollout apply), then import again"
    )
}

/// Import of a kind that is only observed ("A kind that is only observed" in `docs/13`): the items the plan would
/// show are bound under their labels, so that `rollout outputs` lists them, and none is written to the project.
/// State keeps only what is shown: whenever the read of a place (an asset's history) was complete, the items
/// of the kind bound for that place and no longer shown are unbound. A read that was not complete (a place that
/// could not be listed, a row with no ID, the pages the kind may read used up) changes nothing for its place,
/// unless the kind lists the newest first (`observed.newest-first`) and the only shortfall is a full page or the
/// page bound: the items shown are then the newest there are, and are kept like those of a whole read.
async fn import_observed<T: Transport, C: Clock>(
    client: &Client<T, C>,
    input: &ImportInput<'_>,
    definition: &Definition,
    section: &str,
    result: &mut ImportResult,
) {
    let parent = definition.parent.as_deref().unwrap_or("item");
    let prefix = format!("{section}.");
    // What state binds of the kind now, a record of a half-done replacement apart (a kind of this sort has none).
    let bound: Vec<(&String, &str)> = input
        .state
        .resources
        .iter()
        .filter(|(address, _)| address.starts_with(&prefix) && !crate::leftover::is_record(address))
        .map(|(address, resource)| (address, resource.id.as_str()))
        .collect();
    if observed_values(input.definitions, definition, input.state).is_some_and(|v| v.is_empty()) {
        result.skipped.push(SkippedImport {
            address: section.to_owned(),
            property: None,
            reason: no_parent_bound_reason(section, parent),
        });
        // Nothing is bound for it any more, so nothing of the kind is kept.
        result
            .unbound
            .extend(bound.iter().map(|(address, _)| (*address).clone()));
        return;
    }
    let observations = observe_kind(
        client,
        input.definitions,
        definition,
        input.state,
        input.universe,
        &mut result.warnings,
    )
    .await;
    let mut kept: BTreeSet<String> = BTreeSet::new();
    // The IDs the complete reads listed, shown or not: the items bound for a place that is known to be this one's.
    let mut listed: BTreeSet<&str> = BTreeSet::new();
    let mut every_place_complete = true;
    for observation in &observations {
        let place = observation
            .place
            .as_ref()
            .map_or_else(String::new, |(property, value)| {
                format!(" for {property} {value}")
            });
        if let Some(why) = &observation.failed {
            every_place_complete = false;
            result.skipped.push(SkippedImport {
                address: section.to_owned(),
                property: None,
                reason: format!("could not be listed{place}: {why}"),
            });
        } else if let Some(why) = &observation.incomplete
            && !observation.newest_known
        {
            every_place_complete = false;
            result.skipped.push(SkippedImport {
                address: section.to_owned(),
                property: None,
                reason: format!(
                    "the list{place} was not read in full ({why}), so what state binds for it is left as it is"
                ),
            });
        } else {
            // A read that stopped short of an end the kind's order puts at the old items (`newest_known`) binds the
            // items shown, as a whole read does: the count says "at least", and state keeps what plan shows.
            if let Some(why) = &observation.incomplete {
                result.skipped.push(SkippedImport {
                    address: section.to_owned(),
                    property: None,
                    reason: format!(
                        "the list{place} was not read in full ({why}); it lists the newest first, so the ones shown are the newest there are, and state keeps those and lets go of the rest"
                    ),
                });
            }
            for item in &observation.shown {
                kept.insert(format!("{prefix}{}", item.label));
                result.bindings.push(Binding {
                    address: format!("{prefix}{}", item.label),
                    id: item.id.clone(),
                });
            }
            listed.extend(observation.items.iter().map(|(_, id)| id.as_str()));
        }
    }
    // What is bound and no longer shown goes: everything of it when every place was read in full (an asset the
    // project dropped and a version Roblox stopped listing included), else only the items a complete read listed,
    // the only ones known to belong to a place that was read in full.
    result.unbound.extend(
        bound
            .iter()
            .filter(|(address, id)| {
                !kept.contains(address.as_str()) && (every_place_complete || listed.contains(id))
            })
            .map(|(address, _)| (*address).clone()),
    );
    result.observed.extend(observations);
}

fn item_name(definition: &Definition, sources: &Sources) -> Option<String> {
    let reference = definition.label.as_ref()?.from.as_ref()?;
    let json = sources.get(&reference.source)?;
    let pointer = sources.resolve(&reference.pointer).ok()?;
    let mut scratch = Warnings::new();
    Reader::new(json, "import", &mut scratch)
        .value(&pointer)
        .known()
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

/// Say, for each address import found bound to the ID state already gives it, that a pending
/// create of the address is still there. Import does not settle it: a pending create of a bound
/// address is a replacement that was started, and seeing the old item again says nothing of the
/// new one.
fn note_pending_creates(state: &State, result: &mut ImportResult) {
    for binding in &result.bindings {
        let same = state
            .resource(&binding.address)
            .is_some_and(|bound| bound.id == binding.id);
        let Some(entry) = state.pending.get(&binding.address) else {
            continue;
        };
        if same {
            // What becomes of the old item when the new one is adopted: a replacement of a kind that
            // keeps the old item until the new one is approved records it for removal, and any other
            // create leaves it on Roblox, unmanaged.
            let old_item = if entry.replaces.as_deref() == Some(binding.id.as_str()) {
                format!(
                    "{id} is then kept as a record (`{address}~old=<id>`) and removed once the new item is approved",
                    id = binding.id,
                    address = binding.address
                )
            } else {
                format!("{id} then stays on Roblox, unmanaged", id = binding.id)
            };
            result.warnings.push(Warning {
                context: binding.address.clone(),
                pointer: String::new(),
                expected: "a create that was started to be settled".to_owned(),
                found: format!(
                    "import found item {id}, which {address} was already bound to, and that says nothing about the item a started replacement may have made, so the create is still pending in state and plans skip {address}. Adopt the new item with `rollout state bind {address} <id> --force` ({old_item}), clear the entry and keep the binding with `rollout state bind {address} {id}`, or forget both with `rollout state unbind {address}`",
                    id = binding.id,
                    address = binding.address
                ),
            });
        }
    }
}

/// The label state already gives this ID within a section.
fn bound_label(state: &State, prefix: &str, id: &str) -> Option<String> {
    let bound_to = |records: bool| {
        state
            .resources
            .iter()
            .find(|(address, bound)| {
                address.starts_with(prefix)
                    && bound.id == id
                    && crate::leftover::is_record(address) == records
            })
            .and_then(|(address, _)| address.strip_prefix(prefix))
            .map(str::to_owned)
    };
    // A label stands for the item before a record does: a record is what is left when none does.
    bound_to(false).or_else(|| bound_to(true))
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
        if property.read_only || matches!(property.kind, PropertyKind::Sealed { .. }) {
            continue;
        }
        let known = match observed {
            Observed::Absent => continue,
            Observed::Unknown => {
                let reason = unread_reason(property, sources);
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
            PropertyKind::File {
                extension, import, ..
            } => {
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
                // The value the project gets is the one Roblox has queued for the property, when it
                // has one: the live value is about to be replaced by it.
                let (candidate, queued) =
                    queued_instead(property, sources, resource.address, &name, &known, result);
                // A value the project could not set is left out, and import says so: a project
                // that held it would be refused by every later command, and a campaign that is
                // taken out of such a project to be rid of it is cancelled.
                let canonical = match normalize_desired(&name, property, &candidate) {
                    Ok(canonical) => canonical,
                    Err(message) => {
                        skip(
                            result,
                            resource,
                            &name,
                            format!("{message}; left out of rollout.yml"),
                        );
                        continue;
                    }
                };
                // Roblox has the default when its value is that value. A map that Roblox merges into is
                // compared as "has every entry", which the empty map is in any map, so what is asked
                // here is equality, not that.
                let is_default = property.default.as_ref().is_some_and(|d| {
                    if property.merge {
                        value_eq(d, &canonical)
                    } else {
                        compare(property, d, &Observed::Known(canonical.clone()))
                            == Difference::Same
                    }
                });
                if is_default {
                    None
                } else {
                    result.notes.extend(queued);
                    // A value the rule refuses is written as Roblox has it, and import says so: the plan sends
                    // it only if the project changes it, and refuses it then.
                    if let Err(message) = check_desired(&name, property, &canonical) {
                        result.notes.push(ImportNote {
                            address: resource.address.to_owned(),
                            property: name.clone(),
                            text: format!(
                                "Roblox holds a value that rollout's rule for this property refuses, and it is written to rollout.yml as Roblox has it (a plan only judges a value it would send, so it stays until the project changes it): {message}"
                            ),
                        });
                    }
                    Some(canonical)
                }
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

/// The value import writes for a property that Roblox may apply a change to later, and the note to
/// make when it is not the one Roblox reports now ("A change Roblox applies later" in `docs/13`).
/// When Roblox has another value queued for the property, the project gets that one: the live
/// value is about to be replaced, and a project that held it would plan to put it back once the
/// queued value had taken effect, which for a budget is a raise, and spends. With nothing queued,
/// or the live value queued, it is the live value and no note.
fn queued_instead(
    property: &PropertyDef,
    sources: &Sources,
    address: &str,
    name: &str,
    live: &Value,
    result: &mut ImportResult,
) -> (Value, Option<ImportNote>) {
    let Some(queued) = observe_scheduled(property, sources, address, &mut result.warnings) else {
        return (live.clone(), None);
    };
    if compare(property, &queued.value, &Observed::Known(live.clone())) == Difference::Same {
        return (live.clone(), None);
    }
    let when = queued
        .at
        .as_deref()
        .map(|at| format!(" (from {at})"))
        .unwrap_or_default();
    let note = ImportNote {
        address: address.to_owned(),
        property: name.to_owned(),
        text: format!(
            "Roblox has {} now and {} queued{when}; rollout.yml gets the queued value",
            show_value(live, false),
            show_value(&queued.value, false)
        ),
    };
    (queued.value, Some(note))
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
    let folder = match resource.additional {
        Some(additional) => format!("assets/{}/{}", additional.environment, resource.section),
        None => format!("assets/{}", resource.section),
    };
    let path = match resource.label {
        Some(label) => format!("{folder}/{label}/{name}.{extension}"),
        None => format!("{folder}/{name}.{extension}"),
    };
    let target = input.project_dir.join(&path);
    // A file already at the path is kept. When state has no record of the property (state was lost, or
    // this is a new environment), its bytes are compared with what Roblox serves: the same bytes are
    // recorded as a file import wrote, so that the label does not plan a replacement for an image the
    // experience already has; other bytes are recorded as nothing, and said.
    let on_disk = target.exists() && !input.options.overwrite_files;
    let recorded = input
        .state
        .resource(resource.address)
        .is_some_and(|bound| bound.files.contains_key(name));
    if on_disk && recorded {
        skip(
            result,
            resource,
            name,
            format!("a file already exists at {path}"),
        );
        return None;
    }
    // State has a record for the file, and the project names it at a path other than the one import would
    // download to: the record is for the project's file, and Roblox serves another one (it may have
    // re-encoded the image), so recording the download would make the next plan upload the file again as a
    // change. The record is left alone, and the download is not written (unless the person asked for files to be
    // overwritten, which writes it and still records nothing).
    let named_elsewhere = existing_file(resource, name)
        .filter(|existing| recorded && *existing != path)
        .map(|existing| {
            format!(
                "state already holds a file record for this property (the hash of the file that was uploaded or imported for it and the identity Roblox gave, not a path), and the project names {existing}, which that record may not be for, so the record is left as it is (Roblox serves its own copy of the file, which may differ from it, and recording that would make the next plan upload {existing} again)"
            )
        });
    if let Some(left) = &named_elsewhere
        && !input.options.overwrite_files
    {
        skip(
            result,
            resource,
            name,
            format!("{left}; no download was made, and {path} was not written"),
        );
        return None;
    }

    let mut failures = Vec::new();
    // The file was downloaded already when its label was chosen by what it holds.
    let mut found = resource
        .served
        .iter()
        .find(|served| served.property == name)
        .map(|served| (served.bytes.clone(), served.lossy));
    for source in entries {
        if found.is_some() {
            break;
        }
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
        let reason = if on_disk {
            format!(
                "a file already exists at {path}, and it could not be compared with the file Roblox serves, so no file was recorded for it ({reason})"
            )
        } else {
            reason
        };
        skip(result, resource, name, reason);
        return None;
    };

    if on_disk {
        let same = std::fs::read(&target).is_ok_and(|have| have == bytes);
        if !same {
            skip(
                result,
                resource,
                name,
                format!(
                    "a file already exists at {path}, and its bytes differ from the file Roblox serves, so no file was recorded for it: the next plan would upload the file as a change. To have it match, move the file away and import again, or run import with --overwrite-files"
                ),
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
            staged: false,
        });
        return Some(Value::String(path));
    }

    // The same bytes as the file the project already names: keep no second copy, and read the
    // property as that path, so nothing differs from what the project says.
    if let Some(existing) = existing_file(resource, name)
        && existing != path
        && std::fs::read(input.project_dir.join(&existing)).is_ok_and(|have| have == bytes)
    {
        result.files.push(ImportedFile {
            address: resource.address.to_owned(),
            property: name.to_owned(),
            path: existing.clone(),
            sha256: hex_sha256(&bytes),
            remote_id: remote_id.clone(),
            lossy,
            bytes: bytes.len() as u64,
            staged: false,
        });
        return Some(Value::String(existing));
    }

    // A staged file goes to the import's staging folder, which has the layout of the project; any
    // other is written in the project at once.
    let write = || -> std::io::Result<()> {
        if let Some(staging) = resource.staging {
            return staging.put(&path, &bytes);
        }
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
    if let Some(left) = named_elsewhere {
        skip(
            result,
            resource,
            name,
            format!("{left}; the download was written to {path}, and recorded as nothing"),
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
        staged: resource.staging.is_some(),
    });
    Some(Value::String(path))
}

/// The path the project already names for this file property of this label.
fn existing_file(resource: &Resource<'_>, name: &str) -> Option<String> {
    let section = resource.project?.get(resource.section)?;
    let item = match resource.label {
        Some(label) => section.as_object()?.get(label)?,
        None => section,
    };
    get_path(item, name)?.as_str().map(str::to_owned)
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
        fresh: &[],
    };
    let params = resolve_params(&source.params, &context)?;
    let options = CallOptions {
        auth: if source.anonymous {
            AuthOverride::Anonymous
        } else {
            AuthOverride::Auto
        },
        ..CallOptions::default()
    };
    let outcome = client
        .call(&source.op, &params, CallBody::None, &options)
        .await
        .map_err(|e| failure_reason(&e))?;
    let bytes = if let Some(pointer) = &source.location {
        let resolved = resolve_pointer_for(pointer, &resource.ctx.values, Some(resource.id))?;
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
    for address in &result.unbound {
        state.unbind(address);
    }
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

/// A resource that came from a fragment, and that import would have added something to if the
/// project were one file. It is left as it is: import never writes into a fragment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftAlone {
    /// `places.start`, or `experience`.
    pub address: String,
    /// The fragment the resource came from, from the project folder.
    pub path: String,
}

/// What [`merge_into_written_for`] did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Merged {
    /// The dotted paths added to the sections as written, as [`merge_into_sections_for`] gives
    /// them.
    pub added: Vec<String>,
    /// The resources of fragments that import left as they are, in the order of their addresses.
    pub left_alone: Vec<LeftAlone>,
    /// The address (`passes.gold`) of each label the merge added to a section of the project as
    /// written, which had no such label before: the sections in the order they are written, and in
    /// each the new labels in order. A property added to a label that was there is not one.
    pub new_labels: Vec<String>,
}

/// As [`merge_into_sections_for`], into the sections of a project as they are written in
/// `rollout.yml`, when the project has fragments. `resolved` is the same project with each
/// `$include` replaced by what it names (see [`crate::Project::resolve_includes`]) and `origins` says
/// which of its resources came from a fragment.
///
/// What import adds goes into `written` only where it is `rollout.yml`'s to change: a resource
/// that came from a fragment is left as it is, and is not copied into `rollout.yml` either, which
/// would define it twice. A resource that is new, or that `rollout.yml` itself holds, is merged as
/// usual. `left_alone` names each resource of a fragment that import would have added something
/// to, which is what the person is told. With no fragments this is [`merge_into_sections_for`].
pub fn merge_into_written_for(
    definitions: &[Definition],
    written: &mut Map<String, Value>,
    resolved: &Map<String, Value>,
    origins: &Origins,
    imported: &Map<String, Value>,
) -> Merged {
    let before = label_addresses(definitions, written);
    if origins.is_empty() {
        let added = merge_into_sections_for(definitions, written, imported);
        return Merged {
            added,
            left_alone: Vec::new(),
            new_labels: labels_since(&before, definitions, written),
        };
    }
    // What import would add if the project were one file: the resources of fragments among them
    // are the ones it leaves alone.
    let mut whole = resolved.clone();
    let would_add = merge_into_sections_for(definitions, &mut whole, imported);
    let mut left_alone: Vec<LeftAlone> = Vec::new();
    for path in &would_add {
        let Some((address, from)) = origins.containing(path) else {
            continue;
        };
        if !left_alone.iter().any(|left| left.address == address) {
            left_alone.push(LeftAlone {
                address: address.to_owned(),
                path: from.to_owned(),
            });
        }
    }
    left_alone.sort_by(|a, b| a.address.cmp(&b.address));
    let kept = origins.without(imported);
    let added = merge_into_sections_for(definitions, written, &kept);
    Merged {
        added,
        left_alone,
        new_labels: labels_since(&before, definitions, written),
    }
}

/// The address (`passes.vip`) of every label in the sections that have labels, in the order they
/// are written. The experience, and any other section that is one resource, has properties where
/// a label would be, and no labels; an `$include` is no label.
fn label_addresses(definitions: &[Definition], sections: &Map<String, Value>) -> Vec<String> {
    let mut addresses = Vec::new();
    for (section, value) in sections {
        let one_resource = definitions
            .iter()
            .any(|definition| definition.singleton && definition.kind == *section);
        let Some(labels) = value.as_object() else {
            continue;
        };
        if one_resource {
            continue;
        }
        for label in labels.keys().filter(|label| *label != INCLUDE_KEY) {
            addresses.push(format!("{section}.{label}"));
        }
    }
    addresses
}

/// The labels `sections` has now that the addresses in `before` did not name.
fn labels_since(
    before: &[String],
    definitions: &[Definition],
    sections: &Map<String, Value>,
) -> Vec<String> {
    let known: BTreeSet<&str> = before.iter().map(String::as_str).collect();
    label_addresses(definitions, sections)
        .into_iter()
        .filter(|address| !known.contains(address.as_str()))
        .collect()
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
            .is_some_and(|p| matches!(p.kind, PropertyKind::Json | PropertyKind::Sealed { .. }))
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

/// Whether importing `environment` into this project is an additional import: the project
/// already has a resource section with content, and another environment. Every other import is a
/// first import. The caller says the project file already existed; a new project is never
/// additional.
///
/// An additional import never changes the shared sections. What differs goes into the
/// environment's `overrides`: see [`import_overrides`].
pub fn is_additional_import(project: &Project, environment: &str) -> bool {
    let has_content = project
        .sections
        .values()
        .any(|section| section.as_object().is_some_and(|map| !map.is_empty()));
    has_content
        && project
            .environments
            .iter()
            .any(|other| other.name != environment)
}

/// What an additional import writes into one environment's overrides.
#[derive(Debug, Clone, PartialEq)]
pub struct OverridesUpdate {
    /// The environment's overrides after the import: the old ones with the changes made.
    pub overrides: Map<String, Value>,
    /// The dotted path of every value written, replaced or removed, e.g. `passes.vip.price`.
    /// A resource written whole counts one path for each of its properties.
    pub written: Vec<String>,
    /// The address (`passes.gold`) of each resource written whole, because the project as the
    /// environment sees it has no such label: a label the overrides add.
    pub new_labels: Vec<String>,
    /// What to tell the person about a group import left as it was: see [`collapse_empty_groups`].
    pub notes: Vec<String>,
}

/// Work out what to write into `environment`'s overrides after an import. Pure: it reads
/// nothing and changes nothing.
///
/// It compares each property the import read with what the project already says for the
/// environment (the shared sections with its overrides applied, as `plan` sees them), by the
/// property's own comparison. Equal: nothing is written. Different, or not set there: the live
/// value goes into the overrides at the same path, replacing an override already there. A
/// property the project sets and Roblox leaves unset is removed (a `null` over a shared value, or
/// the override dropped). A property the import skipped is left alone, and so is a section it
/// could not list. A resource the environment has and the project does not is written whole. A
/// resource the project has and the environment does not is left alone. The shared sections are
/// never in the result.
pub fn import_overrides(
    definitions: &[Definition],
    project: &Project,
    environment: &Environment,
    result: &ImportResult,
) -> OverridesUpdate {
    import_overrides_over(
        definitions,
        project,
        (environment, environment.overrides.as_ref()),
        result,
    )
}

/// As [`import_overrides`], over the overrides as `rollout.yml` writes them. `project` and
/// `environment` are the project as the commands read it, with each `$json` replaced by what its file
/// holds; `written_overrides` are the environment's overrides before that. The update starts from
/// them, so an override that names a file keeps its `$json` map and is not written over: import never
/// writes a value into a `$json` file or in place of one, and the next plan shows what differs.
pub fn import_overrides_over(
    definitions: &[Definition],
    project: &Project,
    (environment, written_overrides): (&Environment, Option<&Map<String, Value>>),
    result: &ImportResult,
) -> OverridesUpdate {
    let resolved = project.resolved_sections(&environment.name);
    let mut root = Value::Object(written_overrides.cloned().unwrap_or_default());
    let mut written = Vec::new();
    let mut notes = Vec::new();
    let mut new_labels = Vec::new();
    let views = Views {
        shared: &project.sections,
        resolved: &resolved,
        result,
    };
    for definition in definitions {
        let section = if definition.singleton {
            definition.kind.as_str()
        } else {
            definition.section.as_deref().unwrap_or(&definition.kind)
        };
        let Some(imported) = result.sections.get(section) else {
            continue;
        };
        if definition.singleton {
            compare_resource(
                definition,
                &views,
                (section, None),
                imported,
                (&mut root, &mut written, &mut notes),
            );
            continue;
        }
        let Some(imported) = imported.as_object() else {
            continue;
        };
        for (label, value) in imported {
            let known = resolved
                .get(section)
                .and_then(Value::as_object)
                .is_some_and(|labels| labels.contains_key(label));
            if known {
                compare_resource(
                    definition,
                    &views,
                    (section, Some(label)),
                    value,
                    (&mut root, &mut written, &mut notes),
                );
                continue;
            }
            let at = format!("{section}.{label}");
            if put(&mut root, &at, value.clone()) {
                new_labels.push(at.clone());
                let leaves = leaves_for(definition, value);
                if leaves.is_empty() {
                    written.push(at);
                } else {
                    for (path, _) in leaves {
                        written.push(format!("{at}.{path}"));
                    }
                }
            }
        }
    }
    let overrides = match root {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    OverridesUpdate {
        overrides,
        written,
        new_labels,
        notes,
    }
}

/// What the comparison reads: the shared sections, the sections as the environment sees them,
/// and what the import skipped.
struct Views<'a> {
    shared: &'a Map<String, Value>,
    resolved: &'a Map<String, Value>,
    result: &'a ImportResult,
}

fn item_in<'a>(
    sections: &'a Map<String, Value>,
    section: &str,
    label: Option<&str>,
) -> Option<&'a Value> {
    let found = sections.get(section)?;
    match label {
        Some(label) => found.as_object()?.get(label),
        None => Some(found),
    }
}

/// Whether a value is a `$json` map: one whose only key is `$json`, which names the file the value
/// is in.
fn names_a_file(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|map| map.len() == 1 && map.contains_key(JSON_KEY))
}

/// Whether the project can read this property back, so import may write it.
fn is_readable(property: &rollout_resources::PropertyDef) -> bool {
    !property.read.is_empty() || matches!(property.kind, PropertyKind::Flags { .. })
}

/// Set a value at a dotted path in the overrides, replacing whatever is in the way.
fn put(root: &mut Value, path: &str, value: Value) -> bool {
    if set_path(root, path, value.clone()) {
        return true;
    }
    // Something that is not a map sits on the way, such as `passes: null` or a group's `conditionalRules: null`: it
    // gives way, and nothing else does.
    let mut end = 0;
    for part in path.split('.') {
        end += part.len();
        if end >= path.len() {
            break;
        }
        if get_path(root, &path[..end]).is_some_and(|found| !found.is_object()) {
            remove_path(root, &path[..end]);
            break;
        }
        end += 1;
    }
    set_path(root, path, value)
}

/// Each place under `value` where a map names a file (`{ $json: path }`): its path, relative to `value`, and the file's
/// name.
fn file_members(value: &Value, prefix: &str, out: &mut Vec<(String, String)>) {
    let Some(map) = value.as_object() else { return };
    if names_a_file(value) {
        let file = map
            .get(JSON_KEY)
            .and_then(Value::as_str)
            .unwrap_or_default();
        out.push((prefix.to_owned(), file.to_owned()));
        return;
    }
    for (key, child) in map {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        file_members(child, &path, out);
    }
}

/// `value` without the maps that name a file.
fn without_files(value: &Value) -> Value {
    match value {
        Value::Object(map) if !names_a_file(value) => Value::Object(
            map.iter()
                .filter(|(_, child)| !names_a_file(child))
                .map(|(key, child)| (key.clone(), without_files(child)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Make the override of one resource leave no empty group. A group is what the definition gives
/// ([`groups_of`]); a map at it that holds nothing once the override is merged over the shared item is refused by the
/// project loader ("sets none of its properties"), so it is written as one `null` for the group instead of a `null`
/// for each member. Only a group is collapsed: a `json` property is a property, not a group, and its value is never
/// pruned.
///
/// A group is judged by its values as the project loads them: a member written as `{ $json: file }` counts as what its
/// file holds, which is what `current` (the item as the environment sees it) has there. When the group is empty and
/// one of its members is written that way, the group's `null` would replace the file's map, which import never does:
/// then the group is put back as it was written before this import (`before`), nothing is written for it, and a note
/// says what to write by hand.
fn collapse_empty_groups(
    definition: &Definition,
    (base, current, before): (Option<&Value>, Option<&Value>, Option<&Value>),
    (root, address): (&mut Value, &str),
    (written, notes): (&mut Vec<String>, &mut Vec<String>),
) {
    for group in groups_of(definition) {
        let at = format!("{address}.{group}");
        let Some(over_group) = get_path(root, &at).filter(|value| value.is_object()) else {
            continue;
        };
        let mut files = Vec::new();
        file_members(over_group, "", &mut files);
        let mut merged = base.cloned().unwrap_or_else(|| Value::Object(Map::new()));
        if let Some(over) = get_path(root, address) {
            merge(&mut merged, &without_files(over));
        }
        for (member, _) in &files {
            let path = if member.is_empty() {
                group.clone()
            } else {
                format!("{group}.{member}")
            };
            match current.and_then(|item| get_path(item, &path)) {
                Some(value) if !value.is_null() => {
                    put(&mut merged, &path, value.clone());
                }
                _ => {
                    // Taken away as an override does, which leaves the group a map with what is left in it.
                    let mut over = Value::Null;
                    for part in path.rsplit('.') {
                        over = Value::Object(Map::from_iter([(part.to_owned(), over)]));
                    }
                    merge(&mut merged, &over);
                }
            }
        }
        let empty = get_path(&merged, &group)
            .and_then(Value::as_object)
            .is_some_and(Map::is_empty);
        if !empty {
            continue;
        }
        let members = format!("{at}.");
        let Some((_, file)) = files.first() else {
            if put(root, &at, Value::Null) {
                // The group's `null` stands for the members that were written; they are not counted again.
                written.retain(|path| !path.starts_with(&members));
                written.push(at);
            }
            continue;
        };
        // Put the group back as it was written, and write nothing for it.
        match before.and_then(|item| get_path(item, &group)) {
            Some(value) => {
                put(root, &at, value.clone());
            }
            None => {
                remove_path(root, &at);
            }
        }
        written.retain(|path| !path.starts_with(&members));
        notes.push(format!(
            "{at}: Roblox has none of this group's values, and {file} gives one of its members, so import wrote nothing for it. To match Roblox, write `{group}: null` in its place under the environment's overrides, or set one of its members."
        ));
    }
}

fn compare_resource(
    definition: &Definition,
    views: &Views<'_>,
    (section, label): (&str, Option<&str>),
    live: &Value,
    (root, written, notes): (&mut Value, &mut Vec<String>, &mut Vec<String>),
) {
    let address = match label {
        Some(label) => format!("{section}.{label}"),
        None => section.to_owned(),
    };
    let current = item_in(views.resolved, section, label);
    let base = item_in(views.shared, section, label);
    let before = get_path(root, &address).cloned();
    for (name, property) in &definition.properties {
        if property.read_only || !is_readable(property) {
            continue;
        }
        let skipped = views
            .result
            .skipped
            .iter()
            .any(|s| s.address == address && s.property.as_deref() == Some(name.as_str()));
        if skipped {
            continue;
        }
        let desired = current
            .and_then(|item| get_path(item, name))
            .filter(|value| !value.is_null());
        let at = format!("{address}.{name}");
        // An override that names a file is left as it is written: import writes no value in its
        // place, as it writes none into the file.
        if get_path(root, &at).is_some_and(names_a_file) {
            continue;
        }
        let shared_value = base.and_then(|item| get_path(item, name));
        let Some(live_value) = get_path(live, name) else {
            // Roblox leaves it unset. A project that sets it says something else.
            let Some(desired) = desired else { continue };
            if same_value(property, name, Some(desired), None) {
                continue;
            }
            let changed = if shared_value.is_some() {
                put(root, &at, Value::Null)
            } else {
                remove_path(root, &at).is_some()
            };
            if changed {
                written.push(at);
            }
            continue;
        };
        if same_value(property, name, desired, Some(live_value)) {
            continue;
        }
        let value = match (&property.kind, shared_value) {
            (PropertyKind::Json, Some(base)) => overlay(base, live_value),
            _ => live_value.clone(),
        };
        if put(root, &at, value) {
            written.push(at);
        }
    }
    collapse_empty_groups(
        definition,
        (base, current, before.as_ref()),
        (root, &address),
        (written, notes),
    );
}

/// Whether what the project says for a property is what Roblox has, by the property's own
/// comparison. `live` is `None` when Roblox has it unset. A file property is the same when it
/// names the path import read.
fn same_value(
    property: &rollout_resources::PropertyDef,
    name: &str,
    desired: Option<&Value>,
    live: Option<&Value>,
) -> bool {
    if matches!(property.kind, PropertyKind::File { .. }) {
        return match (desired, live) {
            (Some(Value::String(a)), Some(Value::String(b))) => a == b,
            (None, None) => true,
            _ => false,
        };
    }
    let normalized = desired.map(|value| normalize_desired(name, property, value));
    let desired = match &normalized {
        Some(Ok(value)) => value,
        Some(Err(_)) => desired.unwrap_or(&Value::Null),
        None => &Value::Null,
    };
    let observed = match live {
        Some(value) => Observed::Known(value.clone()),
        None => Observed::Absent,
    };
    compare(property, desired, &observed) == Difference::Same
}

/// What to write over `base` so that, merged as overrides are, the result is `live`: changed
/// keys with their new values, and a `null` for each key that is gone. Overrides merge maps key
/// by key, so a whole value that has lost a key needs the `null`.
fn overlay(base: &Value, live: &Value) -> Value {
    let (Value::Object(base), Value::Object(live)) = (base, live) else {
        return live.clone();
    };
    let mut out = Map::new();
    for (key, value) in live {
        match base.get(key) {
            Some(old) if old == value => {}
            Some(old @ Value::Object(_)) if value.is_object() => {
                out.insert(key.clone(), overlay(old, value));
            }
            _ => {
                out.insert(key.clone(), value.clone());
            }
        }
    }
    for key in base.keys() {
        if !live.contains_key(key) {
            out.insert(key.clone(), Value::Null);
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests;
