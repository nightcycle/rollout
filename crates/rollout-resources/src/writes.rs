//! The typed form of the write keys of a definition, and their parser ("Writes" in `docs/13`).

use serde_json::Value;

use crate::chunked::ChunkedDef;
use crate::definition::{
    Expressions, Obj, ParamValue, Parsed, PropertyDef, WriteGuard, describe, invalid, join,
    parse_param_value_with, parse_params_with, parse_read_ref, pointer_problem,
    pointer_problem_with,
};
use crate::desired::normalize_desired;
use crate::member::{ONLY_SEGMENT, count_segments, id_segments};

/// How the body of a write call is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyKind {
    Json,
    Multipart,
    Raw,
    None,
}

impl BodyKind {
    /// The word a definition writes for it: `json`, `multipart`, `raw` or `none`.
    pub fn name(self) -> &'static str {
        match self {
            BodyKind::Json => "json",
            BodyKind::Multipart => "multipart",
            BodyKind::Raw => "raw",
            BodyKind::None => "none",
        }
    }
}

/// One write call: `create`, or one entry of `update`.
#[derive(Debug, Clone, PartialEq)]
pub struct TargetDef {
    pub op: String,
    pub params: Vec<(String, ParamValue)>,
    pub body: BodyKind,
    /// The query parameter that lists the fields written (`json` and `multipart` bodies).
    pub mask: Option<String>,
    /// Pointer to the new resource's ID in the response (`create` only).
    pub id: Option<String>,
    /// The properties whose values, joined by `/`, are the new item's ID, when the response does not
    /// say it (`create` only, instead of `id`): the project's values of those properties, in order.
    /// An item whose ID is its configuration's and its name together is made this way ("A create the
    /// list shows under another ID" in `docs/13`).
    pub id_from: Vec<String>,
    /// Pointer to the new identity of an uploaded file in the response.
    pub identity: Option<String>,
    pub costs_robux: bool,
    /// The call commits money (an ad campaign's budget). It is skipped unless `--allow-spending` is
    /// given. Only `create` has it ("A guard on spending" in `docs/13`).
    pub spends_money: bool,
    /// Body fields sent on every call: pointer to value, in file order.
    pub fixed: Vec<(String, FixedValue)>,
    /// How to wait for the operation this call starts ("Waiting for an operation" in `docs/13`).
    /// `create`, an update target and `remove` (a discard that is an operation) have one.
    pub wait: Option<Box<WaitDef>>,
    /// A call made straight after this one ("A follow-up call" in `docs/13`). Only `create` and
    /// update targets have one.
    pub then: Option<Box<ThenDef>>,
    /// The call replaces everything this target can write, so every property written to it is
    /// sent each time. Only update targets have it.
    pub whole: bool,
    /// Set on an update target only ("A call that goes last" in `docs/13`): the call goes after
    /// every other call the resource makes in the run, wherever the target is written under
    /// `update`, and is made only if each of them was made. The text says what going before them
    /// would do; a call that is held says it. `None`: the call goes where its target is written.
    pub after_all: Option<String>,
    /// Set on an update target only ("A move that waits for the item's other changes" in `docs/13`): the call goes after
    /// every other call the resource makes in the run, as `after-all` does, and is made only if every other change of the
    /// item in the run was made: a change that was held, refused, skipped as unreadable or failed holds it, the item fails
    /// for it, and the plan holds it too. The text says what going before them would do.
    pub after_changes: Option<String>,
    /// Set on an update target only ("A call that is sent when the ID of a new item could not be
    /// saved" in `docs/13`): when a run created the item, has its ID and still holds the lock, and
    /// the save of that ID failed, the call is still sent to the new item, and then the run stops.
    /// Roblox cannot create a campaign paused, so a campaign's pause is such a call: stopped before
    /// it, the campaign would run, and the entry that holds the address would keep every later run
    /// from pausing it. A call that commits money, or that waits for the others (`after-all`), is
    /// not one.
    pub even_if_unsaved: bool,
    /// Pointer, in the response (after `wait`, if there is one), to a failure the call reports
    /// inside a success ("A failure inside a success" in `docs/13`).
    pub failed: Option<String>,
    /// `judged-by-read: true`: a failure listed at `failed` does not say that nothing was made, so the read
    /// that confirms the call decides what was (an update's properties each confirmed or reported not
    /// written; a create the list shows is bound). Needs `failed`.
    pub judged_by_read: bool,
    /// One sentence from Roblox's document on what else this call does. Only a `remove` call has
    /// one. Shown, and changes nothing else.
    pub caution: Option<String>,
    /// Set on a `remove` call only ("`remove`" in `docs/13`): a 404 answer to it does not mean the
    /// item is gone, so the removal fails and the item stays in state. The sentence says what the
    /// 404 does mean here. `None`: a 404 is taken as the item already gone.
    pub not_found_is_not_gone: Option<String>,
    /// Set on a `remove` call only ("A removal whose answer says whether it was made" in `docs/13`):
    /// pointer, with one `$id` segment, to the flag in the answer that says whether this item was
    /// removed. `false` there is a failed removal; `true` is a removed item.
    pub confirmed_by: Option<String>,
    /// Set on `create` only ("A replacement that waits for the list" in `docs/13`): a replacement made by this create removes the old item only once the kind's list
    /// shows the new one.
    pub replace_after_listed: bool,
    /// Set on `create` only, with `replace-after-listed` ("A replacement that waits for approval" in `docs/13`): a
    /// replacement removes the old item only once the new item, as the list shows it, has the status the
    /// definition calls approved.
    pub approved_when: Option<Approval>,
    /// Set on a `remove` call only ("A removal that warns" in `docs/13`): the plan and the apply say so when the
    /// item the list shows has the value the definition names.
    pub warn_when: Option<RemovalWarning>,
    /// Set on an update target only ("A guard of one call" in `docs/13`): the conditions the item must meet, as
    /// Roblox reads it now, for this call to be made. Where a target has them they stand in place of the
    /// kind's `only-when` for the call; empty means the kind's guard (if it has one) holds this call as it holds
    /// every other.
    pub only_when: Vec<WriteGuard>,
    /// Set on `create` only ("What a new item reads as" in `docs/13`): the values a new item reads as, for judging the
    /// calls the project's values make after the create. A value the project sets that is the one listed is no change;
    /// the guard of each such call is judged against them. Property and value, in file order.
    pub starts_as: Vec<(String, Value)>,
    /// Set on `create` and an update target ("A file sent in chunks" in `docs/13`): a file larger than `above` bytes is sent
    /// through the five calls of Roblox's multipart upload instead of this target's one call. Boxed: it is large, and few
    /// targets have it.
    pub chunked: Option<Box<ChunkedDef>>,
}

/// What `approved-when` says: where, in a row of the kind's list, the item's review status is, which value is
/// approval, and which says it was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub at: String,
    pub is: String,
    pub refused: Option<String>,
}

/// What `warn-when` says: where, in a row of the kind's list, a status is, the value that warrants the warning,
/// and the sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovalWarning {
    pub at: String,
    pub is: String,
    pub text: String,
}

