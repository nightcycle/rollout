//! Runs a definition's `list` and `read` calls and collects what they return.
//!
//! Everything here is read-only: it only issues `GET`-style operations named by a definition.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rbx_web::client::{AuthOverride, CallBody, CallOptions, Client, ClientError};
use rbx_web::http::{Clock, Transport};
use rbx_web::lenient::{Lookup, Presence, Reader, Warning, Warnings};
use rollout_resources::{
    AbsenceDoubt, ContextValues, Definition, FreshValue, IdPart, ListDef, ParamContext,
    PropertyDef, ReadRef, SourceDef, Sources, context_sources, join_pieces, list_filters_resolve,
    list_item_left_out, list_item_matches, member_miss, read_failure, resolve_context,
    resolve_params, resolve_pointer,
};
use serde_json::{Map, Value, json};

/// The most pages `list_items` follows before it gives up.
const MAX_PAGES: usize = 1_000;

/// What `list.keep` says for the key of the member an item is.
const KEY_ID: &str = "$key";

/// An error from the engine.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum EngineError {
    /// A definition or project problem the user must fix. `location` is like "passes.vip.price".
    #[error("{location}: {message}")]
    Invalid { location: String, message: String },
    /// A list call failed. Listing cannot be partial.
    #[error("could not list {kind}: {message}")]
    List { kind: String, message: String },
    /// A file could not be read.
    #[error("{path}: {message}")]
    File { path: String, message: String },
    /// The state store failed: a lock, a save or a conflict.
    #[error("state: {message}")]
    State { message: String },
    /// Someone else holds the state lock.
    #[error("state is locked by {holder} (until {expires_at})")]
    Locked { holder: String, expires_at: u64 },
    /// The state lock record is damaged: only a person can say whether another run holds it.
    #[error("the state lock record is damaged")]
    LockDamaged,
    /// The command line asked for something that cannot be done, such as `--rewrite` naming an item
    /// that does not exist. A usage error, not a failure of the run.
    #[error("{message}")]
    Usage { message: String },
}

/// Values the `$experience.id` and `$parent.id` expressions stand for.
#[derive(Debug, Clone, Copy)]
pub struct ReadContext<'a> {
    pub experience_id: &'a str,
    pub parent_id: Option<&'a str>,
}

/// What reading a kind's context values came to: the values, and the responses of the sources
/// they were read from, which a property that reads the same source reuses instead of calling it
/// again. See "Context values" in `docs/13`.
///
/// It also carries the kind's shared sources (see `SharedSources`). Whoever holds one value of
/// this type for a kind, and passes it to every item's read, gets each shared source called once.
/// A clone shares them; a value built with `ContextRead::default()` starts with none.
#[derive(Debug, Clone, Default)]
pub struct ContextRead {
    pub values: ContextValues,
    pub sources: Sources,
    pub shared: SharedSources,
    /// The values a list made for each value is made for ("A list made for each value" in `docs/13`):
    /// the project's values of the scope's property and the scope of each ID state holds. `None` when
    /// whoever made this read did not give them, and such a list then cannot be read.
    pub scope: Option<Vec<String>>,
    /// The versions of the responses read so far for the kind's items (`version-at`), shared by every read made from
    /// this context and from the cache it came from.
    pub versions: VersionLog,
}

/// The highest version each response with a `version-at` has shown for an item, so that a read whose version is lower is
/// told from a read that is not ("A read whose version goes backwards" in `docs/13`). A clone shares the log.
#[derive(Debug, Clone, Default)]
pub struct VersionLog {
    inner: Arc<Mutex<BTreeMap<String, i64>>>,
}

impl VersionLog {
    const SEPARATOR: char = '\u{1f}';

    pub fn new() -> Self {
        Self::default()
    }

    fn entries(&self) -> MutexGuard<'_, BTreeMap<String, i64>> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The key for the source `source` of the item `id` of `kind`.
    pub fn key(kind: &str, id: &str, source: &str) -> String {
        let sep = Self::SEPARATOR;
        format!("{kind}{sep}{id}{sep}{source}")
    }

    /// A log that already holds these versions, each under its key.
    pub fn seeded(seen: impl IntoIterator<Item = (String, i64)>) -> Self {
        let log = Self::new();
        for (key, version) in seen {
            log.note(&key, version);
        }
        log
    }

    /// A log that holds the versions of `seen` that are for the kind `kind`.
    pub fn seeded_for(kind: &str, seen: &[(String, i64)]) -> Self {
        let prefix = format!("{kind}{}", Self::SEPARATOR);
        Self::seeded(
            seen.iter()
                .filter(|(key, _)| key.starts_with(&prefix))
                .cloned(),
        )
    }

    /// Every version held, by key.
    pub fn seen(&self) -> Vec<(String, i64)> {
        self.entries()
            .iter()
            .map(|(key, version)| (key.clone(), *version))
            .collect()
    }

    fn note(&self, key: &str, version: i64) {
        let mut entries = self.entries();
        let held = entries.entry(key.to_owned()).or_insert(version);
        *held = (*held).max(version);
    }

    /// Judge a response: `Ok` when it shows a version no lower than the highest one held for `key` (which it then
    /// raises), or shows none while the log holds none for `key`; `Err` with the reason when it shows a lower one, or none
    /// after the log has held one. A version has been seen only on `InExperienceConfig`, so a read that shows none is read
    /// as it is until the run has seen one for the same item and source.
    pub(crate) fn judge(&self, key: &str, found: Option<i64>, pointer: &str) -> Result<(), String> {
        let mut entries = self.entries();
        let Some(version) = found else {
            return match entries.get(key) {
                None => Ok(()),
                Some(held) => Err(format!(
                    "the response has no version at `{pointer}`, and a read earlier in this run showed version {held}, so it cannot be told from an old one"
                )),
            };
        };
        match entries.get(key) {
            Some(held) if *held > version => Err(format!(
                "the response is version {version} at `{pointer}`, and a read earlier in this run showed version {held}: it is an old answer"
            )),
            _ => {
                entries.insert(key.to_owned(), version);
                Ok(())
            }
        }
    }
}

/// The responses of a kind's shared sources: those under `read` whose `params` do not use `$id`,
/// in a kind that is not a singleton. They answer the same for every item, so the first item that
/// needs one calls it and the others take its response, a failure included, with the HTTP status
/// of a failure. See "Sources" in `docs/13`.
///
/// It lives as long as the `ContextRead` it is part of, which is the kind's `ContextCache` in a
/// plan and in an apply, and the one `ContextRead` made for the kind in an import or a check. The
/// read that confirms a write is given a `ContextRead` with an empty one, so it calls again.
#[derive(Debug, Clone, Default)]
pub struct SharedSources {
    inner: Arc<Mutex<SharedEntries>>,
}

#[derive(Debug, Default)]
struct SharedEntries {
    sources: Sources,
    statuses: Vec<(String, u16)>,
}

impl SharedSources {
    pub fn new() -> Self {
        Self::default()
    }

    fn entries(&self) -> MutexGuard<'_, SharedEntries> {
        // A panic elsewhere cannot leave a half-written entry: each is inserted whole.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Copy what was recorded under `name` into `sources`, and the status of its failure into
    /// `statuses`. False when nothing was recorded.
    fn serve(&self, name: &str, sources: &mut Sources, statuses: &mut Vec<(String, u16)>) -> bool {
        let entries = self.entries();
        if !sources.copy_entry(&entries.sources, name) {
            return false;
        }
        statuses.extend(entries.statuses.iter().filter(|(n, _)| n == name).cloned());
        true
    }

    /// Record what `sources` holds under `name`, with the status of its failure, if any.
    fn store(&self, name: &str, sources: &Sources, status: Option<u16>) {
        let mut entries = self.entries();
        if entries.sources.copy_entry(sources, name) {
            entries.statuses.retain(|(n, _)| n != name);
            if let Some(status) = status {
                entries.statuses.push((name.to_owned(), status));
            }
        }
    }
}

/// A kind's context, read the first time something needs it and then kept.
#[derive(Debug, Default)]
pub struct ContextCache {
    read: Option<ContextRead>,
    shared: SharedSources,
    /// `retry_failed` has run.
    retried: bool,
    /// The values a list made for each value is made for, given to every read of this cache.
    scope: Option<Vec<String>>,
    /// The versions every read of this cache has seen.
    versions: VersionLog,
}

