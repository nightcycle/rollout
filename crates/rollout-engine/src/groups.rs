//! A call into a group this environment does not list ("A call into a place this environment does not list" in
//! `docs/13`).
//!
//! A kind whose items sit in groups (a list in groups: a custom signal sits in a scoring configuration) and whose
//! calls name the group in their paths cannot be created in, changed in, replaced in or removed from a group the
//! experience's own list did not return. A project shared by several environments names one environment's group
//! in a shared label (`cfg-prod-casual`), and a run for another environment would then call into the first one's
//! group with its own credentials. The plan holds such work, whatever the label was bound to, and says the
//! environment needs a value of its own for the group, as an override.

use rollout_resources::{Definition, GroupPlace};
use serde_json::Value;

use crate::plan::{Action, ResourcePlan, Skipped};

/// The text of the group value a list kept, when it kept one: `list.keep` of the group.
fn kept_text(group: &[(String, Value)], member: &str) -> Option<String> {
    group
        .iter()
        .find(|(name, _)| name == member)
        .and_then(|(_, value)| value.as_str())
        .map(str::to_owned)
}

/// Hold the planned work for an item whose group is not one of the groups `groups` says the experience has: nothing
/// is created, changed, replaced or removed, and the resource says why. `groups` is what each group the list
/// returned keeps of itself, for every group, an empty one included. The group is the new item's (the project's
/// value) or the old one's (the ID state holds), whichever is not listed. A resource whose group is listed, or
/// that names none, is left alone.
pub(crate) fn hold_for_unlisted_group(
    definition: &Definition,
    section: &str,
    resource: &mut ResourcePlan,
    places: &[GroupPlace],
    groups: &[Vec<(String, Value)>],
) {
    if resource.action == Action::None {
        return;
    }
    for place in places {
        let wanted = matches!(resource.action, Action::Create | Action::Replace)
            .then(|| {
                resource
                    .desired
                    .iter()
                    .find(|(name, _)| *name == place.property)
                    .and_then(|(_, value)| value.as_str())
                    .map(str::to_owned)
            })
            .flatten();
        let held = (resource.action != Action::Create)
            .then(|| resource.id.as_deref().and_then(|id| place.value_in(id)))
            .flatten();
        let listed: Vec<String> = groups
            .iter()
            .filter_map(|group| kept_text(group, &place.member))
            .collect();
        let is_missing = |value: &String| {
            !listed
                .iter()
                .any(|known| known.to_lowercase() == value.to_lowercase())
        };
        let (missing, bound_elsewhere) = match (wanted, held) {
            (Some(wanted), _) if is_missing(&wanted) => (wanted, false),
            (_, Some(held)) if is_missing(&held) => (held, true),
            _ => continue,
        };
        let label = resource
            .address
            .split_once('.')
            .map_or("<label>", |(_, label)| label);
        let has = if listed.is_empty() {
            "this experience's list has none".to_owned()
        } else {
            format!("this experience's list has {}", listed.join(", "))
        };
        let address = &resource.address;
        let property = &place.property;
        let kind = &definition.kind;
        let lead = format!(
            "{address} names {property} `{missing}`, which is not one of this experience's ({has}), so nothing is sent to it from here: a {kind} is made in, changed in and removed from the {property} named in the path of the call, and a {property} this experience does not have is another environment's."
        );
        // A binding to another environment's item is forgotten, not overridden: the label may already be out of the
        // project (a removal), and an override for an item that is bound elsewhere changes nothing.
        let reason = if bound_elsewhere {
            format!(
                "{lead} {address} is bound to an item of that {property}, which is another environment's: forget the binding with rollout state unbind {address}, and the next plan judges the label again (a create into a {property} this experience does not have is held, and says to give the label an override)"
            )
        } else {
            format!(
                "{lead} This environment needs its own value for {property}: give it as an override, with environments.<environment>.overrides.{section}.{label}.{property} set to one of this experience's, or take the label out of this environment's project"
            )
        };
        resource.action = Action::None;
        resource.changes.clear();
        resource.skipped.push(Skipped {
            name: format!("({})", place.property),
            reason,
        });
        return;
    }
}
