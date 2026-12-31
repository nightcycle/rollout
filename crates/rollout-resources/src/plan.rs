//! Which calls an apply would make. Pure: no I/O, and file contents are not read.

use rbx_web::lenient::{Lookup, Reader, Warnings};
use serde_json::{Map, Value};

use crate::chunked::{ChunkedCall, ChunkedDef};
use crate::definition::{
    AsList, Definition, ParamValue, PropertyDef, PropertyKind, ReadRef, Translate,
};
use crate::helpers::{FreshValue, ParamContext, fresh_value, resolve_params};
use crate::writes::{
    BodyKind, Done, FixedValue, NothingToPublish, RemoveDef, TargetDef, ThenDef, UnknownWhen,
    WHOLE_BODY, WaitDef, WriteRef, is_position, segments,
};

/// One call an apply would make.
#[derive(Debug, Clone, PartialEq)]
pub struct WriteCall {
    /// `create`, or an update target's name.
    pub target: String,
    pub op: String,
    /// Resolved parameters, including the mask parameter when there is one.
    pub params: Map<String, Value>,
    pub body: WriteBody,
    /// The properties this call writes, in definition order.
    pub properties: Vec<String>,
    pub costs_robux: bool,
    /// The call commits money: its target says so (`spends-money`), or it carries a property marked
    /// `money`. Apply makes it only with `--allow-spending`.
    pub spends_money: bool,
    /// Pointer, in the JSON body, to the field a `$idempotency` value fills. The body has the field,
    /// empty: the engine makes the key from the rest of the body and puts it there
    /// ([`WriteCall::set_idempotency_key`]).
    pub idempotency: Option<String>,
    pub id_pointer: Option<String>,
    /// The ID the new item has, when the create says it from the project's values (`id: [$property...]`):
    /// those values joined by `/`, which the answer does not have to give.
    pub new_id: Option<String>,
    pub identity_pointer: Option<String>,
    /// How to wait for the operation this call starts, with its parameters resolved.
    pub wait: Option<WaitCall>,
    /// The call to make straight after this one, with everything resolved that can be before this
    /// call has been made. See `finish_then`.
    pub then: Option<ThenCall>,
    /// Pointer, in the response, to a failure the call reports inside a success (see
    /// `reported_failure`).
    /// The target has a `mask`: the top level of what it describes is not checked for the fields
    /// Roblox requires (see `missing_required`).
    pub masked: bool,
    pub failed: Option<String>,
    /// As `TargetDef::judged_by_read`.
    pub judged_by_read: bool,
    /// For each file property this call writes that says which extensions it accepts (`content-types`): the property
    /// and its extension-to-content-type map. A file of a property listed here is sent with the type the map gives
    /// its extension, and with none else; any other property's file keeps the type its extension usually has.
    pub content_types: Vec<(String, Vec<(String, String)>)>,
    /// The chunked form of this call ("A file sent in chunks" in `docs/13`): the target says that a file above a size goes
    /// through the five calls of a multipart upload, and this is everything those calls need from the call. The engine
    /// decides, from the file's size, which form is sent.
    pub chunked: Option<ChunkedCall>,
}

impl WriteCall {
    /// The content type to send for `property`'s file `file_name`: `Ok(None)` when the property names no types, and
    /// `Err` (the accepted extensions) when it does and the file's extension is not among them.
    pub fn content_type_of(
        &self,
        property: &str,
        file_name: &str,
    ) -> Result<Option<String>, String> {
        let Some((_, accepted)) = self.content_types.iter().find(|(p, _)| p == property) else {
            return Ok(None);
        };
        let extension = std::path::Path::new(file_name)
            .extension()
            .and_then(std::ffi::OsStr::to_str)
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        match accepted.iter().find(|(e, _)| *e == extension) {
            Some((_, content_type)) => Ok(Some(content_type.clone())),
            None => Err(accepted_extensions(accepted)),
        }
    }

    /// Put the key `$idempotency` stands for at the field the call set aside for it. `Err` when the
    /// call has no such field, or its body is not JSON.
    pub fn set_idempotency_key(&mut self, key: &str) -> Result<(), String> {
        let Some(pointer) = &self.idempotency else {
            return Err(format!("`{}` has no field for an idempotency key", self.op));
        };
        let WriteBody::Json(body) = &mut self.body else {
            return Err(format!(
                "the body of `{}` is not JSON, so it has no field for an idempotency key",
                self.op
            ));
        };
        match body.pointer_mut(pointer) {
            Some(slot) => {
                *slot = Value::String(key.to_owned());
                Ok(())
            }
            None => Err(format!(
                "the body of `{}` has no `{pointer}` to put the idempotency key in",
                self.op
            )),
        }
    }
}

/// A follow-up call, as far as it can be resolved before the call it follows has been made
/// ("A follow-up call" in `docs/13`). The values that come from that call's response, and the
/// fresh reads that must happen between the two, are left for `finish_then`.
#[derive(Debug, Clone, PartialEq)]
pub struct ThenCall {
    /// The name of the target it follows, such as `main` or `create`.
    pub after_target: String,
    /// The operation of the call it follows.
    pub after_op: String,
    pub op: String,
    /// The parameters that were already resolved.
    pub params: Map<String, Value>,
    /// The parameters that wait for the response or a fresh read (`$response`, `$read`), in file
    /// order.
    pub late_params: Vec<(String, ParamValue)>,
    /// `Json` or `None`.
    pub body: BodyKind,
    /// The body fields, in file order.
    pub fixed: Vec<(String, ThenField)>,
    /// As `WriteCall::failed`, for the follow-up call.
    pub failed: Option<String>,
    /// What a refusal of the call with a given status and code means ("A publish with nothing to publish" in `docs/13`).
    pub nothing_to_publish: Option<NothingToPublishCall>,
}

/// `NothingToPublish` with the reset call's parameters resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct NothingToPublishCall {
    pub status: u16,
    pub code: String,
    pub text: String,
    /// The call that resets the draft, when the definition names one.
    pub reset: Option<ResetCall>,
}

/// The call that resets a draft, as far as it can be resolved before the call that made the draft has answered: its
/// body quotes a value from that answer.
#[derive(Debug, Clone, PartialEq)]
pub struct ResetCall {
    pub op: String,
    pub params: Map<String, Value>,
    pub body: BodyKind,
    /// The body fields, in file order.
    pub fixed: Vec<(String, ThenField)>,
}

impl ThenCall {
    /// Whether a failure of this call (the status, and the text of the error it was reported with) is the refusal
    /// `nothing-to-publish` names: the status is the one named, and the body has a `"code"` member with the code.
    pub fn refused_with_nothing_to_publish(&self, status: Option<u16>, message: &str) -> bool {
        let Some(nothing) = &self.nothing_to_publish else {
            return false;
        };
        status == Some(nothing.status) && has_code_member(message, &nothing.code)
    }

    /// The call that resets the draft after a publish that had nothing to publish. `response` is the response of the
    /// call that made the draft (after its `wait`): the body quotes the draft's hash from it, as the draft is still the
    /// one that call made. `None` when the definition names no reset; `Err` when the hash is not in the response, so
    /// that nothing is sent for a draft that might be another.
    pub fn reset_call(&self, response: &Value) -> Option<Result<WriteCall, String>> {
        let reset = self.nothing_to_publish.as_ref()?.reset.as_ref()?;
        Some(self.finish_reset(reset, response))
    }

    fn finish_reset(&self, reset: &ResetCall, response: &Value) -> Result<WriteCall, String> {
        let here = format!("reset `{}`", reset.op);
        let body = match reset.body {
            BodyKind::Json => {
                let mut root = Doc::new();
                for (pointer, field) in &reset.fixed {
                    let value = match field {
                        ThenField::Ready(value) => value.clone(),
                        ThenField::Late(late) => late_value(self, &late.value, response, &[])
                            .map_err(|e| format!("{here}: {e}"))?,
                    };
                    root.set(pointer, value)
                        .map_err(|e| format!("{here}: {e}"))?;
                }
                WriteBody::Json(root.finish().map_err(|e| format!("{here}: {e}"))?)
            }
            _ => WriteBody::None,
        };
        Ok(WriteCall {
            target: format!("{}.then.reset", self.after_target),
            op: reset.op.clone(),
            params: reset.params.clone(),
            body,
            properties: Vec::new(),
            costs_robux: false,
            spends_money: false,
            idempotency: None,
            id_pointer: None,
            new_id: None,
            identity_pointer: None,
            wait: None,
            then: None,
            failed: None,
            judged_by_read: false,
            masked: false,
            content_types: Vec::new(),
            chunked: None,
        })
    }
}

/// Whether `text` has a JSON `"code": "<code>"` member: a refusal's body arrives in the error text as Roblox sent it,
/// possibly cut short, so it is searched and not parsed.
fn has_code_member(text: &str, code: &str) -> bool {
    let mut rest = text;
    while let Some(at) = rest.find("\"code\"") {
        rest = &rest[at + "\"code\"".len()..];
        let after = rest.trim_start();
        if let Some(value) = after.strip_prefix(':') {
            let value = value.trim_start();
            if let Some(inner) = value.strip_prefix('"')
                && inner.strip_prefix(code).is_some_and(|r| r.starts_with('"'))
            {
                return true;
            }
        }
    }
    false
}

/// One body field of a follow-up call.
#[derive(Debug, Clone, PartialEq)]
pub enum ThenField {
    /// Resolved already.
    Ready(Value),
    /// Waits for the response of the first call or for a fresh read.
    Late(FixedValue),
}