impl ContextRead {
    /// This read for one item of a list made for each value ("A list made for each value" in
    /// `docs/13`): of the values it was given, only the one the item's ID carries, since the item is in
    /// the call of that value and no other. The read that confirms a write to one entry then lists the
    /// table the entry is in, and not every table the project names. A read with no values, a list that
    /// is made once, and an ID with no such piece are left as they are.
    pub fn for_item(&self, definition: &Definition, id: &str) -> ContextRead {
        let mut narrowed = self.clone();
        if narrowed.scope.is_some()
            && let Some(value) = definition
                .list
                .as_ref()
                .and_then(|list| list.scope_of_id(id))
        {
            narrowed.scope = Some(vec![value]);
        }
        narrowed
    }
}

impl ContextCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// The context, reading it on the first call. See `read_context_full` for `id`.
    pub async fn get<T: Transport, C: Clock>(
        &mut self,
        client: &Client<T, C>,
        definition: &Definition,
        id: Option<&str>,
        context: &ReadContext<'_>,
        warnings: &mut Warnings,
    ) -> &ContextRead {
        if self.read.is_none() {
            let mut read = read_context_full(client, definition, id, context, warnings).await;
            read.shared = self.shared.clone();
            read.scope = self.scope.clone();
            read.versions = self.versions.clone();
            self.read = Some(read);
        }
        let shared = self.shared.clone();
        let scope = self.scope.clone();
        let versions = self.versions.clone();
        self.read.get_or_insert_with(|| ContextRead {
            shared,
            scope,
            versions,
            ..ContextRead::default()
        })
    }

    /// Give every read of this cache, and the reads of the context it holds, this log of versions: what an earlier
    /// run of the plan saw.
    pub fn set_versions(&mut self, versions: VersionLog) {
        if let Some(read) = &mut self.read {
            read.versions = versions.clone();
        }
        self.versions = versions;
    }

    /// The log of the versions every read of this cache is judged by.
    pub fn version_log(&self) -> VersionLog {
        self.versions.clone()
    }

    /// The versions the reads of this cache have seen, by key ([`VersionLog::key`]).
    pub fn versions(&self) -> Vec<(String, i64)> {
        self.versions.seen()
    }

    /// Give every read of this cache the values a list made for each value is made for. A read made
    /// before keeps the values it was given.
    pub fn set_scope(&mut self, scope: Vec<String>) {
        if let Some(read) = &mut self.read {
            read.scope = Some(scope.clone());
        }
        self.scope = Some(scope);
    }

    /// As [`ContextCache::set_scope`], for a cache being made.
    pub fn with_scope(mut self, scope: Vec<String>) -> Self {
        self.set_scope(scope);
        self
    }

    /// A cache that already holds these values, as if they had been read. Their sources are not
    /// kept, so a read that wants a source calls it afresh.
    pub fn seeded(values: ContextValues) -> Self {
        let shared = SharedSources::new();
        let versions = VersionLog::new();
        Self {
            read: Some(ContextRead {
                values,
                sources: Sources::new(),
                shared: shared.clone(),
                scope: None,
                versions: versions.clone(),
            }),
            shared,
            retried: false,
            scope: None,
            versions,
        }
    }

    /// The values read so far, when they were read and at least one of them could be. Each value
    /// stands on its own: one that could not be read is in the result as an error, beside the ones
    /// that could, and is read again by `retry_failed`.
    pub fn values(&self) -> Option<ContextValues> {
        let read = self.read.as_ref()?;
        read.values
            .iter()
            .any(|(_, value)| value.is_ok())
            .then(|| read.values.clone())
    }

    /// Read the sources again, once, for the values that could not be read, and take from that
    /// read only those values. A value that was read is kept as it was, whatever the sources say
    /// now: an apply that changes what a value is read from must not retarget its later calls.
    pub async fn retry_failed<T: Transport, C: Clock>(
        &mut self,
        client: &Client<T, C>,
        definition: &Definition,
        id: Option<&str>,
        context: &ReadContext<'_>,
        warnings: &mut Warnings,
    ) {
        if self.retried {
            return;
        }
        self.retried = true;
        let failed = self
            .read
            .as_ref()
            .is_some_and(|read| read.values.iter().any(|(_, value)| value.is_err()));
        if !failed {
            return;
        }
        let again = read_context_full(client, definition, id, context, warnings).await;
        if let Some(read) = self.read.as_mut() {
            for (name, value) in &mut read.values {
                if value.is_err()
                    && let Some((_, fresh)) = again.values.iter().find(|(n, _)| n == name)
                {
                    *value = fresh.clone();
                }
            }
        }
    }

    /// For a read that needs no context value: no values, and the kind's shared sources.
    pub fn without_context(&self) -> ContextRead {
        ContextRead {
            shared: self.shared.clone(),
            scope: self.scope.clone(),
            versions: self.versions.clone(),
            ..ContextRead::default()
        }
    }
}

/// Why an item cannot be read when its kind's list was read and does not have it.
pub const LIST_LACKS_ITEM: &str = "Roblox's list no longer has it";

/// One existing item found by a list call.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveItem {
    pub id: String,
    pub item: Value,
}

/// What reading `item` came to for one resource. A kind Roblox can list but cannot read one at
/// a time has its properties read from the list.
#[derive(Debug, Clone, PartialEq)]
pub enum ItemRead {
    /// None of the properties wanted reads from `item`.
    NotNeeded,
    Found(Value),
    /// The list failed, or no longer has the resource. The text says which.
    Missing(String),
}

impl ItemRead {
    /// Find one resource in the result of listing its kind.
    pub fn from_list(listed: &Result<Vec<LiveItem>, String>, id: &str) -> Self {
        match listed {
            Ok(items) => match items.iter().find(|i| i.id == id) {
                Some(found) => ItemRead::Found(found.item.clone()),
                None => ItemRead::Missing(LIST_LACKS_ITEM.to_owned()),
            },
            Err(reason) => ItemRead::Missing(reason.clone()),
        }
    }

    /// The item, to hand to `read_sources`.
    pub fn value(&self) -> Option<&Value> {
        match self {
            ItemRead::Found(item) => Some(item),
            _ => None,
        }
    }

    /// Record why `item` could not be read, so a skipped property can say so.
    pub fn note_failure(&self, sources: &mut Sources) {
        if let ItemRead::Missing(reason) = self {
            sources.insert_failure("item", reason);
        }
    }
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

fn auth_for(anonymous: bool) -> CallOptions {
    CallOptions {
        auth: if anonymous {
            AuthOverride::Anonymous
        } else {
            AuthOverride::Auto
        },
        ..CallOptions::default()
    }
}

/// Call the sources this kind's context values read from, and resolve the values.
/// `id` is the resource's ID for a singleton and `None` for a kind with a list.
pub async fn read_context<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    id: Option<&str>,
    context: &ReadContext<'_>,
    warnings: &mut Warnings,
) -> ContextValues {
    read_context_full(client, definition, id, context, warnings)
        .await
        .values
}

/// As `read_context`, and keeps what the sources returned.
pub async fn read_context_full<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    id: Option<&str>,
    context: &ReadContext<'_>,
    warnings: &mut Warnings,
) -> ContextRead {
    if definition.context.is_empty() {
        return ContextRead::default();
    }
    let param_context = ParamContext {
        id,
        experience_id: Some(context.experience_id),
        parent_id: context.parent_id,
        ..ParamContext::default()
    };
    let mut sources = Sources::new();
    for name in context_sources(definition) {
        call_source(
            client,
            definition,
            &name,
            &param_context,
            &mut sources,
            warnings,
        )
        .await;
    }
    let values = resolve_context(definition, &sources, warnings);
    ContextRead {
        values,
        sources,
        shared: SharedSources::new(),
        scope: None,
        versions: VersionLog::new(),
    }
}

/// Every existing item of a kind, following pages until the cursor is absent or empty. Stops with
/// an error after 1,000 pages, or when a cursor comes back and the list has not come round through
/// an empty page (see [`list_read`]).
pub async fn list_items<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    context: &ReadContext<'_>,
    ctx: &ContextRead,
    warnings: &mut Warnings,
) -> Result<Vec<LiveItem>, EngineError> {
    list_read(client, definition, context, ctx, warnings)
        .await
        .map(|read| read.items)
}

/// As [`list_items`], for a caller that concludes an item does not exist when it is not listed. A
/// row of the kind whose ID could not be read might be that item, so such a list is a failed list.
/// (A page with no list field is still no items: Roblox leaves an empty list out.)
pub async fn list_items_whole<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    context: &ReadContext<'_>,
    ctx: &ContextRead,
    warnings: &mut Warnings,
) -> Result<Vec<LiveItem>, EngineError> {
    let read = list_read(client, definition, context, ctx, warnings).await?;
    if !read.items_whole {
        return Err(EngineError::List {
            kind: definition.kind.clone(),
            message: "a row of the list had no usable ID, so the list could not be read in full"
                .to_owned(),
        });
    }
    Ok(read.items)
}

