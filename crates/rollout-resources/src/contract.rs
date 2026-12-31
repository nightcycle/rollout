//! Checking a definition against the spec ("Contract rules" in `docs/13`).

use std::collections::{BTreeMap, BTreeSet};

use rbx_web::spec::{Method, Spec, request_fields, response_fields};

use crate::chunked::ChunkedDef;
use crate::definition::{
    Definition, IdPart, KEY_ID, ListDef, Money, PIECES_ID, PROPERTY_PLACES, ParamValue,
    PropertyKind, ReadRef, blocked_writes_problems, content_type_problems, context_name,
    create_id_problems, example_label_problem, input_problems, money_name_problems,
    observed_problems, pieces_problems, refusal_problems, starts_as_problems, write_guard_problems,
};
use crate::map_fields::{MEMBER, member_fields};
use crate::member::{ID_SEGMENT, ONLY_SEGMENT, split_id_segment};
use crate::required::{request_schema, unwritten_required};
use crate::writes::{
    BodyKind, Done, FixedValue, RemoveDef, TargetDef, ThenDef, WHOLE_BODY, WaitDef, WriteRef,
    is_position, segments, when_pointer_problem,
};

/// One thing wrong between a definition and the spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractProblem {
    /// `unknown-operation`, `unknown-parameter`, `unknown-pointer`, `unknown-source`,
    /// `bad-expression`, `duplicate-enum-value`, `flag-not-boolean`, `unknown-target`,
    /// `unknown-write-pointer`, `bad-raw-target`, `bad-write`, `bad-context`,
    /// `unknown-context`, `unknown-property`, `bad-label`, `bad-list`, `bad-order`, `bad-wait`,
    /// `bad-id`, `bad-then`, `bad-read`, `bad-observed`, `bad-chunked` or `missing-required`.
    pub kind: String,
    /// Where in the definition, such as `properties.icon.import[1].op`.
    pub location: String,
    pub message: String,
}

/// A call to check for the fields Roblox requires: where it is in the definition, its operation,
/// body, whether it has a mask, and the pointers written into it (as segments).
type RequiredCheck = (String, String, BodyKind, bool, Vec<Vec<String>>);

/// What the spec says about one operation.
struct OpInfo {
    is_get: bool,
    method: Method,
    params: BTreeSet<String>,
    /// Lower-cased response field paths with `[]` for array items, to their kinds.
    fields: BTreeMap<String, String>,
    /// The same for the request body of the transport that takes an API key, else the first.
    request: BTreeMap<String, String>,
}

/// The path of an item of the list in the response's field paths: the groups, when the list has
/// them, then the items, which are the elements of an array or, with `$key` in `id`, the members of an
/// object.
fn item_prefix(list: &ListDef) -> String {
    let element = if list.over_members() { MEMBER } else { "[]" };
    match &list.groups {
        Some(groups) => format!(
            "{}/[]{}/{element}",
            normalize_pointer(groups),
            normalize_pointer(&list.items)
        ),
        None => format!("{}/{element}", normalize_pointer(&list.items)),
    }
}

/// Where the fields of the operation's result are in the response of its poll: below the member of
/// the map the wait says the finished operations are in, or at the top for a wait that reads a flag.
fn member_prefix(done: &Done) -> String {
    match done {
        Done::Flag(_) => String::new(),
        Done::Member(map) => format!("{}/{MEMBER}", normalize_pointer(map)),
    }
}