/// How to wait for the operation a write call started ("Waiting for an operation" in `docs/13`).
#[derive(Debug, Clone, PartialEq)]
pub struct WaitCall {
    /// The operation that reports progress. A GET.
    pub op: String,
    /// Its resolved parameters, except the one that takes the operation's ID.
    pub params: Map<String, Value>,
    /// Pointer, in the write's response, to the operation's ID.
    pub operation: String,
    /// The parameter of `op` that takes that ID.
    pub param: String,
    /// How the poll says the operation has finished.
    pub done: Done,
    /// Pointer to the reason, when the operation finished by failing.
    pub failed: Option<String>,
    /// The failures of the operation whose outcome is not known (`unknown-when` in `docs/13`).
    pub unknown_when: Option<UnknownWhen>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WriteBody {
    None,
    Json(Value),
    Multipart {
        fields: Vec<(String, String)>,
        files: Vec<FilePart>,
    },
    Raw {
        property: String,
        path: String,
    },
}

/// A file in a multipart form. `path` is the property's value: reading it is the engine's job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePart {
    pub field: String,
    pub property: String,
    pub path: String,
}

/// The value as the API spells it: an enum's `wire` value; everything else unchanged.
pub fn wire_value(property: &PropertyDef, canonical: &Value) -> Value {
    if let PropertyKind::Enum { values } = &property.kind
        && let Value::String(name) = canonical
        && let Some(found) = values.iter().find(|v| v.name == *name)
    {
        return Value::String(found.wire.clone());
    }
    canonical.clone()
}

/// Which entries of a map kept as a list a call carries ("Taking entries away in a call of their own" in
/// `docs/13`): all of them, only the ones that set a text, or only the ones taken away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Carried {
    All,
    Sets,
    Deletions,
}

/// The value as a body takes it: `wire_value`, and a map that Roblox keeps as a list of objects
/// (`as-list`, "A map kept as a list" in `docs/13`) written as that list. `create` says the call makes
/// a new item, which has nothing to take away: an entry set to `null` is left out of it. `target` is the
/// call: when the property's `as-list` names a call for the entries it takes away (`delete-in`), that call
/// carries only those, and the others carry only the entries that set a text. `None` when the call has
/// nothing of this property to carry then.
fn body_value(
    property: &PropertyDef,
    canonical: &Value,
    (create, whole): (bool, bool),
    target: &str,
) -> Option<Value> {
    if let (Some(form), Value::Object(map)) = (&property.as_list, canonical) {
        let carried = match form.delete_in.as_deref() {
            Some(apart) if !create && apart == target => Carried::Deletions,
            Some(_) if !create && form.deletes() => Carried::Sets,
            _ => Carried::All,
        };
        let list = list_of_entries(form, map, create, carried);
        return match (carried, &list) {
            (Carried::All, _) => Some(list),
            (_, Value::Array(items)) if items.is_empty() => None,
            _ => Some(list),
        };
    }
    // A call that replaces the whole item sends the whole map, and a member the property reads as unset when it is
    // `null` (`unset-is`) is one the item does not have: it is left out, and the call takes it away by lacking it, not by
    // naming it ("Empty values Roblox adds" in `docs/13`). A call that changes only some members names it `null`.
    if (create || whole)
        && property.unset_is.iter().any(Value::is_null)
        && let Value::Object(map) = canonical
    {
        let kept: Map<String, Value> = map
            .iter()
            .filter(|(_, member)| !member.is_null())
            .map(|(key, member)| (key.clone(), member.clone()))
            .collect();
        return Some(wire_value(property, &Value::Object(kept)));
    }
    Some(wire_value(property, canonical))
}

/// A map as a list of objects: for each entry an object with the key and the text at the pointers
/// `form` gives, in the order of the map. An entry set to `null` is an object with the key and the flag
/// that takes the entry away, and is left out when the call is a create or the property has no flag.
/// `carried` leaves out the entries the call does not carry.
fn list_of_entries(
    form: &AsList,
    map: &Map<String, Value>,
    create: bool,
    carried: Carried,
) -> Value {
    let mut items = Vec::with_capacity(map.len());
    for (key, entry) in map {
        let taken_away = matches!(entry, Value::Null)
            || matches!(entry, Value::Object(held) if held_text(held).is_some());
        match carried {
            Carried::Sets if taken_away => continue,
            Carried::Deletions if !taken_away => continue,
            _ => {}
        }
        let mut object = Doc::new();
        let put = |object: &mut Doc, pointer: &str, value: Value| object.set_named(pointer, value);
        let written = match (entry, &form.delete) {
            (Value::Null, _) if create => continue,
            (Value::Null, None) => continue,
            (Value::Null, Some(flag)) => put(&mut object, &form.key, Value::String(key.clone()))
                .and_then(|()| put(&mut object, flag, Value::Bool(true))),
            // A deletion that carries the text Roblox has: the flag goes beside the text.
            (Value::Object(held), Some(flag)) if held_text(held).is_some() => {
                let text = held_text(held).unwrap_or_default();
                put(&mut object, &form.key, Value::String(key.clone()))
                    .and_then(|()| put(&mut object, &form.value, Value::String(text.to_owned())))
                    .and_then(|()| put(&mut object, flag, Value::Bool(true)))
            }
            (Value::Object(_), _) => continue,
            (text, _) => put(&mut object, &form.key, Value::String(key.clone()))
                .and_then(|()| put(&mut object, &form.value, text.clone())),
        };
        // The pointers were checked when the definition was loaded, so they do not clash.
        if written.is_ok()
            && let Ok(done) = object.finish()
        {
            items.push(done);
        }
    }
    Value::Array(items)
}

/// The member that marks an entry of a map kept as a list as a deletion that carries the text Roblox has
/// ("A map kept as a list" in `docs/13`). It exists only between `carry_held_text` and the body: what the
/// project writes, and what a plan shows, is `null`.
const HELD_MEMBER: &str = "delete";

fn held_text(held: &Map<String, Value>) -> Option<&str> {
    match (held.len(), held.get(HELD_MEMBER)) {
        (1, Some(Value::String(text))) => Some(text),
        _ => None,
    }
}

/// Give each deletion in a map kept as a list the text Roblox has for its key, as the plan read it
/// (`held` is the live map of each property, by name), so that the body sends the text beside the flag:
/// Roblox refused a translation's deletion without it (`docs/09-verification.md`, 2026-12-03). An entry
/// Roblox has no text for stays a plain deletion. Only a property whose `as-list` has a flag is changed.
pub fn carry_held_text(
    definition: &Definition,
    values: &mut [(String, Value)],
    held: &[(String, Value)],
) {
    for (name, value) in values.iter_mut() {
        let Some(property) = definition.property(name) else {
            continue;
        };
        if !property.as_list.as_ref().is_some_and(AsList::deletes) {
            continue;
        }
        let (Value::Object(map), Some((_, Value::Object(live)))) =
            (&mut *value, held.iter().find(|(n, _)| n == name))
        else {
            continue;
        };
        for (key, entry) in map.iter_mut() {
            if let (Value::Null, Some(Value::String(text))) = (&*entry, live.get(key)) {
                let mut marked = Map::new();
                marked.insert(HELD_MEMBER.to_owned(), Value::String(text.clone()));
                *entry = Value::Object(marked);
            }
        }
    }
}

/// One value to put in a body.
#[derive(Clone)]
struct Entry<'a> {
    property: &'a str,
    definition: &'a PropertyDef,
    pointer: &'a str,
    /// Already in wire form; for a flag member, the boolean.
    value: Value,
    /// Writing this value commits money: the property is marked `money`, and (for a list of values)
    /// the project's value is one of them.
    commits_money: bool,
}

/// The most positions a list in a body may have.
const LIST_LIMIT: usize = 10_000;

/// A JSON body, or a JSON document in a form field, built from pointers. A segment that is a
/// position makes a list ("Lists in a body" in `docs/13`).
struct Doc {
    root: Value,
    /// Positions of a list that were skipped over and not written (yet): a hole if still here at
    /// the end.
    holes: Vec<Vec<String>>,
    /// Every pointer written, with its segments, to name the other side of a clash.
    written: Vec<(String, Vec<String>)>,
}

fn pointer_of(path: &[String]) -> String {
    path.iter()
        .map(|s| format!("/{}", s.replace('~', "~0").replace('/', "~1")))
        .collect()
}

impl Doc {
    fn new() -> Self {
        Self {
            root: Value::Object(Map::new()),
            holes: Vec::new(),
            written: Vec::new(),
        }
    }

    /// Put a value at a pointer, creating parents as needed.
    fn set(&mut self, pointer: &str, value: Value) -> Result<(), String> {
        self.set_path(pointer, &segments(pointer), value, true)
    }

    /// As `set`, with no segment taken for a position.
    fn set_named(&mut self, pointer: &str, value: Value) -> Result<(), String> {
        self.set_path(pointer, &segments(pointer), value, false)
    }

    /// Make sure there is a list at a path: an empty one when nothing has been put there. A list
    /// whose elements were all left out is sent empty.
    fn ensure_list(&mut self, path: &[String]) -> Result<(), String> {
        let mut current = Some(&self.root);
        for segment in path {
            current = match current {
                Some(Value::Object(map)) => map.get(segment),
                Some(Value::Array(items)) if is_position(segment) => {
                    segment.parse::<usize>().ok().and_then(|i| items.get(i))
                }
                _ => None,
            };
        }
        let present = match current {
            Some(Value::Object(map)) => !map.is_empty(),
            Some(Value::Null) | None => false,
            Some(_) => true,
        };
        if present {
            return Ok(());
        }
        self.set_path(&pointer_of(path), path, Value::Array(Vec::new()), true)
    }