/// The items a list gave, and the place where its response lacked a list of items, when it did.
#[derive(Debug, Clone, PartialEq)]
pub struct Listing {
    pub items: Vec<LiveItem>,
    /// Set when a page, or a group, had no list of items: the items are those of the parts that were
    /// there, so an item that is not among them is not shown to be gone ([`Gap`]).
    pub gap: Option<Gap>,
    /// The values of a list made for each value whose call failed, each with why ([`ListRead::unlisted`]).
    pub unlisted: Vec<(String, String)>,
    /// In a list in groups, what each group the response had keeps of itself (`list.keep`, as name and value), a group
    /// with no items included: the places Roblox has for this experience ([`ListRead::groups`]).
    pub groups: Vec<Vec<(String, Value)>>,
    /// Why the read is not the whole of what Roblox lists though every page had its list of items (a full page
    /// in the one-page form, an offset not proven against its total, the pages used up), when it is not: an item
    /// that is not among `items` is not shown to be gone, as with a [`Gap`].
    pub partial: Option<String>,
}

/// As [`list_items_whole`], and also where the response lacked its list of items. A caller that
/// concludes an item does not exist when it is not listed must look at the gap first: an item that
/// is not listed may be in the part of the response that was not there.
pub async fn list_items_noted<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    context: &ReadContext<'_>,
    ctx: &ContextRead,
    warnings: &mut Warnings,
) -> Result<Listing, EngineError> {
    let read = list_read_per_scope(client, definition, context, ctx, warnings).await?;
    if !read.items_whole {
        return Err(EngineError::List {
            kind: definition.kind.clone(),
            message: "a row of the list had no usable ID, so the list could not be read in full"
                .to_owned(),
        });
    }
    let partial: Vec<String> = read
        .shortfalls
        .iter()
        .filter(|(_, shortfall)| shortfall.leaves_items_open())
        .map(|(_, shortfall)| shortfall.describe())
        .collect();
    Ok(Listing {
        items: read.items,
        partial: (!partial.is_empty()).then(|| partial.join("; ")),
        gap: read.gap,
        unlisted: read.unlisted,
        groups: read.groups,
    })
}

/// Where the response of a list lacked the list of items: the field is not there at all, in a page
/// or in a group. Roblox leaves an empty list out, so a field that is missing is no items, and proves
/// nothing of any item ("A list in groups" in `docs/13`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gap {
    /// The pointer that was missing: the list of groups, or the items (inside a group, in a list in
    /// groups).
    pub pointer: String,
    /// The position of the group that lacked it, from 1, in a list in groups.
    pub group: Option<usize>,
}

impl std::fmt::Display for Gap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.group {
            Some(group) => write!(f, "group {group} of the response has no `{}`", self.pointer),
            None => write!(f, "the response has no `{}`", self.pointer),
        }
    }
}

/// What listing a kind came to, with what is needed to tell whether an item is really absent.
#[derive(Debug, Clone, PartialEq)]
pub struct ListRead {
    /// The items of the kind: rows that pass the list's `where` and `except` and have a readable
    /// ID, as `list_items` gives them.
    pub items: Vec<LiveItem>,
    /// The ID of every row as Roblox returned it, before any filter, in order. A row whose ID
    /// could not be read is not here, and makes `complete` false, unless a filter of the list
    /// positively leaves the row out (`list_item_left_out`: a `where` field that is there and
    /// differs, an `except` field that is there and equals): such a row is not counted at all.
    pub row_ids: Vec<String>,
    /// Every page had its list field, as a list, and every row's ID could be read, but for rows
    /// a filter positively leaves out. A row with no ID whose filter field is missing, null or
    /// not text may be one of the kind's, so it keeps this false. Only when this is true does
    /// an ID missing from `row_ids` mean the item is not on Roblox.
    pub complete: bool,
    /// Every row that passes the list's filters had a usable ID. A row that is not one of the
    /// kind's does not count against it, and neither does a page with no list field (Roblox
    /// leaves an empty list out).
    pub items_whole: bool,
    /// The first place where the response lacked its list of items, when it did (and then `complete`
    /// is false): the items found are the items of the parts that were there, and an item that is not
    /// among them may be in the part that was not.
    pub gap: Option<Gap>,
    /// In a list made for each value, the values whose call could not be made, each with why: the items
    /// of those values are not here and are not shown to be gone, so `complete` is false. Only
    /// [`list_read_per_scope`] gives any; [`list_read`] fails on the first.
    pub unlisted: Vec<(String, String)>,
    /// In a list in groups ("A list in groups" in `docs/13`), what each group the response had keeps of itself
    /// (`list.keep`, as name and value), a group with no items included: the places Roblox has, whether or not
    /// anything is in them. Empty for a list that is not in groups.
    pub groups: Vec<Vec<(String, Value)>>,
    /// Where the read is not the whole of what Roblox lists, each with the value of the list's scope it is for
    /// (empty for a list with no scope): a row with no usable ID, or the pages an observed kind may read used
    /// up. A caller that counts the items must not call the count whole while this is not empty.
    pub shortfalls: Vec<(String, Shortfall)>,
}

/// Why a read is not the whole of what Roblox lists ([`ListRead::shortfalls`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shortfall {
    /// A row of the list had no usable ID: it is not among the items, and not counted.
    RowWithoutId,
    /// The list had more pages, and the read stopped after this many (`observed.pages`).
    PageLimit(usize),
    /// A list that is one page ("A list that is one page" in `docs/13`) gave as many rows as it asked for, or
    /// more: the rows it gave, and the size asked for. There may be more that one call cannot reach.
    PageFull { rows: usize, size: u64 },
    /// A list that pages by offset could not be shown to reach the total its response gives (or the response gave
    /// none that could be used): why, in words.
    Unproven(String),
    /// A page had no list of items, or a null one, so nothing is known of what it holds: the pointer that was
    /// missing and, in a list in groups, the group (counted from 1).
    NoList {
        pointer: String,
        group: Option<usize>,
    },
}

impl Shortfall {
    /// What the read fell short of, in words.
    pub fn describe(&self) -> String {
        match self {
            Shortfall::RowWithoutId => {
                "a row of the list had no usable ID, so it is not counted".to_owned()
            }
            Shortfall::PageLimit(pages) => {
                format!("only the first {pages} pages were read, so there may be more than these")
            }
            Shortfall::PageFull { rows, size } => format!(
                "the list is read as one page of {size} and this page was full ({rows} rows), so there may be more that one call cannot reach"
            ),
            Shortfall::Unproven(why) => why.clone(),
            Shortfall::NoList { pointer, group } => match group {
                None => format!(
                    "the response had no `{pointer}` list, so what it holds could not be read in full"
                ),
                Some(group) => format!(
                    "the response had no `{pointer}` list in group {group}, so what it holds could not be read in full"
                ),
            },
        }
    }

    /// The read stopped short of the rows Roblox lists, though what it did read had every page's list: a full
    /// page, an offset not proven against its total, or the pages an observed kind may read used up. An item
    /// the read does not show may be among the rows it did not reach.
    pub fn is_partial(&self) -> bool {
        matches!(
            self,
            Shortfall::PageLimit(_) | Shortfall::PageFull { .. } | Shortfall::Unproven(_)
        )
    }

    /// An item the read does not show may still be there: the read stopped short ([`Shortfall::is_partial`]), or a row
    /// that may be one of the kind's had no usable ID, so it may be the very item that is looked for ("A list's read
    /// is whole or not" in `docs/13`). [`list_items_noted`] reports these as `partial`, so that a plan says it could
    /// not tell and plans neither a create nor a removal. A row that a filter positively leaves out is no shortfall
    /// at all, and is not here. `is_partial` itself is unchanged, and now only this method calls it.
    pub fn leaves_items_open(&self) -> bool {
        self.is_partial() || matches!(self, Shortfall::RowWithoutId)
    }
}

impl ListRead {
    /// The list shows the item is gone: it was read in full, and no row has the ID, filtered or
    /// not.
    pub fn shows_absent(&self, id: &str) -> bool {
        self.complete && !self.row_ids.iter().any(|row| row == id)
    }
}

/// What a page cursor that comes back says when the list is not at its end: the page brought rows
/// not listed before, so the list goes on without end. No cursor text: Roblox chose it.
const CURSOR_BROUGHT_ROWS: &str =
    "the page cursor came back with rows not listed before; the list does not end";