/// The call made straight after a write. No property writes into it.
#[derive(Debug, Clone, PartialEq)]
pub struct ThenDef {
    pub op: String,
    pub params: Vec<(String, ParamValue)>,
    /// `json` or `none`; the contract check rejects any other.
    pub body: BodyKind,
    /// Body fields: pointer to value, in file order.
    pub fixed: Vec<(String, FixedValue)>,
    /// As `TargetDef::failed`, read from this call's own response.
    pub failed: Option<String>,
    /// What the call's refusal means when there was nothing to publish ("A publish with nothing to publish" in `docs/13`).
    pub nothing_to_publish: Option<NothingToPublish>,
}

/// `nothing-to-publish`, on a follow-up call: Roblox refuses the call, with this status and code, because the draft the
/// write made holds no change from what is published. That means what was written is already published, so the write is
/// a success; `reset` is the call that then clears the draft that is left.
#[derive(Debug, Clone, PartialEq)]
pub struct NothingToPublish {
    pub status: u16,
    /// The `code` member of the refusal's body (`EmptyDraft`).
    pub code: String,
    /// What is said of it, in the report.
    pub text: String,
    pub reset: Option<ResetDef>,
}

/// The call that resets a draft: an operation with parameters, and a body of `json` (the draft's hash, which it quotes
/// from the response of the call that made the draft) or `none`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResetDef {
    pub op: String,
    pub params: Vec<(String, ParamValue)>,
    pub body: BodyKind,
    /// Body fields: pointer to value, in file order. `$response` is the response of the call that made the draft.
    pub fixed: Vec<(String, FixedValue)>,
}

/// How to wait for an operation that a write call started.
#[derive(Debug, Clone, PartialEq)]
pub struct WaitDef {
    /// The operation that reports progress. A GET.
    pub op: String,
    pub params: Vec<(String, ParamValue)>,
    /// Pointer, in the write's own response, to the ID of the operation to wait for.
    pub operation: String,
    /// The parameter of `op` that takes that ID.
    pub param: String,
    /// How the poll says the operation has finished.
    pub done: Done,
    /// Pointer to the reason, present when the operation finished by failing. With
    /// [`Done::Member`], below the operation's member.
    pub failed: Option<String>,
    /// `unknown-when`: a failure of the operation whose error says Roblox could not tell whether it did what was
    /// asked, so the outcome of the call is not known ("An operation whose failure says nothing was made" in `docs/13`).
    pub unknown_when: Option<UnknownWhen>,
}

/// Which failures of an operation leave its outcome open: the value at `at` in the finished operation, read as
/// text, is one of `is`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownWhen {
    pub at: String,
    pub is: Vec<String>,
}

/// How a poll says an operation has finished ("Waiting for an operation" in `docs/13`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Done {
    /// The value at this pointer reads `true`: `done`.
    Flag(String),
    /// The object at this pointer has a member named by the operation's ID, which holds the
    /// operation's result: `finished-in`. The pointers of the target's `id`, `identity` and
    /// `failed` are then read below that member.
    Member(String),
}

/// A body field sent on every call: a constant, or an ID taken from the context.
#[derive(Debug, Clone, PartialEq)]
pub struct FixedValue {
    pub value: ParamValue,
    /// Send an ID as a JSON number instead of text.
    pub integer: bool,
}

/// `main:/name` as a write: when target `main` runs, put the value at `/name` in its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteRef {
    pub target: String,
    pub pointer: String,
}

/// How the order of a kind's items is written ("Order" in `docs/13`). The body is always JSON.
#[derive(Debug, Clone, PartialEq)]
pub struct OrderDef {
    pub op: String,
    pub params: Vec<(String, ParamValue)>,
    /// Body fields sent on every call: pointer to value, in file order.
    pub fixed: Vec<(String, FixedValue)>,
    /// Pointer in the body to the array of item IDs, in order.
    pub ids: String,
    /// Send each ID as a JSON number instead of text.
    pub integer: bool,
    /// As `TargetDef::failed`.
    pub failed: Option<String>,
}

/// What removing a resource does.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum RemoveDef {
    /// Only drop the resource from state.
    #[default]
    None,
    /// Write these property values first, through the update targets, then drop it from state.
    Set(Vec<(String, Value)>),
    /// Call this operation, then drop the resource from state. Boxed: a call is a good deal larger
    /// than the other two.
    Call(Box<TargetDef>),
}

/// The write targets of a definition, as far as the parser of a property needs them.
pub(crate) struct Targets<'a> {
    pub(crate) create: Option<&'a TargetDef>,
    pub(crate) update: &'a [(String, TargetDef)],
}

impl Targets<'_> {
    pub(crate) fn body(&self, name: &str) -> Option<BodyKind> {
        if name == "create" {
            self.create.map(|t| t.body)
        } else {
            self.update
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, t)| t.body)
        }
    }

    /// The update target of this name, when the definition has one.
    pub(crate) fn update_target(&self, name: &str) -> Option<&TargetDef> {
        self.update.iter().find(|(n, _)| n == name).map(|(_, t)| t)
    }
}

fn body_kind(value: Option<&Value>, loc: &str) -> Parsed<BodyKind> {
    match value {
        None => invalid(loc, "required key is missing"),
        Some(Value::String(s)) => match s.as_str() {
            "json" => Ok(BodyKind::Json),
            "multipart" => Ok(BodyKind::Multipart),
            "raw" => Ok(BodyKind::Raw),
            "none" => Ok(BodyKind::None),
            other => invalid(
                loc,
                format!("expected json, multipart, raw or none, found \"{other}\""),
            ),
        },
        Some(other) => invalid(loc, format!("expected text, found {}", describe(other))),
    }
}

/// A pointer that names a place to write in a body of this kind.
fn check_write_pointer(pointer: &str, body: BodyKind, loc: &str) -> Parsed<()> {
    match body {
        BodyKind::Json if pointer.is_empty() => {
            invalid(loc, "a pointer into a json body must name a field")
        }
        BodyKind::Multipart if pointer.is_empty() => invalid(
            loc,
            "a pointer into a multipart body must name a form field",
        ),
        _ => Ok(()),
    }
}

