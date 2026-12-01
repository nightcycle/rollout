//! Runs a definition's `list` and `read` calls and collects what they return.
//!
//! Everything here is read-only: it only issues `GET`-style operations named by a definition.

use std::collections::BTreeSet;

use rollout_client::{AuthOverride, CallBody, CallOptions, Client, ClientError};
use rollout_http::{Clock, Transport};
use rollout_lenient::{Lookup, Reader, Warning, Warnings};
use rollout_resources::{Definition, ParamContext, Sources, resolve_params};
use serde_json::{Map, Value};

/// The most pages `list_items` follows before it gives up.
const MAX_PAGES: usize = 1_000;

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
}

/// Values the `$experience.id` and `$parent.id` expressions stand for.
#[derive(Debug, Clone, Copy)]
pub struct ReadContext<'a> {
    pub experience_id: &'a str,
    pub parent_id: Option<&'a str>,
}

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
                None => ItemRead::Missing("Roblox's list no longer has it".to_owned()),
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
    }
}

/// Every existing item of a kind, following pages until the cursor is absent or empty.
/// Stops with an error after 1,000 pages, or if a cursor repeats.
pub async fn list_items<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    context: &ReadContext<'_>,
    warnings: &mut Warnings,
) -> Result<Vec<LiveItem>, EngineError> {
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
        ..ParamContext::default()
    };
    let base = resolve_params(&list.params, &param_context).map_err(list_error)?;
    let options = auth_for(list.anonymous);
    let read_context = format!("list {kind}");

    let mut items = Vec::new();
    let mut seen_cursors: BTreeSet<String> = BTreeSet::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut params: Map<String, Value> = base.clone();
        if let (Some(page), Some(cursor)) = (&list.page, &cursor) {
            params.insert(page.param.clone(), Value::String(cursor.clone()));
        }
        let outcome = client
            .call(&list.op, &params, CallBody::None, &options)
            .await
            .map_err(|e| list_error(failure_reason(&e)))?;
        warnings.extend(outcome.warnings);
        let Some(body) = outcome.json else {
            return Err(list_error("the response was not JSON".to_owned()));
        };

        let array = Reader::new(&body, read_context.clone(), warnings).array(&list.items);
        let mut page_was_empty = true;
        match array {
            Lookup::Known(array) => {
                page_was_empty = array.is_empty();
                for item in array {
                    let id = Reader::new(item, read_context.clone(), warnings).id(&list.id);
                    match id {
                        Lookup::Known(id) => items.push(LiveItem {
                            id,
                            item: item.clone(),
                        }),
                        _ => warnings.push(Warning {
                            context: read_context.clone(),
                            pointer: list.id.clone(),
                            expected: "an item ID".to_owned(),
                            found: "no usable ID; the item was skipped".to_owned(),
                        }),
                    }
                }
            }
            Lookup::Absent => {}
            Lookup::Unknown => {
                return Err(list_error(format!(
                    "`{}` in the response is not a list",
                    list.items
                )));
            }
        }

        let Some(page) = &list.page else {
            return Ok(items);
        };
        let next = Reader::new(&body, read_context.clone(), warnings)
            .string(&page.next)
            .known()
            .filter(|c| !c.is_empty());
        let Some(next) = next else {
            return Ok(items);
        };
        if !seen_cursors.insert(next.clone()) {
            // Some lists hand back a cursor even on their last page, and the same one again
            // when it is followed: the secrets list answers `"nextPageCursor": "n"` with no
            // items. An empty page at a cursor already seen is the end. A page with items at
            // one is a loop.
            if page_was_empty {
                return Ok(items);
            }
            return Err(list_error(format!(
                "the page cursor `{next}` came back twice"
            )));
        }
        cursor = Some(next);
    }
    Err(list_error(format!("more than {MAX_PAGES} pages; stopped")))
}

/// Call the named sources for one resource and collect what they return.
/// `item`, when given, is stored as the `item` source without a call.
/// A source that fails is recorded with `Sources::insert_failure`; this function itself does not fail.
#[allow(clippy::too_many_arguments)]
pub async fn read_sources<T: Transport, C: Clock>(
    client: &Client<T, C>,
    definition: &Definition,
    id: &str,
    context: &ReadContext<'_>,
    item: Option<&Value>,
    names: &[String],
    warnings: &mut Warnings,
) -> Sources {
    let mut sources = Sources::new();
    if let Some(item) = item {
        sources.insert("item", item.clone());
    }
    let param_context = ParamContext {
        id: Some(id),
        experience_id: Some(context.experience_id),
        parent_id: context.parent_id,
        value: None,
    };
    for name in names {
        if name == "item" {
            continue;
        }
        let Some(source) = definition.source(name) else {
            sources.insert_failure(name, &format!("the definition has no source `{name}`"));
            continue;
        };
        let params = match resolve_params(&source.params, &param_context) {
            Ok(params) => params,
            Err(reason) => {
                sources.insert_failure(name, &reason);
                continue;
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
            }
            Err(error) => sources.insert_failure(name, &failure_reason(&error)),
        }
    }
    sources
}

#[cfg(test)]
mod tests;