/// What a page cursor that comes back says when it brought nothing new and no page of the way round
/// was empty: a server that ignores the cursor and answers with a page it already gave.
const CURSOR_NEVER_EMPTY: &str = "the page cursor came back with nothing new and the list never reached an empty page; it does not end";

/// What identifies a row among the rows of one read: its ID and the values it has at the list's
/// `where` and `except` pointers. Two rows of one list can share an ID and still be two rows (a
/// user and a group among the translators), and those pointers are what tell them apart. Any other
/// field can change between two pages of one read, and the row is still the one already listed. A
/// row with no usable ID is compared whole. `key` is the key of a member, in a list over a map's
/// members, and is the row's ID.
fn row_identity(list: &ListDef, row: &Row<'_>, context: &str) -> String {
    let value: &Value = &row.value;
    match row_id(list, row, context, &mut Warnings::new()) {
        Lookup::Known(id) => {
            let mut at_pointers: Vec<&Value> = list
                .filters
                .iter()
                .chain(list.except.iter())
                .map(|(pointer, _)| value.pointer(pointer).unwrap_or(&Value::Null))
                .collect();
            // In a list in groups, what an item kept of its group says which group it sat in: one
            // ID in two groups is two rows, however the list is filtered.
            at_pointers.extend(
                list.keep
                    .iter()
                    .map(|(name, _)| value.get(name).unwrap_or(&Value::Null)),
            );
            // In a list made for each value, what an item kept of the call it came from says which
            // call that was.
            if let Some(scope) = &list.scope {
                at_pointers.push(value.get(&scope.property).unwrap_or(&Value::Null));
            }
            format!("id:{}", json!([id, at_pointers]))
        }
        _ => format!("row:{}", json!([row.key, value])),
    }
}

/// The ID of a row: each piece of the list's `id`, in order, and several pieces joined by `/`
/// ("A list over a map's members" in `docs/13`). A piece is the key of the row's member, which is usable
/// when it has some text, or what is at a pointer in the row, which includes what the row kept of its
/// group. The row has no usable ID when any piece has none.
fn row_id(list: &ListDef, row: &Row<'_>, context: &str, warnings: &mut Warnings) -> Lookup<String> {
    let mut pieces: Vec<String> = Vec::new();
    for part in list.id.parts() {
        let piece = match part {
            // With `id: pieces` any text is a piece, and the key of a member too: the empty text, and
            // text of white space, are pieces like any other.
            IdPart::Key if list.pieces => match &row.key {
                Some(key) => Lookup::Known(key.clone()),
                None => Lookup::Unknown,
            },
            IdPart::Key => match &row.key {
                Some(key) if !key.trim().is_empty() => Lookup::Known(key.clone()),
                _ => Lookup::Unknown,
            },
            IdPart::Pointer(pointer) if list.pieces => {
                piece_text(&row.value, pointer, context, warnings)
            }
            IdPart::Pointer(pointer) => {
                Reader::new(&row.value, context.to_owned(), warnings).id(pointer)
            }
        };
        match piece {
            Lookup::Known(text) => pieces.push(text),
            Lookup::Absent => return Lookup::Absent,
            Lookup::Unknown => return Lookup::Unknown,
        }
    }
    Lookup::Known(join_pieces(&pieces, list.pieces))
}

/// One piece of an ID made of pieces (`id: pieces`, "An ID made of pieces" in `docs/13`), read from a row
/// at `pointer`: text is the piece, whatever it holds (empty text and white space included), and a whole
/// number is its digits. A field that is null, or missing from an object that is there, is the empty
/// text: Roblox leaves out what an entry has none of, an entry with no context among them. A field
/// whose parent is not there, or is not an object, is `Absent`, so that a response that changed shape is
/// not read as a row of empty pieces; anything else that is there is `Unknown`, with a warning.
fn piece_text(
    row: &Value,
    pointer: &str,
    context: &str,
    warnings: &mut Warnings,
) -> Lookup<String> {
    match row.pointer(pointer) {
        Some(Value::String(text)) => Lookup::Known(text.clone()),
        Some(Value::Number(number)) if number.is_i64() || number.is_u64() => {
            Lookup::Known(number.to_string())
        }
        Some(Value::Null) => Lookup::Known(String::new()),
        Some(other) => {
            warnings.push(Warning {
                context: context.to_owned(),
                pointer: pointer.to_owned(),
                expected: "text for a piece of the ID".to_owned(),
                found: describe_shape(other).to_owned(),
            });
            Lookup::Unknown
        }
        None => {
            let parent = pointer.rsplit_once('/').map_or("", |(parent, _)| parent);
            match row.pointer(parent) {
                Some(Value::Object(_)) => Lookup::Known(String::new()),
                _ => Lookup::Absent,
            }
        }
    }
}

/// One row of a page: the item, and, in a list over a map's members, the key of the member.
struct Row<'v> {
    key: Option<String>,
    value: Cow<'v, Value>,
}

/// The rows of one page of a list.
struct PageRows<'v> {
    rows: Vec<Row<'v>>,
    /// The first place where the page lacked a list: its own, or that of a group. A row missing from
    /// `rows` says something only when this is `None`. Roblox leaves an empty list out, so a list that
    /// is not there is no rows and proves nothing of any item.
    gap: Option<Gap>,
    /// What each group of the page keeps of itself (`list.keep`), for every group, an empty one included.
    groups: Vec<Vec<(String, Value)>>,
}

/// What a list found at one place that holds items: the array of them, or, in a list over a map's
/// members, the object whose members they are.
enum Held<'v> {
    /// The items, each with its key when it is a member.
    Items(Vec<(Option<String>, &'v Value)>),
    /// Nothing is there, or it is null: Roblox leaves an empty list out.
    Absent,
    /// Something else is there.
    Wrong,
}

/// The items `pointer` names inside `holder`: the elements of an array, or, with `id: $key`, the
/// members of an object ("A list over a map's members" in `docs/13`), in the order the response has
/// them.
fn items_at<'v>(
    list: &ListDef,
    holder: &'v Value,
    pointer: &str,
    context: String,
    warnings: &mut Warnings,
) -> Held<'v> {
    let mut reader = Reader::new(holder, context, warnings);
    if list.over_members() {
        return match reader.value(pointer) {
            Lookup::Known(Value::Object(members)) => Held::Items(
                members
                    .iter()
                    .map(|(key, member)| (Some(key.clone()), member))
                    .collect(),
            ),
            Lookup::Known(_) | Lookup::Unknown => Held::Wrong,
            Lookup::Absent => Held::Absent,
        };
    }
    match reader.array(pointer) {
        Lookup::Known(rows) => Held::Items(rows.iter().map(|row| (None, row)).collect()),
        Lookup::Absent => Held::Absent,
        Lookup::Unknown => Held::Wrong,
    }
}

/// What the items are, in words for an error: a list, or a map.
fn items_noun(list: &ListDef) -> &'static str {
    if list.over_members() { "map" } else { "list" }
}

