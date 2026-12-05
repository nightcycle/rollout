//! Which properties a write must carry along with the one asked for ("Properties written
//! together" and `sent-with` in `docs/13`).
//!
//! One rule serves every call the engine makes, whoever put a property into it: a change, a
//! property left over from a create, a value set to remove an item. A property is expanded to the
//! properties that must go with it, and those to theirs, until nothing more is added. The plan
//! uses the same function to say what a change will send, so the plan and the apply agree.

use rollout_resources::{
    Definition, PropertyKind, call_inputs, sent_with, translate_label, written_together,
};
use serde_json::Value;

use crate::plan::{Action, ResourcePlan};

/// Where the value of a companion may come from.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Known<'a> {
    /// Every value the project sets for the item, changed or not.
    pub desired: &'a [(String, Value)],
    /// The live values of properties listed under `sent-with` that the project does not set.
    pub live: &'a [(String, Value)],
    /// The properties whose live value could not be read.
    pub unread: &'a [String],
    /// The address of the item, for what a refusal tells the person to set. Empty when unknown.
    pub address: &'a str,
    /// What Roblox had, when the plan read it, for each property that changes: the `from` of a change. A
    /// deletion in a map kept as a list is sent with the text it holds here.
    pub held: &'a [(String, Value)],
    /// A property held in part, with the value a whole call sends for it: the project's value with each held key as
    /// Roblox has it ("A write that is refused while another item runs" in `docs/13`). A companion in this list is sent
    /// with that value, never with the project's, and its live value is not needed.
    pub safe: &'a [(String, Value)],
}

impl<'a> Known<'a> {
    /// What the project says for `name`, or for a property held in part the value that is safe to send for it.
    fn set(&self, name: &str) -> Option<&'a (String, Value)> {
        self.safe
            .iter()
            .chain(self.desired.iter())
            .find(|(n, _)| n == name)
    }

    /// Whether the live value of `name` could not be read, and no safe value stands in for it.
    fn unreadable(&self, name: &str) -> bool {
        self.unread.iter().any(|n| n == name) && !self.safe.iter().any(|(n, _)| n == name)
    }
}

/// Why a property cannot be sent. The plan works it out from what it read and shows such a change
/// as a skip, so that what the plan offers is what apply makes; apply works it out again, as the
/// net under the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refused {
    pub reason: String,
}

fn is_sealed(definition: &Definition, name: &str) -> bool {
    definition
        .property(name)
        .is_some_and(|p| matches!(p.kind, PropertyKind::Sealed { .. }))
}

/// Whether `value` for the property `name` is a value being taken away by the call of its own that the
/// property names (`unset`): the project sets the property to null, and the property has such a call
/// ("Taking a value away with another call" in `docs/13`). That call is the whole of the change. It
/// carries nothing, so it takes no companion along, and what the property lists under `sent-with`,
/// or shares a target with, is written only by its own changes.
pub(crate) fn is_taken_away(definition: &Definition, name: &str, value: &Value) -> bool {
    value.is_null()
        && definition
            .property(name)
            .is_some_and(|property| property.unset.is_some())
}

fn is_file(definition: &Definition, name: &str) -> bool {
    definition
        .property(name)
        .is_some_and(|p| matches!(p.kind, PropertyKind::File { .. }))
}

/// The properties that write to an update target marked `whole` that `name` writes to too, other
/// than `name`, in definition order. Such a target replaces everything the item has, so the call
/// carries all of them.
pub(crate) fn whole_companions(definition: &Definition, name: &str) -> Vec<String> {
    let Some(property) = definition.property(name) else {
        return Vec::new();
    };
    // A sealed value is sent only when its item is created or rewritten: it takes no companions
    // from a `whole` target, and is nobody else's.
    if matches!(property.kind, PropertyKind::Sealed { .. }) {
        return Vec::new();
    }
    let mine = property.write_targets();
    let whole: Vec<&str> = definition
        .update
        .iter()
        .filter(|(target_name, target)| target.whole && mine.contains(&target_name.as_str()))
        .map(|(target_name, _)| target_name.as_str())
        .collect();
    definition
        .properties
        .iter()
        .filter(|(other, property)| {
            other != name
                && !matches!(property.kind, PropertyKind::Sealed { .. })
                && property
                    .write_targets()
                    .iter()
                    .any(|target| whole.contains(target))
        })
        .map(|(other, _)| other.clone())
        .collect()
}