    /// Put a value at a path of already unescaped segments. `label` is the pointer it came from,
    /// for messages.
    fn set_path(
        &mut self,
        label: &str,
        path: &[String],
        value: Value,
        positions: bool,
    ) -> Result<(), String> {
        let clash = |written: &[(String, Vec<String>)], at: usize| -> String {
            let other = written.iter().find(|(_, earlier)| {
                earlier.len() > at
                    && earlier[..at] == path[..at]
                    && is_position(&earlier[at]) != (positions && is_position(&path[at]))
            });
            match other {
                Some((pointer, _)) => format!(
                    "`{label}` and `{pointer}` cannot both be written: at the same place in the body one names a field and the other a position in a list"
                ),
                None => format!(
                    "`{label}` cannot be written: `{}` already holds a value of another kind",
                    pointer_of(&path[..at])
                ),
            }
        };
        let mut current = &mut self.root;
        for (at, segment) in path.iter().enumerate() {
            if positions && is_position(segment) {
                let index = segment
                    .parse::<usize>()
                    .ok()
                    .filter(|i| *i < LIST_LIMIT)
                    .ok_or_else(|| {
                        format!(
                            "`{label}`: position {segment} is beyond the {LIST_LIMIT} a list may hold"
                        )
                    })?;
                match &mut *current {
                    Value::Array(_) => {}
                    Value::Object(map) if !map.is_empty() => {
                        return Err(clash(&self.written, at));
                    }
                    _ => *current = Value::Array(Vec::new()),
                }
                let Value::Array(items) = current else {
                    return Err(clash(&self.written, at));
                };
                while items.len() < index {
                    let mut hole = path[..at].to_vec();
                    hole.push(items.len().to_string());
                    self.holes.push(hole);
                    items.push(Value::Null);
                }
                if items.len() == index {
                    items.push(Value::Null);
                }
                self.holes.retain(|hole| hole[..] != path[..=at]);
                current = &mut items[index];
            } else {
                match &mut *current {
                    Value::Object(_) => {}
                    Value::Array(_) => return Err(clash(&self.written, at)),
                    _ => *current = Value::Object(Map::new()),
                }
                let Value::Object(map) = current else {
                    return Err(clash(&self.written, at));
                };
                current = map.entry(segment.clone()).or_insert(Value::Null);
            }
        }
        *current = value;
        self.holes.retain(|hole| !hole.starts_with(path));
        self.written.push((label.to_owned(), path.to_vec()));
        Ok(())
    }

    /// The finished value, unless a list has a hole.
    fn finish(self) -> Result<Value, String> {
        if let Some(hole) = self.holes.first() {
            let position = hole.last().cloned().unwrap_or_default();
            let list = pointer_of(&hole[..hole.len().saturating_sub(1)]);
            let list = if list.is_empty() {
                "the body".to_owned()
            } else {
                format!("the list `{list}`")
            };
            return Err(format!(
                "{list} has a hole: position {position} is not written, but a later position is"
            ));
        }
        Ok(self.root)
    }
}

/// Which elements of a list in a body are left out of one call, and where the later elements of
/// that list move to ("Lists in a body" in `docs/13`).
///
/// An element is a pointer up to and including a position. One that at least one property of the
/// definition writes into, for this target, is a change: it is sent only when the call writes at
/// least one of those properties. The decision is made from the positions as the definition writes
/// them, before any element moves. All paths are unescaped segments; the first `skip` segments of
/// a path are never a position (the form field's name, in a form).
struct Shape {
    skip: usize,
    /// The elements left out, as the paths they have in the definition.
    dropped: Vec<Vec<String>>,
}

/// A list with a position that nothing in the definition writes, below one that is sent.
struct Hole {
    /// The path of the list, as the definition writes it.
    list: Vec<String>,
    position: usize,
}

impl Hole {
    /// The message, with the list named relative to a body that starts after `skip` segments.
    fn message(&self, skip: usize) -> String {
        let list = pointer_of(self.list.get(skip..).unwrap_or_default());
        let list = if list.is_empty() {
            "the body".to_owned()
        } else {
            format!("the list `{list}`")
        };
        format!(
            "{list} has a hole: position {} is not written, but a later position is",
            self.position
        )
    }
}

/// The elements a path goes through: each prefix that ends in a position.
fn element_prefixes(path: &[String], skip: usize) -> impl Iterator<Item = &[String]> {
    (skip..path.len())
        .filter(move |i| is_position(&path[*i]))
        .map(move |i| &path[..=i])
}

impl Shape {
    /// `writers` are the pointers every property of the definition writes for the target,
    /// `fixed` its `fixed` pointers and `written` the pointers this call writes properties to.
    fn new(
        skip: usize,
        writers: &[Vec<String>],
        fixed: &[Vec<String>],
        written: &[Vec<String>],
    ) -> Result<Self, Hole> {
        let mut dropped: Vec<Vec<String>> = Vec::new();
        for path in writers {
            for element in element_prefixes(path, skip) {
                let sent = written.iter().any(|w| w.starts_with(element));
                if !sent && !dropped.iter().any(|d| d == element) {
                    dropped.push(element.to_vec());
                }
            }
        }
        let shape = Self { skip, dropped };
        shape.check_holes(writers, fixed, written)?;
        Ok(shape)
    }

    /// The lists that lost an element and are still sent, as the definition writes their paths.
    /// One whose every element was left out must still be sent, empty.
    fn lists(&self) -> Vec<Vec<String>> {
        let mut out: Vec<Vec<String>> = Vec::new();
        for dropped in &self.dropped {
            let list = &dropped[..dropped.len().saturating_sub(1)];
            if self.keeps(list) && !out.iter().any(|o| o == list) {
                out.push(list.to_vec());
            }
        }
        out
    }

    /// Whether a path is sent: no element it goes through is left out.
    fn keeps(&self, path: &[String]) -> bool {
        !self.dropped.iter().any(|d| path.starts_with(d))
    }

    /// The path the doc puts a value at: every position lowered by the number of elements left out
    /// below it in the same list.
    fn remap(&self, path: &[String]) -> Vec<String> {
        let mut out = path.to_vec();
        for (at, segment) in path.iter().enumerate().skip(self.skip) {
            if !is_position(segment) {
                continue;
            }
            let Ok(index) = segment.parse::<usize>() else {
                continue;
            };
            let below = self
                .dropped
                .iter()
                .filter(|d| {
                    d.len() == at + 1
                        && d[..at] == path[..at]
                        && d[at].parse::<usize>().is_ok_and(|other| other < index)
                })
                .count();
            out[at] = (index - below).to_string();
        }
        out
    }

    /// A position below the highest one sent that nothing in the definition writes is a hole. The
    /// check is made on the positions as written, so closing a gap left by an element that was
    /// left out cannot hide one.
    fn check_holes(
        &self,
        writers: &[Vec<String>],
        fixed: &[Vec<String>],
        written: &[Vec<String>],
    ) -> Result<(), Hole> {
        let positions = |paths: Vec<&Vec<String>>| {
            let mut lists: Vec<(Vec<String>, Vec<usize>)> = Vec::new();
            for path in paths {
                for element in element_prefixes(path, self.skip) {
                    let Some((last, list)) = element.split_last() else {
                        continue;
                    };
                    let Ok(position) = last.parse::<usize>() else {
                        continue;
                    };
                    match lists.iter_mut().find(|(l, _)| l == list) {
                        Some((_, found)) => found.push(position),
                        None => lists.push((list.to_vec(), vec![position])),
                    }
                }
            }
            lists
        };
        let defined = positions(writers.iter().chain(fixed.iter()).collect());
        let sent = positions(
            written
                .iter()
                .chain(fixed.iter().filter(|p| self.keeps(p)))
                .collect(),
        );
        for (list, found) in &sent {
            let Some(highest) = found.iter().max() else {
                continue;
            };
            let known = defined.iter().find(|(l, _)| l == list);
            for position in 0..*highest {
                // A position the definition writes is sent or left out: only one it does not
                // write at all is a hole.
                let written_somewhere = known.is_some_and(|(_, all)| all.contains(&position));
                if !written_somewhere && !found.contains(&position) {
                    return Err(Hole {
                        list: list.clone(),
                        position,
                    });
                }
            }
        }
        Ok(())
    }
}

pub(crate) fn scalar_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => {
            if n.is_f64()
                && let Some(f) = n.as_f64()
                && let Some(canonical) = crate::desired::canonical_number(f)
            {
                return canonical.to_string();
            }
            n.to_string()
        }
        other => other.to_string(),
    }
}

fn target_refs<'a>(
    property: &'a PropertyDef,
    target: &str,
) -> impl Iterator<Item = &'a WriteRef> + 'a {
    let target = target.to_owned();
    property
        .write
        .iter()
        .chain(property.flag_writes.iter().map(|(_, r)| r))
        .filter(move |r| r.target == target)
}