/// The rows of one page: the items at `list.items`, or, in a list in groups ("A list in groups" in
/// `docs/13`), the items of each group in order, each with the members it keeps of its group. `Err`
/// says which list is there and is not a list: a list cannot be partial.
fn page_rows<'v>(
    list: &ListDef,
    (groups_pointer, items_pointer): (Option<&str>, &str),
    body: &'v Value,
    context: &str,
    warnings: &mut Warnings,
) -> Result<PageRows<'v>, String> {
    let noun = items_noun(list);
    let Some(groups_pointer) = groups_pointer else {
        return Ok(
            match items_at(list, body, items_pointer, context.to_owned(), warnings) {
                Held::Items(rows) => PageRows {
                    rows: rows
                        .into_iter()
                        .map(|(key, value)| Row {
                            key,
                            value: Cow::Borrowed(value),
                        })
                        .collect(),
                    gap: None,
                    groups: Vec::new(),
                },
                Held::Absent => PageRows {
                    rows: Vec::new(),
                    gap: Some(Gap {
                        pointer: items_pointer.to_owned(),
                        group: None,
                    }),
                    groups: Vec::new(),
                },
                Held::Wrong => {
                    return Err(format!("`{}` in the response is not a {noun}", list.items));
                }
            },
        );
    };
    let groups = match Reader::new(body, context.to_owned(), warnings).array(groups_pointer) {
        Lookup::Known(groups) => groups,
        Lookup::Absent => {
            return Ok(PageRows {
                rows: Vec::new(),
                gap: Some(Gap {
                    pointer: groups_pointer.to_owned(),
                    group: None,
                }),
                groups: Vec::new(),
            });
        }
        Lookup::Unknown => {
            return Err(format!("`{groups_pointer}` in the response is not a list"));
        }
    };
    let mut rows = Vec::new();
    let mut gap: Option<Gap> = None;
    let mut places: Vec<Vec<(String, Value)>> = Vec::new();
    for (index, group) in groups.iter().enumerate() {
        // A group is an object. One that is null, or anything else, could hold the items of the kind
        // and says nothing: the list fails, with the group's position, and is never partial.
        if !group.is_object() {
            return Err(format!(
                "group {} of the response is not an object (it is {})",
                index + 1,
                describe_shape(group)
            ));
        }
        // What the group keeps of itself, whether or not it holds an item: the place exists.
        places.push(
            list.keep
                .iter()
                .filter(|(_, pointer)| pointer != KEY_ID)
                .filter_map(|(name, pointer)| {
                    group
                        .pointer(pointer)
                        .map(|kept| (name.clone(), kept.clone()))
                })
                .collect(),
        );
        let here = format!("{context} group {}", index + 1);
        let items = match items_at(list, group, items_pointer, here, warnings) {
            Held::Items(items) => items,
            Held::Absent => {
                gap.get_or_insert_with(|| Gap {
                    pointer: items_pointer.to_owned(),
                    group: Some(index + 1),
                });
                continue;
            }
            Held::Wrong => {
                return Err(format!(
                    "`{}` in group {} of the response is not a {noun}",
                    list.items,
                    index + 1
                ));
            }
        };
        for (key, item) in items {
            let mut row = item.clone();
            if let Value::Object(members) = &mut row {
                for (name, pointer) in &list.keep {
                    // The key of the member the item is, kept as a field of it: a member that is not an
                    // object keeps nothing.
                    if pointer == KEY_ID {
                        if let Some(key) = &key {
                            members.insert(name.clone(), Value::String(key.clone()));
                        }
                    } else if let Some(kept) = group.pointer(pointer) {
                        members.insert(name.clone(), kept.clone());
                    }
                }
            }
            rows.push(Row {
                key,
                value: Cow::Owned(row),
            });
        }
    }
    Ok(PageRows {
        rows,
        gap,
        groups: places,
    })
}

/// What a value is, in a word, for a message: `null`, `text`, `a number`, `true or false`, `a list`.
fn describe_shape(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::String(_) => "text",
        Value::Number(_) => "a number",
        Value::Bool(_) => "true or false",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

/// As [`list_items`], and also what the unfiltered rows were and whether the read was complete.
///
/// A list ends at a missing, null or empty cursor. It also ends at a cursor that was already used
/// or returned in this read, but only if nothing new came with it and the pages since that cursor
/// was first followed include one with no rows: the list came round through its end. That is the
/// end actually seen live for Roblox's list of secrets. A server that ignores the cursor and
/// answers with a page it already gave comes round without an empty page, and calling its list whole
/// would be calling a short list whole, so that is a loop and the list fails.
pub async fn list_read<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    context: &ReadContext<'_>,
    ctx: &ContextRead,
    warnings: &mut Warnings,
) -> Result<ListRead, EngineError> {
    list_read_with(client, definition, context, ctx, warnings, false).await
}

/// As [`list_read`], except that in a list made for each value a value whose call fails does not fail the
/// list: it is left out of the items and named in [`ListRead::unlisted`] with why, and the values that
/// could be read are read. The caller judges each item by its own value ("A list made for each value" in
/// `docs/13`). A list that is made once fails as it does in [`list_read`].
pub async fn list_read_per_scope<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    context: &ReadContext<'_>,
    ctx: &ContextRead,
    warnings: &mut Warnings,
) -> Result<ListRead, EngineError> {
    list_read_with(client, definition, context, ctx, warnings, true).await
}

async fn list_read_with<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    context: &ReadContext<'_>,
    ctx: &ContextRead,
    warnings: &mut Warnings,
    per_scope: bool,
) -> Result<ListRead, EngineError> {
    let kind = definition.kind.clone();
    let list_error = |message: String| EngineError::List {
        kind: kind.clone(),
        message,
    };
    let Some(list) = &definition.list else {
        return Err(EngineError::Invalid {
            location: format!("{kind}.list"),
            message: "the definition has no list call".to_owned(),
        });
    };
    let param_context = ParamContext {
        experience_id: Some(context.experience_id),
        parent_id: context.parent_id,
        context: &ctx.values,
        ..ParamContext::default()
    };
    let base = resolve_params(&list.params, &param_context).map_err(list_error)?;
    let items_pointer = resolve_pointer(&list.items, &ctx.values).map_err(list_error)?;
    let groups_pointer = list
        .groups
        .as_deref()
        .map(|groups| resolve_pointer(groups, &ctx.values))
        .transpose()
        .map_err(list_error)?;
    // A filter that names a context value that cannot be read cannot be applied, so the list fails:
    // no item is taken to pass or to fail it.
    list_filters_resolve(list, &ctx.values).map_err(list_error)?;
    let prepared = Prepared {
        kind: &kind,
        list,
        items_pointer: &items_pointer,
        groups_pointer: groups_pointer.as_deref(),
        options: auth_for(list.anonymous),
        read_context: format!("list {kind}"),
        values: &ctx.values,
        page_limit: definition.observed.as_ref().map(|observed| observed.pages),
    };
    let Some(scope) = &list.scope else {
        return read_pages(client, &prepared, &base, None, warnings).await;
    };
    // A list made for each value: the call is made once for each, and what the calls list is one list.
    // Whoever reads it must have said which values, or a list of nothing would be taken for a whole one.
    let Some(values) = &ctx.scope else {
        return Err(list_error(format!(
            "this list is made for each `{}` the project names, and this read was not given them",
            scope.property
        )));
    };
    let mut merged = ListRead {
        items: Vec::new(),
        row_ids: Vec::new(),
        complete: true,
        items_whole: true,
        gap: None,
        unlisted: Vec::new(),
        groups: Vec::new(),
        shortfalls: Vec::new(),
    };
    for value in values {
        let mut params = base.clone();
        params.insert(scope.param.clone(), Value::String(value.clone()));
        let one = match read_pages(
            client,
            &prepared,
            &params,
            Some((&scope.property, value)),
            warnings,
        )
        .await
        {
            Ok(one) => one,
            Err(EngineError::List { message, .. }) if per_scope => {
                merged.complete = false;
                merged.unlisted.push((value.clone(), message));
                continue;
            }
            Err(EngineError::List { kind, message }) => {
                return Err(EngineError::List {
                    kind,
                    message: format!("{} `{value}`: {message}", scope.property),
                });
            }
            Err(other) => return Err(other),
        };
        merged.items.extend(one.items);
        merged.row_ids.extend(one.row_ids);
        merged.complete &= one.complete;
        merged.items_whole &= one.items_whole;
        merged.shortfalls.extend(one.shortfalls);
        if merged.gap.is_none() {
            merged.gap = one.gap;
        }
        for kept in one.groups {
            if !merged.groups.contains(&kept) {
                merged.groups.push(kept);
            }
        }
    }
    Ok(merged)
}

/// What every call of one list read shares: the definition's list, with its pointers and the context
/// resolved.
struct Prepared<'a> {
    kind: &'a str,
    list: &'a ListDef,
    items_pointer: &'a str,
    groups_pointer: Option<&'a str>,
    options: CallOptions,
    read_context: String,
    /// The most pages one call of the list reads (`observed.pages`); none for a list read to its end.
    page_limit: Option<usize>,
    values: &'a ContextValues,
}