fn param_key(name: &str) -> String {
    name.chars()
        .filter(|c| *c != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

/// A selection step `[name=value]`: its member name and its value, as written.
fn selection(segment: &str) -> Option<(&str, &str)> {
    segment
        .strip_prefix('[')?
        .strip_suffix(']')?
        .split_once('=')
        .filter(|(name, _)| !name.is_empty())
}

/// A pointer in the form field paths use: digit segments and selection steps become `[]`, a `$id`
/// segment, which names a member of an object, becomes `{}`, and case is ignored.
fn normalize_pointer(pointer: &str) -> String {
    pointer
        .split('/')
        .map(|segment| {
            if segment == ID_SEGMENT || segment == ONLY_SEGMENT {
                MEMBER.to_owned()
            } else if selection(segment).is_some()
                || (!segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit()))
            {
                "[]".to_owned()
            } else {
                segment.to_lowercase()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// A pointer into a request body in the form field paths use: a position in a list becomes `[]`,
/// case is ignored. A segment of digits with a leading zero, or a sign, is a name.
fn normalize_write_pointer(pointer: &str) -> String {
    pointer
        .split('/')
        .map(|segment| {
            if is_position(segment) {
                "[]".to_owned()
            } else {
                segment.to_lowercase()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn op_info(spec: &Spec, id: &str) -> Option<OpInfo> {
    let op = spec.operation(id)?;
    let params = op
        .transports
        .iter()
        .flat_map(|t| t.parameters.iter())
        .map(|p| param_key(&p.name))
        .collect();
    let mut fields: BTreeMap<String, String> = op
        .transports
        .first()
        .map(|t| response_fields(spec, t))
        .unwrap_or_default()
        .into_iter()
        .map(|(path, kind)| (path.to_lowercase(), kind))
        .collect();
    // What the spec says of the members of a map, which the fields leave out.
    if let Some(transport) = op.transports.first() {
        for (path, kind) in member_fields(spec, transport) {
            fields.entry(path.to_lowercase()).or_insert(kind);
        }
    }
    let request = op
        .transports
        .iter()
        .find(|t| t.auth.api_key)
        .or_else(|| op.transports.first())
        .map(|t| request_fields(spec, t))
        .unwrap_or_default()
        .into_iter()
        .map(|(path, kind)| (path.to_lowercase(), kind))
        .collect();
    Some(OpInfo {
        is_get: op.method == Method::Get,
        method: op.method,
        params,
        fields,
        request,
    })
}

struct Checker<'a> {
    definition: &'a Definition,
    spec: &'a Spec,
    infos: BTreeMap<String, Option<OpInfo>>,
    problems: Vec<ContractProblem>,
}

/// Check a definition against the spec. The order of problems is stable.
pub fn validate(definition: &Definition, spec: &Spec) -> Vec<ContractProblem> {
    let mut ops: Vec<&str> = Vec::new();
    if let Some(list) = &definition.list {
        ops.push(&list.op);
    }
    ops.extend(definition.read.iter().map(|(_, s)| s.op.as_str()));
    // The second call a read's 404 waits for (`absent-only-if`).
    ops.extend(
        definition
            .read
            .iter()
            .filter_map(|(_, s)| s.absent_only_if.as_ref())
            .map(|a| a.op.as_str()),
    );
    ops.extend(definition.create.iter().map(|t| t.op.as_str()));
    ops.extend(definition.update.iter().map(|(_, t)| t.op.as_str()));
    ops.extend(
        definition
            .create
            .iter()
            .chain(definition.update.iter().map(|(_, t)| t))
            .filter_map(|t| t.wait.as_ref())
            .map(|w| w.op.as_str()),
    );
    ops.extend(
        definition
            .create
            .iter()
            .chain(definition.update.iter().map(|(_, t)| t))
            .filter_map(|t| t.then.as_ref())
            .map(|t| t.op.as_str()),
    );
    // The five calls of a file sent in chunks (the target's own call is the sixth, and is listed above).
    ops.extend(
        definition
            .create
            .iter()
            .chain(definition.update.iter().map(|(_, t)| t))
            .filter_map(|t| t.chunked.as_ref())
            .flat_map(|c| {
                [
                    c.start.op.as_str(),
                    c.chunk_done.op.as_str(),
                    c.done.op.as_str(),
                    c.abort.op.as_str(),
                ]
            }),
    );
    // The call that resets a draft after a publish that had nothing to publish.
    ops.extend(
        definition
            .create
            .iter()
            .chain(definition.update.iter().map(|(_, t)| t))
            .filter_map(|t| t.then.as_ref())
            .filter_map(|t| t.nothing_to_publish.as_ref())
            .filter_map(|n| n.reset.as_ref())
            .map(|r| r.op.as_str()),
    );
    if let RemoveDef::Call(target) = &definition.remove {
        ops.push(&target.op);
        // A discard that answers with an operation is waited for.
        ops.extend(target.wait.iter().map(|w| w.op.as_str()));
    }
    if let Some(order) = &definition.order {
        ops.push(&order.op);
    }
    for (_, property) in &definition.properties {
        if let PropertyKind::File { import, .. } = &property.kind {
            ops.extend(
                import
                    .iter()
                    .filter(|i| i.url.is_none())
                    .map(|i| i.op.as_str()),
            );
        }
    }
    let infos = ops
        .into_iter()
        .map(|op| (op.to_owned(), op_info(spec, op)))
        .collect();
    let mut checker = Checker {
        definition,
        spec,
        infos,
        problems: Vec::new(),
    };
    checker.run();
    checker.problems
}

impl Checker<'_> {
    /// Make what an item keeps of its group a field of the item, in the list operation's response
    /// fields: each kept name takes the type, and the fields below it, of the group field it keeps,
    /// so that every pointer into an item is checked as it always was. A kept name the item has
    /// already hides that field, and is a problem.
    fn add_kept_members(&mut self, list: &ListDef, group_prefix: &str) {
        let item = item_prefix(list);
        let mut clashes = Vec::new();
        if let Some(Some(info)) = self.infos.get_mut(&list.op) {
            for (name, pointer) in &list.keep {
                let to = format!("{item}/{}", name.to_lowercase());
                if info.fields.contains_key(&to) {
                    clashes.push(name.clone());
                    continue;
                }
                // The key of the member the item is: text, whatever the member holds.
                if pointer == KEY_ID {
                    info.fields.insert(to, "string".to_owned());
                    continue;
                }
                let from = format!("{group_prefix}{}", normalize_pointer(pointer));
                let below = format!("{from}/");
                let copies: Vec<(String, String)> = info
                    .fields
                    .iter()
                    .filter(|(key, _)| **key == from || key.starts_with(&below))
                    .map(|(key, kind)| (format!("{to}{}", &key[from.len()..]), kind.clone()))
                    .collect();
                info.fields.extend(copies);
            }
        }
        for name in clashes {
            self.problem(
                "bad-list",
                &format!("list.keep.{name}"),
                format!(
                    "the item already has a field `{name}` in the response of `{}`, and a kept member of that name would hide it",
                    list.op
                ),
            );
        }
    }

    /// Make the value a list made for each value keeps (`list.scope`) a field of the item, in the list
    /// operation's response fields: text, named like the property. A field the item has already would
    /// be hidden by it, and is a problem.
    fn add_scope_member(&mut self, list: &ListDef, property: &str) {
        let to = format!("{}/{}", item_prefix(list), property.to_lowercase());
        let mut clash = false;
        if let Some(Some(info)) = self.infos.get_mut(&list.op) {
            match info.fields.entry(to) {
                std::collections::btree_map::Entry::Occupied(_) => clash = true,
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert("string".to_owned());
                }
            }
        }
        if clash {
            self.problem(
                "bad-list",
                "list.scope.property",
                format!(
                    "the item already has a field `{property}` in the response of `{}`, and the value the list keeps there would hide it",
                    list.op
                ),
            );
        }
    }

    /// The items are the members of an object exactly when `id` uses `$key`: where the spec types what
    /// `items` names, the type agrees ("A list over a map's members" in `docs/13`). A field the spec
    /// gives no type is not checked.
    fn check_list_elements(&mut self, list: &ListDef) {
        let Some(info) = self.info(&list.op) else {
            return;
        };
        let group_prefix = list
            .groups
            .as_ref()
            .map(|groups| format!("{}/[]", normalize_pointer(groups)))
            .unwrap_or_default();
        let at = format!("{group_prefix}{}", normalize_pointer(&list.items));
        let Some(kind) = info.fields.get(&at).cloned() else {
            return;
        };
        let kinds: Vec<&str> = kind.split(" | ").collect();
        if kind.is_empty() || kinds.contains(&"unknown") {
            return;
        }
        let object = kinds.contains(&"object");
        let array = kinds.contains(&"array");
        let items = &list.items;
        let op = &list.op;
        if list.over_members() && !object {
            self.problem(
                "bad-list",
                "list.id",
                format!(
                    "`$key` in `id` lists the members of an object, and `{items}` is {kind} in the response of `{op}`"
                ),
            );
        } else if !list.over_members() && object && !array {
            self.problem(
                "bad-list",
                "list.items",
                format!(
                    "`{items}` is an object in the response of `{op}`: its members are the items only when `id` uses `$key`"
                ),
            );
        }
    }

    fn problem(&mut self, kind: &str, location: &str, message: String) {
        self.problems.push(ContractProblem {
            kind: kind.to_owned(),
            location: location.to_owned(),
            message,
        });
    }

    fn info(&self, op: &str) -> Option<&OpInfo> {
        self.infos.get(op).and_then(Option::as_ref)
    }

    fn run(&mut self) {
        let definition = self.definition;
        self.check_id();
        self.check_create_id();
        // What a kind that is only observed needs ("A kind that is only observed" in `docs/13`). Loading
        // says the first of these of a definition made from text; this is for one built another way.
        for problem in observed_problems(definition) {
            self.problem("bad-observed", &problem.location, problem.message);
        }
        // What a kind that holds its writes to a state needs ("A write that waits for the item's state" in
        // `docs/13`). Loading says the first of these of a definition made from text; this is for one built
        // another way.
        for problem in write_guard_problems(definition) {
            self.problem("bad-guard", &problem.location, problem.message);
        }
        // The accepted types of a file and the writes Roblox refuses for some value of another property ("Files" and
        // "A write Roblox refuses for some values of another property" in `docs/13`): loading says the first of
        // these of a definition made from text; this is for one built another way.
        for problem in content_type_problems(definition) {
            self.problem("bad-content-types", &problem.location, problem.message);
        }
        for problem in refusal_problems(definition) {
            self.problem("bad-refusal", &problem.location, problem.message);
        }
        // What a kind that Roblox refuses to overwrite while another item runs names ("A write that is refused while
        // another item runs" in `docs/13`): its own half, for a definition built another way, and the pointers the
        // draft is judged by, which are in the response of the source's operation.
        if let Some(blocked) = &definition.blocked_by {
            let has_target = |name: &str| definition.update.iter().any(|(n, _)| n == name);
            if !has_target(&blocked.whole) || !has_target(&blocked.partial) {
                self.problem(
                    "bad-blocked-by",
                    "blocked-by.call",
                    "`whole` and `partial` must name update targets".to_owned(),
                );
            }
            if definition.property(&blocked.property).is_none() {
                self.problem(
                    "bad-blocked-by",
                    "blocked-by.property",
                    format!("there is no property `{}`", blocked.property),
                );
            }
            for (key, name) in [
                ("source", &blocked.draft_source),
                ("against", &blocked.draft_against),
            ] {
                if definition.source(name).is_none() {
                    self.problem(
                        "unknown-source",
                        &format!("blocked-by.draft.{key}"),
                        format!("there is no source `{name}`"),
                    );
                }
            }
            if definition.source(&blocked.draft_source).is_some()
                && definition.source(&blocked.draft_against).is_some()
            {
                // The draft's pointers are in the draft's response, the published ones in the published config's, and
                // the draft's hash (what a quoted `$read` names, left out when there is no draft) in the draft's.
                for compare in &blocked.draft_compare {
                    for (source, pointer) in [
                        (&blocked.draft_source, &compare.draft),
                        (&blocked.draft_against, &compare.published),
                    ] {
                        let reference = ReadRef {
                            source: source.clone(),
                            pointer: pointer.clone(),
                        };
                        self.check_ref(&reference, "blocked-by.draft.compare", false);
                    }
                    if let Some(name) = &compare.property
                        && definition.property(name).is_none()
                    {
                        self.problem(
                            "bad-blocked-by",
                            "blocked-by.draft.compare",
                            format!("there is no property `{name}`"),
                        );
                    }
                }
            }
            // Every write is one the guard sees ("A kind whose writes the guard sees" in `docs/13`).
            for problem in blocked_writes_problems(definition) {
                self.problem("bad-blocked-by", &problem.location, problem.message);
            }
            if let Some((_, target)) = definition
                .update
                .iter()
                .find(|(name, _)| *name == blocked.partial)
            {
                // A field left out when there is no draft is one the partial call sends.
                for pointer in &blocked.draft_omit_when_absent {
                    if !target.fixed.iter().any(|(at, _)| at == pointer) {
                        self.problem(
                            "bad-blocked-by",
                            "blocked-by.draft.omit-when-absent",
                            format!(
                                "`{pointer}` is not a `fixed` field of the partial call `{}`",
                                blocked.partial
                            ),
                        );
                    }
                }
            }
        }
        // The properties that are values for another property's call ("A value for the call another property
        // chooses" in `docs/13`). Loading says the first of these; this is for a definition built another way.
        for problem in input_problems(definition) {
            self.problem("bad-input", &problem.location, problem.message);
        }
        // The values a new item reads as ("What a new item reads as" in `docs/13`). Loading says the first of these.
        for problem in starts_as_problems(definition) {
            self.problem("bad-starts-as", &problem.location, problem.message);
        }
        if let Some(list) = &definition.list {
            self.check_op(&list.op, "list");
            // The spec says what the operation is, however the definition names it: a report's list is read by
            // every plan and import, and only a GET is read.
            if definition.observed.is_some() && self.info(&list.op).is_some_and(|info| !info.is_get)
            {
                self.problem(
                    "bad-observed",
                    "list.op",
                    format!(
                        "`{}` must be a GET: a report's list is read by every plan and import",
                        list.op
                    ),
                );
            }
            self.check_params(&list.op, &list.params, "list", false);
            let prefix = item_prefix(list);
            match &list.groups {
                None => self.check_pointer(&list.op, "", &list.items, "list.items", false),
                Some(groups) => {
                    // The items are inside a group, and what an item keeps is a field of the group.
                    let group_prefix = format!("{}/[]", normalize_pointer(groups));
                    self.check_pointer(&list.op, "", groups, "list.groups", false);
                    self.check_pointer(&list.op, &group_prefix, &list.items, "list.items", false);
                    for (name, pointer) in &list.keep {
                        // The key of a member is no field of the group, so there is no pointer to check.
                        if pointer == KEY_ID {
                            continue;
                        }
                        let here = format!("list.keep.{name}");
                        self.check_pointer(&list.op, &group_prefix, pointer, &here, false);
                    }
                    self.add_kept_members(list, &group_prefix);
                }
            }
            // A list made for each value: the request parameter exists, and each item keeps the value as
            // a member, which every pointer into an item may then read.
            if let Some(scope) = &list.scope {
                self.check_param_name(&list.op, &scope.param, "list.scope.param");
                self.add_scope_member(list, &scope.property);
            }
            // The key of a member is no field of it, so there is no pointer to check; every other piece
            // of the ID is a pointer into the item, a kept member included.
            let joined = list.id.parts().len() > 1;
            for (index, part) in list.id.parts().iter().enumerate() {
                if let IdPart::Pointer(pointer) = part {
                    let here = if joined {
                        format!("list.id[{index}]")
                    } else {
                        "list.id".to_owned()
                    };
                    self.check_pointer(&list.op, &prefix, pointer, &here, false);
                }
            }
            self.check_list_elements(list);
            // What orders a report is a field of the item.
            if let Some(sort) = definition.observed.as_ref().and_then(|o| o.sort.as_deref()) {
                self.check_pointer(&list.op, &prefix, sort, "observed.sort", false);
            }
            if let Some(page) = &list.page {
                self.check_param_name(&list.op, &page.param, "list.page.param");
                self.check_pointer(&list.op, "", &page.next, "list.page.next", false);
            }
            if let Some(offset) = &list.offset {
                self.check_param_name(&list.op, &offset.param, "list.page.offset");
                self.check_param_name(&list.op, &offset.size_param, "list.page.size");
                self.check_pointer(&list.op, "", &offset.total, "list.page.total", false);
            }
            if let Some(one) = &list.one_page {
                self.check_param_name(&list.op, &one.size_param, "list.page.size");
            }
            for (key, filters) in [("where", &list.filters), ("except", &list.except)] {
                for (pointer, wanted) in filters {
                    let here = format!("list.{key}.{pointer}");
                    self.check_pointer(&list.op, &prefix, pointer, &here, false);
                    if let Some(name) = wanted.as_str().and_then(context_name) {
                        self.check_context_name(name, &here);
                    }
                }
            }
        }
        for (name, source) in &definition.read {
            let loc = format!("read.{name}");
            self.check_op(&source.op, &loc);
            self.check_params(&source.op, &source.params, &loc, false);
            if let Some(pointer) = &source.version_at {
                self.check_version_at(&source.op, pointer, &format!("{loc}.version-at"));
            }
            // A pointer of `confirm-empty` is a field of the response ("A read that answers empty" in `docs/13`).
            if let Some(confirm) = &source.confirm_empty {
                for pointer in &confirm.at {
                    self.check_pointer(
                        &source.op,
                        "",
                        pointer,
                        &format!("{loc}.confirm-empty.at"),
                        false,
                    );
                }
            }
            // The second call of `absent-only-if` is an operation of the spec with parameters it has, and `items` is a field
            // of its response ("An item that is never gone" in `docs/13`).
            if let Some(absent) = &source.absent_only_if {
                let here = format!("{loc}.absent-only-if");
                self.check_op(&absent.op, &here);
                self.check_params(&absent.op, &absent.params, &here, false);
                self.check_pointer(
                    &absent.op,
                    "",
                    &absent.items,
                    &format!("{here}.items"),
                    false,
                );
            }
        }
        self.check_context();
        if let Some(label) = &definition.label {
            for (i, fixed) in label.fixed.iter().enumerate() {
                self.check_ref(&fixed.when, &format!("label.fixed[{i}].when"), false);
            }
            // `from` is one field or a list of them; a list's fields are checked as `label.from[0]`, ...
            let several = !label.also.is_empty();
            for (i, from) in label.sources().enumerate() {
                let here = if several {
                    format!("label.from[{i}]")
                } else {
                    "label.from".to_owned()
                };
                self.check_ref(from, &here, false);
                if definition.properties.iter().any(|(_, property)| {
                    matches!(property.kind, PropertyKind::Json) && property.read.contains(from)
                }) {
                    self.problem(
                        "bad-label",
                        &here,
                        "a json property cannot be a label source".to_owned(),
                    );
                }
            }
        }
        self.check_targets();
        self.check_forms();
        self.check_order();
        self.check_required();
        for (name, property) in &definition.properties {
            let loc = format!("properties.{name}");
            self.check_property_writes(name, property);
            self.check_add_only(name, property);
            self.check_merge(name, property);
            self.check_text_elements(name, property);
            self.check_unset_is(name, property);
            self.check_assigned(name, property);
            self.check_names_in(name, property);
            self.check_members_need(name, property);
            self.check_value_rule(name, property);
            self.check_recreate(name, property);
            self.check_sealed(name, property);
            if let Some(at) = &property.omitted_at {
                for reference in &property.read {
                    if !is_pointer_prefix(at, &reference.pointer) {
                        self.problem(
                            "bad-read",
                            &format!("{loc}.omitted-when-unset"),
                            format!(
                                "`{at}` must be the start of every pointer the property reads, and is not the start of `{}`",
                                reference.pointer
                            ),
                        );
                    }
                }
            }
            if let Some(each) = &property.each {
                for reference in &property.read {
                    self.check_each(reference, each, &format!("{loc}.each"));
                }
            }
            let many = property.read.len() > 1;
            for (i, reference) in property.read.iter().enumerate() {
                let here = if many {
                    format!("{loc}.read[{i}]")
                } else {
                    format!("{loc}.read")
                };
                self.check_ref(reference, &here, property.undocumented);
            }
            // What Roblox queues a change to is read from the response too.
            for (key, reference) in [
                ("scheduled", &property.scheduled),
                ("scheduled-at", &property.scheduled_at),
            ] {
                if let Some(reference) = reference {
                    self.check_ref(reference, &format!("{loc}.{key}"), property.undocumented);
                }
            }
            match &property.kind {
                PropertyKind::Enum { values } => self.check_enum(values, &loc),
                PropertyKind::Flags { members } => {
                    for (member, reference) in members {
                        let here = format!("{loc}.members.{member}");
                        self.check_ref(reference, &here, property.undocumented);
                        if !property.undocumented {
                            self.check_boolean(reference, &here);
                        }
                    }
                }
                PropertyKind::File { import, .. } => {
                    for (i, entry) in import.iter().enumerate() {
                        let here = format!("{loc}.import[{i}]");
                        if let Some(url) = &entry.url {
                            self.check_ref(url, &format!("{here}.url"), property.undocumented);
                            continue;
                        }
                        self.check_op(&entry.op, &here);
                        self.check_params(&entry.op, &entry.params, &here, true);
                        if let Some(location) = &entry.location {
                            self.check_pointer(
                                &entry.op,
                                "",
                                location,
                                &format!("{here}.location"),
                                property.undocumented,
                            );
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Every field the request schema requires can be written by the target, by a property or a
    /// `fixed` entry ("What Roblox requires" in `docs/13`). The top level of what a `mask`
    /// describes is exempt. A `then` call, a `remove` call and `order` are targets too.
    fn check_required(&mut self) {
        let definition = self.definition;
        let spec = self.spec;
        let pointers = |fixed: &[(String, FixedValue)]| -> Vec<Vec<String>> {
            fixed.iter().map(|(p, _)| segments(p)).collect()
        };
        let mut calls: Vec<RequiredCheck> = Vec::new();
        let mut targets: Vec<(String, &str, &TargetDef)> = Vec::new();
        if let Some(create) = &definition.create {
            targets.push(("create".to_owned(), "create", create));
        }
        for (name, target) in &definition.update {
            targets.push((format!("update.{name}"), name, target));
        }
        if let RemoveDef::Call(target) = &definition.remove {
            targets.push(("remove".to_owned(), "", target));
        }
        for (loc, name, target) in targets {
            let mut paths = pointers(&target.fixed);
            if !name.is_empty() {
                for (_, property) in &definition.properties {
                    paths.extend(
                        property
                            .write
                            .iter()
                            .chain(property.flag_writes.iter().map(|(_, r)| r))
                            .filter(|r| r.target == name)
                            .map(|r| segments(&r.pointer)),
                    );
                    // A field a `write-when` entry writes is written by the target too.
                    paths.extend(
                        property
                            .write_when
                            .iter()
                            .map(|(_, r)| r)
                            .filter(|r| r.target == name && !r.pointer.is_empty())
                            .map(|r| segments(&r.pointer)),
                    );
                }
            }
            calls.push((
                loc.clone(),
                target.op.clone(),
                target.body,
                target.mask.is_some(),
                paths,
            ));
            if let Some(then) = &target.then {
                calls.push((
                    format!("{loc}.then"),
                    then.op.clone(),
                    then.body,
                    false,
                    pointers(&then.fixed),
                ));
            }
        }
        if let Some(order) = &definition.order {
            let mut paths = pointers(&order.fixed);
            paths.push(segments(&order.ids));
            calls.push((
                "order".to_owned(),
                order.op.clone(),
                BodyKind::Json,
                false,
                paths,
            ));
        }
        for (loc, op, body, masked, paths) in calls {
            if !matches!(body, BodyKind::Json | BodyKind::Multipart) {
                continue;
            }
            for field in unwritten_required(spec, &op, body, masked, &paths) {
                self.problem(
                    "missing-required",
                    &loc,
                    format!(
                        "Roblox requires `{field}` in the request of `{op}`, and nothing in `{loc}` writes it, by a property or a `fixed` entry"
                    ),
                );
            }
        }
    }

    /// `id` is `label`, `pieces` or absent; a kind with `id: label` is not a singleton, and its `create`
    /// has no `id` pointer. `id: pieces` and what depends on it ("An ID made of pieces" and "A list made
    /// for each value" in `docs/13`) are checked here too.
    fn check_id(&mut self) {
        let definition = self.definition;
        if let Some(message) = example_label_problem(
            definition.id.as_deref(),
            definition.example_label.as_deref(),
        ) {
            self.problem("bad-label", "example-label", message.to_owned());
        }
        // What `id: pieces` needs, what a list made for each value needs, and where `$id.<n>` may be.
        // Loading says the first of these of a definition made from text; this is for one built another
        // way.
        for problem in pieces_problems(definition) {
            let kind = if problem.location.starts_with("list.scope") {
                "bad-list"
            } else if problem.location.contains(".params.") || problem.location.contains(".fixed.")
            {
                "bad-expression"
            } else {
                "bad-id"
            };
            self.problem(kind, &problem.location, problem.message);
        }
        let Some(id) = &definition.id else {
            return;
        };
        if id != "label" && id != PIECES_ID {
            self.problem(
                "bad-id",
                "id",
                format!("`id` is `label`, `pieces` or absent, found `{id}`"),
            );
        } else if definition.singleton && id == "label" {
            self.problem(
                "bad-id",
                "id",
                "a singleton has no label for its ID to be".to_owned(),
            );
        }
        if id == "label"
            && definition
                .create
                .as_ref()
                .is_some_and(|c| c.id.is_some() || !c.id_from.is_empty())
        {
            self.problem(
                "bad-id",
                "create.id",
                "with `id: label` the new item's ID is its label, so `create` has no `id` pointer"
                    .to_owned(),
            );
        }
    }

    /// A create that makes the new item's ID of the project's values (`id: [$property.a, $property.b]`,
    /// "A create the list shows under another ID" in `docs/13`): each piece is a property the project
    /// can set and the create sends, and the pieces are the ones the list's `id` is made of, so that
    /// the ID the create records is the ID the list gives the item.
    fn check_create_id(&mut self) {
        let definition = self.definition;
        let Some(create) = &definition.create else {
            return;
        };
        if create.id_from.is_empty() {
            return;
        }
        let many = create.id_from.len() > 1;
        let place = |index: usize| {
            if many {
                format!("create.id[{index}]")
            } else {
                "create.id".to_owned()
            }
        };
        for (index, name) in create.id_from.iter().enumerate() {
            let here = place(index);
            self.check_property_param(name, "create", &here);
            if let Some(property) = definition.property(name)
                && !property.written_to_create()
            {
                self.problem(
                    "bad-id",
                    &here,
                    format!(
                        "`{name}` is not written to `create`, so the new item's ID would be made of a value the create does not send"
                    ),
                );
            }
        }
        let Some(list) = &definition.list else {
            return;
        };
        // The pieces are the ones the list's `id` is made of, in number and in order. Loading says the
        // first of these of a definition made from text; this is for one built another way.
        for problem in create_id_problems(&create.id_from, list, &definition.properties) {
            self.problem("bad-id", &problem.location, problem.message);
        }
    }

    /// A property marked `recreate` is written to `create`, and its kind has one.
    /// A sealed property is written and never read: it has a `write`, no `read`, its writes go into
    /// json bodies, and the key it is sealed to is a context value of the kind.
    fn check_sealed(&mut self, name: &str, property: &crate::definition::PropertyDef) {
        let PropertyKind::Sealed { seal } = &property.kind else {
            return;
        };
        let loc = format!("properties.{name}");
        if !property.read.is_empty() {
            self.problem(
                "bad-read",
                &format!("{loc}.read"),
                "a sealed property is never read: Roblox does not return its value".to_owned(),
            );
        }
        if property.write.is_empty() {
            self.problem(
                "bad-write",
                &format!("{loc}.write"),
                "a sealed property is written: it needs a `write`".to_owned(),
            );
        }
        if !property.write_when.is_empty() {
            self.problem(
                "bad-write",
                &loc,
                "a sealed property cannot select a target with `write-when`".to_owned(),
            );
        }
        let many = property.write.len() > 1;
        for (i, reference) in property.write.iter().enumerate() {
            let here = if many {
                format!("{loc}.write[{i}]")
            } else {
                format!("{loc}.write")
            };
            let in_json = self
                .target_def(&reference.target)
                .is_none_or(|target| target.body == BodyKind::Json);
            if !in_json || reference.pointer == WHOLE_BODY {
                self.problem(
                    "bad-write",
                    &here,
                    "a sealed property can only be written into a field of a json body".to_owned(),
                );
            }
        }
        if let ParamValue::Context(context) = seal {
            self.check_context_name(context, &format!("{loc}.seal"));
        }
    }

    /// An add-only property is a list: where the spec types what it reads and what it writes, it
    /// types them as arrays.
    fn check_add_only(&mut self, name: &str, property: &crate::definition::PropertyDef) {
        if !property.add_only {
            return;
        }
        let loc = format!("properties.{name}");
        let listy = |kind: &str| {
            kind.is_empty() || kind.split(" | ").any(|k| k == "array" || k == "unknown")
        };
        let many = property.read.len() > 1;
        for (i, reference) in property.read.iter().enumerate() {
            let here = if many {
                format!("{loc}.read[{i}]")
            } else {
                format!("{loc}.read")
            };
            let Some((op, prefix)) = self.target_quiet(reference) else {
                continue;
            };
            let Some(Some(kind)) = self.lookup(&op, &prefix, &reference.pointer) else {
                continue;
            };
            if !listy(kind) {
                let message = format!(
                    "an add-only property is a list, and `{}` is {kind} in the response of `{op}`",
                    reference.pointer
                );
                self.problem("bad-read", &here, message);
            }
        }
        let many = property.write.len() > 1;
        for (i, reference) in property.write.iter().enumerate() {
            let here = if many {
                format!("{loc}.write[{i}]")
            } else {
                format!("{loc}.write")
            };
            let Some(op) = self.target_def(&reference.target).map(|t| t.op.clone()) else {
                continue;
            };
            let Some(kind) = self.info(&op).and_then(|info| {
                info.request
                    .get(&normalize_write_pointer(&reference.pointer))
            }) else {
                continue;
            };
            if !listy(kind) {
                let message = format!(
                    "an add-only property is a list, and `{}` is {kind} in the request of `{op}`",
                    reference.pointer
                );
                self.problem("bad-write", &here, message);
            }
        }
    }

    /// A property that Roblox merges into is a map: where the spec types what it reads and what it
    /// writes, it types them as objects ("A map that Roblox merges into" in `docs/13`).
    fn check_merge(&mut self, name: &str, property: &crate::definition::PropertyDef) {
        if !property.merge {
            return;
        }
        let loc = format!("properties.{name}");
        // A map Roblox keeps as a list of objects is a list on the wire, in what it reads and what it
        // writes ("A map kept as a list" in `docs/13`).
        let kept_as_list = property.as_list.is_some();
        let mappy = |kind: &str| {
            kind.is_empty()
                || kind.split(" | ").any(|k| {
                    k == "unknown"
                        || if kept_as_list {
                            k == "array"
                        } else {
                            k == "object"
                        }
                })
        };
        // What the property is, as the messages say it: a plain merged map keeps the words it always had.
        let what = if kept_as_list {
            "a map kept as a list by Roblox"
        } else {
            "a map"
        };
        let many = property.read.len() > 1;
        for (i, reference) in property.read.iter().enumerate() {
            let here = if many {
                format!("{loc}.read[{i}]")
            } else {
                format!("{loc}.read")
            };
            let Some((op, prefix)) = self.target_quiet(reference) else {
                continue;
            };
            let Some(Some(kind)) = self.lookup(&op, &prefix, &reference.pointer) else {
                continue;
            };
            // What is read is a map, or a list that `each` takes a map from.
            let reads_a_list = property.each.is_some() && kind.split(" | ").any(|k| k == "array");
            if !mappy(kind) && !reads_a_list {
                let message = format!(
                    "a property that is merged into is {what}, and `{}` is {kind} in the response of `{op}`",
                    reference.pointer
                );
                self.problem("bad-read", &here, message);
            }
        }
        let many = property.write.len() > 1;
        for (i, reference) in property.write.iter().enumerate() {
            let here = if many {
                format!("{loc}.write[{i}]")
            } else {
                format!("{loc}.write")
            };
            let Some(op) = self.target_def(&reference.target).map(|t| t.op.clone()) else {
                continue;
            };
            let Some(kind) = self.info(&op).and_then(|info| {
                info.request
                    .get(&normalize_write_pointer(&reference.pointer))
            }) else {
                continue;
            };
            if !mappy(kind) {
                let message = format!(
                    "a property that is merged into is {what}, and `{}` is {kind} in the request of `{op}`",
                    reference.pointer
                );
                self.problem("bad-write", &here, message);
            }
        }
        self.check_as_list(name, property);
    }

    /// The pointers of `as-list` are fields of one object of the list, in what the property reads and
    /// in what it writes: the key and the value in both, and the flag in what it writes.
    fn check_as_list(&mut self, name: &str, property: &crate::definition::PropertyDef) {
        let Some(form) = &property.as_list else {
            return;
        };
        let loc = format!("properties.{name}");
        // A pointer that is wrong is said once, whatever number of places read or write it.
        let mut said: Vec<(&str, bool)> = Vec::new();
        let mut reads: Vec<(String, String, String)> = Vec::new();
        for reference in &property.read {
            let Some((op, prefix)) = self.target_quiet(reference) else {
                continue;
            };
            let elements = format!("{prefix}{}/[]", normalize_pointer(&reference.pointer));
            reads.push((op, elements, reference.pointer.clone()));
        }
        for (op, elements, pointer) in reads {
            let Some(info) = self.info(&op) else {
                continue;
            };
            // What the spec does not describe is not checked.
            if !info.fields.contains_key(&elements) {
                continue;
            }
            let missing: Vec<(&str, &String)> = [("key", &form.key), ("value", &form.value)]
                .into_iter()
                .filter(|(_, at)| {
                    !info
                        .fields
                        .contains_key(&format!("{elements}{}", normalize_pointer(at)))
                })
                .collect();
            for (which, at) in missing {
                if said.contains(&(which, false)) {
                    continue;
                }
                said.push((which, false));
                self.problem(
                    "unknown-pointer",
                    &format!("{loc}.as-list.{which}"),
                    format!(
                        "`{at}` is not in the elements of `{pointer}` in the response of `{op}`"
                    ),
                );
            }
        }
        let mut writes: Vec<(String, String, String)> = Vec::new();
        for reference in &property.write {
            let Some(op) = self.target_def(&reference.target).map(|t| t.op.clone()) else {
                continue;
            };
            let elements = format!("{}/[]", normalize_write_pointer(&reference.pointer));
            writes.push((op, elements, reference.pointer.clone()));
        }
        for (op, elements, pointer) in writes {
            let Some(info) = self.info(&op) else {
                continue;
            };
            if !info.request.contains_key(&elements) {
                continue;
            }
            let named = [
                ("key", Some(&form.key)),
                ("value", Some(&form.value)),
                ("delete", form.delete.as_ref()),
            ];
            let missing: Vec<(&str, &String)> = named
                .into_iter()
                .filter_map(|(which, at)| Some((which, at?)))
                .filter(|(_, at)| {
                    !info
                        .request
                        .contains_key(&format!("{elements}{}", normalize_write_pointer(at)))
                })
                .collect();
            for (which, at) in missing {
                if said.contains(&(which, true)) {
                    continue;
                }
                said.push((which, true));
                self.problem(
                    "unknown-write-pointer",
                    &format!("{loc}.as-list.{which}"),
                    format!(
                        "`{at}` is not in the elements of `{pointer}` in the request of `{op}`"
                    ),
                );
            }
        }
    }

    /// `unset-is` is for a `json` value compared whole ("Empty values Roblox adds" in `docs/13`), and the values it
    /// lists are scalars. Loading says the same; this is for a definition built another way.
    fn check_unset_is(&mut self, name: &str, property: &crate::definition::PropertyDef) {
        if property.unset_is.is_empty() {
            return;
        }
        let loc = format!("properties.{name}.unset-is");
        if !matches!(property.kind, crate::definition::PropertyKind::Json) {
            self.problem(
                "bad-read",
                &loc,
                "`unset-is` is only for a `json` property".to_owned(),
            );
        }
        if property.merge || property.add_only {
            self.problem(
                "bad-read",
                &loc,
                "`unset-is` is for a value compared whole, and this property is compared as a merge or as an add-only list".to_owned(),
            );
        }
        if property.read.is_empty() {
            self.problem(
                "bad-read",
                &loc,
                "`unset-is` is about what Roblox reads back, and this property has no read"
                    .to_owned(),
            );
        }
        if property.unset_is.iter().any(|v| {
            matches!(
                v,
                serde_json::Value::Array(_) | serde_json::Value::Object(_)
            )
        }) {
            self.problem(
                "bad-read",
                &loc,
                "`unset-is` lists scalar values only".to_owned(),
            );
        }
    }

    /// `assigned` is for a `json` value compared whole ("Members Roblox assigns" in `docs/13`), about what Roblox reads
    /// back, and each path in it is names joined by `/`. Loading says the same; this is for a definition built
    /// another way.
    fn check_assigned(&mut self, name: &str, property: &crate::definition::PropertyDef) {
        if property.assigned.is_empty() {
            return;
        }
        let loc = format!("properties.{name}.assigned");
        if !matches!(property.kind, crate::definition::PropertyKind::Json) {
            self.problem(
                "bad-read",
                &loc,
                "`assigned` is only for a `json` property".to_owned(),
            );
        }
        if property.merge || property.add_only {
            self.problem(
                "bad-read",
                &loc,
                "`assigned` is for a value compared whole, and this property is compared as a merge or as an add-only list".to_owned(),
            );
        }
        if property.read.is_empty() {
            self.problem(
                "bad-read",
                &loc,
                "`assigned` is about what Roblox reads back, and this property has no read"
                    .to_owned(),
            );
        }
        if let Some(path) = property
            .assigned
            .iter()
            .find(|path| !crate::definition::is_member_path(path))
        {
            self.problem(
                "bad-read",
                &loc,
                format!("`{path}` is not a path within an item (names joined by `/`, none empty)"),
            );
        }
    }

    /// `version-at` is a field of the response that the spec types as a whole number ("A read whose version goes
    /// backwards" in `docs/13`): a version that is text or a list cannot be compared with an earlier one.
    fn check_version_at(&mut self, op: &str, pointer: &str, location: &str) {
        self.check_pointer(op, "", pointer, location, false);
        if let Some(Some(kind)) = self.lookup(op, "", pointer)
            && !kind.is_empty()
            && !kind
                .split(" | ")
                .all(|k| k.starts_with("integer") || k == "unknown")
        {
            self.problem(
                "bad-read",
                location,
                format!(
                    "`{pointer}` is typed {kind} in the response of `{op}`, and a version must be a whole number"
                ),
            );
        }
    }

    /// `names-in` is for a `json` list compared whole ("A name with nothing behind it" in `docs/13`), read from the
    /// same response as the object it points into, and the pointer is in the response schema. Loading says the same
    /// of the shape; this is for a definition built another way, and the only check of the pointer.
    fn check_names_in(&mut self, name: &str, property: &crate::definition::PropertyDef) {
        let Some(reference) = &property.names_in else {
            return;
        };
        let loc = format!("properties.{name}.names-in");
        if !matches!(property.kind, crate::definition::PropertyKind::Json) {
            self.problem(
                "bad-read",
                &loc,
                "`names-in` is only for a `json` property".to_owned(),
            );
        }
        if property.merge || property.add_only {
            self.problem(
                "bad-read",
                &loc,
                "`names-in` is for a value compared whole, and this property is compared as a merge or as an add-only list".to_owned(),
            );
        }
        if !property.read.iter().any(|r| r.source == reference.source) {
            self.problem(
                "bad-read",
                &loc,
                format!(
                    "`names-in` is the object in the same read as the list, and `{}` is not a source this property reads",
                    reference.source
                ),
            );
        }
        self.check_ref(reference, &loc, property.undocumented);
    }

    /// `members-need` is for a `json` map the project writes ("A rule with nothing in it" in `docs/13`), and each
    /// property it names to hold back with it is another property of the kind. Loading says the same of the shape; this
    /// is for a definition built another way, and the only check of the names.
    fn check_members_need(&mut self, name: &str, property: &crate::definition::PropertyDef) {
        let Some(need) = &property.members_need else {
            return;
        };
        let loc = format!("properties.{name}.members-need");
        if !matches!(property.kind, crate::definition::PropertyKind::Json) {
            self.problem(
                "bad-write",
                &loc,
                "`members-need` is only for a `json` property".to_owned(),
            );
        }
        if property.write.is_empty() {
            self.problem(
                "bad-write",
                &loc,
                "`members-need` is about a value the project writes, and this property has no write"
                    .to_owned(),
            );
        }
        if need.at.is_empty() || need.text.trim().is_empty() {
            self.problem(
                "bad-write",
                &loc,
                "`members-need` names a field of each member and says why".to_owned(),
            );
        }
        for other in &need.with {
            if other == name || self.definition.property(other).is_none() {
                self.problem(
                    "bad-write",
                    &format!("{loc}.with"),
                    format!("`{other}` is not another property of the kind"),
                );
            }
        }
    }

    /// A `check` is a rule about a value the project writes, and its parts fit the property's type ("A rule a value
    /// must meet" in `docs/13`). Loading says the same; this is for a definition built another way.
    fn check_value_rule(&mut self, name: &str, property: &crate::definition::PropertyDef) {
        use crate::definition::PropertyKind;
        let Some(rule) = &property.check else {
            return;
        };
        let loc = format!("properties.{name}.check");
        if property.write.is_empty() && property.write_when.is_empty() {
            self.problem(
                "bad-write",
                &loc,
                "`check` is a rule about a value the project writes, and this property has no write".to_owned(),
            );
        }
        let textual = !rule.first.is_empty()
            || !rule.only.is_empty()
            || rule.min_length.is_some()
            || rule.max_length.is_some();
        let numeric = rule.min.is_some() || rule.max.is_some();
        if textual && !matches!(property.kind, PropertyKind::String) {
            self.problem(
                "bad-write",
                &loc,
                "a rule about characters is for a string property".to_owned(),
            );
        }
        if numeric && !matches!(property.kind, PropertyKind::Integer | PropertyKind::Number) {
            self.problem(
                "bad-write",
                &loc,
                "a rule about a range is for an integer or a number property".to_owned(),
            );
        }
        if !textual && !numeric {
            self.problem(
                "bad-write",
                &loc,
                "the rule states nothing to check".to_owned(),
            );
        }
        if rule.text.trim().is_empty() {
            self.problem(
                "bad-write",
                &loc,
                "the rule gives no reason (`text`)".to_owned(),
            );
        }
    }

    /// A list of text is a list, and where the spec says what its elements are, they are text: it
    /// types what the property reads and what it writes ("A list of text" in `docs/13`). A field
    /// the spec gives no element type for is not checked. An element typed as an enum of text is
    /// text.
    fn check_text_elements(&mut self, name: &str, property: &crate::definition::PropertyDef) {
        if !property.text_elements {
            return;
        }
        let loc = format!("properties.{name}");
        let listy = |kind: &str| {
            kind.is_empty() || kind.split(" | ").any(|k| k == "array" || k == "unknown")
        };
        let texty = |kind: &str| {
            kind.is_empty()
                || kind
                    .split(" | ")
                    .any(|k| k.starts_with("string") || k.starts_with("enum(") || k == "unknown")
        };
        let many = property.read.len() > 1;
        for (i, reference) in property.read.iter().enumerate() {
            let here = if many {
                format!("{loc}.read[{i}]")
            } else {
                format!("{loc}.read")
            };
            let Some((op, prefix)) = self.target_quiet(reference) else {
                continue;
            };
            let pointer = &reference.pointer;
            if let Some(Some(kind)) = self.lookup(&op, &prefix, pointer)
                && !listy(kind)
            {
                let message = format!(
                    "a list of text is a list, and `{pointer}` is {kind} in the response of `{op}`"
                );
                self.problem("bad-read", &here, message);
                continue;
            }
            if let Some(Some(kind)) = self.lookup(&op, &prefix, &format!("{pointer}/[]"))
                && !texty(kind)
            {
                let message = format!(
                    "a list of text has text elements, and the elements of `{pointer}` are {kind} in the response of `{op}`"
                );
                self.problem("bad-read", &here, message);
            }
        }
        let many = property.write.len() > 1;
        for (i, reference) in property.write.iter().enumerate() {
            let here = if many {
                format!("{loc}.write[{i}]")
            } else {
                format!("{loc}.write")
            };
            let Some(op) = self.target_def(&reference.target).map(|t| t.op.clone()) else {
                continue;
            };
            let pointer = &reference.pointer;
            let (field, elements) = match self.info(&op) {
                Some(info) => (
                    info.request.get(&normalize_write_pointer(pointer)).cloned(),
                    info.request
                        .get(&normalize_write_pointer(&format!("{pointer}/[]")))
                        .cloned(),
                ),
                None => (None, None),
            };
            if let Some(kind) = field
                && !listy(&kind)
            {
                let message = format!(
                    "a list of text is a list, and `{pointer}` is {kind} in the request of `{op}`"
                );
                self.problem("bad-write", &here, message);
                continue;
            }
            if let Some(kind) = elements
                && !texty(&kind)
            {
                let message = format!(
                    "a list of text has text elements, and the elements of `{pointer}` are {kind} in the request of `{op}`"
                );
                self.problem("bad-write", &here, message);
            }
        }
    }

    fn check_recreate(&mut self, name: &str, property: &crate::definition::PropertyDef) {
        if !property.recreate {
            return;
        }
        let loc = format!("properties.{name}.recreate");
        if self.definition.create.is_none() {
            self.problem(
                "bad-write",
                &loc,
                "`recreate` replaces the item by creating a new one, and the definition has no `create`"
                    .to_owned(),
            );
        } else if !property.written_to_create() {
            self.problem(
                "bad-write",
                &loc,
                "`recreate` needs the property to be written to `create`, or named in a parameter of it with `$property.<name>`"
                    .to_owned(),
            );
        }
    }

    /// The `order` target: its operation, parameters and fixed fields, its `ids` array and the
    /// type of the IDs it holds, and a `list` to read the live order from.
    fn check_order(&mut self) {
        let definition = self.definition;
        let Some(order) = &definition.order else {
            return;
        };
        if definition.list.is_none() {
            self.problem(
                "bad-order",
                "order",
                "a kind with `order` needs a `list`, to read the live order from".to_owned(),
            );
        }
        self.check_op(&order.op, "order");
        self.check_params(&order.op, &order.params, "order", false);
        if let Some(failed) = &order.failed {
            self.check_pointer(&order.op, "", failed, "order.failed", false);
        }
        for (pointer, fixed) in &order.fixed {
            let here = format!("order.fixed.{pointer}");
            if let ParamValue::Context(name) = &fixed.value {
                self.check_context_name(name, &here);
            }
            if let ParamValue::Property(_) = &fixed.value {
                self.problem("bad-expression", &here, PROPERTY_PLACES.to_owned());
            }
            self.check_request_pointer(&order.op, BodyKind::Json, pointer, &here, false);
            self.check_fixed_type(&order.op, pointer, fixed, &here);
        }
        self.check_request_pointer(&order.op, BodyKind::Json, &order.ids, "order.ids", false);
        let Some(info) = self.info(&order.op) else {
            return;
        };
        let normalized = normalize_pointer(&order.ids);
        let Some(kind) = info.request.get(&normalized) else {
            return;
        };
        let element = info.request.get(&format!("{normalized}/[]")).cloned();
        let is_array = kind.split(" | ").any(|k| k == "array");
        let kind = kind.clone();
        if !is_array {
            self.problem(
                "bad-order",
                "order.ids",
                format!(
                    "`{}` must be an array of IDs, but the request of `{}` types it {kind}",
                    order.ids, order.op
                ),
            );
            return;
        }
        let Some(element) = element else {
            return;
        };
        if element.is_empty() || element.split(" | ").any(|k| k == "unknown") {
            return;
        }
        let integer = element.split(" | ").all(|k| k.starts_with("integer"));
        let message = if order.integer && !integer {
            format!(
                "`type: integer` needs an array the spec types as integers, but `{}` holds {element}",
                order.ids
            )
        } else if !order.integer && integer {
            format!(
                "`{}` holds {element} in the spec, so `type: integer` is needed to send the IDs as numbers",
                order.ids
            )
        } else {
            return;
        };
        self.problem("bad-order", "order.type", message);
    }

    /// Every context value reads from a source that does not itself depend on context or, in a
    /// kind with a list, on the item.
    fn check_context(&mut self) {
        let definition = self.definition;
        for (name, reference) in &definition.context {
            let loc = format!("context.{name}");
            self.check_ref(reference, &loc, false);
            if reference.source == "item" {
                if definition.list.is_some() {
                    self.problem(
                        "bad-context",
                        &loc,
                        "a context value cannot read from `item`, which differs for every item"
                            .to_owned(),
                    );
                }
                continue;
            }
            let Some(source) = definition.source(&reference.source) else {
                continue;
            };
            // A prefix is taken off text: a field the spec types as a number or a boolean has none.
            if let Some(prefix) = definition.context_strip_of(name)
                && let Some((op, at)) = self.target(reference, &loc)
                && let Some(Some(kind)) = self.lookup(&op, &at, &reference.pointer)
                && !kind.is_empty()
                && !kind
                    .split(" | ")
                    .any(|k| k.starts_with("string") || k.starts_with("enum(") || k == "unknown")
            {
                self.problem(
                    "bad-context",
                    &format!("{loc}.strip-prefix"),
                    format!(
                        "`strip-prefix: {prefix}` is taken off text, and `{}` is {kind} in the response of `{op}`",
                        reference.pointer
                    ),
                );
            }
            for (param, value) in &source.params {
                let message = match value {
                    ParamValue::Context(_) => format!(
                        "source `{}` reads context values, and context values do not chain (parameter `{param}`)",
                        reference.source
                    ),
                    ParamValue::Id if definition.list.is_some() => format!(
                        "source `{}` uses `$id`, so its value would differ for every item (parameter `{param}`)",
                        reference.source
                    ),
                    _ => continue,
                };
                self.problem("bad-context", &loc, message);
            }
        }
    }

    fn check_context_name(&mut self, name: &str, location: &str) {
        if !self.definition.context.iter().any(|(n, _)| n == name) {
            self.problem(
                "unknown-context",
                location,
                format!("there is no context value `{name}`"),
            );
        }
    }

    fn target_def(&self, name: &str) -> Option<&TargetDef> {
        if name == "create" {
            self.definition.create.as_ref()
        } else {
            self.definition
                .update
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, t)| t)
        }
    }

    fn check_targets(&mut self) {
        let definition = self.definition;
        let mut targets: Vec<(String, &TargetDef)> = Vec::new();
        if let Some(create) = &definition.create {
            targets.push(("create".to_owned(), create));
        }
        targets.extend(
            definition
                .update
                .iter()
                .map(|(n, t)| (format!("update.{n}"), t)),
        );
        if let RemoveDef::Call(target) = &definition.remove {
            targets.push(("remove".to_owned(), target));
        }
        for (loc, target) in targets {
            self.check_op(&target.op, &loc);
            // The answer to a removal is all this key is about. Loading refuses it anywhere else, so
            // only a definition built another way gets here with it.
            if target.not_found_is_not_gone.is_some() && loc != "remove" {
                self.problem(
                    "bad-write",
                    &format!("{loc}.not-found-is-not-gone"),
                    "`not-found-is-not-gone` is only allowed on `remove`".to_owned(),
                );
            }
            let is_update = loc.starts_with("update.");
            // Going after every other call is about the calls of an update. Loading refuses the key
            // anywhere else, so only a definition built another way gets here with it.
            if target.after_all.is_some() && !is_update {
                self.problem(
                    "bad-write",
                    &format!("{loc}.after-all"),
                    "`after-all` is only allowed on an update target".to_owned(),
                );
            }
            // A move that waits for the item's other changes is a call of an update, and is not one that
            // another way of going last (`after-all`) or of going whatever becomes of the rest
            // (`even-if-unsaved`) also names. Loading refuses each of these, so only a definition built
            // another way gets here with one.
            if target.after_changes.is_some() {
                if !is_update {
                    self.problem(
                        "bad-write",
                        &format!("{loc}.after-changes"),
                        "`after-changes` is only allowed on an update target".to_owned(),
                    );
                } else {
                    if target.after_all.is_some() {
                        self.problem(
                            "bad-write",
                            &format!("{loc}.after-changes"),
                            "`after-changes` and `after-all` cannot be used together".to_owned(),
                        );
                    }
                    if target.even_if_unsaved {
                        self.problem(
                            "bad-write",
                            &format!("{loc}.after-changes"),
                            "`after-changes` and `even-if-unsaved` cannot be used together"
                                .to_owned(),
                        );
                    }
                }
            }
            // The values a new item reads as are about the create alone.
            if !target.starts_as.is_empty() && loc != "create" {
                self.problem(
                    "bad-write",
                    &format!("{loc}.starts-as"),
                    "`starts-as` is only allowed on `create`".to_owned(),
                );
            }
            // A call that is sent when the ID of a new item could not be saved is a call of an update,
            // and neither waits for the others nor commits money. Loading refuses the first two, so
            // only a definition built another way gets here with one; the third, a call that commits
            // money, loads (a patch file may name `paused` in `money`), and only this check says it.
            if target.even_if_unsaved {
                if !is_update {
                    self.problem(
                        "bad-write",
                        &format!("{loc}.even-if-unsaved"),
                        "`even-if-unsaved` is only allowed on an update target".to_owned(),
                    );
                } else {
                    if target.after_all.is_some() {
                        self.problem(
                            "bad-write",
                            &format!("{loc}.even-if-unsaved"),
                            "`even-if-unsaved` and `after-all` cannot be used together".to_owned(),
                        );
                    }
                    let name = loc.strip_prefix("update.").unwrap_or(&loc);
                    if let Some(message) =
                        crate::writes::unsaved_call_commits_money(name, &definition.properties)
                    {
                        self.problem("bad-write", &format!("{loc}.even-if-unsaved"), message);
                    }
                }
            }
            // `$value` in a target that sends a body stays a `bad-expression`, as it always was.
            let takes_value = is_update && target.body == BodyKind::None;
            self.check_params(&target.op, &target.params, &loc, takes_value);
            if takes_value {
                self.check_value_target(&loc, target);
            }
            if let Some(mask) = &target.mask {
                self.check_param_name(&target.op, mask, &format!("{loc}.mask"));
            }
            // With `wait`, the new ID and identity are read from the final progress response, and
            // with `finished-in` from the operation's member of it.
            let response_op = target.wait.as_ref().map_or(&target.op, |w| &w.op);
            let response_prefix = target
                .wait
                .as_ref()
                .map_or_else(String::new, |w| member_prefix(&w.done));
            for (key, pointer) in [("id", &target.id), ("identity", &target.identity)] {
                if let Some(pointer) = pointer {
                    self.check_pointer(
                        response_op,
                        &response_prefix,
                        pointer,
                        &format!("{loc}.{key}"),
                        false,
                    );
                }
            }
            if let Some(failed) = &target.failed {
                self.check_pointer(
                    response_op,
                    &response_prefix,
                    failed,
                    &format!("{loc}.failed"),
                    false,
                );
            }
            if let Some(confirmed) = &target.confirmed_by {
                self.check_confirmed_by(&target.op, confirmed, &loc);
            }
            if target.replace_after_listed && (loc != "create" || definition.list.is_none()) {
                self.problem(
                    "bad-write",
                    &format!("{loc}.replace-after-listed"),
                    "`replace-after-listed` is only allowed on `create` of a kind that has a `list`: the list is what shows the new item".to_owned(),
                );
            }
            if target.replace_after_listed
                && loc == "create"
                && (matches!(definition.remove, RemoveDef::None) || definition.id_is_label())
            {
                self.problem(
                    "bad-write",
                    &format!("{loc}.replace-after-listed"),
                    "`replace-after-listed` keeps the old item until the new one is listed, and a kind with `remove: none` has no call that removes it later, and a kind with `id: label` has no new ID to wait for".to_owned(),
                );
            }
            if let Some(list) = &definition.list {
                let item = item_prefix(list);
                if let Some(approval) = &target.approved_when {
                    if loc != "create" || !target.replace_after_listed {
                        self.problem(
                            "bad-write",
                            &format!("{loc}.approved-when"),
                            "`approved-when` is only allowed on `create`, with `replace-after-listed`".to_owned(),
                        );
                    }
                    self.check_pointer(
                        &list.op,
                        &item,
                        &approval.at,
                        &format!("{loc}.approved-when.at"),
                        false,
                    );
                }
                if let Some(warning) = &target.warn_when {
                    self.check_pointer(
                        &list.op,
                        &item,
                        &warning.at,
                        &format!("{loc}.warn-when.at"),
                        false,
                    );
                }
            } else if target.approved_when.is_some() || target.warn_when.is_some() {
                let key = if target.approved_when.is_some() {
                    "approved-when"
                } else {
                    "warn-when"
                };
                self.problem(
                    "bad-write",
                    &format!("{loc}.{key}"),
                    format!("`{key}` reads a row of the kind's list, and the kind has none"),
                );
            }
            self.check_list_mask(&loc, target);
            if let Some(wait) = &target.wait {
                self.check_wait(&loc, &target.op, wait);
            }
            if let Some(then) = &target.then {
                self.check_then(&loc, target, then);
            }
            if let Some(chunked) = &target.chunked {
                self.check_chunked(&loc, target, chunked);
            }
            for (pointer, fixed) in &target.fixed {
                let here = format!("{loc}.fixed.{pointer}");
                if let ParamValue::Context(name) = &fixed.value {
                    self.check_context_name(name, &here);
                }
                if let ParamValue::Read(reference) = &fixed.value {
                    self.check_read(reference, &here, &loc);
                }
                // In the body of an update target, as in its path, it is the value the item has.
                // A create is given the value the project sets, and `write` carries that; loading
                // refuses it there and in a `remove`, so only a definition built another way has it.
                if let ParamValue::Property(property) = &fixed.value {
                    if is_update {
                        self.check_property_param(property, &loc, &here);
                    } else {
                        self.problem("bad-expression", &here, PROPERTY_PLACES.to_owned());
                    }
                }
                if fixed.value == ParamValue::Idempotency {
                    if loc != "create" {
                        self.problem(
                            "bad-expression",
                            &here,
                            "`$idempotency` is only allowed in a create's `fixed`".to_owned(),
                        );
                    } else if target.body != BodyKind::Json {
                        self.problem(
                            "bad-expression",
                            &here,
                            "`$idempotency` is made from a JSON body, so the create needs `body: json`"
                                .to_owned(),
                        );
                    }
                }
                self.check_request_pointer(&target.op, target.body, pointer, &here, false);
                if target.body == BodyKind::Json {
                    self.check_fixed_type(&target.op, pointer, fixed, &here);
                }
            }
            if target.body == BodyKind::Raw {
                let name = loc.strip_prefix("update.").unwrap_or(&loc);
                let writers = self
                    .definition
                    .properties
                    .iter()
                    .filter(|(_, p)| writes_to(p, name))
                    .count();
                if writers != 1 {
                    self.problem(
                        "bad-raw-target",
                        &loc,
                        format!("a raw target is written by exactly one property, found {writers}"),
                    );
                }
            }
        }
        for (name, _) in remove_names(definition) {
            let written = definition
                .properties
                .iter()
                .find(|(n, _)| *n == name)
                .is_some_and(|(_, p)| definition.update.iter().any(|(t, _)| writes_to(p, t)));
            if !written {
                self.problem(
                    "bad-write",
                    &format!("remove.set.{name}"),
                    format!("no update target writes `{name}`"),
                );
            }
        }
    }

    /// A `mask` names the first segments of a body that is an object. A body whose pointers all
    /// begin with a position is a list, which has none.
    fn check_list_mask(&mut self, loc: &str, target: &TargetDef) {
        if target.mask.is_none() || target.body != BodyKind::Json {
            return;
        }
        let name = loc.strip_prefix("update.").unwrap_or(loc);
        let mut pointers: Vec<&str> = target.fixed.iter().map(|(p, _)| p.as_str()).collect();
        for (_, property) in &self.definition.properties {
            pointers.extend(
                property
                    .write
                    .iter()
                    .chain(property.flag_writes.iter().map(|(_, r)| r))
                    .filter(|r| r.target == name)
                    .map(|r| r.pointer.as_str()),
            );
        }
        let is_list = !pointers.is_empty()
            && pointers
                .iter()
                .all(|p| segments(p).first().is_some_and(|s| is_position(s)));
        if is_list {
            self.problem(
                "bad-write",
                &format!("{loc}.mask"),
                "the body of this target is a list, which has no fields for a `mask` to name"
                    .to_owned(),
            );
        }
    }

    /// A follow-up call: an operation that exists, a body of `json` or `none`, parameters and
    /// fixed fields as for any target, and every `$response` pointer in the response of the call
    /// it follows (after its `wait`, if it has one).
    fn check_then(&mut self, loc: &str, target: &TargetDef, then: &ThenDef) {
        let here = format!("{loc}.then");
        self.check_op(&then.op, &here);
        if !matches!(then.body, BodyKind::Json | BodyKind::None) {
            self.problem(
                "bad-then",
                &format!("{here}.body"),
                "a follow-up call has `body: json` or `body: none`".to_owned(),
            );
        }
        let response_op = target
            .wait
            .as_ref()
            .map_or(target.op.as_str(), |w| w.op.as_str())
            .to_owned();
        self.check_params_for(&then.op, &then.params, &here, false, Some(&response_op));
        if let Some(failed) = &then.failed {
            self.check_pointer(&then.op, "", failed, &format!("{here}.failed"), false);
        }
        if let Some(nothing) = &then.nothing_to_publish
            && let Some(reset) = &nothing.reset
        {
            let at = format!("{here}.nothing-to-publish.reset");
            self.check_op(&reset.op, &at);
            self.check_params_for(&reset.op, &reset.params, &at, false, None);
            if reset.body == BodyKind::None && !reset.fixed.is_empty() {
                self.problem(
                    "bad-then",
                    &format!("{at}.fixed"),
                    "`fixed` is the body, and this reset has `body: none`".to_owned(),
                );
            }
            for (pointer, fixed) in &reset.fixed {
                let here_field = format!("{at}.fixed.{pointer}");
                match &fixed.value {
                    ParamValue::Response(found) => {
                        self.check_pointer(&response_op, "", found, &here_field, false);
                    }
                    ParamValue::Context(name) => self.check_context_name(name, &here_field),
                    ParamValue::Read(_) | ParamValue::Property(_) => self.problem(
                        "bad-then",
                        &here_field,
                        "a reset quotes a constant or the response of the call that made the draft"
                            .to_owned(),
                    ),
                    _ => {}
                }
                if reset.body == BodyKind::Json {
                    self.check_request_pointer(&reset.op, reset.body, pointer, &here_field, false);
                    self.check_fixed_type(&reset.op, pointer, fixed, &here_field);
                }
            }
        }
        if then.body == BodyKind::None && !then.fixed.is_empty() {
            self.problem(
                "bad-then",
                &format!("{here}.fixed"),
                "`fixed` is the body, and this follow-up call has `body: none`".to_owned(),
            );
        }
        for (pointer, fixed) in &then.fixed {
            let at = format!("{here}.fixed.{pointer}");
            match &fixed.value {
                ParamValue::Context(name) => self.check_context_name(name, &at),
                ParamValue::Response(found) => {
                    self.check_pointer(&response_op, "", found, &at, false);
                }
                ParamValue::Read(reference) => self.check_read(reference, &at, &here),
                // Not the call it follows: loading refuses it, so only a definition built another way
                // has one ("A property's value in a parameter" in `docs/13`).
                ParamValue::Property(_) => {
                    self.problem("bad-expression", &at, PROPERTY_PLACES.to_owned());
                }
                _ => {}
            }
            if then.body == BodyKind::Json {
                self.check_request_pointer(&then.op, then.body, pointer, &at, false);
                self.check_fixed_type(&then.op, pointer, fixed, &at);
            }
        }
    }

    /// A `$read`: a source of the kind, a pointer in its response, and not on `create`. `owner` is
    /// the location of the target it is written in.
    fn check_read(&mut self, reference: &ReadRef, location: &str, owner: &str) {
        if owner == "create" || owner.starts_with("create.") {
            self.problem(
                "bad-expression",
                location,
                "`$read` is not allowed on `create`, where there is no item yet".to_owned(),
            );
        }
        if reference.source == "item" {
            self.problem(
                "unknown-source",
                location,
                "`item` cannot be read again; name a source under `read`".to_owned(),
            );
            return;
        }
        self.check_ref(reference, location, false);
    }

    /// A `wait`: a GET that exists, a parameter it has, and pointers in the responses.
    fn check_wait(&mut self, loc: &str, write_op: &str, wait: &WaitDef) {
        let here = format!("{loc}.wait");
        self.check_op(&wait.op, &here);
        self.check_params(&wait.op, &wait.params, &here, false);
        if self.info(&wait.op).is_some_and(|info| !info.is_get) {
            self.problem(
                "bad-wait",
                &format!("{here}.op"),
                format!("`{}` must be a GET: waiting only reads", wait.op),
            );
        }
        if self
            .info(&wait.op)
            .is_some_and(|info| !info.params.contains(&param_key(&wait.param)))
        {
            self.problem(
                "bad-wait",
                &format!("{here}.param"),
                format!("`{}` has no parameter `{}`", wait.op, wait.param),
            );
        }
        if self.lookup(write_op, "", &wait.operation) == Some(None) {
            self.problem(
                "bad-wait",
                &format!("{here}.operation"),
                format!(
                    "`{}` is not in the response of `{write_op}`, which should name the operation",
                    wait.operation
                ),
            );
        }
        let prefix = member_prefix(&wait.done);
        let (key, pointer) = match &wait.done {
            Done::Flag(pointer) => ("done", pointer),
            Done::Member(pointer) => ("finished-in", pointer),
        };
        if self.lookup(&wait.op, "", pointer) == Some(None) {
            self.problem(
                "bad-wait",
                &format!("{here}.{key}"),
                format!("`{pointer}` is not in the response of `{}`", wait.op),
            );
        } else if matches!(wait.done, Done::Member(_))
            && let Some(Some(kind)) = self.lookup(&wait.op, "", pointer)
            && !kind.is_empty()
            && !kind.split(" | ").any(|k| k == "object" || k == "unknown")
        {
            self.problem(
                "bad-wait",
                &format!("{here}.finished-in"),
                format!(
                    "`{pointer}` is {kind} in the response of `{}`: `finished-in` names a map, whose members are the finished operations",
                    wait.op
                ),
            );
        }
        if let Some(failed) = &wait.failed
            && self.lookup(&wait.op, &prefix, failed) == Some(None)
        {
            self.problem(
                "bad-wait",
                &format!("{here}.failed"),
                format!("`{failed}` is not in the response of `{}`", wait.op),
            );
        }
        // `unknown-when` says which of the failures `failed` reports leave the outcome open, and reads its value
        // from the same response. Loading refuses one without `failed`; only a definition built another way gets here.
        if let Some(unknown) = &wait.unknown_when {
            if wait.failed.is_none() {
                self.problem(
                    "bad-wait",
                    &format!("{here}.unknown-when"),
                    "`unknown-when` needs `failed`: it says which of the failures that key reports leave the outcome open"
                        .to_owned(),
                );
            }
            if self.lookup(&wait.op, &prefix, &unknown.at) == Some(None) {
                self.problem(
                    "bad-wait",
                    &format!("{here}.unknown-when.at"),
                    format!("`{}` is not in the response of `{}`", unknown.at, wait.op),
                );
            }
        }
    }

    /// `chunked` ("A file sent in chunks" in `docs/13`): the five calls exist and are the right methods, every pointer the
    /// definition names is in the spec's body or answer, and the target is one that sends a file in a form and waits.
    fn check_chunked(&mut self, loc: &str, target: &TargetDef, chunked: &ChunkedDef) {
        let here = format!("{loc}.chunked");
        let bad = |checker: &mut Self, at: &str, message: String| {
            checker.problem("bad-chunked", &format!("{here}.{at}"), message);
        };
        if loc == "remove" {
            bad(
                self,
                "",
                "`chunked` is only allowed on `create` and an update target".to_owned(),
            );
        }
        if target.body != BodyKind::Multipart {
            bad(
                self,
                "",
                "`chunked` needs `body: multipart`: it sends the file the form would have carried"
                    .to_owned(),
            );
        }
        let Some(wait) = &target.wait else {
            bad(
                self,
                "",
                "`chunked` needs `wait`: the upload's last call answers with the operation to wait for".to_owned(),
            );
            return;
        };
        let name = loc.strip_prefix("update.").unwrap_or(loc);
        let writes_file = self
            .definition
            .properties
            .iter()
            .any(|(_, p)| matches!(p.kind, PropertyKind::File { .. }) && writes_to(p, name));
        if !writes_file {
            bad(
                self,
                "",
                format!("`chunked` sends a file, and no file property is written to `{name}`"),
            );
        }
        let in_form = target
            .fixed
            .iter()
            .map(|(pointer, _)| first_segment(pointer))
            .chain(self.definition.properties.iter().flat_map(|(_, p)| {
                p.write
                    .iter()
                    .filter(|r| r.target == name)
                    .map(|r| first_segment(&r.pointer))
            }))
            .any(|field| field == chunked.start.form_field);
        if !in_form {
            bad(
                self,
                "start.form-field",
                format!(
                    "nothing is written to the form field `{}` of `{name}`, so there is no asset document for the start call to carry",
                    chunked.start.form_field
                ),
            );
        }

        let start = &chunked.start;
        let start_loc = format!("{here}.start");
        self.check_op(&start.op, &start_loc);
        self.check_params(&start.op, &start.params, &start_loc, false);
        for (key, pointer) in [
            ("asset", Some(&start.asset)),
            ("content-type", Some(&start.content_type)),
            ("size", Some(&start.size)),
            ("md5", start.md5.as_ref().map(|(p, _)| p)),
            ("chunk-plan", Some(&start.chunk_plan)),
        ] {
            if let Some(pointer) = pointer {
                self.check_request_pointer(
                    &start.op,
                    BodyKind::Json,
                    pointer,
                    &format!("{start_loc}.{key}"),
                    false,
                );
            }
        }
        self.check_pointer(
            &start.op,
            "",
            &start.operation,
            &format!("{start_loc}.operation"),
            false,
        );
        self.check_pointer(
            &start.op,
            "",
            &start.urls,
            &format!("{start_loc}.urls"),
            false,
        );
        if let Some(Some(kind)) = self.lookup(&start.op, "", &start.urls)
            && !kind.is_empty()
            && !kind.split(" | ").any(|k| k == "array" || k == "unknown")
        {
            self.problem(
                "bad-chunked",
                &format!("{start_loc}.urls"),
                format!(
                    "`{}` is {kind} in the response of `{}`: `urls` names a list of upload URLs",
                    start.urls, start.op
                ),
            );
        }
        let element = format!("{}/[]", normalize_pointer(&start.urls));
        let url = &chunked.url;
        for (key, pointer) in [
            ("verb", Some(&url.verb)),
            ("url", Some(&url.url)),
            ("chunk", Some(&url.chunk)),
            ("offset", Some(&url.offset)),
            ("length", Some(&url.length)),
            ("expires", url.expires.as_ref()),
        ] {
            if let Some(pointer) = pointer {
                self.check_pointer(
                    &start.op,
                    &element,
                    pointer,
                    &format!("{here}.url.{key}"),
                    false,
                );
            }
        }

        let done_loc = format!("{here}.chunk-done");
        let chunk_done = &chunked.chunk_done;
        self.check_op(&chunk_done.op, &done_loc);
        self.check_method(&chunk_done.op, Method::Post, &done_loc);
        self.check_param_name(
            &chunk_done.op,
            &chunk_done.param,
            &format!("{done_loc}.param"),
        );
        for (key, pointer) in [("chunk", &chunk_done.chunk), ("etag", &chunk_done.etag)] {
            self.check_request_pointer(
                &chunk_done.op,
                BodyKind::Json,
                pointer,
                &format!("{done_loc}.{key}"),
                false,
            );
        }

        let complete_loc = format!("{here}.done");
        self.check_op(&chunked.done.op, &complete_loc);
        self.check_method(&chunked.done.op, Method::Post, &complete_loc);
        self.check_param_name(
            &chunked.done.op,
            &chunked.done.param,
            &format!("{complete_loc}.param"),
        );
        // The answer of the last call is what the target's `wait` reads, as the one call's answer is.
        if self.lookup(&chunked.done.op, "", &wait.operation) == Some(None) {
            self.problem(
                "bad-chunked",
                &format!("{complete_loc}.op"),
                format!(
                    "`{}` is not in the response of `{}`, which should name the operation the target's `wait` waits for",
                    wait.operation, chunked.done.op
                ),
            );
        }

        let abort_loc = format!("{here}.abort");
        self.check_op(&chunked.abort.op, &abort_loc);
        self.check_method(&chunked.abort.op, Method::Delete, &abort_loc);
        self.check_param_name(
            &chunked.abort.op,
            &chunked.abort.param,
            &format!("{abort_loc}.param"),
        );
    }

    /// The operation has the method the definition's use of it needs.
    fn check_method(&mut self, op: &str, wanted: Method, location: &str) {
        if self.info(op).is_some_and(|info| info.method != wanted) {
            self.problem(
                "bad-chunked",
                &format!("{location}.op"),
                format!("`{op}` must be a {}", wanted.as_str()),
            );
        }
    }

    /// `confirmed-by`: a boolean in the answer of the removal, at a member named by the item's ID.
    fn check_confirmed_by(&mut self, op: &str, pointer: &str, loc: &str) {
        let here = format!("{loc}.confirmed-by");
        self.check_pointer(op, "", pointer, &here, false);
        if let Some(Some(kind)) = self.lookup(op, "", pointer)
            && !kind.is_empty()
            && !kind.split(" | ").any(|k| k == "boolean" || k == "unknown")
        {
            self.problem(
                "flag-not-boolean",
                &here,
                format!("`{pointer}` is {kind} in the spec, not boolean"),
            );
        }
    }

    /// In a `multipart` target a form field is a plain field or a JSON document, not both.
    /// Reported at the second use, taking `fixed` first and then the properties in order.
    fn check_forms(&mut self) {
        let definition = self.definition;
        let mut targets: Vec<(String, String)> = Vec::new();
        if definition
            .create
            .as_ref()
            .is_some_and(|t| t.body == BodyKind::Multipart)
        {
            targets.push(("create".to_owned(), "create".to_owned()));
        }
        for (name, target) in &definition.update {
            if target.body == BodyKind::Multipart {
                targets.push((name.clone(), format!("update.{name}")));
            }
        }
        for (name, loc) in targets {
            let Some(target) = self.target_def(&name) else {
                continue;
            };
            // (form field, is a document, where)
            let mut uses: Vec<(String, bool, String)> = target
                .fixed
                .iter()
                .map(|(pointer, _)| {
                    (
                        first_segment(pointer),
                        is_document(pointer),
                        format!("{loc}.fixed.{pointer}"),
                    )
                })
                .collect();
            for (property_name, property) in &definition.properties {
                let base = format!("properties.{property_name}");
                let many = property.write.len() > 1;
                for (i, reference) in property.write.iter().enumerate() {
                    if reference.target != name {
                        continue;
                    }
                    let here = if many {
                        format!("{base}.write[{i}]")
                    } else {
                        format!("{base}.write")
                    };
                    uses.push((
                        first_segment(&reference.pointer),
                        is_document(&reference.pointer),
                        here,
                    ));
                }
                for (member, reference) in &property.flag_writes {
                    if reference.target == name {
                        uses.push((
                            first_segment(&reference.pointer),
                            is_document(&reference.pointer),
                            format!("{base}.members.{member}.write"),
                        ));
                    }
                }
            }
            let mut seen: Vec<(String, bool)> = Vec::new();
            let mut problems: Vec<(String, String)> = Vec::new();
            for (field, document, here) in uses {
                match seen.iter().find(|(f, _)| *f == field) {
                    None => seen.push((field, document)),
                    Some((_, earlier)) if *earlier != document => problems.push((
                        here,
                        format!(
                            "the form field `{field}` of `{name}` is written both as a plain field and as a JSON document"
                        ),
                    )),
                    Some(_) => {}
                }
            }
            for (here, message) in problems {
                self.problem("bad-write", &here, message);
            }
        }
    }

    /// An update target whose parameters use `$value` takes the new value of the one property that
    /// writes to it, with no body.
    fn check_value_target(&mut self, location: &str, target: &TargetDef) {
        if !uses_value(target) {
            return;
        }
        let name = location.strip_prefix("update.").unwrap_or(location);
        let writers: Vec<&crate::definition::PropertyDef> = self
            .definition
            .properties
            .iter()
            .map(|(_, p)| p)
            .filter(|p| writes_to(p, name))
            .collect();
        if writers.len() != 1 {
            self.problem(
                "bad-write",
                location,
                format!(
                    "a target that uses `$value` is written by exactly one property, found {}",
                    writers.len()
                ),
            );
        }
        let other_pointer = writers.iter().any(|p| {
            p.write
                .iter()
                .chain(p.flag_writes.iter().map(|(_, r)| r))
                .any(|r| r.target == name && r.pointer != "/")
        });
        if other_pointer {
            self.problem(
                "bad-write",
                location,
                "a target that uses `$value` is written with the pointer `/`".to_owned(),
            );
        }
        let selected = self
            .definition
            .properties
            .iter()
            .any(|(_, p)| p.write_when.iter().any(|(_, r)| r.target == name));
        if selected {
            self.problem(
                "bad-write",
                location,
                "a target that uses `$value` cannot be selected by `write-when`".to_owned(),
            );
        }
    }

    /// A fixed ID goes to an integer field as a number, and to any other field as text.
    fn check_fixed_type(&mut self, op: &str, pointer: &str, fixed: &FixedValue, location: &str) {
        let Some(kind) = self
            .info(op)
            .and_then(|info| info.request.get(&normalize_write_pointer(pointer)))
        else {
            return;
        };
        // A field the spec gives no type, even in one of its descriptions, is not checked.
        if kind.is_empty() || kind.split(" | ").any(|k| k == "unknown") {
            return;
        }
        let integer = kind.split(" | ").all(|k| k.starts_with("integer"));
        let is_id = matches!(
            fixed.value,
            ParamValue::Id
                | ParamValue::IdPiece(_)
                | ParamValue::ExperienceId
                | ParamValue::ParentId
        );
        let text = kind.split(" | ").all(|k| k.starts_with("string"));
        let message = if fixed.integer && !integer {
            format!(
                "`type: integer` needs a field the spec types as an integer, but `{pointer}` is {kind}"
            )
        } else if fixed.value == ParamValue::Idempotency && !text {
            format!("`$idempotency` is text, and `{pointer}` is {kind} in the spec")
        } else if !fixed.integer && is_id && integer {
            format!(
                "`{pointer}` is {kind} in the spec, so an ID needs `type: integer` to be sent as a number"
            )
        } else {
            return;
        };
        self.problem("bad-write", location, message);
    }

    /// Whether a property is a value for the call `target` that the property `name` chooses (`input-for`).
    fn has_input_for(&self, name: &str, target: &str) -> bool {
        self.definition.properties.iter().any(|(_, input)| {
            input.input_for.as_deref() == Some(name)
                && input
                    .write
                    .iter()
                    .any(|reference| reference.target == target)
        })
    }

    fn check_property_writes(&mut self, name: &str, property: &crate::definition::PropertyDef) {
        let loc = format!("properties.{name}");
        // `money: [active]` names values, so the property must have values, and each name must be
        // one of them ("A guard on spending" in `docs/13`). Loading a definition says the same
        // (round 12, fix 4), so a definition that was loaded from text has nothing to report here;
        // the rule stays for one that was built another way.
        if let Money::To(listed) = &property.money {
            let here = format!("{loc}.money");
            for message in money_name_problems(name, &property.kind, listed) {
                self.problem("bad-write", &here, message);
            }
        }
        let is_file = matches!(property.kind, PropertyKind::File { .. });
        let is_json = matches!(property.kind, PropertyKind::Json);
        if is_json && !property.write_when.is_empty() {
            self.problem(
                "bad-write",
                &loc,
                "a json property cannot select a target with `write-when`".to_owned(),
            );
        }
        if let Some(target) = &property.unset {
            self.check_unset(name, property, target);
        }
        // A read-only property is written only to a `whole` update target, which carries the value
        // Roblox has. Loading says the same, so only a definition built another way can break it.
        if property.read_only {
            let many = property.write.len() > 1;
            for (i, reference) in property.write.iter().enumerate() {
                let carried = self
                    .definition
                    .update
                    .iter()
                    .any(|(target, call)| *target == reference.target && call.whole);
                if !carried {
                    let here = if many {
                        format!("{loc}.write[{i}]")
                    } else {
                        format!("{loc}.write")
                    };
                    self.problem(
                        "bad-write",
                        &here,
                        format!(
                            "a read-only property is written only to a `whole` update target, and `{}` is not one",
                            reference.target
                        ),
                    );
                }
            }
        }
        let many = property.write.len() > 1;
        for (i, reference) in property.write.iter().enumerate() {
            let here = if many {
                format!("{loc}.write[{i}]")
            } else {
                format!("{loc}.write")
            };
            if is_json
                && self.target_def(&reference.target).is_some_and(|target| {
                    target.body != BodyKind::Json
                        && !(target.body == BodyKind::Multipart && is_document(&reference.pointer))
                })
            {
                self.problem(
                    "bad-write",
                    &here,
                    "a json property can only be written into a json body, or into a JSON document in a form field"
                        .to_owned(),
                );
            } else if reference.pointer == WHOLE_BODY
                && self
                    .target_def(&reference.target)
                    .is_some_and(|target| target.body == BodyKind::Json)
            {
                self.check_value_body(reference, &here, property, is_file);
            } else {
                self.check_write(reference, &here, property.undocumented, is_file);
            }
        }
        for (member, reference) in &property.flag_writes {
            let here = format!("{loc}.members.{member}.write");
            self.check_write(reference, &here, property.undocumented, false);
        }
        for (i, (_, reference)) in property.write_when.iter().enumerate() {
            let here = format!("{loc}.write-when[{i}]");
            let target = &reference.target;
            // An entry that names a field writes the value there, as `write` does, when its value
            // is the one chosen; one that names none is the call itself.
            let names_a_field = !reference.pointer.is_empty();
            match self.target_def(target) {
                None if target == "create" => self.problem(
                    "bad-write",
                    &here,
                    "`write-when` selects an update target, not `create`".to_owned(),
                ),
                None => self.problem(
                    "unknown-target",
                    &here,
                    format!("there is no update target `{target}`"),
                ),
                Some(t) if names_a_field => {
                    // Loading refuses these too, so only a definition built another way has one.
                    match when_pointer_problem(t, &reference.pointer) {
                        Some(message) => self.problem("bad-write", &here, message),
                        None => self.check_write(reference, &here, property.undocumented, false),
                    }
                }
                // A call with `body: json` may be chosen by name too, when properties that are values for it
                // (`input-for`) fill its body: without one, the call would send nothing the value chose.
                Some(t) if t.body == BodyKind::Json && self.has_input_for(name, target) => {}
                Some(t) if t.body != BodyKind::None => self.problem(
                    "bad-write",
                    &here,
                    format!(
                        "`{target}` must have `body: none` to be selected by `write-when`, or `body: json` with a property that is `input-for` `{name}` written to it"
                    ),
                ),
                Some(_) => {}
            }
        }
    }

    /// `unset` ("Taking a value away with another call" in `docs/13`): a property whose value can be
    /// null, that is read and written and not read-only, and an update target with no body, where
    /// the call itself takes the value away. Loading checks the same, so only a definition built
    /// another way can break these.
    fn check_unset(&mut self, name: &str, property: &crate::definition::PropertyDef, target: &str) {
        let here = format!("properties.{name}.unset");
        if target == "create" {
            self.problem(
                "bad-write",
                &here,
                "`unset` names an update target, not `create`".to_owned(),
            );
        } else {
            match self.target_def(target) {
                None => self.problem(
                    "unknown-target",
                    &here,
                    format!("there is no update target `{target}`"),
                ),
                Some(call) if call.body != BodyKind::None => self.problem(
                    "bad-write",
                    &here,
                    format!("`{target}` must have `body: none` to take a value away"),
                ),
                Some(_) => {}
            }
        }
        let kind = match property.kind {
            PropertyKind::Json => "json",
            PropertyKind::File { .. } => "file",
            PropertyKind::Flags { .. } => "flags",
            PropertyKind::Sealed { .. } => "sealed",
            _ => "",
        };
        if !kind.is_empty() {
            self.problem(
                "bad-write",
                &here,
                format!("`unset` takes away a value that is null, and a {kind} property has none"),
            );
        }
        if property.read_only {
            self.problem(
                "bad-write",
                &here,
                "a read-only property is never changed, so no call takes its value away".to_owned(),
            );
        }
        if property.write.is_empty() {
            self.problem(
                "bad-write",
                &here,
                "`unset` takes away what `write` sets, and the property has no `write`".to_owned(),
            );
        }
        if property.read.is_empty() {
            self.problem(
                "bad-read",
                &here,
                "`unset` takes away a value Roblox has, and the property has no `read` to tell whether it does"
                    .to_owned(),
            );
        }
    }

    /// A property written with `/` into a `json` target is the whole body: the operation's request
    /// schema must be a single value of the property's type, not an object ("A value as the body"
    /// in `docs/13`). Nothing is checked when the operation has no request schema.
    fn check_value_body(
        &mut self,
        reference: &WriteRef,
        location: &str,
        property: &crate::definition::PropertyDef,
        is_file: bool,
    ) {
        if is_file {
            self.problem(
                "bad-write",
                location,
                format!(
                    "a file property cannot go into the json body of `{}`",
                    reference.target
                ),
            );
            return;
        }
        let Some(op) = self.target_def(&reference.target).map(|t| t.op.clone()) else {
            return;
        };
        let Some(schema) = request_schema(self.spec, &op, BodyKind::Json) else {
            return;
        };
        let Some(found) = schema.get("type").and_then(|t| t.as_str()) else {
            return;
        };
        let wanted = match property.kind {
            PropertyKind::Boolean => "boolean",
            PropertyKind::String
            | PropertyKind::Time
            | PropertyKind::Uuid
            | PropertyKind::Enum { .. } => "string",
            PropertyKind::Integer => "integer",
            PropertyKind::Number => "number",
            // A whole value is whatever the field holds.
            _ => return,
        };
        if found != wanted {
            let message = if matches!(found, "object" | "array") {
                format!(
                    "`{op}` takes {} as its body, not a single {wanted}, so a property cannot be its whole body",
                    if found == "object" {
                        "an object"
                    } else {
                        "a list"
                    }
                )
            } else {
                format!(
                    "`{op}` takes a body of type {found}, and this property is of type {wanted}"
                )
            };
            self.problem("bad-write", location, message);
        }
    }

    fn check_write(
        &mut self,
        reference: &WriteRef,
        location: &str,
        undocumented: bool,
        is_file: bool,
    ) {
        let Some(target) = self.target_def(&reference.target) else {
            let message = if reference.target == "create" {
                "the definition has no `create`".to_owned()
            } else {
                format!("there is no write target `{}`", reference.target)
            };
            self.problem("unknown-target", location, message);
            return;
        };
        let (op, body) = (target.op.clone(), target.body);
        let takes_value = uses_value(target);
        match body {
            BodyKind::None if takes_value => {}
            BodyKind::None => self.problem(
                "bad-write",
                location,
                format!(
                    "`{}` has `body: none`, which takes no fields",
                    reference.target
                ),
            ),
            BodyKind::Raw => {
                if !is_file {
                    self.problem(
                        "bad-raw-target",
                        location,
                        format!(
                            "`{}` is raw, so only a file property can be written to it",
                            reference.target
                        ),
                    );
                }
            }
            BodyKind::Json if is_file => self.problem(
                "bad-write",
                location,
                format!(
                    "a file property cannot go into the json body of `{}`",
                    reference.target
                ),
            ),
            BodyKind::Json | BodyKind::Multipart => {
                self.check_request_pointer(&op, body, &reference.pointer, location, undocumented);
                if body == BodyKind::Multipart && !is_file {
                    // A part the spec types as binary, or as a list of binary parts (an upload that takes
                    // several files, which rollout fills with one): only a file property fills it.
                    let binary = self.info(&op).is_some_and(|info| {
                        let key = normalize_write_pointer(&reference.pointer);
                        info.request
                            .get(&key)
                            .is_some_and(|kind| kind.contains("(binary)"))
                            || info
                                .request
                                .get(&format!("{key}/[]"))
                                .is_some_and(|kind| kind.contains("(binary)"))
                    });
                    if binary {
                        self.problem(
                            "bad-write",
                            location,
                            format!(
                                "`{}` is a file part, and only a file property can fill one",
                                reference.pointer
                            ),
                        );
                    }
                }
            }
        }
    }

    fn check_request_pointer(
        &mut self,
        op: &str,
        body: BodyKind,
        pointer: &str,
        location: &str,
        undocumented: bool,
    ) {
        if undocumented || !matches!(body, BodyKind::Json | BodyKind::Multipart) {
            return;
        }
        let Some(info) = self.info(op) else {
            return;
        };
        if info.request.is_empty() {
            return;
        }
        let key = normalize_write_pointer(pointer);
        if info.request.contains_key(&key) {
            return;
        }
        // A position needs a list. Say so when the field is there and is not one.
        let path = segments(pointer);
        let normal: Vec<&str> = key.split('/').collect();
        for (i, segment) in path.iter().enumerate() {
            if !is_position(segment) {
                continue;
            }
            let parent = normal[..=i].join("/");
            if parent.is_empty() {
                // The body itself has no entry of its own.
                continue;
            }
            let Some(kind) = info.request.get(&parent) else {
                break;
            };
            if !kind.split(" | ").any(|k| k == "array" || k == "unknown") {
                let kind = kind.clone();
                let at: String = path[..i].iter().map(|s| format!("/{s}")).collect();
                self.problem(
                    "unknown-write-pointer",
                    location,
                    format!(
                        "`{pointer}` puts a position in `{at}`, which the request of `{op}` types {kind}, not a list"
                    ),
                );
                return;
            }
        }
        // A document in a form field is checked inside only when the spec describes the field's
        // contents; a field with no described contents is left alone.
        if body == BodyKind::Multipart && is_document(pointer) {
            let field = key.split('/').take(2).collect::<Vec<_>>().join("/");
            let described = info
                .request
                .keys()
                .any(|k| k.starts_with(&format!("{field}/")));
            if info.request.contains_key(&field) && !described {
                return;
            }
        }
        self.problem(
            "unknown-write-pointer",
            location,
            format!("`{pointer}` is not in the request of `{op}`"),
        );
    }

    fn check_op(&mut self, op: &str, location: &str) {
        if self.info(op).is_none() {
            self.problem(
                "unknown-operation",
                &format!("{location}.op"),
                format!("the spec has no operation `{op}`"),
            );
        }
    }

    fn check_param_name(&mut self, op: &str, name: &str, location: &str) {
        let Some(info) = self.info(op) else {
            return;
        };
        if !info.params.contains(&param_key(name)) {
            let message = format!("`{op}` has no parameter `{name}`");
            self.problem("unknown-parameter", location, message);
        }
    }

    fn check_params(
        &mut self,
        op: &str,
        params: &[(String, ParamValue)],
        location: &str,
        allow_value: bool,
    ) {
        self.check_params_for(op, params, location, allow_value, None);
    }

    /// As `check_params`. `response_op`, in a follow-up call, is the operation whose response a
    /// `$response` pointer reads from.
    fn check_params_for(
        &mut self,
        op: &str,
        params: &[(String, ParamValue)],
        location: &str,
        allow_value: bool,
        response_op: Option<&str>,
    ) {
        for (name, value) in params {
            let here = format!("{location}.params.{name}");
            self.check_param_name(op, name, &here);
            match value {
                ParamValue::Context(name) => self.check_context_name(name, &here),
                ParamValue::Property(property) => self.check_property_param(property, location, &here),
                ParamValue::Read(reference) => self.check_read(reference, &here, location),
                ParamValue::Response(pointer) => {
                    if let Some(response_op) = response_op {
                        self.check_pointer(response_op, "", pointer, &here, false);
                    }
                }
                ParamValue::Value if !allow_value => self.problem(
                    "bad-expression",
                    &here,
                    "`$value` is only allowed in a file `import` or an update target with `body: none`"
                        .to_owned(),
                ),
                ParamValue::ParentId if self.definition.parent.is_none() => self.problem(
                    "bad-expression",
                    &here,
                    "`$parent.id` needs the definition to have a `parent`".to_owned(),
                ),
                _ => {}
            }
        }
    }

    /// `$property.<name>` in a call's parameters, or in the `fixed` of an update target ("A property's
    /// value in a parameter" in `docs/13`): the kind has the property, and its value is text a
    /// parameter can take. In a create it is the value the project sets, so the property is one the
    /// project can set and has no default to stand in for it. In a call on an existing item, in its
    /// path or its body, it is the value the item has, so the property is read, and no call changes
    /// it. The body of a create, a `remove`, a follow-up call or an `order` is not a place for it:
    /// the caller says so there, and does not come here.
    fn check_property_param(&mut self, name: &str, location: &str, here: &str) {
        let definition = self.definition;
        let Some(property) = definition.property(name) else {
            self.problem(
                "unknown-property",
                here,
                format!("there is no property `{name}`"),
            );
            return;
        };
        // The place is the call itself: `create`, `remove`, or `update.<target>` for a target the
        // definition has. A place that only begins with `update.` is another thing of an update
        // target (`update.main.then`, `update.main.wait`), and is not one of them.
        let is_create = location == "create";
        let is_update = location
            .strip_prefix("update.")
            .is_some_and(|target| definition.update.iter().any(|(name, _)| name == target));
        if !is_create && location != "remove" && !is_update {
            self.problem("bad-expression", here, PROPERTY_PLACES.to_owned());
            return;
        }
        let kind = match property.kind {
            PropertyKind::Json => "json",
            PropertyKind::File { .. } => "file",
            PropertyKind::Flags { .. } => "flags",
            PropertyKind::Sealed { .. } => "sealed",
            _ => "",
        };
        if !kind.is_empty() {
            self.problem(
                "bad-expression",
                here,
                format!(
                    "`{name}` is a {kind} property, and a parameter takes text: name a string, a number, a boolean, a time or an enum"
                ),
            );
            return;
        }
        if is_create {
            if property.read_only {
                self.problem(
                    "bad-expression",
                    here,
                    format!(
                        "`{name}` is read-only, so the project cannot set it, and a create is given the value the project sets"
                    ),
                );
            } else if property.default.is_some()
                // A piece of the ID of a kind with `id: pieces` may be left out by the project, and
                // is then its default: an entry with no context has an empty one.
                && !(definition.id_is_pieces() && here.starts_with("create.id"))
            {
                self.problem(
                    "bad-expression",
                    here,
                    format!(
                        "`{name}` has a default, which the create's parameter cannot stand on: the project must set it"
                    ),
                );
            }
        } else if property.read.is_empty() {
            self.problem(
                "bad-expression",
                here,
                format!(
                    "`{name}` has no `read`, so the value the item has is not known for this call"
                ),
            );
        } else if let Some(target) = property
            .write_targets()
            .into_iter()
            .find(|target| *target != "create")
        {
            self.problem(
                "bad-expression",
                here,
                format!(
                    "`{name}` is written by `{target}`, so this call could not tell the value the item has from the one the project asks for: name a property that only `create` writes"
                ),
            );
        }
    }

    /// Where a read reference points: the operation, the path prefix, or a problem.
    fn target(&mut self, reference: &ReadRef, location: &str) -> Option<(String, String)> {
        let definition = self.definition;
        if reference.source == "item" {
            match &definition.list {
                Some(list) => Some((list.op.clone(), item_prefix(list))),
                None => {
                    self.problem(
                        "unknown-source",
                        location,
                        "`item` needs the definition to have a `list`".to_owned(),
                    );
                    None
                }
            }
        } else if let Some(source) = definition.source(&reference.source) {
            Some((source.op.clone(), String::new()))
        } else {
            self.problem(
                "unknown-source",
                location,
                format!("there is no source `{}` under `read`", reference.source),
            );
            None
        }
    }

    /// An `each` pointer is in the schema of what the property reads, where the spec gives it.
    /// The spec names the value schema of an array's elements; a map's value schema it does not
    /// list among the fields, so a pointer over a map's values is not checked here.
    fn check_each(&mut self, reference: &ReadRef, each: &str, location: &str) {
        let Some((op, prefix)) = self.target(reference, location) else {
            return;
        };
        let Some(info) = self.info(&op) else {
            return;
        };
        let read = format!("{prefix}{}", normalize_pointer(&reference.pointer));
        let elements = format!("{read}/[]");
        if !info.fields.contains_key(&elements) {
            return;
        }
        let wanted = format!("{elements}{}", normalize_pointer(each));
        if !info.fields.contains_key(&wanted) {
            self.problem(
                "unknown-pointer",
                location,
                format!(
                    "`{each}` is not in the elements of `{}` in the response of `{op}`",
                    reference.pointer
                ),
            );
        }
    }

    fn check_ref(&mut self, reference: &ReadRef, location: &str, undocumented: bool) {
        if let Some((op, prefix)) = self.target(reference, location) {
            self.check_pointer(&op, &prefix, &reference.pointer, location, undocumented);
        }
    }

    fn lookup(&self, op: &str, prefix: &str, pointer: &str) -> Option<Option<&str>> {
        let info = self.info(op)?;
        if pointer.is_empty() || info.fields.is_empty() {
            return Some(Some(""));
        }
        let key = format!("{prefix}{}", normalize_pointer(pointer));
        Some(info.fields.get(&key).map(String::as_str))
    }

    fn check_pointer(
        &mut self,
        op: &str,
        prefix: &str,
        pointer: &str,
        location: &str,
        undocumented: bool,
    ) {
        for segment in pointer.split('/') {
            if let Some((_, value)) = selection(segment)
                && let Some(name) = value.strip_prefix("$context.")
            {
                self.check_context_name(name, location);
            }
        }
        if undocumented {
            return;
        }
        if self.lookup(op, prefix, pointer) == Some(None) {
            let message = self
                .id_segment_problem(op, prefix, pointer)
                .unwrap_or_else(|| format!("`{pointer}` is not in the response of `{op}`"));
            self.problem("unknown-pointer", location, message);
            return;
        }
        self.check_selections(op, prefix, pointer, location);
    }

    /// A `$id` segment names a member of an object. When the field before it is there and the
    /// response does not type it as an object, say what it is.
    fn id_segment_problem(&self, op: &str, prefix: &str, pointer: &str) -> Option<String> {
        let (before, _) = split_id_segment(pointer)?;
        let info = self.info(op)?;
        let parent = format!("{prefix}{}", normalize_pointer(before));
        let kind = info.fields.get(&parent)?;
        if kind.split(" | ").any(|k| k == "object" || k == "unknown") {
            return None;
        }
        Some(format!(
            "`{pointer}` names a member of `{}` by `$id`, which the response of `{op}` types {kind}, not an object",
            if before.is_empty() { "/" } else { before }
        ))
    }

    /// A selection step applies to an array whose elements have the member it names.
    fn check_selections(&mut self, op: &str, prefix: &str, pointer: &str, location: &str) {
        let Some(info) = self.info(op) else {
            return;
        };
        if info.fields.is_empty() {
            return;
        }
        let normalized = normalize_pointer(pointer);
        let normal: Vec<&str> = normalized.split('/').collect();
        let mut messages = Vec::new();
        for (i, segment) in pointer.split('/').enumerate() {
            let Some((member, _)) = selection(segment) else {
                continue;
            };
            let parent = format!("{prefix}{}", normal[..i].join("/"));
            let is_array = parent.is_empty()
                || info
                    .fields
                    .get(&parent)
                    .is_some_and(|kind| kind.split(" | ").any(|k| k == "array"));
            if !is_array {
                messages.push(format!(
                    "`{pointer}` selects from `{}`, which the response of `{op}` does not type as an array",
                    parent.strip_prefix(prefix).unwrap_or(&parent)
                ));
            } else if !info
                .fields
                .contains_key(&format!("{parent}/[]/{}", member.to_lowercase()))
            {
                messages.push(format!(
                    "`{pointer}` selects by `{member}`, which the elements of the array in the response of `{op}` do not have"
                ));
            }
        }
        for message in messages {
            self.problem("unknown-pointer", location, message);
        }
    }

    fn check_boolean(&mut self, reference: &ReadRef, location: &str) {
        let Some((op, prefix)) = self.target_quiet(reference) else {
            return;
        };
        let Some(Some(kind)) = self.lookup(&op, &prefix, &reference.pointer) else {
            return;
        };
        if !kind.is_empty() && !kind.split(" | ").any(|k| k == "boolean") {
            let message = format!("`{}` is {kind} in the spec, not boolean", reference.pointer);
            self.problem("flag-not-boolean", location, message);
        }
    }

    fn target_quiet(&self, reference: &ReadRef) -> Option<(String, String)> {
        if reference.source == "item" {
            let list = self.definition.list.as_ref()?;
            Some((list.op.clone(), item_prefix(list)))
        } else {
            let source = self.definition.source(&reference.source)?;
            Some((source.op.clone(), String::new()))
        }
    }

    fn check_enum(&mut self, values: &[crate::definition::EnumValue], loc: &str) {
        let mut names = BTreeSet::new();
        let mut wires = BTreeSet::new();
        let mut numbers = BTreeSet::new();
        for (i, value) in values.iter().enumerate() {
            let here = format!("{loc}.values[{i}]");
            if !names.insert(value.name.to_lowercase()) {
                self.problem(
                    "duplicate-enum-value",
                    &format!("{here}.name"),
                    format!("duplicate name `{}`", value.name),
                );
            }
            if !wires.insert(value.wire.to_lowercase()) {
                self.problem(
                    "duplicate-enum-value",
                    &format!("{here}.wire"),
                    format!("duplicate wire value `{}`", value.wire),
                );
            }
            if let Some(n) = value.number
                && !numbers.insert(n)
            {
                self.problem(
                    "duplicate-enum-value",
                    &format!("{here}.number"),
                    format!("duplicate number {n}"),
                );
            }
        }
    }
}

/// The first segment of a pointer: the form field of a multipart write.
/// Whether `prefix` is `pointer` or names a field above it, by whole segments.
pub(crate) fn is_pointer_prefix(prefix: &str, pointer: &str) -> bool {
    pointer == prefix
        || pointer
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn first_segment(pointer: &str) -> String {
    pointer.split('/').nth(1).unwrap_or_default().to_owned()
}

/// Whether a pointer into a multipart body goes inside a JSON document in a form field.
fn is_document(pointer: &str) -> bool {
    pointer.get(1..).is_some_and(|rest| rest.contains('/'))
}

/// Whether the target takes the new value of a property in its parameters.
fn uses_value(target: &TargetDef) -> bool {
    target
        .params
        .iter()
        .any(|(_, p)| matches!(p, ParamValue::Value))
}

/// Whether the property writes to the target of this name, by `write` or a flag member.
fn writes_to(property: &crate::definition::PropertyDef, target: &str) -> bool {
    property
        .write
        .iter()
        .chain(property.flag_writes.iter().map(|(_, r)| r))
        .any(|r| r.target == target)
}

fn remove_names(definition: &Definition) -> Vec<(String, ())> {
    match &definition.remove {
        crate::writes::RemoveDef::None => Vec::new(),
        crate::writes::RemoveDef::Set(items) => {
            items.iter().map(|(n, _)| (n.clone(), ())).collect()
        }
        crate::writes::RemoveDef::Call(_) => Vec::new(),
    }
}

/// The schemas of the 2xx responses of the operation `id`, as the spec gives them.
fn response_schemas<'s>(spec: &'s Spec, id: &str) -> Vec<&'s serde_json::Value> {
    let Some(raw) = spec
        .operation(id)
        .and_then(|op| op.transports.first())
        .and_then(|transport| spec.pointer(&transport.pointer))
    else {
        return Vec::new();
    };
    let Some(responses) = raw.get("responses").and_then(serde_json::Value::as_object) else {
        return Vec::new();
    };
    responses
        .iter()
        .filter(|(status, _)| {
            status.as_str() == "2XX"
                || matches!(status.as_bytes(), [b'2', b'0'..=b'9', b'0'..=b'9'])
        })
        .filter_map(|(_, value)| {
            spec.resolve(value)
                .get("content")
                .and_then(serde_json::Value::as_object)
        })
        .flat_map(|content| content.values().filter_map(|media| media.get("schema")))
        .collect()
}

/// A schema and the branches of its `allOf`, `oneOf` and `anyOf`, each resolved.
fn schema_branches<'s>(
    spec: &'s Spec,
    schema: &'s serde_json::Value,
    depth: usize,
) -> Vec<&'s serde_json::Value> {
    let schema = spec.resolve(schema);
    let mut out = vec![schema];
    if depth < 6 {
        for keyword in ["allOf", "oneOf", "anyOf"] {
            if let Some(branches) = schema.get(keyword).and_then(serde_json::Value::as_array) {
                for branch in branches {
                    out.extend(schema_branches(spec, branch, depth + 1));
                }
            }
        }
    }
    out
}

/// The schemas that sit at `segments` below `schema`: a name is a property, a number is an element of an array. Empty
/// when the path leads nowhere in the schema. Unlike the flattened fields of a response, this goes as deep as the path.
fn schemas_at<'s>(
    spec: &'s Spec,
    schema: &'s serde_json::Value,
    segments: &[&str],
) -> Vec<&'s serde_json::Value> {
    let here = schema_branches(spec, schema, 0);
    let Some((first, rest)) = segments.split_first() else {
        return here;
    };
    let is_index = !first.is_empty() && first.bytes().all(|b| b.is_ascii_digit());
    let mut out = Vec::new();
    for candidate in here {
        let next = if is_index {
            candidate.get("items")
        } else {
            candidate
                .get("properties")
                .and_then(serde_json::Value::as_object)
                .and_then(|properties| {
                    properties
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case(first))
                        .map(|(_, child)| child)
                })
        };
        if let Some(next) = next {
            out.extend(schemas_at(spec, next, rest));
        }
    }
    out
}

/// The schemas at `pointer` in the response of `op`, below `inside` (names and positions, from the root).
fn schemas_of_response<'s>(
    spec: &'s Spec,
    op: &str,
    inside: &[&str],
    pointer: &str,
) -> Vec<&'s serde_json::Value> {
    let mut segments: Vec<&str> = inside.to_vec();
    segments.extend(pointer.split('/').filter(|s| !s.is_empty()));
    response_schemas(spec, op)
        .into_iter()
        .flat_map(|schema| schemas_at(spec, schema, &segments))
        .collect()
}

/// Check what a kind's `blocked-by` says of the other kind against the spec, which the check of one definition cannot
/// see: the state values are among the values the spec gives the field, and the paths into a row of the other kind's
/// list and into one of its variants lead somewhere in the schema of what its operations answer. Each problem is
/// paired with the kind that owns the `blocked-by`. The order is stable.
pub fn validate_blocked_by(
    definitions: &[Definition],
    spec: &Spec,
) -> Vec<(String, ContractProblem)> {
    let mut out: Vec<(String, ContractProblem)> = Vec::new();
    for definition in definitions {
        let Some(blocked) = &definition.blocked_by else {
            continue;
        };
        let mut say = |location: &str, message: String| {
            out.push((
                definition.kind.clone(),
                ContractProblem {
                    kind: "bad-blocked-by".to_owned(),
                    location: location.to_owned(),
                    message,
                },
            ));
        };
        let Some(other) = definitions.iter().find(|d| d.kind == blocked.kind) else {
            say(
                "blocked-by.kind",
                format!("there is no definition of the kind `{}`", blocked.kind),
            );
            continue;
        };
        let Some(list) = &other.list else {
            say(
                "blocked-by.kind",
                format!("`{}` has no `list` to read the rows of", other.kind),
            );
            continue;
        };
        // A row of the list, and a state in it.
        let items: Vec<&str> = list.items.split('/').filter(|s| !s.is_empty()).collect();
        let mut row: Vec<&str> = items.clone();
        row.push("0");
        let mut states: Vec<(&str, &str, &Vec<String>)> =
            vec![("running", blocked.running_at.as_str(), &blocked.running_is)];
        if let Some(kept) = &blocked.kept {
            states.push((
                "kept.completed",
                kept.completed_at.as_str(),
                &kept.completed_is,
            ));
        }
        for (name, at, is) in states {
            let found = schemas_of_response(spec, &list.op, &row, at);
            if found.is_empty() {
                say(
                    &format!("blocked-by.{name}.at"),
                    format!("`{at}` is not in a row of the response of `{}`", list.op),
                );
                continue;
            }
            let listed: Vec<&str> = found
                .iter()
                .filter_map(|schema| schema.get("enum").and_then(serde_json::Value::as_array))
                .flatten()
                .filter_map(serde_json::Value::as_str)
                .collect();
            for value in is {
                if !listed.contains(&value.as_str()) {
                    say(
                        &format!("blocked-by.{name}.is"),
                        format!(
                            "`{value}` is not one of the values the spec gives `{at}` in a row of `{}`",
                            list.op
                        ),
                    );
                }
            }
        }
        // A variant: an element of what the other kind's property reads.
        for property in &blocked.uses_from {
            let Some(reference) = other.property(property).and_then(|p| p.read.first()) else {
                say(
                    "blocked-by.uses.from",
                    format!(
                        "`{}` has no property `{property}` with a `read`",
                        other.kind
                    ),
                );
                continue;
            };
            let (op, inside): (String, Vec<&str>) = if reference.source == "item" {
                (list.op.clone(), row.clone())
            } else if let Some(source) = other.source(&reference.source) {
                (source.op.clone(), Vec::new())
            } else {
                continue;
            };
            let mut paths = vec![("blocked-by.uses.key", blocked.uses_key.as_str())];
            if let Some(kept) = &blocked.kept {
                paths.push(("blocked-by.kept.baseline", kept.baseline.as_str()));
                paths.push(("blocked-by.kept.value", kept.value.as_str()));
            }
            for (location, pointer) in paths {
                let mut segments: Vec<&str> = inside.clone();
                segments.extend(reference.pointer.split('/').filter(|s| !s.is_empty()));
                segments.push("0");
                segments.extend(pointer.split('/').filter(|s| !s.is_empty()));
                let found: Vec<&serde_json::Value> = response_schemas(spec, &op)
                    .into_iter()
                    .flat_map(|schema| schemas_at(spec, schema, &segments))
                    .collect();
                if found.is_empty() {
                    say(
                        location,
                        format!(
                            "`{pointer}` is not in an element of `{}` in the response of `{op}`",
                            reference.pointer
                        ),
                    );
                }
            }
        }
    }
    out
}