/// `name` with `value`, and every property that must be sent with it, in the order found. The
/// first entry is `name`. A value comes from the project; a property under `sent-with` may take
/// the live value when the project does not set it, except a file: what Roblox reports for a file
/// is an identity, never something to upload, so a file comes only from the project.
///
/// A property that shares a `whole` update target with another is sent whatever the project says
/// of it: with the project's value, else its live value, else (when Roblox has none) its default,
/// else left out, since the item does not have it. Under a `mask` the project must set it.
///
/// A value that is being taken away by the call of its own that its property names (`unset`) takes
/// nothing along: the group is the property alone ([`is_taken_away`]).
pub(crate) fn together(
    definition: &Definition,
    name: &str,
    value: &Value,
    known: Known<'_>,
) -> Result<Vec<(String, Value)>, Refused> {
    let mut group: Vec<(String, Value)> = vec![(name.to_owned(), value.clone())];
    // A value that is taken away is a call of its own, with nothing to carry.
    if is_taken_away(definition, name, value) {
        return Ok(group);
    }
    let mut next = 0;
    while let Some((current, _)) = group.get(next).cloned() {
        next += 1;
        let whole = whole_companions(definition, &current);
        for companion in written_together(definition, &current) {
            if group.iter().any(|(n, _)| *n == companion) {
                continue;
            }
            let unread = known.unreadable(&companion);
            if whole.contains(&companion) {
                let set = known.set(&companion);
                if is_file(definition, &companion) {
                    match set {
                        Some((n, v)) if !unread => group.push((n.clone(), v.clone())),
                        _ if unread => {
                            return Err(Refused {
                                reason: format!(
                                    "`{companion}` is written with it, and its live value could not be read"
                                ),
                            });
                        }
                        _ => {
                            return Err(Refused {
                                reason: format!(
                                    "{companion} must be sent with it, and it is a file: the project must set {companion}"
                                ),
                            });
                        }
                    }
                    continue;
                }
                if unread {
                    return Err(Refused {
                        reason: format!(
                            "`{companion}` is written with it, and its live value could not be read"
                        ),
                    });
                }
                let found = set
                    .or_else(|| known.live.iter().find(|(n, _)| *n == companion))
                    .map(|(_, v)| v.clone())
                    .or_else(|| {
                        definition
                            .property(&companion)
                            .and_then(|p| p.default.clone())
                    });
                // With no value anywhere the item does not have it: leaving it out keeps it so.
                if let Some(v) = found {
                    group.push((companion, v));
                }
                continue;
            }
            match known.set(&companion) {
                Some((n, v)) if !unread => group.push((n.clone(), v.clone())),
                _ if unread => {
                    return Err(Refused {
                        reason: format!(
                            "`{companion}` is written with it, and its live value could not be read"
                        ),
                    });
                }
                _ => {
                    return Err(Refused {
                        reason: format!(
                            "set `{companion}` in the project too: the two are written together, and writing this alone could clear it"
                        ),
                    });
                }
            }
        }
        // The values for the call this value chooses ("A value for the call another property chooses" in
        // `docs/13`): the project's, each in the call that goes with the one asked for. One that is not optional
        // and that the project leaves out refuses the change, and a label is turned into what Roblox's read
        // pairs it with.
        let current_value = group
            .iter()
            .find(|(n, _)| *n == current)
            .map(|(_, v)| v.clone())
            .unwrap_or(Value::Null);
        for (input, optional) in call_inputs(definition, &current, &current_value) {
            if group.iter().any(|(n, _)| *n == input) {
                continue;
            }
            let Some((_, set)) = known.desired.iter().find(|(n, _)| *n == input) else {
                if optional {
                    continue;
                }
                return Err(Refused {
                    reason: format!(
                        "`{input}` is needed by the call that setting `{current}` to {} makes: set it in the project too",
                        crate::apply::show_value(&current_value, false)
                    ),
                });
            };
            let value = match definition
                .property(&input)
                .and_then(|p| p.translate.as_ref())
            {
                Some(translate) => {
                    let Some(label) = set.as_str() else {
                        return Err(Refused {
                            reason: format!("`{input}` must be text: the label of an entry"),
                        });
                    };
                    let lives: Vec<(&str, Option<&Value>)> = translate
                        .from
                        .iter()
                        .map(|from| {
                            let live = known.live.iter().find(|(n, _)| n == from).map(|(_, v)| v);
                            (from.as_str(), live)
                        })
                        .collect();
                    if let Some(from) = translate
                        .from
                        .iter()
                        .find(|from| known.unread.contains(from))
                    {
                        return Err(Refused {
                            reason: format!(
                                "`{input}` is looked up in `{from}`, and its live value could not be read"
                            ),
                        });
                    }
                    translate_label(&input, translate, label, &lives)
                        .map_err(|reason| Refused { reason })?
                }
                None => set.clone(),
            };
            group.push((input, value));
        }
        for listed in sent_with(definition, &current, false) {
            if group.iter().any(|(n, _)| *n == listed) {
                continue;
            }
            // A sealed value comes only from the project, as the variable that holds it, and is
            // sealed when the call is built. Nothing is taken from Roblox: it never says.
            if is_sealed(definition, &listed) {
                match known.desired.iter().find(|(n, _)| *n == listed) {
                    Some((n, v)) => group.push((n.clone(), v.clone())),
                    None => {
                        let at = if known.address.is_empty() {
                            listed.clone()
                        } else {
                            format!("{}.{listed}", known.address)
                        };
                        return Err(Refused {
                            reason: format!("{listed} must be sent with it: set {at}"),
                        });
                    }
                }
                continue;
            }
            // A property the plan could not read is refused before anything else is considered:
            // a file the project sets is no exception, since what the plan could not check is
            // not something to send along.
            if known.unreadable(&listed) {
                return Err(Refused {
                    reason: format!(
                        "{listed} must be sent with it, and its live value could not be read"
                    ),
                });
            }
            let set = known.set(&listed);
            if is_file(definition, &listed) {
                match set {
                    Some((n, v)) => group.push((n.clone(), v.clone())),
                    None => {
                        return Err(Refused {
                            reason: format!(
                                "{listed} must be sent with it, and it is a file: the project must set {listed}"
                            ),
                        });
                    }
                }
                continue;
            }
            let found = set
                .or_else(|| known.live.iter().find(|(n, _)| *n == listed))
                .map(|(_, v)| v.clone());
            match found {
                Some(v) => group.push((listed, v)),
                None => {
                    return Err(Refused {
                        reason: format!(
                            "`{listed}` is sent with it, and is neither set in the project nor readable from Roblox"
                        ),
                    });
                }
            }
        }
    }
    Ok(group)
}