/// The other properties that must be sent whenever `name` is written.
///
/// A masked update names top-level fields. When several properties write into one such field,
/// as a social link's title and address do, the field is replaced as a whole, so sending one
/// property without the others could clear them. The companions of a property are the
/// properties that share the first pointer segment with it on an update target that has a
/// `mask`. On a target marked `whole`, which replaces everything it can write, they are every
/// other property written to that target. Returned in definition order, without `name` itself.
pub fn written_together(definition: &Definition, name: &str) -> Vec<String> {
    let Some(property) = definition.property(name) else {
        return Vec::new();
    };
    // A sealed value travels only when its item is created or rewritten: it takes no companions,
    // and is nobody else's.
    if matches!(property.kind, PropertyKind::Sealed { .. }) {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for (target_name, target) in &definition.update {
        if target.whole {
            if target_refs(property, target_name).next().is_none() {
                continue;
            }
            for (other_name, other) in &definition.properties {
                if other_name != name
                    && !out.contains(other_name)
                    && !matches!(other.kind, PropertyKind::Sealed { .. })
                    && target_refs(other, target_name).next().is_some()
                {
                    out.push(other_name.clone());
                }
            }
            continue;
        }
        if target.mask.is_none() {
            continue;
        }
        // A JSON mask names top-level fields. A form's mask names paths inside its document, so
        // the field is the form field and the first segment inside it.
        let depth = if target.body == BodyKind::Multipart {
            2
        } else {
            1
        };
        let first = |reference: &WriteRef| {
            let parts = segments(&reference.pointer);
            let take = if parts.len() > 1 { depth } else { 1 };
            let key: Vec<String> = parts.into_iter().take(take).collect();
            (!key.is_empty()).then(|| key.join("/"))
        };
        let mine: Vec<String> = target_refs(property, target_name)
            .filter_map(first)
            .collect();
        if mine.is_empty() {
            continue;
        }
        for (other_name, other) in &definition.properties {
            if other_name == name
                || out.contains(other_name)
                || matches!(other.kind, PropertyKind::Sealed { .. })
            {
                continue;
            }
            if target_refs(other, target_name)
                .filter_map(first)
                .any(|segment| mine.contains(&segment))
            {
                out.push(other_name.clone());
            }
        }
    }
    out
}

/// The properties that `name` lists under `sent-with` and that write to a target the same call
/// carries: with `create`, the create call; otherwise any update target `name` writes to.
/// Returned in the order listed. One-way: what lists `name` is not looked at.
pub fn sent_with(definition: &Definition, name: &str, create: bool) -> Vec<String> {
    let Some(property) = definition.property(name) else {
        return Vec::new();
    };
    let mine: Vec<&str> = property
        .write_targets()
        .into_iter()
        .filter(|t| (*t == "create") == create)
        .collect();
    property
        .sent_with
        .iter()
        .filter(|listed| {
            definition
                .property(listed)
                .is_some_and(|other| other.write_targets().iter().any(|t| mine.contains(t)))
        })
        .cloned()
        .collect()
}

/// The properties that are values for the call that `name`'s `value` chooses by name in its `write-when`
/// (`input-for`, "A value for the call another property chooses" in `docs/13`), with whether each is optional:
/// those of them written to the chosen call. Empty for a value that chooses a call with no such property, and for
/// a property that chooses none by name.
pub fn call_inputs(definition: &Definition, name: &str, value: &Value) -> Vec<(String, bool)> {
    let Some(chooser) = definition.property(name) else {
        return Vec::new();
    };
    let chosen: Vec<&str> = chooser
        .write_when
        .iter()
        .filter(|(key, reference)| reference.pointer.is_empty() && matches_key(key, value))
        .map(|(_, reference)| reference.target.as_str())
        .collect();
    if chosen.is_empty() {
        return Vec::new();
    }
    definition
        .properties
        .iter()
        .filter(|(_, input)| {
            input.input_for.as_deref() == Some(name)
                && input
                    .write
                    .iter()
                    .any(|reference| chosen.contains(&reference.target.as_str()))
        })
        .map(|(input_name, input)| (input_name.clone(), input.optional))
        .collect()
}

/// The sentence of the property's `write-when` that holds a change to `desired`, when it names that value as one no
/// call writes (`{ hold: "..." }`).
pub fn held_value<'a>(property: &'a PropertyDef, desired: &Value) -> Option<&'a str> {
    property
        .write_hold
        .iter()
        .find(|(key, _)| matches_key(key, desired))
        .map(|(_, text)| text.as_str())
}

/// The value a call carries for a label the project writes, from what Roblox's read of the item pairs with it
/// (`translate`): the entry in `lives` that holds the label, and the value at `take` in it. `lives` is each of the
/// properties `translate.from` names, with the value its read gave, in that order, or `None` for one the read did not
/// give. A label that more than one entry holds, in one list or in several, is not translated: the call would carry
/// one of them by chance. `Err` is the sentence that says why the call is not made.
pub fn translate_label(
    name: &str,
    translate: &Translate,
    label: &str,
    lives: &[(&str, Option<&Value>)],
) -> Result<Value, String> {
    let (from, entry) = translate_entry(name, translate, label, lives)?;
    match entry.pointer(&translate.take) {
        Some(taken @ (Value::Number(_) | Value::Bool(_))) => Ok(taken.clone()),
        Some(taken @ Value::String(text)) if !text.is_empty() => Ok(taken.clone()),
        _ => Err(format!(
            "{name}: the entry of {from} labelled `{label}` has no value at {} yet, and the call needs it",
            translate.take
        )),
    }
}

/// The entry that holds the label a `translate` looks up, and the name of the property whose list it is in: what
/// [`translate_label`] takes the value from, and what a call that does more with the entry (`publishes`) reads.
/// `lives` is as for [`translate_label`]. A label that more than one entry holds, and one that none does, is `Err`,
/// with the sentence that says why the call is not made.
pub fn translate_entry<'v>(
    name: &str,
    translate: &Translate,
    label: &str,
    lives: &[(&'v str, Option<&'v Value>)],
) -> Result<(&'v str, &'v Value), String> {
    let mut seen: Vec<String> = Vec::new();
    // The entries that hold the label, each with the list it is in.
    let mut holding: Vec<(&'v str, &'v Value)> = Vec::new();
    for (from, live) in lives {
        let Some(Value::Array(entries)) = live else {
            continue;
        };
        for entry in entries {
            let Some(found) = entry.pointer(&translate.label).and_then(Value::as_str) else {
                continue;
            };
            if found == label {
                holding.push((from, entry));
            } else {
                seen.push(found.to_owned());
            }
        }
    }
    if holding.len() > 1 {
        let mut lists: Vec<&str> = Vec::new();
        for (from, _) in &holding {
            if !lists.contains(from) {
                lists.push(from);
            }
        }
        return Err(format!(
            "{name}: `{label}` is the label of more than one entry (in {}), so rollout cannot tell which the call is for: give each entry a label of its own",
            lists.join(" and ")
        ));
    }
    if let Some(found) = holding.first() {
        return Ok(*found);
    }
    let shown = if seen.is_empty() {
        "Roblox's read shows none".to_owned()
    } else {
        seen.join(", ")
    };
    Err(format!(
        "{name}: `{label}` is not one of the labels Roblox's read of the item shows ({shown})"
    ))
}

fn flag_on(desired: &Value, member: &str) -> bool {
    matches!(desired, Value::Array(items) if items.iter().any(|i| i.as_str() == Some(member)))
}

/// Whether `desired` is a value that the property's `unset` call takes away: the project sets the
/// property to null, and the property has such a call.
fn is_taken_away(property: &PropertyDef, desired: &Value) -> bool {
    property.unset.is_some() && desired.is_null()
}

/// The entries target `name` gets from the given properties, in definition order.
fn entries_for<'a>(
    definition: &'a Definition,
    values: &'a [(String, Value)],
    name: &str,
) -> Vec<Entry<'a>> {
    let mut out = Vec::new();
    for (property_name, property) in &definition.properties {
        let Some((_, desired)) = values.iter().find(|(n, _)| n == property_name) else {
            continue;
        };
        // A property that is taken away by a call of its own is not written a null by the call that
        // sets it ("Taking a value away with another call" in `docs/13`). A create has nothing to
        // take away, and carries what the project sets as it always did.
        let taken_away = name != "create" && is_taken_away(property, desired);
        for reference in &property.write {
            if reference.target == name && !taken_away {
                // A call that has nothing of this property to carry (the call that takes entries away, when
                // none is) is not made for it.
                let whole = definition
                    .update
                    .iter()
                    .any(|(target, call)| target == name && call.whole);
                let Some(value) = body_value(property, desired, (name == "create", whole), name)
                else {
                    continue;
                };
                out.push(Entry {
                    property: property_name,
                    definition: property,
                    pointer: &reference.pointer,
                    value,
                    commits_money: property.commits_money(desired),
                });
            }
        }
        for (member, reference) in &property.flag_writes {
            if reference.target == name {
                out.push(Entry {
                    property: property_name,
                    definition: property,
                    pointer: &reference.pointer,
                    value: Value::Bool(flag_on(desired, member)),
                    commits_money: property.commits_money(desired),
                });
            }
        }
        // A `write-when` entry that names a field writes the value there, when this value is the
        // one that chose the call. One that names none is the call itself, and writes no field.
        for (key, reference) in &property.write_when {
            if reference.target == name
                && !reference.pointer.is_empty()
                && matches_key(key, desired)
            {
                out.push(Entry {
                    property: property_name,
                    definition: property,
                    pointer: &reference.pointer,
                    value: wire_value(property, desired),
                    commits_money: property.commits_money(desired),
                });
            }
        }
    }
    out
}

/// A fixed value as it goes in a body. `text_only` is for a form, where everything is text.
fn resolve_fixed(
    pointer: &str,
    fixed: &FixedValue,
    context: &ParamContext<'_>,
    text_only: bool,
) -> Result<Value, String> {
    let mut resolved = resolve_params(&[(pointer.to_owned(), fixed.value.clone())], context)
        .map_err(|e| format!("fixed `{pointer}`: {e}"))?;
    let value = resolved.remove(pointer).unwrap_or(Value::Null);
    if !fixed.integer || text_only {
        return Ok(value);
    }
    to_number(pointer, &value)
}

/// Every pointer a property of the definition writes into target `name`, whether or not this call
/// writes it. They say which elements of a list in the body are changes ("Lists in a body" in
/// `docs/13`).
fn writer_paths(definition: &Definition, name: &str) -> Vec<Vec<String>> {
    definition
        .properties
        .iter()
        .flat_map(|(_, property)| target_refs(property, name))
        .map(|reference| segments(&reference.pointer))
        .collect()
}

