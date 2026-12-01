//! Which properties a write must carry along with the one asked for ("Properties written
//! together" and `sent-with` in `docs/13`).
//!
//! One rule serves every call the engine makes, whoever put a property into it: a change, a
//! property left over from a create, a value set to remove an item. A property is expanded to the
//! properties that must go with it, and those to theirs, until nothing more is added. The plan
//! uses the same function to say what a change will send, so the plan and the apply agree.

use rollout_resources::{Definition, PropertyKind, sent_with, written_together};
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
}

/// Why a property cannot be sent, and whether the plan says so already.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refused {
    pub reason: String,
    /// The plan can see this from what it read, so it shows the change as skipped. The other
    /// refusals are left to the apply, as they always were.
    pub in_plan: bool,
}

fn is_file(definition: &Definition, name: &str) -> bool {
    definition
        .property(name)
        .is_some_and(|p| matches!(p.kind, PropertyKind::File { .. }))
}

/// `name` with `value`, and every property that must be sent with it, in the order found. The
/// first entry is `name`. A value comes from the project; a property under `sent-with` may take
/// the live value when the project does not set it, except a file: what Roblox reports for a file
/// is an identity, never something to upload, so a file comes only from the project.
pub(crate) fn together(
    definition: &Definition,
    name: &str,
    value: &Value,
    known: Known<'_>,
) -> Result<Vec<(String, Value)>, Refused> {
    let mut group: Vec<(String, Value)> = vec![(name.to_owned(), value.clone())];
    let mut next = 0;
    while let Some((current, _)) = group.get(next).cloned() {
        next += 1;
        for companion in written_together(definition, &current) {
            if group.iter().any(|(n, _)| *n == companion) {
                continue;
            }
            let unread = known.unread.contains(&companion);
            match known.desired.iter().find(|(n, _)| *n == companion) {
                Some((n, v)) if !unread => group.push((n.clone(), v.clone())),
                _ if unread => {
                    return Err(Refused {
                        reason: format!(
                            "`{companion}` is written with it, and its live value could not be read"
                        ),
                        in_plan: false,
                    });
                }
                _ => {
                    return Err(Refused {
                        reason: format!(
                            "set `{companion}` in the project too: the two are written together, and writing this alone could clear it"
                        ),
                        in_plan: false,
                    });
                }
            }
        }
        for listed in sent_with(definition, &current, false) {
            if group.iter().any(|(n, _)| *n == listed) {
                continue;
            }
            // A property the plan could not read is refused before anything else is considered:
            // a file the project sets is no exception, since what the plan could not check is
            // not something to send along.
            if known.unread.contains(&listed) {
                return Err(Refused {
                    reason: format!(
                        "{listed} must be sent with it, and its live value could not be read"
                    ),
                    in_plan: true,
                });
            }
            let set = known.desired.iter().find(|(n, _)| *n == listed);
            if is_file(definition, &listed) {
                match set {
                    Some((n, v)) => group.push((n.clone(), v.clone())),
                    None => {
                        return Err(Refused {
                            reason: format!(
                                "{listed} must be sent with it, and it is a file: the project must set {listed}"
                            ),
                            in_plan: true,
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
                        in_plan: false,
                    });
                }
            }
        }
    }
    Ok(group)
}

/// The names of the properties of a plan's skips: the ones whose live value is not known.
pub(crate) fn unread_names(plan_skipped: &[crate::plan::Skipped]) -> Vec<String> {
    plan_skipped.iter().map(|s| s.name.clone()).collect()
}

/// For each change of a plan, by its position in `changes`, the properties the write of it will
/// send that are not changes themselves: companions that come along. Empty entries are left out.
/// A change that cannot be sent is not listed.
pub fn sent_along(definition: &Definition, plan: &ResourcePlan) -> Vec<(usize, Vec<String>)> {
    if plan.action != Action::Update {
        return Vec::new();
    }
    let unread = unread_names(&plan.skipped);
    let known = Known {
        desired: &plan.desired,
        live: &plan.live,
        unread: &unread,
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