/// Read the pages of one list call, from its first to its last. `base` is the call's parameters. In a
/// list made for each value, `scope_member` is the name and the value its items keep as a member.
async fn read_pages<T: Transport, C: Clock>(
    client: &Client<T, C>,
    prepared: &Prepared<'_>,
    base: &Map<String, Value>,
    scope_member: Option<(&str, &str)>,
    warnings: &mut Warnings,
) -> Result<ListRead, EngineError> {
    let Prepared {
        kind,
        list,
        items_pointer,
        groups_pointer,
        options,
        read_context,
        values,
        page_limit,
    } = prepared;
    let list: &ListDef = list;
    let list_error = |message: String| EngineError::List {
        kind: (*kind).to_owned(),
        message,
    };
    let read_context = read_context.clone();
    let mut items = Vec::new();
    let mut row_ids: Vec<String> = Vec::new();
    let mut complete = true;
    let mut items_whole = true;
    // Whether any row had no usable ID, but for a row a filter positively leaves out, which is not counted.
    let mut row_without_id = false;
    let mut gap: Option<Gap> = None;
    // What each group of a list in groups keeps of itself, for every page.
    let mut kept_groups: Vec<Vec<(String, Value)>> = Vec::new();
    let mut seen_cursors: BTreeSet<String> = BTreeSet::new();
    // For each cursor, how many pages had been read when it was first followed: the page it asked
    // for is the one at that number. With `page_was_empty`, this says whether the way round to a
    // cursor that comes back passed through an empty page.
    let mut followed_at: BTreeMap<String, usize> = BTreeMap::new();
    // Whether each page read so far had no rows (a missing list field counts: Roblox leaves an
    // empty list out).
    let mut page_was_empty: Vec<bool> = Vec::new();
    // What identifies every row so far (see `row_identity`), so that a row returned a second time
    // is not listed twice and a page of rows already listed is known to have brought nothing new.
    let mut seen_rows: BTreeSet<String> = BTreeSet::new();
    // The ID of every item listed, for a list in groups: an item belongs to one group.
    let mut listed_ids: BTreeSet<String> = BTreeSet::new();
    // What the read fell short of, for the value this read is for (`cut` when its pages ran out).
    let place = scope_member.map_or_else(String::new, |(_, value)| value.to_owned());
    let shortfalls =
        |row_without_id: bool, cut: bool, gap: &Option<Gap>, more: Option<Shortfall>| {
            let mut out = Vec::new();
            if row_without_id {
                out.push((place.clone(), Shortfall::RowWithoutId));
            }
            // A list field that is missing or null proves nothing of what it did not show: not an empty list.
            if let Some(gap) = gap {
                out.push((
                    place.clone(),
                    Shortfall::NoList {
                        pointer: gap.pointer.clone(),
                        group: gap.group,
                    },
                ));
            }
            if let (true, Some(limit)) = (cut, *page_limit) {
                out.push((place.clone(), Shortfall::PageLimit(limit)));
            }
            out.extend(more.map(|shortfall| (place.clone(), shortfall)));
            out
        };
    let mut cursor: Option<String> = None;
    // For a list that pages by offset: how many rows the pages before this one gave, and the total the first page
    // gave (every later page must give the same).
    let mut skip: u64 = 0;
    let mut total_seen: Option<u64> = None;
    for _ in 0..MAX_PAGES {
        let mut params: Map<String, Value> = base.clone();
        if let (Some(page), Some(cursor)) = (&list.page, &cursor) {
            params.insert(page.param.clone(), Value::String(cursor.clone()));
        }
        // A list that pages by offset asks for the page size every time and for the rows to skip from the second page.
        if let Some(offset) = &list.offset {
            params.insert(offset.size_param.clone(), Value::from(offset.size));
            if skip > 0 {
                params.insert(offset.param.clone(), Value::from(skip));
            }
        }
        // A list that is one page asks for its size, once.
        if let Some(one) = &list.one_page {
            params.insert(one.size_param.clone(), Value::from(one.size));
        }
        let outcome = client
            .call(&list.op, &params, CallBody::None, options)
            .await
            .map_err(|e| list_error(failure_reason(&e)))?;
        warnings.extend(outcome.warnings);
        let Some(body) = outcome.json else {
            return Err(list_error("the response was not JSON".to_owned()));
        };

        let mut page = page_rows(
            list,
            (*groups_pointer, items_pointer),
            &body,
            &read_context,
            warnings,
        )
        .map_err(list_error)?;
        kept_groups.extend(std::mem::take(&mut page.groups));
        // What an item of a list made for each value keeps of the call it came from: the value, as a
        // member named like the property, so that a piece of the ID and a property can read it.
        if let Some((name, value)) = scope_member {
            for row in &mut page.rows {
                if let Value::Object(members) = row.value.to_mut() {
                    members.insert(name.to_owned(), Value::String(value.to_owned()));
                }
            }
        }
        // Whether this page listed a row that was not already listed.
        let mut page_brought_something = false;
        page_was_empty.push(page.rows.is_empty());
        // A missing list field reads as no items, and proves nothing about any item.
        complete &= page.gap.is_none();
        if gap.is_none() {
            gap = page.gap.clone();
        }
        for row in &page.rows {
            let item: &Value = &row.value;
            if !seen_rows.insert(row_identity(list, row, &read_context)) {
                // The same row again: it is the item already listed.
                continue;
            }
            page_brought_something = true;
            let passes = list_item_matches(list, item, values).map_err(list_error)?;
            // A row that is not one of the kind's is read quietly: it matters only for
            // knowing whether the list shows an item to be gone.
            let mut scratch = Warnings::new();
            let sink = if passes { &mut *warnings } else { &mut scratch };
            let id = row_id(list, row, &read_context, sink);
            match id {
                Lookup::Known(id) => {
                    row_ids.push(id.clone());
                    if passes {
                        // One ID in two groups: rollout could not tell which an item is in, and
                        // what it sends names the group.
                        if list.groups.is_some() && !listed_ids.insert(id.clone()) {
                            return Err(list_error(format!(
                                "the ID `{id}` is listed in two groups of the response, and an item's ID must belong to one group: rollout cannot tell which one this item is in"
                            )));
                        }
                        items.push(LiveItem {
                            id,
                            item: item.clone(),
                        });
                    }
                }
                // A row a filter of the list positively leaves out (a `where` field that is there and differs, an `except`
                // field that is there and equals) is not one of this list's rows, so whether it has an ID is of no
                // account: it is not counted at all (the images among the videos of a media list). A row that fails the
                // filters only because a field is missing, null or not text is of unknown membership, and is handled as
                // before round 60: the read is not complete, with no warning.
                _ if !passes => {
                    if !list_item_left_out(list, item, values).map_err(list_error)? {
                        complete = false;
                        row_without_id = true;
                    }
                }
                _ => {
                    // Whether the row is the item asked about is not known.
                    complete = false;
                    row_without_id = true;
                    items_whole = false;
                    warnings.push(Warning {
                        context: read_context.clone(),
                        pointer: list.id.to_string(),
                        expected: "an item ID".to_owned(),
                        found: "no usable ID; the item was skipped".to_owned(),
                    });
                }
            }
        }

        // A list that is one page is whole when the page is not full: a page with as many rows as were asked for
        // may be followed by more, which this call cannot reach ("A list that is one page" in `docs/13`).
        if let Some(one) = &list.one_page {
            let rows = page.rows.len();
            let full = rows as u64 >= one.size;
            return Ok(ListRead {
                items,
                row_ids,
                complete: complete && !full,
                items_whole,
                gap: gap.clone(),
                unlisted: Vec::new(),
                groups: kept_groups,
                shortfalls: shortfalls(
                    row_without_id,
                    false,
                    &gap,
                    full.then_some(Shortfall::PageFull {
                        rows,
                        size: one.size,
                    }),
                ),
            });
        }
        // A list that pages by offset is whole only when the rows read reach the total its response gives
        // ("A list that pages by offset" in `docs/13`). Anything else that ends the read leaves the list not
        // whole: a page that is empty or short before the total, a page with no row not listed before, a total
        // that changed or that cannot be read.
        if let Some(offset) = &list.offset {
            let rows = page.rows.len() as u64;
            let read_so_far = seen_rows.len() as u64;
            let unproven = |why: String, complete_now: &mut bool| {
                *complete_now = false;
                Some(Shortfall::Unproven(why))
            };
            let mut why: Option<Shortfall> = None;
            match offset_total(&body, &offset.total) {
                Err(reason) => why = unproven(reason, &mut complete),
                Ok(total) if total_seen.is_some_and(|first| first != total) => {
                    why = unproven(
                        format!(
                            "the total at `{}` changed from {} to {total} between pages, so the rows read are not known to be the whole list",
                            offset.total,
                            total_seen.unwrap_or(0)
                        ),
                        &mut complete,
                    );
                }
                Ok(total) => {
                    total_seen = Some(total);
                    if read_so_far >= total {
                        return Ok(ListRead {
                            items,
                            row_ids,
                            complete,
                            items_whole,
                            gap: gap.clone(),
                            unlisted: Vec::new(),
                            groups: kept_groups,
                            shortfalls: shortfalls(row_without_id, false, &gap, None),
                        });
                    }
                    if rows == 0 || rows < offset.size {
                        why = unproven(
                            format!(
                                "a page of {rows} rows came before the total of {total} was reached ({read_so_far} read), so the server may give fewer rows a page than the {} asked for",
                                offset.size
                            ),
                            &mut complete,
                        );
                    } else if !page_brought_something {
                        // A full page of rows all listed before: a server that ignores the offset gives the first
                        // page again, and what is past it is not known.
                        why = unproven(
                            format!(
                                "the page at offset {skip} brought no row not listed before, with {read_so_far} of {total} read, so the list does not end where it can be seen"
                            ),
                            &mut complete,
                        );
                    }
                }
            }
            if why.is_some() {
                return Ok(ListRead {
                    items,
                    row_ids,
                    complete,
                    items_whole,
                    gap: gap.clone(),
                    unlisted: Vec::new(),
                    groups: kept_groups,
                    shortfalls: shortfalls(row_without_id, false, &gap, why),
                });
            }
            // An observed kind reads a bounded number of pages: the total is not reached, and more remain.
            if page_limit.is_some_and(|limit| page_was_empty.len() >= limit) {
                return Ok(ListRead {
                    items,
                    row_ids,
                    complete: false,
                    items_whole,
                    gap: gap.clone(),
                    unlisted: Vec::new(),
                    groups: kept_groups,
                    shortfalls: shortfalls(row_without_id, true, &gap, None),
                });
            }
            skip += rows;
            continue;
        }
        let Some(page) = &list.page else {
            return Ok(ListRead {
                items,
                row_ids,
                complete,
                items_whole,
                gap: gap.clone(),
                unlisted: Vec::new(),
                groups: kept_groups,
                shortfalls: shortfalls(row_without_id, false, &gap, None),
            });
        };
        // A missing or null cursor, or an empty one, is the end. A cursor of any other type is a
        // page that cannot be followed: ending the list there would report a short list as whole.
        let next = match body.pointer(&page.next) {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) if text.is_empty() => None,
            Some(Value::String(text)) => Some(text.clone()),
            Some(other) => {
                let mut found = other.to_string();
                if found.chars().count() > 60 {
                    found = found.chars().take(60).collect::<String>() + "...";
                }
                return Err(list_error(format!(
                    "the next-page cursor could not be read ({found} at `{}` is not text)",
                    page.next
                )));
            }
        };
        let Some(next) = next else {
            return Ok(ListRead {
                items,
                row_ids,
                complete,
                items_whole,
                gap: gap.clone(),
                unlisted: Vec::new(),
                groups: kept_groups,
                shortfalls: shortfalls(row_without_id, false, &gap, None),
            });
        };
        if !seen_cursors.insert(next.clone()) {
            // Asking again with a cursor already used or returned in this read can only return
            // what was already returned. When the page that brought such a cursor listed nothing
            // that was not already listed, and the way round to it passed through an empty page,
            // the list has been read to its end and has come round. Roblox's list of secrets goes
            // round: followed by hand on 2026-12-01, the page after the last is empty, and its
            // cursor leads back to the first page (with no secrets, every page is empty and has
            // the same cursor). Without an empty page it is not that: a server that ignores the
            // cursor answers with the first page again and the same cursor, and what is on the
            // pages it never gives is not known. A page that brought something new under a
            // cursor already seen is a loop with no end. A page that brought nothing under a
            // cursor not seen before is followed.
            if page_brought_something {
                return Err(list_error(CURSOR_BROUGHT_ROWS.to_owned()));
            }
            let from = followed_at.get(&next).copied().unwrap_or(0);
            let came_round_through_an_empty_page = page_was_empty
                .get(from..)
                .is_some_and(|pages| pages.iter().any(|empty| *empty));
            if !came_round_through_an_empty_page {
                return Err(list_error(CURSOR_NEVER_EMPTY.to_owned()));
            }
            return Ok(ListRead {
                items,
                row_ids,
                complete,
                items_whole,
                gap: gap.clone(),
                unlisted: Vec::new(),
                groups: kept_groups,
                shortfalls: shortfalls(row_without_id, false, &gap, None),
            });
        }
        // An observed kind reads a bounded number of pages: more remain, and the read says it is not whole.
        if page_limit.is_some_and(|limit| page_was_empty.len() >= limit) {
            return Ok(ListRead {
                items,
                row_ids,
                complete: false,
                items_whole,
                gap: gap.clone(),
                unlisted: Vec::new(),
                groups: kept_groups,
                shortfalls: shortfalls(row_without_id, true, &gap, None),
            });
        }
        followed_at.insert(next.clone(), page_was_empty.len());
        cursor = Some(next);
    }
    Err(list_error(format!("more than {MAX_PAGES} pages; stopped")))
}