fn build_call(
    name: &str,
    target: &TargetDef,
    (entries, writers): (&[Entry<'_>], &[Vec<String>]),
    context: &ParamContext<'_>,
    escape_id: bool,
) -> Result<WriteCall, String> {
    let mut params =
        resolve_params(&target.params, context).map_err(|e| format!("target `{name}`: {e}"))?;
    // The field a `$idempotency` value fills: left empty here, for the engine to make from the rest.
    let mut idempotency: Option<String> = None;
    let mut properties: Vec<String> = Vec::new();
    for entry in entries {
        if !properties.iter().any(|p| p == entry.property) {
            properties.push(entry.property.to_owned());
        }
    }
    let body = match target.body {
        BodyKind::None => WriteBody::None,
        BodyKind::Json if entries.iter().any(|e| e.pointer == WHOLE_BODY) => {
            // The property's value, in its wire form, is the whole body: `true`, `"text"`, `5`.
            // Loading allows no other write to such a target.
            let [entry] = entries else {
                return Err(format!(
                    "target `{name}` takes one value as the whole body, and {} were given",
                    entries.len()
                ));
            };
            if entry.value.is_null() {
                return Err(format!(
                    "target `{name}` takes `{}` as the whole body, and it has no value to send",
                    entry.property
                ));
            }
            WriteBody::Json(entry.value.clone())
        }
        BodyKind::Json => {
            let mut root = Doc::new();
            let fixed_paths: Vec<Vec<String>> =
                target.fixed.iter().map(|(p, _)| segments(p)).collect();
            let entry_paths: Vec<Vec<String>> =
                entries.iter().map(|e| segments(e.pointer)).collect();
            let shape = Shape::new(0, writers, &fixed_paths, &entry_paths)
                .map_err(|hole| format!("target `{name}`: {}", hole.message(0)))?;
            for ((pointer, fixed), path) in target.fixed.iter().zip(&fixed_paths) {
                if !shape.keeps(path) {
                    continue;
                }
                let value = if fixed.value == ParamValue::Idempotency {
                    if name != "create" {
                        return Err(format!(
                            "target `{name}`: `$idempotency` is only allowed in a create's `fixed`"
                        ));
                    }
                    idempotency = Some(pointer.clone());
                    Value::Null
                } else {
                    resolve_fixed(pointer, fixed, context, false)
                        .map_err(|e| format!("target `{name}`: {e}"))?
                };
                root.set_path(pointer, &shape.remap(path), value, true)
                    .map_err(|e| format!("target `{name}`: {e}"))?;
            }
            // When every property written under one top-level field of a masked body is being
            // unset, the field itself is sent as null: Roblox refuses an object of nulls.
            let nulled: Vec<String> = if target.mask.is_some() {
                let mut fields: Vec<String> = Vec::new();
                for path in &entry_paths {
                    let Some(first) = path.first() else { continue };
                    if path.len() > 1 && !is_position(first) && !fields.contains(first) {
                        fields.push(first.clone());
                    }
                }
                fields.retain(|field| {
                    let own = entries
                        .iter()
                        .zip(&entry_paths)
                        .filter(|(_, path)| path.first() == Some(field));
                    own.clone().all(|(entry, path)| {
                        entry.value.is_null()
                            && path.len() > 1
                            && !path.iter().any(|s| is_position(s))
                    }) && !fixed_paths.iter().any(|path| path.first() == Some(field))
                });
                fields
            } else {
                Vec::new()
            };
            for field in &nulled {
                root.set_path(
                    &format!("/{field}"),
                    std::slice::from_ref(field),
                    Value::Null,
                    true,
                )
                .map_err(|e| format!("target `{name}`: {e}"))?;
            }
            let mut mask: Vec<String> = Vec::new();
            for (entry, path) in entries.iter().zip(&entry_paths) {
                if path.first().is_some_and(|first| nulled.contains(first)) && path.len() > 1 {
                    if !mask.contains(&path[0]) {
                        mask.push(path[0].clone());
                    }
                    continue;
                }
                root.set_path(entry.pointer, &shape.remap(path), entry.value.clone(), true)
                    .map_err(|e| format!("target `{name}`: {e}"))?;
                if let Some(first) = segments(entry.pointer).into_iter().next()
                    && !is_position(&first)
                    && !mask.contains(&first)
                {
                    mask.push(first);
                }
            }
            for list in shape.lists() {
                root.ensure_list(&shape.remap(&list))
                    .map_err(|e| format!("target `{name}`: {e}"))?;
            }
            // A mask that names nothing is left out: the call then changes only what it carries
            // outside the mask, such as a file.
            if let Some(param) = &target.mask
                && !mask.is_empty()
            {
                params.insert(param.clone(), Value::String(mask.join(",")));
            }
            WriteBody::Json(root.finish().map_err(|e| format!("target `{name}`: {e}"))?)
        }
        BodyKind::Multipart => {
            let mut form = Form::default();
            // What the call writes into a form: a value that is null or a file is not part of a
            // document.
            let sent = |entry: &Entry<'_>| {
                !entry.value.is_null()
                    && !matches!(entry.definition.kind, PropertyKind::File { .. })
            };
            let fixed_paths: Vec<Vec<String>> =
                target.fixed.iter().map(|(p, _)| segments(p)).collect();
            let entry_paths: Vec<Vec<String>> = entries
                .iter()
                .filter(|e| sent(e))
                .map(|e| segments(e.pointer))
                .collect();
            let shape = Shape::new(1, writers, &fixed_paths, &entry_paths).map_err(|hole| {
                let field = hole.list.first().cloned().unwrap_or_default();
                format!("target `{name}`, form field `{field}`: {}", hole.message(1))
            })?;
            for ((pointer, fixed), path) in target.fixed.iter().zip(&fixed_paths) {
                if !shape.keeps(path) {
                    continue;
                }
                // Inside a JSON document a value keeps its type; a plain field is text.
                let value = resolve_fixed(pointer, fixed, context, path.len() < 2)
                    .map_err(|e| format!("target `{name}`: {e}"))?;
                if !value.is_null() {
                    form.put(pointer, &shape.remap(path), value, name)?;
                }
            }
            let mut files = Vec::new();
            let mut mask: Vec<String> = Vec::new();
            for entry in entries {
                if entry.value.is_null() {
                    continue;
                }
                let path = segments(entry.pointer);
                let field = path.first().cloned().unwrap_or_default();
                if matches!(entry.definition.kind, PropertyKind::File { .. }) {
                    if let Value::String(file_path) = &entry.value {
                        files.push(FilePart {
                            field,
                            property: entry.property.to_owned(),
                            path: file_path.clone(),
                        });
                    }
                    continue;
                }
                let path = shape.remap(&path);
                form.put(entry.pointer, &path, entry.value.clone(), name)?;
                if path.len() > 1 {
                    let inner = path[1..].join(".");
                    if !mask.contains(&inner) {
                        mask.push(inner);
                    }
                }
            }
            for list in shape.lists() {
                form.ensure_list(&shape.remap(&list), name)?;
            }
            // A mask that names nothing is left out: the call then changes only what it carries
            // outside the mask, such as a file.
            if let Some(param) = &target.mask
                && !mask.is_empty()
            {
                params.insert(param.clone(), Value::String(mask.join(",")));
            }
            WriteBody::Multipart {
                fields: form.finish(name)?,
                files,
            }
        }
        BodyKind::Raw => {
            let found = entries.iter().find_map(|e| match &e.value {
                Value::String(path) => Some((e.property, path)),
                _ => None,
            });
            let Some((property, path)) = found else {
                return Err(format!(
                    "target `{name}` sends a raw file, and no property gives it a path"
                ));
            };
            WriteBody::Raw {
                property: property.to_owned(),
                path: path.clone(),
            }
        }
    };
    // The ID the new item will have, when the project's values say it ("A create the list shows under
    // another ID" in `docs/13`): each piece is the value of a property of the kind, as a parameter
    // takes it.
    let new_id = if target.id_from.is_empty() {
        None
    } else {
        let mut pieces: Vec<String> = Vec::with_capacity(target.id_from.len());
        for property in &target.id_from {
            pieces.push(
                crate::helpers::property_text(context.context, property)
                    .map_err(|e| format!("target `{name}`: the new item's ID: {e}"))?,
            );
        }
        Some(crate::id_pieces::join_pieces(&pieces, escape_id))
    };
    let chunked = match &target.chunked {
        Some(def) => Some(resolve_chunked(
            name,
            (target, def),
            (entries, writers),
            &body,
            (context, escape_id),
        )?),
        None => None,
    };
    Ok(WriteCall {
        target: name.to_owned(),
        op: target.op.clone(),
        params,
        body,
        properties,
        costs_robux: target.costs_robux,
        // The call commits money when its target says so, or when it carries a money property.
        spends_money: target.spends_money || entries.iter().any(|e| e.commits_money),
        idempotency,
        id_pointer: target.id.clone(),
        new_id,
        identity_pointer: target.identity.clone(),
        wait: match &target.wait {
            Some(wait) => Some(resolve_wait(name, wait, context)?),
            None => None,
        },
        then: match &target.then {
            Some(then) => Some(resolve_then(name, &target.op, then, context)?),
            None => None,
        },
        failed: target.failed.clone(),
        judged_by_read: target.judged_by_read,
        masked: target.mask.is_some(),
        content_types: entries
            .iter()
            .filter_map(|e| match &e.definition.kind {
                PropertyKind::File { content_types, .. } if !content_types.is_empty() => {
                    Some((e.property.to_owned(), content_types.clone()))
                }
                _ => None,
            })
            .collect(),
        chunked,
    })
}

/// The chunked form of a call ("A file sent in chunks" in `docs/13`): the start call's parameters, and the asset
/// document its body carries. For a create that is the document the call's own form carries in `start.form-field`, as it
/// is. For an update target it is what the call would carry if no property but a file were written to it: the start call
/// has no mask, so it carries only what identifies the asset, and every other change goes in the ordinary call.
fn resolve_chunked(
    name: &str,
    (target, def): (&TargetDef, &ChunkedDef),
    (entries, writers): (&[Entry<'_>], &[Vec<String>]),
    body: &WriteBody,
    (context, escape_id): (&ParamContext<'_>, bool),
) -> Result<ChunkedCall, String> {
    let start_params = resolve_params(&def.start.params, context)
        .map_err(|e| format!("target `{name}`, chunked start: {e}"))?;
    let is_create = name == "create";
    let content_only = if is_create {
        None
    } else {
        let files: Vec<Entry<'_>> = entries
            .iter()
            .filter(|e| matches!(e.definition.kind, PropertyKind::File { .. }))
            .cloned()
            .collect();
        let mut plain = target.clone();
        plain.chunked = None;
        Some(build_call(
            name,
            &plain,
            (&files, writers),
            context,
            escape_id,
        )?)
    };
    let body = match &content_only {
        Some(call) => &call.body,
        None => body,
    };
    let WriteBody::Multipart { fields, .. } = body else {
        return Err(format!(
            "target `{name}`: `chunked` needs a form body, and the call has none"
        ));
    };
    let asset = match fields.iter().find(|(field, _)| *field == def.start.form_field) {
        Some((_, text)) => serde_json::from_str(text).map_err(|_| {
            format!(
                "target `{name}`: the form field `{}` is not a JSON document, so the start call cannot carry it as the asset",
                def.start.form_field
            )
        })?,
        None => Value::Object(Map::new()),
    };
    Ok(ChunkedCall {
        def: def.clone(),
        start_params,
        asset,
        content_only: !is_create,
    })
}

/// The extensions a `content-types` map accepts, as a sentence part: `.rbxm, .rbxmx and .fbx`.
fn accepted_extensions(accepted: &[(String, String)]) -> String {
    let names: Vec<String> = accepted.iter().map(|(e, _)| format!(".{e}")).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::new(),
    }
}

/// What is wrong with a project file for a property that says which extensions it accepts (`content-types`): the file's
/// extension, ignoring case, is not one of them. `None` for a property that says nothing, and for one that is not a
/// file. A project that has such a file is refused before anything is sent.
pub fn file_extension_problem(property: &PropertyDef, path: &str) -> Option<String> {
    let PropertyKind::File { content_types, .. } = &property.kind else {
        return None;
    };
    if content_types.is_empty() {
        return None;
    }
    let extension = std::path::Path::new(path)
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if content_types.iter().any(|(e, _)| *e == extension) {
        return None;
    }
    let shown = if extension.is_empty() {
        "has no extension".to_owned()
    } else {
        format!("has the extension .{extension}")
    };
    Some(format!(
        "{path} {shown}, and Roblox accepts only {} for this file",
        accepted_extensions(content_types)
    ))
}

fn is_late(value: &ParamValue) -> bool {
    matches!(value, ParamValue::Response(_) | ParamValue::Read(_))
}

fn resolve_then(
    name: &str,
    after_op: &str,
    then: &ThenDef,
    context: &ParamContext<'_>,
) -> Result<ThenCall, String> {
    let here = format!("target `{name}`, then");
    if !matches!(then.body, BodyKind::Json | BodyKind::None) {
        return Err(format!("{here}: a follow-up call sends json or no body"));
    }
    let mut params = Map::new();
    let mut late_params = Vec::new();
    for (param, value) in &then.params {
        if is_late(value) {
            late_params.push((param.clone(), value.clone()));
            continue;
        }
        let mut one = resolve_params(&[(param.clone(), value.clone())], context)
            .map_err(|e| format!("{here}: {e}"))?;
        if let Some(resolved) = one.remove(param) {
            params.insert(param.clone(), resolved);
        }
    }
    let mut fixed = Vec::new();
    if then.body == BodyKind::Json {
        for (pointer, field) in &then.fixed {
            if is_late(&field.value) {
                fixed.push((pointer.clone(), ThenField::Late(field.clone())));
            } else {
                let value = resolve_fixed(pointer, field, context, false)
                    .map_err(|e| format!("{here}: {e}"))?;
                fixed.push((pointer.clone(), ThenField::Ready(value)));
            }
        }
    }
    Ok(ThenCall {
        after_target: name.to_owned(),
        after_op: after_op.to_owned(),
        op: then.op.clone(),
        params,
        late_params,
        body: then.body,
        fixed,
        failed: then.failed.clone(),
        nothing_to_publish: match &then.nothing_to_publish {
            Some(nothing) => Some(resolve_nothing_to_publish(nothing, context, &here)?),
            None => None,
        },
    })
}

fn resolve_nothing_to_publish(
    nothing: &NothingToPublish,
    context: &ParamContext<'_>,
    here: &str,
) -> Result<NothingToPublishCall, String> {
    let reset = match &nothing.reset {
        Some(reset) => {
            let mut fixed = Vec::new();
            if reset.body == BodyKind::Json {
                for (pointer, field) in &reset.fixed {
                    if is_late(&field.value) {
                        fixed.push((pointer.clone(), ThenField::Late(field.clone())));
                    } else {
                        let value = resolve_fixed(pointer, field, context, false)
                            .map_err(|e| format!("{here}: {e}"))?;
                        fixed.push((pointer.clone(), ThenField::Ready(value)));
                    }
                }
            }
            Some(ResetCall {
                op: reset.op.clone(),
                params: resolve_params(&reset.params, context)
                    .map_err(|e| format!("{here}: {e}"))?,
                body: reset.body,
                fixed,
            })
        }
        None => None,
    };
    Ok(NothingToPublishCall {
        status: nothing.status,
        code: nothing.code.clone(),
        text: nothing.text.clone(),
        reset,
    })
}

/// The reads a follow-up call needs made afresh before it is finished, without repeats, in the
/// order they are written.
pub fn then_reads(then: &ThenCall) -> Vec<ReadRef> {
    let mut out: Vec<ReadRef> = Vec::new();
    let late_fixed = then.fixed.iter().filter_map(|(_, f)| match f {
        ThenField::Late(late) => Some(&late.value),
        ThenField::Ready(_) => None,
    });
    for value in then.late_params.iter().map(|(_, v)| v).chain(late_fixed) {
        if let ParamValue::Read(reference) = value
            && !out.contains(reference)
        {
            out.push(reference.clone());
        }
    }
    out
}

/// The reads one write target of the definition needs made afresh before its call: the `$read`
/// values in its parameters and fixed fields (not those of its follow-up call; see
/// `then_reads`). `target` is `create`, `remove` or the name of an update target. Without
/// repeats, in the order they are written.
pub fn fresh_reads(definition: &Definition, target: &str) -> Vec<ReadRef> {
    let found = match target {
        "create" => definition.create.as_ref(),
        "remove" => match &definition.remove {
            RemoveDef::Call(target) => Some(&**target),
            RemoveDef::None | RemoveDef::Set(_) => None,
        },
        name => definition
            .update
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, t)| t),
    };
    let Some(found) = found else {
        return Vec::new();
    };
    let mut out: Vec<ReadRef> = Vec::new();
    for value in found
        .params
        .iter()
        .map(|(_, v)| v)
        .chain(found.fixed.iter().map(|(_, f)| &f.value))
    {
        if let ParamValue::Read(reference) = value
            && !out.contains(reference)
        {
            out.push(reference.clone());
        }
    }
    out
}

/// Look one value up in a response, as a plain value: not missing, not null.
fn response_value(response: &Value, pointer: &str) -> Option<Value> {
    let mut scratch = Warnings::new();
    match Reader::new(response, "follow-up", &mut scratch).value(pointer) {
        Lookup::Known(value) if !value.is_null() => Some(value.clone()),
        _ => None,
    }
}

fn late_value(
    then: &ThenCall,
    value: &ParamValue,
    response: &Value,
    fresh: &[FreshValue],
) -> Result<Value, String> {
    match value {
        ParamValue::Response(pointer) => response_value(response, pointer).ok_or_else(|| {
            format!(
                "`$response:{pointer}` is not in the response of `{}`",
                then.after_op
            )
        }),
        ParamValue::Read(reference) => fresh_value(fresh, reference),
        _ => Err("the value is not late".to_owned()),
    }
}

/// Finish a follow-up call: fill in the values taken from the response of the call it follows
/// (after its `wait`, if it has one) and from fresh reads, and return the call to make. `fresh`
/// holds what `then_reads` asked for. `Err` names the `$response` pointer that is missing in the
/// response, or the `$read` that could not be read.
pub fn finish_then(
    then: &ThenCall,
    response: &Value,
    fresh: &[FreshValue],
) -> Result<WriteCall, String> {
    let here = format!("follow-up `{}`", then.op);
    let mut params = then.params.clone();
    for (name, value) in &then.late_params {
        let found = late_value(then, value, response, fresh).map_err(|e| format!("{here}: {e}"))?;
        if matches!(found, Value::Object(_) | Value::Array(_)) {
            return Err(format!(
                "{here}: the value for parameter `{name}` is not a plain value"
            ));
        }
        params.insert(name.clone(), found);
    }
    let body = match then.body {
        BodyKind::Json => {
            let mut root = Doc::new();
            for (pointer, field) in &then.fixed {
                let value = match field {
                    ThenField::Ready(value) => value.clone(),
                    ThenField::Late(late) => {
                        let found = late_value(then, &late.value, response, fresh)
                            .map_err(|e| format!("{here}: {e}"))?;
                        if late.integer {
                            as_number(pointer, found).map_err(|e| format!("{here}: {e}"))?
                        } else {
                            found
                        }
                    }
                };
                root.set(pointer, value)
                    .map_err(|e| format!("{here}: {e}"))?;
            }
            WriteBody::Json(root.finish().map_err(|e| format!("{here}: {e}"))?)
        }
        _ => WriteBody::None,
    };
    Ok(WriteCall {
        target: format!("{}.then", then.after_target),
        op: then.op.clone(),
        params,
        body,
        properties: Vec::new(),
        costs_robux: false,
        spends_money: false,
        idempotency: None,
        id_pointer: None,
        new_id: None,
        identity_pointer: None,
        wait: None,
        then: None,
        failed: then.failed.clone(),
        judged_by_read: false,
        masked: false,
        content_types: Vec::new(),
        chunked: None,
    })
}

/// A late value sent as a number, for `type: integer`: a number stays, an ID of digits becomes one.
fn as_number(pointer: &str, value: Value) -> Result<Value, String> {
    match &value {
        Value::Number(_) => Ok(value),
        other => to_number(pointer, other),
    }
}

/// An ID of digits as a JSON number.
fn to_number(pointer: &str, value: &Value) -> Result<Value, String> {
    match value {
        Value::String(text) if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) => text
            .parse::<u64>()
            .map(Value::from)
            .map_err(|_| format!("fixed `{pointer}`: `{text}` is too large for a number")),
        other => Err(format!(
            "fixed `{pointer}`: expected an ID of digits to send as a number, found {other}"
        )),
    }
}

