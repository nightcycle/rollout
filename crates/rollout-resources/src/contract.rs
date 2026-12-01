//! Checking a definition against the spec ("Contract rules" in `docs/13`).

use std::collections::{BTreeMap, BTreeSet};

use rollout_spec::{Spec, response_fields};

use crate::definition::{Definition, ParamValue, PropertyKind, ReadRef};

/// One thing wrong between a definition and the spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractProblem {
    /// `unknown-operation`, `unknown-parameter`, `unknown-pointer`, `unknown-source`,
    /// `bad-expression`, `duplicate-enum-value` or `flag-not-boolean`.
    pub kind: String,
    /// Where in the definition, such as `properties.icon.import[1].op`.
    pub location: String,
    pub message: String,
}

/// What the spec says about one operation.
struct OpInfo {
    params: BTreeSet<String>,
    /// Lower-cased response field paths with `[]` for array items, to their kinds.
    fields: BTreeMap<String, String>,
}

fn param_key(name: &str) -> String {
    name.chars()
        .filter(|c| *c != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

/// A pointer in the form field paths use: digit segments become `[]`, case is ignored.
fn normalize_pointer(pointer: &str) -> String {
    pointer
        .split('/')
        .map(|segment| {
            if !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit()) {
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
    let fields = op
        .transports
        .first()
        .map(|t| response_fields(spec, t))
        .unwrap_or_default()
        .into_iter()
        .map(|(path, kind)| (path.to_lowercase(), kind))
        .collect();
    Some(OpInfo { params, fields })
}

struct Checker<'a> {
    definition: &'a Definition,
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
    for (_, property) in &definition.properties {
        if let PropertyKind::File { import, .. } = &property.kind {
            ops.extend(import.iter().map(|i| i.op.as_str()));
        }
    }
    let infos = ops
        .into_iter()
        .map(|op| (op.to_owned(), op_info(spec, op)))
        .collect();
    let mut checker = Checker {
        definition,
        infos,
        problems: Vec::new(),
    };
    checker.run();
    checker.problems
}

impl Checker<'_> {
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
        if let Some(list) = &definition.list {
            self.check_op(&list.op, "list");
            self.check_params(&list.op, &list.params, "list", false);
            let prefix = format!("{}/[]", normalize_pointer(&list.items));
            self.check_pointer(&list.op, "", &list.items, "list.items", false);
            self.check_pointer(&list.op, &prefix, &list.id, "list.id", false);
            if let Some(page) = &list.page {
                self.check_param_name(&list.op, &page.param, "list.page.param");
                self.check_pointer(&list.op, "", &page.next, "list.page.next", false);
            }
        }
        for (name, source) in &definition.read {
            let loc = format!("read.{name}");
            self.check_op(&source.op, &loc);
            self.check_params(&source.op, &source.params, &loc, false);
        }
        if let Some(label) = &definition.label {
            for (i, fixed) in label.fixed.iter().enumerate() {
                self.check_ref(&fixed.when, &format!("label.fixed[{i}].when"), false);
            }
            if let Some(from) = &label.from {
                self.check_ref(from, "label.from", false);
            }
        }
        for (name, property) in &definition.properties {
            let loc = format!("properties.{name}");
            let many = property.read.len() > 1;
            for (i, reference) in property.read.iter().enumerate() {
                let here = if many {
                    format!("{loc}.read[{i}]")
                } else {
                    format!("{loc}.read")
                };
                self.check_ref(reference, &here, property.undocumented);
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
        for (name, value) in params {
            let here = format!("{location}.params.{name}");
            self.check_param_name(op, name, &here);
            match value {
                ParamValue::Value if !allow_value => self.problem(
                    "bad-expression",
                    &here,
                    "`$value` is only allowed in a file `import`".to_owned(),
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

    /// Where a read reference points: the operation, the path prefix, or a problem.
    fn target(&mut self, reference: &ReadRef, location: &str) -> Option<(String, String)> {
        let definition = self.definition;
        if reference.source == "item" {
            match &definition.list {
                Some(list) => Some((
                    list.op.clone(),
                    format!("{}/[]", normalize_pointer(&list.items)),
                )),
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
        if undocumented {
            return;
        }
        if self.lookup(op, prefix, pointer) == Some(None) {
            self.problem(
                "unknown-pointer",
                location,
                format!("`{pointer}` is not in the response of `{op}`"),
            );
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
            Some((
                list.op.clone(),
                format!("{}/[]", normalize_pointer(&list.items)),
            ))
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