/// The total number of rows a page of a list that pages by offset says the list has, at `pointer`: a whole number
/// of zero or more. `Err` says why there is none to use.
fn offset_total(body: &Value, pointer: &str) -> Result<u64, String> {
    match body.pointer(pointer) {
        None | Some(Value::Null) => Err(format!(
            "the response had no total at `{pointer}`, so the rows read are not known to be the whole list"
        )),
        Some(value) => value.as_u64().ok_or_else(|| {
            let mut found = value.to_string();
            if found.chars().count() > 40 {
                found = found.chars().take(40).collect::<String>() + "...";
            }
            format!(
                "the total at `{pointer}` ({found}) is not a whole number of zero or more, so the rows read are not known to be the whole list"
            )
        }),
    }
}

/// Call one named source and record what it returns, or why it failed, in `sources`. Returns the
/// HTTP status when Roblox answered with a failure, so a caller can tell a 404 from the rest.
async fn call_source<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    name: &str,
    param_context: &ParamContext<'_>,
    sources: &mut Sources,
    warnings: &mut Warnings,
) -> Option<u16> {
    let Some(source): Option<&SourceDef> = definition.source(name) else {
        sources.insert_failure(name, &format!("the definition has no source `{name}`"));
        return None;
    };
    let params = match resolve_params(&source.params, param_context) {
        Ok(params) => params,
        Err(reason) => {
            sources.insert_failure(name, &reason);
            return None;
        }
    };
    match client
        .call(
            &source.op,
            &params,
            CallBody::None,
            &auth_for(source.anonymous),
        )
        .await
    {
        Ok(outcome) => {
            warnings.extend(outcome.warnings);
            match outcome.json {
                Some(json) => sources.insert(name, json),
                None => sources.insert_failure(name, "the response was not JSON"),
            }
            None
        }
        Err(error) => {
            sources.insert_failure(name, &failure_reason(&error));
            match error {
                ClientError::Http { status, .. } => Some(status),
                _ => None,
            }
        }
    }
}

/// Call the named sources for one resource and collect what they return.
/// `item`, when given, is stored as the `item` source without a call.
/// A source that fails is recorded with `Sources::insert_failure`; this function itself does not fail.
///
/// `ctx` is the kind's context. A source it already holds is not called again, and a source whose
/// parameters need a context value that could not be read is recorded as failed with that reason,
/// without a call. The context values are attached to the result, so a pointer with a selection
/// step can be read from it.
#[allow(clippy::too_many_arguments)]
pub async fn read_sources<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    id: &str,
    context: &ReadContext<'_>,
    ctx: &ContextRead,
    item: Option<&Value>,
    names: &[String],
    warnings: &mut Warnings,
) -> Sources {
    read_sources_status(client, definition, id, context, ctx, item, names, warnings)
        .await
        .0
}