fn resolve_wait(
    name: &str,
    wait: &WaitDef,
    context: &ParamContext<'_>,
) -> Result<WaitCall, String> {
    let params =
        resolve_params(&wait.params, context).map_err(|e| format!("target `{name}`, wait: {e}"))?;
    Ok(WaitCall {
        op: wait.op.clone(),
        params,
        operation: wait.operation.clone(),
        param: wait.param.clone(),
        done: wait.done.clone(),
        failed: wait.failed.clone(),
        unknown_when: wait.unknown_when.clone(),
    })
}

/// The text fields of a form being built. A field is plain text, or a JSON document built from
/// every value whose pointer starts with the field's name and goes deeper.
#[derive(Default)]
struct Form {
    slots: Vec<(String, Slot)>,
}

enum Slot {
    Text(String),
    Document(Doc),
}

impl Form {
    fn put(
        &mut self,
        pointer: &str,
        path: &[String],
        value: Value,
        target: &str,
    ) -> Result<(), String> {
        let field = path.first().cloned().unwrap_or_default();
        let found = self.slots.iter().position(|(name, _)| *name == field);
        if path.len() < 2 {
            return match found {
                Some(i) if matches!(self.slots[i].1, Slot::Document(_)) => {
                    Err(clash(target, &field))
                }
                _ => {
                    self.slots.push((field, Slot::Text(scalar_text(&value))));
                    Ok(())
                }
            };
        }
        let index = match found {
            Some(i) => i,
            None => {
                self.slots.push((field.clone(), Slot::Document(Doc::new())));
                self.slots.len() - 1
            }
        };
        match &mut self.slots[index].1 {
            Slot::Document(root) => root
                .set_path(pointer, &path[1..], value, true)
                .map_err(|e| format!("target `{target}`: {e}")),
            Slot::Text(_) => Err(clash(target, &field)),
        }
    }