/// The names of the properties of a plan's skips: the ones whose live value is not known. The one exception is a
/// property `plan::without_hollow` left out of the project's values for a `members-need` (the property that has the need,
/// or one it names under `with`, and not among `desired`): its live value was read, and what a call carries for it is that
/// value. Any other skip, whatever its name, is unread.
pub(crate) fn unread_names(
    definition: &Definition,
    plan_skipped: &[crate::plan::Skipped],
    desired: &[(String, Value)],
) -> Vec<String> {
    plan_skipped
        .iter()
        .filter(|s| {
            desired.iter().any(|(name, _)| *name == s.name)
                || !held_for_members(definition, &s.name)
        })
        .map(|s| s.name.clone())
        .collect()
}

/// Whether `name` is a property with a `members-need`, or one that a `members-need` holds back with it.
fn held_for_members(definition: &Definition, name: &str) -> bool {
    definition.properties.iter().any(|(own, property)| {
        property
            .members_need
            .as_ref()
            .is_some_and(|need| own == name || need.with.iter().any(|with| with == name))
    })
}

/// Where the value a change takes along comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The project sets it.
    Project,
    /// The project does not, and the plan read it from Roblox.
    Roblox,
    /// Neither: the definition's default.
    Default,
    /// A sealed value, taken from an environment variable when the call is built.
    Environment,
}