/// No expression beyond the usual ones.
const PLAIN: Expressions = Expressions {
    response: false,
    read: false,
    idempotency: false,
    property: false,
    id_piece: false,
};
/// The calls a definition writes with: `$read` too, `$property.<name>` in their `params`, and `$id.<n>`,
/// which the contract check allows in a call on an existing item alone (not in a create).
pub(crate) const WRITE: Expressions = Expressions {
    response: false,
    read: true,
    idempotency: false,
    property: true,
    id_piece: true,
};
/// The `fixed` fields of a write call: `$read`, and `$idempotency`, which the contract check
/// allows in a create's alone, so that it can say where one is not allowed.
const WRITE_FIXED: Expressions = Expressions {
    response: false,
    read: true,
    idempotency: true,
    property: false,
    id_piece: true,
};
/// The `fixed` fields of an update target: the same, and `$property.<name>`, the value the item has.
/// A create is given the value the project sets, and `write` already carries that, so neither a
/// create nor a `remove` takes it here ("A property's value in a parameter" in `docs/13`).
const WRITE_FIXED_UPDATE: Expressions = Expressions {
    property: true,
    ..WRITE_FIXED
};
/// A follow-up call: `$read` and `$response`.
const THEN: Expressions = Expressions {
    response: true,
    read: true,
    idempotency: false,
    property: false,
    id_piece: false,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetRole {
    Create,
    Update,
    Remove,
}

/// One entry of `fixed`: a value as a parameter is, or `{ value: ..., type: integer }`.
fn parse_fixed_value(value: &Value, loc: &str, allow: Expressions) -> Parsed<FixedValue> {
    let (inner, integer, type_loc): (&Value, Option<String>, String) =
        if matches!(value, Value::Object(_)) {
            let mut o = Obj::new(value, loc)?;
            let value_loc = o.at("value");
            let type_loc = o.at("type");
            let inner = o.raw("value");
            let kind = o.raw("type");
            o.finish()?;
            let Some(inner) = inner else {
                return invalid(value_loc, "required key is missing");
            };
            match kind {
                Some(Value::String(s)) if s == "integer" => {}
                Some(other) => {
                    return invalid(
                        type_loc,
                        format!("expected `integer`, found {}", describe(other)),
                    );
                }
                None => return invalid(type_loc, "required key is missing"),
            }
            if matches!(inner, Value::Object(_)) {
                return invalid(value_loc, "expected a constant or an expression");
            }
            (inner, Some(value_loc), type_loc)
        } else {
            (value, None, loc.to_owned())
        };
    let here = integer.clone().unwrap_or_else(|| loc.to_owned());
    let parsed = parse_param_value_with(inner, &here, allow)?;
    if parsed == ParamValue::Value {
        return invalid(here, "`$value` is only allowed in a file `import`");
    }
    if parsed == ParamValue::Idempotency && integer.is_some() {
        return invalid(
            type_loc,
            "`$idempotency` is text, so `type: integer` cannot apply",
        );
    }
    Ok(FixedValue {
        value: parsed,
        integer: integer.is_some(),
    })
}

/// A target's `fixed` mapping, when it has one.
fn parse_fixed(
    value: Option<&Value>,
    loc: &str,
    body: BodyKind,
    allow: Expressions,
) -> Parsed<Vec<(String, FixedValue)>> {
    let mut fixed = Vec::new();
    let Some(value) = value else {
        return Ok(fixed);
    };
    let Value::Object(map) = value else {
        return invalid(
            loc,
            format!("expected a mapping, found {}", describe(value)),
        );
    };
    for (pointer, value) in map {
        let here = join(loc, pointer);
        if let Some(message) = pointer_problem(pointer, false) {
            return invalid(here, message);
        }
        check_write_pointer(pointer, body, &here)?;
        fixed.push((pointer.clone(), parse_fixed_value(value, &here, allow)?));
    }
    Ok(fixed)
}

/// The top-level `order` key.
pub(crate) fn parse_order(value: &Value) -> Parsed<OrderDef> {
    let mut o = Obj::new(value, "order")?;
    let op = o.required_string("op")?;
    let params = parse_params_with(o.raw("params"), &o.at("params"), PLAIN)?;
    let body_loc = o.at("body");
    if let Some(body) = o.raw("body")
        && body.as_str() != Some("json")
    {
        return invalid(
            body_loc,
            format!(
                "the body of an `order` call is always json, found {}",
                describe(body)
            ),
        );
    }
    let ids_loc = o.at("ids");
    let ids = match o.pointer("ids")? {
        Some(pointer) if pointer.is_empty() => {
            return invalid(ids_loc, "a pointer into a json body must name a field");
        }
        Some(pointer) => pointer,
        None => return invalid(ids_loc, "required key is missing"),
    };
    let type_loc = o.at("type");
    let integer = match o.raw("type") {
        None => false,
        Some(Value::String(s)) if s == "integer" => true,
        Some(other) => {
            return invalid(
                type_loc,
                format!("expected `integer`, found {}", describe(other)),
            );
        }
    };
    let failed = parse_failed(&mut o)?;
    let fixed_loc = o.at("fixed");
    let fixed_value = o.raw("fixed");
    o.finish()?;
    let fixed = parse_fixed(fixed_value, &fixed_loc, BodyKind::Json, PLAIN)?;
    Ok(OrderDef {
        op,
        params,
        fixed,
        ids,
        integer,
        failed,
    })
}

fn parse_target(value: &Value, loc: &str, role: TargetRole) -> Parsed<TargetDef> {
    let is_create = role == TargetRole::Create;
    let mut o = Obj::new(value, loc)?;
    let op = o.required_string("op")?;
    // `$read` parses everywhere in a target, so the contract check can say where it is not
    // allowed (on `create`).
    let params = parse_params_with(o.raw("params"), &o.at("params"), WRITE)?;
    let anonymous_loc = o.at("anonymous");
    if o.raw("anonymous").is_some() {
        return invalid(anonymous_loc, "a write target is never anonymous");
    }
    let body_loc = o.at("body");
    let body = body_kind(o.raw("body"), &body_loc)?;
    if role == TargetRole::Remove && !matches!(body, BodyKind::Json | BodyKind::None) {
        return invalid(body_loc, "a `remove` call has `body: none` or `body: json`");
    }
    if role == TargetRole::Remove {
        for key in ["mask", "id", "identity", "costs-robux", "then"] {
            if o.raw(key).is_some() {
                return invalid(o.at(key), format!("`{key}` is not allowed on `remove`"));
            }
        }
    }
    let caution_loc = o.at("caution");
    let caution = o.string("caution")?;
    if caution.is_some() && role != TargetRole::Remove {
        return invalid(caution_loc, "`caution` is only allowed on `remove`");
    }
    let not_found_loc = o.at("not-found-is-not-gone");
    let not_found_is_not_gone = o.string("not-found-is-not-gone")?;
    if not_found_is_not_gone.is_some() && role != TargetRole::Remove {
        return invalid(
            not_found_loc,
            "`not-found-is-not-gone` is only allowed on `remove`",
        );
    }
    let confirmed_loc = o.at("confirmed-by");
    let confirmed_by = confirmed_pointer(&mut o)?;
    if confirmed_by.is_some() && role != TargetRole::Remove {
        return invalid(confirmed_loc, "`confirmed-by` is only allowed on `remove`");
    }
    let replace_loc = o.at("replace-after-listed");
    let replace_after_listed = o.boolean("replace-after-listed")?.unwrap_or(false);
    if replace_after_listed && !is_create {
        return invalid(
            replace_loc,
            "`replace-after-listed` is only allowed on `create`",
        );
    }
    let approved_when = parse_approval(&mut o, is_create, replace_after_listed)?;
    let warn_when = parse_warning(&mut o, role)?;
    // The conditions are parsed with the kind, once its properties are known (`parse_definition`).
    // The values a new item reads as are parsed with the kind, once its properties are known (`parse_definition`).
    let starts_as_loc = o.at("starts-as");
    if o.raw("starts-as").is_some() && !is_create {
        return invalid(starts_as_loc, "`starts-as` is only allowed on `create`");
    }
    let only_when_loc = o.at("only-when");
    if o.raw("only-when").is_some() && role != TargetRole::Update {
        return invalid(
            only_when_loc,
            "`only-when` is only allowed on an update target",
        );
    }
    let mask_loc = o.at("mask");
    let mask = o.string("mask")?;
    if mask.is_some() && !matches!(body, BodyKind::Json | BodyKind::Multipart) {
        return invalid(
            mask_loc,
            "`mask` is only allowed with `body: json` or `body: multipart`",
        );
    }
    let id_loc = o.at("id");
    // The new item's ID is at a pointer in the response, or the project's values of some properties
    // joined: `id: [$property.scoringConfiguration, $property.name]`.
    let made_of_properties = match o.map.get("id") {
        Some(Value::Array(_)) => true,
        Some(Value::String(text)) => text.starts_with("$property."),
        _ => false,
    };
    let (id, id_from) = if made_of_properties {
        let parts: Vec<Value> = match o.raw("id") {
            Some(Value::Array(parts)) => parts.clone(),
            Some(single) => vec![single.clone()],
            None => Vec::new(),
        };
        (None, parse_id_properties(&parts, &id_loc)?)
    } else {
        (o.pointer("id")?, Vec::new())
    };
    if (id.is_some() || !id_from.is_empty()) && !is_create {
        return invalid(id_loc, "`id` is only allowed on `create`");
    }
    let identity = o.pointer("identity")?;
    let costs_robux = o.boolean("costs-robux")?.unwrap_or(false);
    let spends_loc = o.at("spends-money");
    let spends_money = o.boolean("spends-money")?.unwrap_or(false);
    if spends_money && !is_create {
        return invalid(spends_loc, "`spends-money` is only allowed on `create`");
    }
    let whole_loc = o.at("whole");
    let whole = o.boolean("whole")?.unwrap_or(false);
    if whole && role != TargetRole::Update {
        return invalid(whole_loc, "`whole` is only allowed on an update target");
    }
    if whole && mask.is_some() {
        return invalid(
            whole_loc,
            "`whole` and `mask` cannot be used together: a mask says the call is partial",
        );
    }
    let after_all_loc = o.at("after-all");
    let after_all = o.string("after-all")?;
    if after_all.is_some() && role != TargetRole::Update {
        return invalid(
            after_all_loc,
            "`after-all` is only allowed on an update target",
        );
    }
    let after_changes_loc = o.at("after-changes");
    let after_changes = o.string("after-changes")?;
    if after_changes.is_some() && role != TargetRole::Update {
        return invalid(
            after_changes_loc,
            "`after-changes` is only allowed on an update target",
        );
    }
    if after_changes.is_some() && after_all.is_some() {
        return invalid(
            after_changes_loc,
            "`after-changes` and `after-all` cannot be used together: both put the call after every other, and `after-changes` is the stricter",
        );
    }
    let unsaved_loc = o.at("even-if-unsaved");
    let even_if_unsaved = o.boolean("even-if-unsaved")?.unwrap_or(false);
    if even_if_unsaved && role != TargetRole::Update {
        return invalid(
            unsaved_loc,
            "`even-if-unsaved` is only allowed on an update target",
        );
    }
    if even_if_unsaved && after_changes.is_some() {
        return invalid(
            unsaved_loc,
            "`even-if-unsaved` and `after-changes` cannot be used together: a call that waits for every other change to have been made is not one to send when the rest cannot be",
        );
    }
    if even_if_unsaved && after_all.is_some() {
        return invalid(
            unsaved_loc,
            "`even-if-unsaved` and `after-all` cannot be used together: a call that waits for every other call to have been made is not one to send when the rest cannot be",
        );
    }
    let fixed_loc = o.at("fixed");
    let fixed_value = o.raw("fixed");
    let failed = parse_failed(&mut o)?;
    let judged_loc = o.at("judged-by-read");
    let judged_by_read = o.boolean("judged-by-read")?.unwrap_or(false);
    if judged_by_read && failed.is_none() {
        return invalid(
            judged_loc,
            "`judged-by-read` says what to do with a failure the answer lists, so the call needs `failed`",
        );
    }
    if judged_by_read && role == TargetRole::Remove {
        return invalid(
            judged_loc,
            "`judged-by-read` is only allowed on a create or an update target: a removal's answer is its evidence",
        );
    }
    let wait_loc = o.at("wait");
    let wait_value = o.raw("wait");
    if wait_value.is_some() && confirmed_by.is_some() {
        return invalid(
            wait_loc,
            "`wait` and `confirmed-by` cannot be used together on `remove`: `confirmed-by` reads the answer of the removal itself, and a wait replaces it with the finished operation",
        );
    }
    let then_loc = o.at("then");
    let then_value = o.raw("then");
    let chunked_loc = o.at("chunked");
    let chunked_value = o.raw("chunked");
    if chunked_value.is_some() {
        if role == TargetRole::Remove {
            return invalid(
                chunked_loc,
                "`chunked` is only allowed on `create` and an update target",
            );
        }
        if body != BodyKind::Multipart {
            return invalid(
                chunked_loc,
                "`chunked` needs `body: multipart`: it sends the file the form would have carried",
            );
        }
        if wait_value.is_none() {
            return invalid(
                chunked_loc,
                "`chunked` needs `wait`: the upload's last call answers with the operation to wait for, as the one call does",
            );
        }
    }
    o.finish()?;
    let fixed_allows = if role == TargetRole::Update {
        WRITE_FIXED_UPDATE
    } else {
        WRITE_FIXED
    };
    let fixed = parse_fixed(fixed_value, &fixed_loc, body, fixed_allows)?;
    let wait = wait_value
        .map(|v| parse_wait(v, &wait_loc).map(Box::new))
        .transpose()?;
    let then = then_value
        .map(|v| parse_then(v, &then_loc).map(Box::new))
        .transpose()?;
    let chunked = chunked_value
        .map(|v| crate::chunked::parse_chunked(v, &chunked_loc).map(Box::new))
        .transpose()?;
    Ok(TargetDef {
        op,
        params,
        body,
        mask,
        id,
        id_from,
        identity,
        costs_robux,
        spends_money,
        fixed,
        wait,
        then,
        whole,
        after_all,
        after_changes,
        even_if_unsaved,
        failed,
        judged_by_read,
        caution,
        not_found_is_not_gone,
        confirmed_by,
        replace_after_listed,
        approved_when,
        warn_when,
        only_when: Vec::new(),
        starts_as: Vec::new(),
        chunked,
    })
}

/// `create.id` written as expressions: one or more `$property.<name>`, each the project's value of a
/// property of the kind. The ID of the new item is those values joined by `/`.
fn parse_id_properties(parts: &[Value], loc: &str) -> Parsed<Vec<String>> {
    if parts.is_empty() {
        return invalid(loc, "an `id` made of properties names at least one");
    }
    let mut names: Vec<String> = Vec::with_capacity(parts.len());
    for (index, part) in parts.iter().enumerate() {
        let here = if parts.len() > 1 {
            format!("{loc}[{index}]")
        } else {
            loc.to_owned()
        };
        let parsed = match part {
            Value::String(text) if text.starts_with("$property.") => {
                parse_param_value_with(part, &here, WRITE)?
            }
            other => {
                return invalid(
                    here,
                    format!(
                        "expected `$property.<name>` (or a JSON pointer, written alone), found {}",
                        describe(other)
                    ),
                );
            }
        };
        let ParamValue::Property(name) = parsed else {
            return invalid(here, "expected `$property.<name>`");
        };
        if names.contains(&name) {
            return invalid(
                here,
                format!("`$property.{name}` is one piece of an `id` at most"),
            );
        }
        names.push(name);
    }
    Ok(names)
}

/// The `then` key of `create` or an update target.
fn parse_then(value: &Value, loc: &str) -> Parsed<ThenDef> {
    let mut o = Obj::new(value, loc)?;
    let op = o.required_string("op")?;
    let params = parse_params_with(o.raw("params"), &o.at("params"), THEN)?;
    let body_loc = o.at("body");
    let failed = parse_failed(&mut o)?;
    let body = body_kind(o.raw("body"), &body_loc)?;
    let fixed_loc = o.at("fixed");
    let fixed_value = o.raw("fixed");
    let nothing_loc = o.at("nothing-to-publish");
    let nothing = o.raw("nothing-to-publish");
    o.finish()?;
    let fixed = parse_fixed(fixed_value, &fixed_loc, body, THEN)?;
    let nothing_to_publish = match nothing {
        Some(value) => Some(parse_nothing_to_publish(value, &nothing_loc)?),
        None => None,
    };
    Ok(ThenDef {
        op,
        params,
        body,
        fixed,
        failed,
        nothing_to_publish,
    })
}

/// `then.nothing-to-publish`: `{ status, code, text, reset: { op, params, body?, fixed? } }`.
fn parse_nothing_to_publish(value: &Value, loc: &str) -> Parsed<NothingToPublish> {
    let mut o = Obj::new(value, loc)?;
    let status_loc = o.at("status");
    let status = match o.raw("status") {
        Some(Value::Number(n)) => match n.as_u64().and_then(|n| u16::try_from(n).ok()) {
            Some(status) if (400..600).contains(&status) => status,
            _ => return invalid(status_loc, "expected an HTTP error status such as 400"),
        },
        Some(other) => {
            return invalid(
                status_loc,
                format!("expected a number, found {}", describe(other)),
            );
        }
        None => return invalid(status_loc, "required key is missing"),
    };
    let code_loc = o.at("code");
    let code = o.required_string("code")?;
    let text_loc = o.at("text");
    let text = o.required_string("text")?;
    let reset_loc = o.at("reset");
    let reset_value = o.raw("reset");
    o.finish()?;
    if code.trim().is_empty() {
        return invalid(code_loc, "the code is empty");
    }
    if text.trim().is_empty() {
        return invalid(text_loc, "the sentence is empty");
    }
    let reset = match reset_value {
        None => None,
        Some(value) => {
            let mut r = Obj::new(value, &reset_loc)?;
            let op = r.required_string("op")?;
            let params = parse_params_with(r.raw("params"), &r.at("params"), PLAIN)?;
            let body_loc = r.at("body");
            let body = match r.raw("body") {
                None => BodyKind::None,
                other => body_kind(other, &body_loc)?,
            };
            let fixed_loc = r.at("fixed");
            let fixed_value = r.raw("fixed");
            r.finish()?;
            if !matches!(body, BodyKind::Json | BodyKind::None) {
                return invalid(body_loc, "a reset call sends json or no body");
            }
            let fixed = parse_fixed(fixed_value, &fixed_loc, body, THEN)?;
            Some(ResetDef {
                op,
                params,
                body,
                fixed,
            })
        }
    };
    Ok(NothingToPublish {
        status,
        code,
        text,
        reset,
    })
}

/// The `wait` key of `create` or an update target.
fn parse_wait(value: &Value, loc: &str) -> Parsed<WaitDef> {
    let mut o = Obj::new(value, loc)?;
    let op = o.required_string("op")?;
    let params = parse_params_with(o.raw("params"), &o.at("params"), PLAIN)?;
    let operation_loc = o.at("operation");
    let operation = non_empty_pointer(operation_pointer(&mut o)?, operation_loc)?;
    let param = o.required_string("param")?;
    let done_loc = o.at("done");
    let finished_loc = o.at("finished-in");
    let flag = o.pointer("done")?;
    let member = o.pointer("finished-in")?;
    let done = match (flag, member) {
        (Some(flag), None) => Done::Flag(non_empty_pointer(Some(flag), done_loc)?),
        (None, Some(map)) => Done::Member(non_empty_pointer(Some(map), finished_loc)?),
        (None, None) => {
            return invalid(
                done_loc,
                "a wait needs `done` (a flag that reads true) or `finished-in` (a map of the finished operations, by ID)",
            );
        }
        (Some(_), Some(_)) => {
            return invalid(
                finished_loc,
                "`done` and `finished-in` cannot be used together: a wait ends by one of them",
            );
        }
    };
    let failed_loc = o.at("failed");
    let failed = match o.pointer("failed")? {
        Some(pointer) if pointer.is_empty() => {
            return invalid(failed_loc, "a pointer here must name a field");
        }
        other => other,
    };
    let unknown_when = parse_unknown_when(&mut o, failed.is_some())?;
    o.finish()?;
    Ok(WaitDef {
        op,
        params,
        operation,
        param,
        done,
        failed,
        unknown_when,
    })
}

/// `wait.operation`: a pointer in which one segment may be `$only`, the one member of an object.
fn operation_pointer(o: &mut Obj<'_>) -> Parsed<Option<String>> {
    let loc = o.at("operation");
    match o.raw("operation") {
        None => Ok(None),
        Some(Value::String(text)) => {
            if count_segments(text, ONLY_SEGMENT) > 1 {
                return invalid(
                    loc,
                    format!("a pointer has one `{ONLY_SEGMENT}` segment at most"),
                );
            }
            // Everything else of the pointer is checked as any pointer is.
            let plain = text.replace(&format!("/{ONLY_SEGMENT}"), "/only");
            match pointer_problem(&plain, false) {
                None => Ok(Some(text.clone())),
                Some(message) => invalid(loc, message),
            }
        }
        Some(other) => invalid(
            loc,
            format!(
                "expected a JSON pointer such as /name, found {}",
                describe(other)
            ),
        ),
    }
}

/// `approved-when` on `create`: `{ at: <pointer>, is: <value>, refused: <value> }`, with `replace-after-listed`.
fn parse_approval(
    o: &mut Obj<'_>,
    is_create: bool,
    replace_after_listed: bool,
) -> Parsed<Option<Approval>> {
    let loc = o.at("approved-when");
    let Some(value) = o.raw("approved-when") else {
        return Ok(None);
    };
    if !is_create {
        return invalid(loc, "`approved-when` is only allowed on `create`");
    }
    if !replace_after_listed {
        return invalid(
            loc,
            "`approved-when` needs `replace-after-listed: true`: an item is approved as the list shows it",
        );
    }
    let mut inner = Obj::new(value, &loc)?;
    let at = inner.required_pointer("at")?;
    let is = inner.required_string("is")?;
    let refused = inner.string("refused")?;
    inner.finish()?;
    Ok(Some(Approval { at, is, refused }))
}

/// `warn-when` on `remove`: `{ at: <pointer>, is: <value>, text: <sentence> }`.
fn parse_warning(o: &mut Obj<'_>, role: TargetRole) -> Parsed<Option<RemovalWarning>> {
    let loc = o.at("warn-when");
    let Some(value) = o.raw("warn-when") else {
        return Ok(None);
    };
    if role != TargetRole::Remove {
        return invalid(loc, "`warn-when` is only allowed on `remove`");
    }
    let mut inner = Obj::new(value, &loc)?;
    let at = inner.required_pointer("at")?;
    let is = inner.required_string("is")?;
    let text = inner.required_string("text")?;
    inner.finish()?;
    Ok(Some(RemovalWarning { at, is, text }))
}

/// `confirmed-by`: a pointer with exactly one `$id` segment.
fn confirmed_pointer(o: &mut Obj<'_>) -> Parsed<Option<String>> {
    let loc = o.at("confirmed-by");
    match o.raw("confirmed-by") {
        None => Ok(None),
        Some(Value::String(text)) => {
            if let Some(message) = pointer_problem_with(text, false, true) {
                return invalid(loc, message);
            }
            if id_segments(text) != 1 {
                return invalid(
                    loc,
                    "`confirmed-by` names the flag for this item with one `$id` segment, such as /$id: the member of the answer whose key is the item's ID",
                );
            }
            Ok(Some(text.clone()))
        }
        Some(other) => invalid(
            loc,
            format!(
                "expected a JSON pointer such as /$id, found {}",
                describe(other)
            ),
        ),
    }
}

fn non_empty_pointer(pointer: Option<String>, loc: String) -> Parsed<String> {
    match pointer {
        None => invalid(loc, "required key is missing"),
        Some(p) if p.is_empty() => invalid(loc, "a pointer here must name a field"),
        Some(p) => Ok(p),
    }
}

pub(crate) fn parse_create(value: &Value) -> Parsed<TargetDef> {
    parse_target(value, "create", TargetRole::Create)
}

pub(crate) fn parse_update(value: &Value) -> Parsed<Vec<(String, TargetDef)>> {
    let Value::Object(map) = value else {
        return invalid(
            "update",
            format!("expected a mapping, found {}", describe(value)),
        );
    };
    if map.is_empty() {
        return invalid("update", "needs at least one target");
    }
    let mut out = Vec::new();
    for (name, target) in map {
        let loc = join("update", name);
        if name == "create" || name == "item" || name == "remove" {
            return invalid(
                loc,
                format!("`{name}` is reserved and cannot name a target"),
            );
        }
        out.push((
            name.clone(),
            parse_target(target, &loc, TargetRole::Update)?,
        ));
    }
    Ok(out)
}

pub(crate) fn parse_remove(
    value: &Value,
    properties: &[(String, PropertyDef)],
) -> Parsed<RemoveDef> {
    if let Value::String(s) = value {
        return if s == "none" {
            Ok(RemoveDef::None)
        } else {
            invalid(
                "remove",
                format!(
                    "expected `none`, a mapping with `set`, or a mapping with `op`, found \"{s}\""
                ),
            )
        };
    }
    if let Value::Object(map) = value
        && map.contains_key("op")
    {
        if map.contains_key("set") {
            return invalid("remove.set", "`set` and `op` cannot be used together");
        }
        return Ok(RemoveDef::Call(Box::new(parse_target(
            value,
            "remove",
            TargetRole::Remove,
        )?)));
    }
    let mut o = Obj::new(value, "remove")?;
    let set_loc = o.at("set");
    let set = o.raw("set");
    o.finish()?;
    let Some(set) = set else {
        return invalid(
            "remove",
            "expected `none`, a mapping with `set`, or a mapping with `op`",
        );
    };
    let Value::Object(map) = set else {
        return invalid(
            set_loc,
            format!("expected a mapping, found {}", describe(set)),
        );
    };
    if map.is_empty() {
        return invalid(set_loc, "needs at least one property");
    }
    let mut out = Vec::new();
    for (name, value) in map {
        let here = join(&set_loc, name);
        let Some((_, property)) = properties.iter().find(|(n, _)| n == name) else {
            return invalid(here, format!("there is no property `{name}`"));
        };
        match normalize_desired(name, property, value) {
            Ok(canonical) => out.push((name.clone(), canonical)),
            Err(message) => return invalid(here, message),
        }
    }
    Ok(RemoveDef::Set(out))
}

/// `target:/pointer`, checked against the body kind of the target when the target is known.
pub(crate) fn parse_write_ref(value: &Value, loc: &str, targets: &Targets<'_>) -> Parsed<WriteRef> {
    let Value::String(text) = value else {
        return invalid(
            loc,
            format!("expected `target:/pointer`, found {}", describe(value)),
        );
    };
    let reference = parse_read_ref(text, loc, false)?;
    if reference.source == "remove" {
        return invalid(loc, "`remove` is reserved and cannot be written to");
    }
    if let Some(body) = targets.body(&reference.source) {
        check_write_pointer(&reference.pointer, body, loc)?;
    }
    Ok(WriteRef {
        target: reference.source,
        pointer: reference.pointer,
    })
}

pub(crate) fn parse_write(
    value: &Value,
    loc: &str,
    targets: &Targets<'_>,
) -> Parsed<Vec<WriteRef>> {
    match value {
        Value::Array(items) => {
            if items.is_empty() {
                return invalid(loc, "a list of writes must not be empty");
            }
            items
                .iter()
                .enumerate()
                .map(|(i, item)| parse_write_ref(item, &format!("{loc}[{i}]"), targets))
                .collect()
        }
        other => Ok(vec![parse_write_ref(other, loc, targets)?]),
    }
}

/// A `write-when` key. YAML keys reach us as text, so `true` and `"true"` cannot be told apart:
/// text that reads as a boolean or a number becomes one.
fn when_key(text: &str) -> Value {
    match text {
        "true" => return Value::Bool(true),
        "false" => return Value::Bool(false),
        _ => {}
    }
    if let Ok(i) = text.parse::<i64>() {
        return Value::from(i);
    }
    if let Ok(f) = text.parse::<f64>()
        && let Some(n) = crate::desired::canonical_number(f)
    {
        return n;
    }
    Value::String(text.to_owned())
}

/// What is wrong with writing a property's value at `pointer` of the body of `target` when the
/// value chooses the call (`write-when: { value: target:/pointer }`, "A property's `write`" in
/// `docs/13`), or `None`. The call is one whose body is built field by field, and whatever else the
/// definition says of such a call must not need to know which properties a call carries: a `mask`
/// and a `whole` target bring the properties that share a field along, which only a `write`, which
/// does not depend on the value, can say.
pub(crate) fn when_pointer_problem(target: &TargetDef, pointer: &str) -> Option<String> {
    if target.body != BodyKind::Json {
        return Some(format!(
            "`write-when` writes a value into a field of a `json` body, and this target has `body: {}`",
            target.body.name()
        ));
    }
    if target.mask.is_some() {
        return Some(
            "`write-when` cannot write into a target with a `mask`: what shares a field is written together, and only `write` says what that is"
                .to_owned(),
        );
    }
    if target.whole {
        return Some(
            "`write-when` cannot write into a `whole` target, which carries every property written to it on every call"
                .to_owned(),
        );
    }
    if pointer == WHOLE_BODY {
        return Some("`write-when` writes a value at a field, not as the whole body".to_owned());
    }
    if segments(pointer).iter().any(|segment| is_position(segment)) {
        return Some(
            "`write-when` writes a value at a field of an object, not at a position in a list"
                .to_owned(),
        );
    }
    None
}

/// The `write-when` key of a property: a map from a value to the call it chooses. An entry is a
/// target's name, for a target with `body: none` (the call itself is the write), or `target:/pointer`,
/// for a `json` body, where the property's value is written at the pointer, as `write` writes it,
/// but only when the value is the entry's. The entry's `pointer` is empty in the first form.
pub(crate) fn parse_write_when(
    value: &Value,
    loc: &str,
    targets: &Targets<'_>,
) -> Parsed<WriteWhen> {
    let Value::Object(map) = value else {
        return invalid(
            loc,
            format!("expected a mapping, found {}", describe(value)),
        );
    };
    if map.is_empty() {
        return invalid(loc, "needs at least one value");
    }
    let mut out = Vec::new();
    let mut holds: Vec<(Value, String)> = Vec::new();
    for (key, target) in map {
        let here = join(loc, key);
        match target {
            // `{ hold: "reason" }`: a value no call writes. The plan holds a change to it, with the sentence.
            Value::Object(entry) => {
                let mut o = Obj::new(target, &here)?;
                let text_loc = o.at("hold");
                let text = o.required_string("hold")?;
                o.finish()?;
                if text.trim().is_empty() {
                    return invalid(text_loc, "the sentence that says why is empty");
                }
                let _ = entry;
                holds.push((when_key(key), text));
            }
            Value::String(name) if name == "remove" => {
                return invalid(here, "`remove` is reserved and cannot be selected");
            }
            // `target:/pointer`: a target's name has no colon, so this is the form with a field.
            Value::String(text) if text.contains(':') => {
                let reference = parse_write_ref(target, &here, targets)?;
                if reference.pointer.is_empty() {
                    return invalid(
                        here,
                        "expected a target name, or `target:/pointer` with a field after the colon",
                    );
                }
                if let Some(call) = targets.update_target(&reference.target)
                    && let Some(problem) = when_pointer_problem(call, &reference.pointer)
                {
                    return invalid(here, problem);
                }
                out.push((when_key(key), reference));
            }
            Value::String(name) if !name.is_empty() => {
                out.push((
                    when_key(key),
                    WriteRef {
                        target: name.clone(),
                        pointer: String::new(),
                    },
                ));
            }
            other => {
                return invalid(
                    here,
                    format!("expected a target name, found {}", describe(other)),
                );
            }
        }
    }
    Ok((out, holds))
}

/// What a property's `write-when` says: the value to the call it chooses, and the values that no call writes,
/// each with the sentence that says why.
pub(crate) type WriteWhen = (Vec<(Value, WriteRef)>, Vec<(Value, String)>);

/// The `failed` key of a write call: a pointer, in its response, to a failure reported inside a
/// success.
fn parse_failed(o: &mut Obj<'_>) -> Parsed<Option<String>> {
    let loc = o.at("failed");
    match o.pointer("failed")? {
        Some(pointer) if pointer.is_empty() => invalid(loc, "a pointer here must name a field"),
        other => Ok(other),
    }
}

/// Whether a pointer segment is a position in a list: only ASCII digits, and no leading zero
/// unless it is `0` itself ("Lists in a body" in `docs/13`).
pub(crate) fn is_position(segment: &str) -> bool {
    !segment.is_empty()
        && segment.bytes().all(|b| b.is_ascii_digit())
        && (segment == "0" || !segment.starts_with('0'))
}

fn unescape(segment: &str) -> String {
    segment.replace("~1", "/").replace("~0", "~")
}

/// The unescaped segments of a pointer.
pub(crate) fn segments(pointer: &str) -> Vec<String> {
    pointer.split('/').skip(1).map(unescape).collect::<Vec<_>>()
}

/// Two pointers of one body that disagree about what stands at the same place: one names a field
/// there and the other a position in a list.
fn body_conflict(pointers: &[&str]) -> Option<(String, String)> {
    let paths: Vec<Vec<String>> = pointers.iter().map(|p| segments(p)).collect();
    for (i, a) in paths.iter().enumerate() {
        for (j, b) in paths.iter().enumerate().skip(i + 1) {
            let same = a.iter().zip(b.iter()).take_while(|(x, y)| x == y).count();
            if let (Some(x), Some(y)) = (a.get(same), b.get(same))
                && is_position(x) != is_position(y)
            {
                return Some((pointers[i].to_owned(), pointers[j].to_owned()));
            }
        }
    }
    None
}

/// The pointers one target puts in its body, checked for a field and a position at the same place.
fn check_one_body(loc: &str, body: BodyKind, pointers: &[&str]) -> Parsed<()> {
    let groups: Vec<Vec<&str>> = match body {
        BodyKind::Json => vec![pointers.to_vec()],
        BodyKind::Multipart => {
            // Each form field holds its own document, and the field's name is not part of it.
            let mut fields: Vec<(String, Vec<&str>)> = Vec::new();
            for pointer in pointers {
                let path = segments(pointer);
                if path.len() < 2 {
                    continue;
                }
                match fields.iter_mut().find(|(name, _)| *name == path[0]) {
                    Some((_, list)) => list.push(pointer),
                    None => fields.push((path[0].clone(), vec![pointer])),
                }
            }
            fields.into_iter().map(|(_, list)| list).collect()
        }
        BodyKind::Raw | BodyKind::None => return Ok(()),
    };
    for group in groups {
        let inner: Vec<String> = if body == BodyKind::Multipart {
            group
                .iter()
                .map(|p| {
                    let path = segments(p);
                    path[1..]
                        .iter()
                        .map(|s| format!("/{}", s.replace('~', "~0").replace('/', "~1")))
                        .collect::<String>()
                })
                .collect()
        } else {
            group.iter().map(|p| (*p).to_owned()).collect()
        };
        let refs: Vec<&str> = inner.iter().map(String::as_str).collect();
        if let Some((a, b)) = body_conflict(&refs) {
            let index = |wanted: &str| inner.iter().position(|p| p == wanted);
            let name = |wanted: &str| {
                index(wanted)
                    .and_then(|i| group.get(i))
                    .map_or_else(|| wanted.to_owned(), |p| (*p).to_owned())
            };
            return invalid(
                loc,
                format!(
                    "`{}` and `{}` cannot both be written: at the same place in the body one names a field and the other a position in a list",
                    name(&a),
                    name(&b)
                ),
            );
        }
    }
    Ok(())
}

/// Why the update target `name`, which is marked `even-if-unsaved`, is not one to send when the ID
/// of a new item could not be saved: a property marked `money` is written to it, or its value
/// chooses it and the value is one that `money` names. A call that is sent without its item's ID
/// saved commits nothing: what spends waits for the save. `None` when the target is fine.
///
/// The contract check says it. Loading does not: a patch file may name `paused` in a campaign's
/// `money`, and the definition then loads and means what it says, so apply is what does not send
/// such a call without the ID saved ("A call that is sent when the ID of a new item could not be
/// saved" in `docs/13`).
pub(crate) fn unsaved_call_commits_money(
    name: &str,
    properties: &[(String, PropertyDef)],
) -> Option<String> {
    for (property_name, property) in properties {
        if !property.money.is_marked() {
            continue;
        }
        let writes = property
            .write
            .iter()
            .chain(property.flag_writes.iter().map(|(_, r)| r))
            .any(|r| r.target == name);
        if writes {
            return Some(format!(
                "`even-if-unsaved` is for a call that commits no money, and `{property_name}`, which is marked `money`, is written to `{name}`"
            ));
        }
        for (value, chosen) in &property.write_when {
            if chosen.target == name && property.commits_money(value) {
                let shown = match value {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                return Some(format!(
                    "`even-if-unsaved` is for a call that commits no money, and `{property_name}` is marked `money` for `{shown}`, a value that chooses `{name}`"
                ));
            }
        }
    }
    None
}

/// The pointer that writes a property's value as the whole body.
pub(crate) const WHOLE_BODY: &str = "/";

/// A `json` target that a property writes with `/` takes that property's value as the whole body
/// ("A value as the body" in `docs/13`). Nothing else may go into such a body: no `fixed`, `mask`
/// or `whole`, and no other write. `name` is the target's name under `update`, or `create`.
fn check_value_body(
    loc: &str,
    name: &str,
    target: &TargetDef,
    properties: &[(String, PropertyDef)],
) -> Parsed<()> {
    if target.body != BodyKind::Json {
        return Ok(());
    }
    // Every write into the target: the property, whether it is a flags member, and the pointer.
    let mut writers: Vec<(&str, bool, &str)> = Vec::new();
    for (property_name, property) in properties {
        for reference in property.write.iter().filter(|r| r.target == name) {
            writers.push((property_name, false, &reference.pointer));
        }
        for (_, reference) in property
            .flag_writes
            .iter()
            .filter(|(_, r)| r.target == name)
        {
            writers.push((property_name, true, &reference.pointer));
        }
    }
    if !writers.iter().any(|(_, _, pointer)| *pointer == WHOLE_BODY) {
        return Ok(());
    }
    if let Some((property, true, _)) = writers.iter().find(|(_, _, p)| *p == WHOLE_BODY) {
        return invalid(
            format!("properties.{property}.members"),
            "a flags member cannot be written as the whole body",
        );
    }
    if !target.fixed.is_empty() {
        return invalid(
            join(loc, "fixed"),
            "a body that is the value by itself has no `fixed` fields",
        );
    }
    if target.mask.is_some() {
        return invalid(
            join(loc, "mask"),
            "a body that is the value by itself has no `mask`",
        );
    }
    if target.whole {
        return invalid(
            join(loc, "whole"),
            "a body that is the value by itself cannot be `whole`",
        );
    }
    if let Some((property, _, _)) = writers.get(1) {
        return invalid(
            format!("properties.{property}.write"),
            format!(
                "`{name}` takes one property's value as the whole body, so nothing else is written to it"
            ),
        );
    }
    Ok(())
}

/// Every body of the definition, checked for a field and a position at the same place, as far as
/// the pointers can be seen when the definition is parsed. The rest is found when a call is built.
pub(crate) fn check_bodies(
    create: Option<&TargetDef>,
    update: &[(String, TargetDef)],
    remove: &RemoveDef,
    order: Option<&OrderDef>,
    properties: &[(String, PropertyDef)],
) -> Parsed<()> {
    let written = |target: &str| -> Vec<&str> {
        let mut out = Vec::new();
        for (_, property) in properties {
            out.extend(
                property
                    .write
                    .iter()
                    .chain(property.flag_writes.iter().map(|(_, r)| r))
                    .filter(|r| r.target == target)
                    .map(|r| r.pointer.as_str()),
            );
            // A `write-when` entry that names a field writes there when its value is chosen.
            out.extend(
                property
                    .write_when
                    .iter()
                    .map(|(_, r)| r)
                    .filter(|r| r.target == target && !r.pointer.is_empty())
                    .map(|r| r.pointer.as_str()),
            );
        }
        out
    };
    let mut all: Vec<(String, &TargetDef, Vec<&str>)> = Vec::new();
    if let Some(create) = create {
        all.push(("create".to_owned(), create, written("create")));
    }
    for (name, target) in update {
        all.push((format!("update.{name}"), target, written(name)));
    }
    if let RemoveDef::Call(target) = remove {
        all.push(("remove".to_owned(), target, Vec::new()));
    }
    for (loc, target, writes) in &all {
        let target_name = loc.strip_prefix("update.").unwrap_or(loc);
        check_value_body(loc, target_name, target, properties)?;
        let mut pointers: Vec<&str> = target.fixed.iter().map(|(p, _)| p.as_str()).collect();
        pointers.extend(writes.iter().copied());
        check_one_body(loc, target.body, &pointers)?;
        if let Some(then) = &target.then {
            let fixed: Vec<&str> = then.fixed.iter().map(|(p, _)| p.as_str()).collect();
            check_one_body(&format!("{loc}.then"), then.body, &fixed)?;
        }
    }
    if let Some(order) = order {
        let fixed: Vec<&str> = order.fixed.iter().map(|(p, _)| p.as_str()).collect();
        check_one_body("order", BodyKind::Json, &fixed)?;
    }
    Ok(())
}

/// `unknown-when` of a `wait`: `{ at: <pointer>, is: <text or a list of texts> }`, the failures of the operation whose
/// outcome is not known. It needs `failed`: it says which of the failures that key reports are of that kind.
fn parse_unknown_when(o: &mut Obj<'_>, has_failed: bool) -> Parsed<Option<UnknownWhen>> {
    let loc = o.at("unknown-when");
    let Some(value) = o.raw("unknown-when") else {
        return Ok(None);
    };
    if !has_failed {
        return invalid(
            loc,
            "`unknown-when` says which of the failures `failed` reports leave the outcome open, so the wait needs `failed`",
        );
    }
    let mut inner = Obj::new(value, &loc)?;
    let at_loc = inner.at("at");
    let at = inner.required_pointer("at")?;
    if at.is_empty() {
        return invalid(at_loc, "a pointer here must name a field");
    }
    let is_loc = inner.at("is");
    let raw = inner.raw("is").cloned();
    inner.finish()?;
    let listed: Vec<Value> = match raw {
        None => return invalid(is_loc, "required key is missing"),
        Some(Value::Array(items)) if items.is_empty() => {
            return invalid(is_loc, "needs a value, and the list is empty");
        }
        Some(Value::Array(items)) => items,
        Some(single) => vec![single],
    };
    let mut is: Vec<String> = Vec::new();
    for item in listed {
        match item {
            Value::String(text) if !text.is_empty() => {
                if !is.contains(&text) {
                    is.push(text);
                }
            }
            other => {
                return invalid(is_loc, format!("expected text, found {}", describe(&other)));
            }
        }
    }
    Ok(Some(UnknownWhen { at, is }))
}