    /// As `Doc::ensure_list`, for a list inside a JSON document of the form. `path` starts with
    /// the form field's name.
    fn ensure_list(&mut self, path: &[String], target: &str) -> Result<(), String> {
        let Some((field, inner)) = path.split_first() else {
            return Ok(());
        };
        let index = match self.slots.iter().position(|(name, _)| name == field) {
            Some(i) => i,
            None => {
                self.slots.push((field.clone(), Slot::Document(Doc::new())));
                self.slots.len() - 1
            }
        };
        match &mut self.slots[index].1 {
            Slot::Document(root) => root
                .ensure_list(inner)
                .map_err(|e| format!("target `{target}`: {e}")),
            Slot::Text(_) => Err(clash(target, field)),
        }
    }

    fn finish(self, target: &str) -> Result<Vec<(String, String)>, String> {
        let mut out = Vec::with_capacity(self.slots.len());
        for (name, slot) in self.slots {
            out.push(match slot {
                Slot::Text(text) => (name, text),
                Slot::Document(doc) => {
                    let value = doc
                        .finish()
                        .map_err(|e| format!("target `{target}`, form field `{name}`: {e}"))?;
                    (name, value.to_string())
                }
            });
        }
        Ok(out)
    }
}

fn clash(target: &str, field: &str) -> String {
    format!(
        "target `{target}`: the form field `{field}` is written both as a plain field and as a JSON document"
    )
}

fn check_names(definition: &Definition, values: &[(String, Value)]) -> Result<(), String> {
    for (name, _) in values {
        if definition.property(name).is_none() {
            return Err(format!("`{}` has no property `{name}`", definition.kind));
        }
    }
    Ok(())
}

/// The call that creates a resource from these desired values, and the names of the desired
/// properties it could not carry, which must be written by update targets afterwards.
///
/// `desired` holds canonical values (as `normalize_desired` returns them), in any order.
/// `Err` when the definition has no `create`, a property is unknown, or a parameter cannot be
/// resolved.
pub fn plan_create(
    definition: &Definition,
    desired: &[(String, Value)],
    context: &ParamContext<'_>,
) -> Result<(WriteCall, Vec<String>), String> {
    let Some(create) = &definition.create else {
        return Err(format!("`{}` has no `create`", definition.kind));
    };
    check_names(definition, desired)?;
    let carried = with_piece_stand_ins(definition, desired);
    let entries = entries_for(definition, &carried, "create");
    let writers = writer_paths(definition, "create");
    let mut call = build_call(
        "create",
        create,
        (&entries, &writers),
        context,
        definition.id_is_pieces(),
    )?;
    // A property the create takes only in a parameter (a language, in its path) is carried by it as
    // much as one in its body, money included: a create that carries a property marked `money` is
    // held without `--allow-spending` whichever way the value reaches the call ("A guard on
    // spending" in `docs/13`).
    if definition.properties.iter().any(|(name, property)| {
        property.in_create_params
            && desired
                .iter()
                .any(|(n, value)| n == name && property.commits_money(value))
    }) {
        call.spends_money = true;
    }
    // What the create carries in a parameter is carried by it, though no body field holds it.
    call.properties = definition
        .properties
        .iter()
        .filter(|(name, property)| {
            call.properties.contains(name)
                || (property.in_create_params && desired.iter().any(|(n, _)| n == name))
        })
        .map(|(name, _)| name.clone())
        .collect();
    let left = definition
        .properties
        .iter()
        .filter(|(name, property)| {
            desired.iter().any(|(n, _)| n == name) && !property.written_to_create()
        })
        .map(|(name, _)| name.clone())
        .collect();
    Ok((call, left))
}

/// The values a create carries: the project's, and, for a kind with `id: pieces`, the default of each piece of
/// the new item's ID that the project leaves out and the create writes into its body (an entry with no context
/// has an empty one). An update and a removal name the item by every piece of its ID, so a create names it by
/// every piece too, and the three calls name one item alike ("An ID made of pieces" in `docs/13`).
fn with_piece_stand_ins<'a>(
    definition: &Definition,
    desired: &'a [(String, Value)],
) -> std::borrow::Cow<'a, [(String, Value)]> {
    let Some(create) = definition
        .create
        .as_ref()
        .filter(|_| definition.id_is_pieces())
    else {
        return std::borrow::Cow::Borrowed(desired);
    };
    let mut values: Option<Vec<(String, Value)>> = None;
    for name in &create.id_from {
        if desired.iter().any(|(n, _)| n == name) {
            continue;
        }
        let Some(property) = definition.property(name) else {
            continue;
        };
        let Some(default) = &property.default else {
            continue;
        };
        if property.write.iter().any(|r| r.target == "create") {
            values
                .get_or_insert_with(|| desired.to_vec())
                .push((name.clone(), default.clone()));
        }
    }
    match values {
        Some(values) => std::borrow::Cow::Owned(values),
        None => std::borrow::Cow::Borrowed(desired),
    }
}

/// Whether the create of an item named by the project has nothing to carry: its body is JSON,
/// no desired property is written into it, and every element of its lists is left out
/// ("Items named by the project" in `docs/13`). Such a create is not sent: the item is addressed
/// by its label all the same. A create carried by `fixed` entries alone is never empty.
pub fn create_carries_nothing(definition: &Definition, desired: &[(String, Value)]) -> bool {
    let Some(create) = &definition.create else {
        return false;
    };
    if !definition.id_is_label()
        || !matches!(create.body, BodyKind::Json)
        || create.wait.is_some()
        || create.then.is_some()
        || !entries_for(definition, desired, "create").is_empty()
    {
        return false;
    }
    let writers = writer_paths(definition, "create");
    let fixed_paths: Vec<Vec<String>> = create.fixed.iter().map(|(p, _)| segments(p)).collect();
    let Ok(shape) = Shape::new(0, &writers, &fixed_paths, &[]) else {
        return false;
    };
    !shape.dropped.is_empty() && fixed_paths.iter().all(|path| !shape.keeps(path))
}

/// The call that removes a resource, when its definition removes by calling an operation.
///
/// `Ok(None)` for `RemoveDef::None` and `RemoveDef::Set`. The call's `target` is `"remove"`,
/// and its `properties` are empty.
pub fn plan_remove(
    definition: &Definition,
    context: &ParamContext<'_>,
) -> Result<Option<WriteCall>, String> {
    match &definition.remove {
        RemoveDef::Call(target) => build_call(
            "remove",
            target,
            (&[], &[]),
            context,
            definition.id_is_pieces(),
        )
        .map(Some),
        RemoveDef::None | RemoveDef::Set(_) => Ok(None),
    }
}