/// As `read_sources`, and also the HTTP status of every source whose call Roblox answered with a
/// failure.
#[allow(clippy::too_many_arguments)]
pub async fn read_sources_status<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    id: &str,
    context: &ReadContext<'_>,
    ctx: &ContextRead,
    item: Option<&Value>,
    names: &[String],
    warnings: &mut Warnings,
) -> (Sources, Vec<(String, u16)>) {
    let mut statuses = Vec::new();
    let mut sources = Sources::new();
    sources.set_context(ctx.values.clone());
    sources.set_item_id(id);
    if let Some(item) = item {
        sources.insert("item", item.clone());
    }
    let param_context = ParamContext {
        id: Some(id),
        experience_id: Some(context.experience_id),
        parent_id: context.parent_id,
        value: None,
        context: &ctx.values,
        fresh: &[],
    };
    for name in names {
        if name == "item" {
            continue;
        }
        // A context source takes no `$id` and no `$context`, so one response serves every item.
        if context_sources(definition).contains(name) && sources.copy_entry(&ctx.sources, name) {
            continue;
        }
        // A source that does not use `$id` answers the same for every item: the first item calls
        // it, and the others take what it returned.
        let shared = definition.source_is_shared(name);
        if shared && ctx.shared.serve(name, &mut sources, &mut statuses) {
            sources.mark_shared(name);
            continue;
        }
        let mut first = Warnings::new();
        let mut status = call_source(
            client,
            definition,
            name,
            &param_context,
            &mut sources,
            &mut first,
        )
        .await;
        judge_version(
            definition,
            name,
            id,
            &ctx.versions,
            &mut sources,
            &mut first,
        );
        // A 404 from a source with `absent-only-if` is believed only when the second call agrees (the repository's revision
        // list, for a config): otherwise the source is unreadable, and the item is held, not made ("An item that is never
        // gone" in `docs/13`).
        if status == Some(404) {
            status = judge_absence(client, definition, name, &param_context, &mut sources).await;
        }
        // A response with nothing at every pointer of `confirm-empty` is read once more after the wait, whichever read it
        // is, and the later read replaces it: one answer of that kind was seen live, once, and a read of any other kind
        // (a failure, a 404, one with a member) is as it is. What the first read warned of is dropped with it.
        let confirm = definition
            .source(name)
            .and_then(|source| source.confirm_empty.as_ref())
            .filter(|confirm| {
                sources
                    .get(name)
                    .is_some_and(|response| confirm.is_empty(response))
            });
        if let Some(confirm) = confirm {
            client.sleep(Duration::from_secs(confirm.after)).await;
            status = call_source(
                client,
                definition,
                name,
                &param_context,
                &mut sources,
                warnings,
            )
            .await;
            // The later read's own 404 is judged like any other 404 of the source: believed only when the second call agrees.
            if status == Some(404) {
                status =
                    judge_absence(client, definition, name, &param_context, &mut sources).await;
            }
            judge_version(definition, name, id, &ctx.versions, &mut sources, warnings);
        } else {
            warnings.extend(first);
        }
        if shared {
            ctx.shared.store(name, &sources, status);
            sources.mark_shared(name);
        }
        if let Some(status) = status {
            statuses.push((name.clone(), status));
        }
    }
    (sources, statuses)
}

/// What a 404 from the source `name` means when it has `absent-only-if`: the second call is made. The 404 stands (`Some(404)`)
/// when that call answers 404 or lists nothing; when it lists a member, or cannot be read, the source is recorded as
/// unreadable with the doubt, and no status is returned, so that nothing says the item is not there.
async fn judge_absence<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    name: &str,
    param_context: &ParamContext<'_>,
    sources: &mut Sources,
) -> Option<u16> {
    let Some(source) = definition.source(name) else {
        return Some(404);
    };
    let Some(absent) = &source.absent_only_if else {
        return Some(404);
    };
    let doubt = match resolve_params(&absent.params, param_context) {
        Err(reason) => AbsenceDoubt::Unreadable(reason),
        Ok(params) => match client
            .call(
                &absent.op,
                &params,
                CallBody::None,
                &auth_for(source.anonymous),
            )
            .await
        {
            Ok(outcome) => match outcome
                .json
                .as_ref()
                .map(|json| json.pointer(&absent.items))
            {
                None => AbsenceDoubt::Unreadable("the response was not JSON".to_owned()),
                Some(None | Some(Value::Null)) => return Some(404),
                Some(Some(Value::Array(list))) if list.is_empty() => return Some(404),
                Some(Some(Value::Array(_))) => AbsenceDoubt::Shown,
                Some(Some(_)) => AbsenceDoubt::Unreadable(format!(
                    "the response has no list at `{}`",
                    absent.items
                )),
            },
            Err(ClientError::Http { status: 404, .. }) => return Some(404),
            Err(error) => AbsenceDoubt::Unreadable(failure_reason(&error)),
        },
    };
    let reason = match &doubt {
        AbsenceDoubt::Shown => format!(
            "Roblox answered 404, but the response of {} shows an item",
            absent.op
        ),
        AbsenceDoubt::Unreadable(why) => format!(
            "Roblox answered 404, and {} could not be read ({why})",
            absent.op
        ),
    };
    sources.insert_failure(name, &reason);
    sources.doubt_absence(name, doubt);
    None
}

/// A response from a source with a `version-at` is read only if its version is no lower than one the run has seen for the
/// item, and is there once the run has seen one (a read that shows none, when the run has seen none, is read as it is):
/// otherwise it is recorded as a failure, so that every property it gives is unknown, with a warning.
fn judge_version(
    definition: &Definition,
    name: &str,
    id: &str,
    log: &VersionLog,
    sources: &mut Sources,
    warnings: &mut Warnings,
) {
    let Some(source) = definition.source(name) else {
        return;
    };
    let Some(pointer) = source.version_at.as_deref() else {
        return;
    };
    let Some(root) = sources.get(name) else {
        return;
    };
    let found = root.pointer(pointer).and_then(|value| {
        value.as_i64().or_else(|| {
            value
                .as_f64()
                .filter(|number| number.fract() == 0.0 && number.abs() < 9.0e15)
                .map(|number| number as i64)
        })
    });
    let key = VersionLog::key(&definition.kind, id, name);
    if let Err(reason) = log.judge(&key, found, pointer) {
        warnings.push(Warning {
            context: format!("{} {id}: {}", definition.kind, source.op),
            pointer: pointer.to_owned(),
            expected: "a version no lower than an earlier read's".to_owned(),
            found: reason.clone(),
        });
        sources.insert_failure(name, &reason);
    }
}

/// Read what a write's `$read` values name, afresh: each source is called once more for the item
/// (the response the plan read is not reused), and each value is taken from its response. A
/// source that fails, or a field that is missing or null, gives the reason in place of a value.
///
/// `ctx` holds the kind's context values; the sources it was read from are called again too.
pub async fn read_fresh<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    id: &str,
    context: &ReadContext<'_>,
    ctx: &ContextRead,
    reads: &[ReadRef],
    warnings: &mut Warnings,
) -> Vec<FreshValue> {
    if reads.is_empty() {
        return Vec::new();
    }
    let mut names: Vec<String> = Vec::new();
    for read in reads {
        if !names.contains(&read.source) {
            names.push(read.source.clone());
        }
    }
    let again = ContextRead {
        values: ctx.values.clone(),
        ..ContextRead::default()
    };
    let sources = read_sources(
        client, definition, id, context, &again, None, &names, warnings,
    )
    .await;
    reads
        .iter()
        .map(|read| FreshValue {
            source: read.source.clone(),
            pointer: read.pointer.clone(),
            value: fresh_from(&sources, read),
        })
        .collect()
}

/// Why a property's live value is unknown: a source that failed, or a context value that could
/// not be read, or a selection step that matched no element, or a `$id` that names no member of its
/// map (each said with what was looked for), or, failing those, the plain statement that it could
/// not be read.
pub(crate) fn unread_reason(property: &PropertyDef, sources: &Sources) -> String {
    const PLAIN: &str = "the live value could not be read";
    if let Some(reason) = read_failure(property, sources) {
        return reason;
    }
    let mut scratch = Warnings::new();
    for reference in property.read_refs() {
        // The item has no member in the map the pointer names it by.
        if let Some(detail) = member_miss(sources, reference) {
            return format!("{PLAIN}: {detail}");
        }
        let (Some(root), Ok(pointer)) = (
            sources.get(&reference.source),
            sources.resolve(&reference.pointer),
        ) else {
            continue;
        };
        if let Some(detail) = Reader::new(root, "", &mut scratch).selection_miss(&pointer) {
            return format!("{PLAIN}: {detail}");
        }
    }
    PLAIN.to_owned()
}

fn fresh_from(sources: &Sources, read: &ReadRef) -> Result<Value, String> {
    if let Some(reason) = sources.failure(&read.source) {
        return Err(reason.to_owned());
    }
    let Some(root) = sources.get(&read.source) else {
        return Err(format!("source `{}` was not read", read.source));
    };
    let mut scratch = Warnings::new();
    let mut reader = Reader::new(root, format!("read {}", read.source), &mut scratch);
    match reader.value(&read.pointer) {
        Lookup::Known(value) if !value.is_null() => Ok(value.clone()),
        Lookup::Known(_) => Err(format!("the field `{}` is null", read.pointer)),
        Lookup::Absent => {
            if reader.presence(&read.pointer) == Presence::Null {
                Err(format!("the field `{}` is null", read.pointer))
            } else if let Some(detail) = reader.selection_miss(&read.pointer) {
                Err(format!(
                    "the field `{}` is not in the response: {detail}",
                    read.pointer
                ))
            } else {
                Err(format!(
                    "the field `{}` is not in the response",
                    read.pointer
                ))
            }
        }
        Lookup::Unknown => Err(format!(
            "the response could not be read at `{}`",
            read.pointer
        )),
    }
}

#[cfg(test)]
mod tests;