impl Origin {
    /// The name `plan --json` gives it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Roblox => "roblox",
            Self::Default => "default",
            Self::Environment => "environment",
        }
    }
}

/// One property a change sends along: its value, and where the value comes from.
#[derive(Debug, Clone, PartialEq)]
pub struct SentWith {
    pub name: String,
    pub value: Value,
    pub from: Origin,
}

/// For each change of a plan, by its position in `changes`, the properties the write of it will
/// send that are not changes themselves: companions that come along, with their values and where
/// they come from. Empty entries are left out. A change that cannot be sent is not listed.
pub fn sent_values(definition: &Definition, plan: &ResourcePlan) -> Vec<(usize, Vec<SentWith>)> {
    sent_values_with(definition, plan, &[])
}

/// As [`sent_values`], for a plan that holds a property in part: `safe` gives, for each, the value a whole call sends
/// for it (the project's with each held key as Roblox has it), which a change takes along as a companion.
pub(crate) fn sent_values_with(
    definition: &Definition,
    plan: &ResourcePlan,
    safe: &[(String, Value)],
) -> Vec<(usize, Vec<SentWith>)> {
    if plan.action != Action::Update {
        return Vec::new();
    }
    let unread = unread_names(definition, &plan.skipped, &plan.desired);
    let known = Known {
        desired: &plan.desired,
        live: &plan.live,
        unread: &unread,
        address: &plan.address,
        held: &[],
        safe,
    };
    let mut out = Vec::new();
    for (index, change) in plan.changes.iter().enumerate() {
        let Ok(group) = together(definition, &change.name, &change.to, known) else {
            continue;
        };
        let added: Vec<SentWith> = group
            .into_iter()
            .skip(1)
            .filter(|(name, _)| !plan.changes.iter().any(|c| c.name == *name))
            .map(|(name, value)| {
                let sealed = definition
                    .property(&name)
                    .is_some_and(|p| matches!(p.kind, PropertyKind::Sealed { .. }));
                let from = if sealed {
                    Origin::Environment
                } else if safe.iter().any(|(n, _)| *n == name) {
                    Origin::Roblox
                } else if plan.desired.iter().any(|(n, _)| *n == name) {
                    Origin::Project
                } else if plan.live.iter().any(|(n, _)| *n == name) {
                    if plan.defaulted.contains(&name) {
                        Origin::Default
                    } else {
                        Origin::Roblox
                    }
                } else {
                    Origin::Default
                };
                SentWith { name, value, from }
            })
            .collect();
        if !added.is_empty() {
            out.push((index, added));
        }
    }
    out
}

/// As [`sent_values`], with the names only.
pub fn sent_along(definition: &Definition, plan: &ResourcePlan) -> Vec<(usize, Vec<String>)> {
    if plan.action != Action::Update {
        return Vec::new();
    }
    let unread = unread_names(definition, &plan.skipped, &plan.desired);
    let known = Known {
        desired: &plan.desired,
        live: &plan.live,
        unread: &unread,
        address: &plan.address,
        held: &[],
        safe: &[],
    };
    let mut out = Vec::new();
    for (index, change) in plan.changes.iter().enumerate() {
        let Ok(group) = together(definition, &change.name, &change.to, known) else {
            continue;
        };
        let added: Vec<String> = group
            .into_iter()
            .skip(1)
            .map(|(name, _)| name)
            .filter(|name| !plan.changes.iter().any(|c| c.name == *name))
            .collect();
        if !added.is_empty() {
            out.push((index, added));
        }
    }
    out
}