/// The call that writes the order of a kind's items. `ids` are in the order to write.
///
/// `Ok(None)` when the kind has no `order`. The body is the `fixed` fields plus the array of IDs
/// at `ids`: numbers when the definition says `type: integer`, text otherwise. The call's `target`
/// is `"order"` and its `properties` are empty. `Err` when a parameter cannot be resolved, or an
/// ID that must be a number is not all digits.
pub fn plan_order(
    definition: &Definition,
    ids: &[String],
    context: &ParamContext<'_>,
) -> Result<Option<WriteCall>, String> {
    let Some(order) = &definition.order else {
        return Ok(None);
    };
    let params =
        resolve_params(&order.params, context).map_err(|e| format!("target `order`: {e}"))?;
    let mut root = Doc::new();
    for (pointer, fixed) in &order.fixed {
        let value = resolve_fixed(pointer, fixed, context, false)
            .map_err(|e| format!("target `order`: {e}"))?;
        root.set(pointer, value)
            .map_err(|e| format!("target `order`: {e}"))?;
    }
    let mut sent = Vec::with_capacity(ids.len());
    for id in ids {
        if !order.integer {
            sent.push(Value::String(id.clone()));
            continue;
        }
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!(
                "target `order`: the ID `{id}` is not all digits, so it cannot be sent as a number"
            ));
        }
        let number = id.parse::<u64>().map_err(|_| {
            format!("target `order`: the ID `{id}` is too large to send as a number")
        })?;
        sent.push(Value::from(number));
    }
    root.set_named(&order.ids, Value::Array(sent))
        .map_err(|e| format!("target `order`: {e}"))?;
    let root = root.finish().map_err(|e| format!("target `order`: {e}"))?;
    Ok(Some(WriteCall {
        target: "order".to_owned(),
        op: order.op.clone(),
        params,
        body: WriteBody::Json(root),
        properties: Vec::new(),
        costs_robux: false,
        spends_money: false,
        idempotency: None,
        id_pointer: None,
        new_id: None,
        identity_pointer: None,
        wait: None,
        then: None,
        failed: order.failed.clone(),
        judged_by_read: false,
        masked: false,
        content_types: Vec::new(),
        chunked: None,
    }))
}

fn matches_key(key: &Value, desired: &Value) -> bool {
    scalar_text(key) == scalar_text(desired)
}

/// The calls that write these properties to an existing resource: one per update target that at
/// least one of them writes to, the calls a property's value chooses with `write-when`, and the call
/// that takes a value away (`unset`) for a property set to null, in
/// the order the targets appear under `update` in the definition, except that a target marked
/// `after-all` goes after every other one ("A call that goes last" in `docs/13`). Properties that
/// no call carries are returned as the second value.
pub fn plan_update(
    definition: &Definition,
    changed: &[(String, Value)],
    context: &ParamContext<'_>,
) -> Result<(Vec<WriteCall>, Vec<String>), String> {
    let (targets, left) = update_targets(definition, changed)?;
    let mut calls = Vec::with_capacity(targets.len());
    for name in &targets {
        calls.push(plan_update_target(definition, changed, name, context)?);
    }
    Ok((calls, left))
}

/// The update targets that would be called to write these properties, in the order they are called,
/// and the properties that no call carries. A target is called when a property writes to it, or
/// when a property's value chooses it with `write-when`.
///
/// The order is the order the targets appear under `update`, so that the author of a definition
/// controls it by where each target is written, except that a target marked `after-all` goes after
/// every one that is not, in the order they are written ("A call that goes last" in `docs/13`).
///
/// Apply makes the calls one at a time with `plan_update_target`, so it can read what a call needs
/// afresh immediately before making it.
pub fn update_targets(
    definition: &Definition,
    changed: &[(String, Value)],
) -> Result<(Vec<String>, Vec<String>), String> {
    update_targets_in(definition, changed, false)
}

/// As [`update_targets`], for an item written in whole (`partial` false) or in part (`partial` true). A kind with
/// `blocked-by` has two calls for the same properties: the whole one, which a blocked item is not written by, and the
/// partial one, which is called in its place and carries only what it writes ("A write that is refused while another
/// item runs" in `docs/13`). A property the partial call does not write is then one that no call carries.
pub fn update_targets_in(
    definition: &Definition,
    changed: &[(String, Value)],
    partial: bool,
) -> Result<(Vec<String>, Vec<String>), String> {
    check_names(definition, changed)?;
    let mut targets: Vec<String> = Vec::new();
    let mut carried: Vec<&str> = Vec::new();
    // The call a blocked item is not written by, or the one that is called only for a blocked item.
    let unused: Option<&str> = definition.blocked_by.as_ref().map(|blocked| {
        if partial {
            blocked.whole.as_str()
        } else {
            blocked.partial.as_str()
        }
    });
    for (name, _) in &definition.update {
        if unused == Some(name.as_str()) {
            continue;
        }
        let entries = entries_for(definition, changed, name);
        if entries.is_empty() {
            continue;
        }
        carried.extend(entries.iter().map(|e| e.property));
        targets.push(name.clone());
    }
    for (property_name, property) in &definition.properties {
        let Some((_, desired)) = changed.iter().find(|(n, _)| n == property_name) else {
            continue;
        };
        let Some((_, chosen)) = property
            .write_when
            .iter()
            .find(|(key, _)| matches_key(key, desired))
        else {
            continue;
        };
        let target_name = &chosen.target;
        carried.push(property_name);
        if targets.contains(target_name) {
            continue;
        }
        if !definition.update.iter().any(|(n, _)| n == target_name) {
            return Err(format!(
                "`{property_name}` writes to `{target_name}`, which is not an update target"
            ));
        }
        targets.push(target_name.clone());
    }
    // A value that is taken away is the call of its own that the property names.
    for (property_name, property) in &definition.properties {
        let Some((_, desired)) = changed.iter().find(|(n, _)| n == property_name) else {
            continue;
        };
        let Some(target_name) = property
            .unset
            .as_ref()
            .filter(|_| is_taken_away(property, desired))
        else {
            continue;
        };
        carried.push(property_name);
        if targets.contains(target_name) {
            continue;
        }
        if !definition.update.iter().any(|(n, _)| n == target_name) {
            return Err(format!(
                "`{property_name}` is taken away by `{target_name}`, which is not an update target"
            ));
        }
        targets.push(target_name.clone());
    }
    // However a call was chosen, it runs where its target stands under `update`, so the author of
    // a definition controls the order by where each target is written. A target that goes after
    // all the others stands after them wherever it is written.
    targets.sort_by_key(|name| {
        let at = definition.update.iter().position(|(n, _)| n == name);
        let last = at
            .and_then(|at| definition.update.get(at))
            .is_some_and(|(_, target)| {
                target.after_all.is_some() || target.after_changes.is_some()
            });
        (last, at.unwrap_or(usize::MAX))
    });
    let left = definition
        .properties
        .iter()
        .filter(|(name, _)| {
            changed.iter().any(|(n, _)| n == name) && !carried.contains(&name.as_str())
        })
        .map(|(name, _)| name.clone())
        .collect();
    Ok((targets, left))
}

/// Whether writing `name` as `value` to an existing item goes through a call marked `even-if-unsaved`
/// ("A call that is sent when the ID of a new item could not be saved" in `docs/13`): such a call is
/// sent to a new item even when the save of its ID failed, and nothing else is.
pub fn goes_out_unsaved(definition: &Definition, name: &str, value: &Value) -> bool {
    let Ok((targets, _)) = update_targets(definition, &[(name.to_owned(), value.clone())]) else {
        return false;
    };
    targets.iter().any(|target| {
        definition
            .update
            .iter()
            .any(|(n, t)| n == target && t.even_if_unsaved)
    })
}

/// The one call that writes these properties through the update target `name`: the properties
/// that write to it, and those whose value chooses it with `write-when`. Build it with the
/// context as it should be when the call is made, `$read` values included.
pub fn plan_update_target(
    definition: &Definition,
    changed: &[(String, Value)],
    name: &str,
    context: &ParamContext<'_>,
) -> Result<WriteCall, String> {
    check_names(definition, changed)?;
    let Some((_, target)) = definition.update.iter().find(|(n, _)| n == name) else {
        return Err(format!("`{name}` is not an update target"));
    };
    let entries = entries_for(definition, changed, name);
    // A target that takes the new value in its parameters gets it as text.
    let value_text = if !entries.is_empty()
        && target
            .params
            .iter()
            .any(|(_, p)| matches!(p, ParamValue::Value))
    {
        match entries.first().map(|e| &e.value) {
            Some(value) if !value.is_null() => Some(Value::String(scalar_text(value))),
            _ => {
                return Err(format!("target `{name}`: `$value` has no value to send"));
            }
        }
    } else {
        None
    };
    let call_context = ParamContext {
        value: value_text.as_ref().or(context.value),
        ..*context
    };
    let writers = writer_paths(definition, name);
    let mut call = build_call(
        name,
        target,
        (&entries, &writers),
        &call_context,
        definition.id_is_pieces(),
    )?;
    for (property_name, property) in &definition.properties {
        let Some((_, desired)) = changed.iter().find(|(n, _)| n == property_name) else {
            continue;
        };
        let chosen = property
            .write_when
            .iter()
            .any(|(key, reference)| reference.target == name && matches_key(key, desired));
        // A value that is taken away is carried by the call of its own that the property names.
        let taken_away =
            property.unset.as_deref() == Some(name) && is_taken_away(property, desired);
        if (chosen || taken_away) && !call.properties.contains(property_name) {
            call.properties.push(property_name.clone());
        }
        // A property whose value chooses the call is carried by it, whichever value chose it.
        if (chosen || taken_away) && property.commits_money(desired) {
            call.spends_money = true;
        }
    }
    Ok(call)
}

/// How many characters of a reported failure are kept for its reason.
const FAILURE_REASON_LIMIT: usize = 200;

/// A failure a call reported inside a successful response ("A failure inside a success" in
/// `docs/13`). `None` when the value at `pointer` is missing, null, `false`, an empty string, an
/// empty list or an empty map. Anything else is a failure, and the reason is the value as compact
/// JSON, cut to 200 characters (with `…` after them when it was longer).
pub fn reported_failure(response: &Value, pointer: &str) -> Option<String> {
    let mut scratch = Warnings::new();
    let found = match Reader::new(response, "failed", &mut scratch).value(pointer) {
        Lookup::Known(value) => value.clone(),
        _ => return None,
    };
    let none = match &found {
        Value::Null | Value::Bool(false) => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(map) => map.is_empty(),
        Value::Bool(true) | Value::Number(_) => false,
    };
    if none {
        return None;
    }
    let text = found.to_string();
    let mut chars = text.chars();
    let kept: String = chars.by_ref().take(FAILURE_REASON_LIMIT).collect();
    Some(if chars.next().is_some() {
        format!("{kept}…")
    } else {
        kept
    })
}
