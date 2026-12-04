//! The old entry of a replacement that is left half done ("A replacement left half done" in `docs/13`).
//!
//! A replacement of an entry made of pieces makes the new entry, binds the label to it, and removes the old
//! one only once the table lists both as two rows. When the list does not show that, or the create's answer
//! listed a failure, the label stands for the new entry and the old one is still on Roblox. State records it
//! under an address of its own, so that the plan sees an entry no label stands for and removes it once the
//! table lists the new entry, and says which entry is left until then. A record kept because the create's answer
//! listed a failure waits for more: the new entry must also hold what the project sets, since the failure
//! may be what it lacks.
//!
//! A kind whose `create` says `replace-after-listed` has the same record for any replacement that waits (a homepage
//! thumbnail whose new image is in review or refused): the old item is recorded as `~old=<new ID>`, and the plan
//! removes it once the list shows the item the label is bound to, approved where the kind says what approved is
//! (`approved-when`, [`Review`]).
//!
//! The address is the label's, `~old` (`~old2` when that one is taken) or, for a record kept because the create's
//! answer listed a failure, `~refused` (`~refused2`), and `=` and the new entry's ID: the record says which entry
//! its replacement made, so that it never depends on the label, which may be renamed (`rollout state mv`) or
//! unbound while the record waits. rollout reserves `~` in labels, so a label of the project and a record never
//! meet. A record written before the ID was put in the address (`play~old`) is read by its label, as it was.

use rollout_state::State;

/// What follows a label in the address that records the old entry of a replacement.
const SUFFIX: &str = "~old";

/// What follows a label in the address of a record kept because the create's answer listed a failure.
const REFUSED_SUFFIX: &str = "~refused";

/// What follows the suffix (and its number) before the ID of the entry the replacement made.
const NEW_MARK: char = '=';

/// The character no label of the project may hold: it starts the record of a replacement left half done.
pub(crate) const RESERVED: char = '~';

/// The address that records the old entry of the replacement of `address`, which made the entry `new_id`:
/// the first of `~old=<ID>`, `~old2=<ID>`, ... that state does not bind, so that a second half-done
/// replacement of the label does not lose the first. `refused` is for a record kept because the create's answer
/// listed a failure, which has `~refused` where the others have `~old`.
pub(crate) fn leftover_address(
    state: &State,
    address: &str,
    new_id: &str,
    refused: bool,
) -> String {
    let suffix = if refused { REFUSED_SUFFIX } else { SUFFIX };
    let mut candidate = format!("{address}{suffix}{NEW_MARK}{new_id}");
    let mut number = 2;
    while state.resource(&candidate).is_some() {
        candidate = format!("{address}{suffix}{number}{NEW_MARK}{new_id}");
        number += 1;
    }
    candidate
}

/// Whether `address` is a record state keeps for an item no label stands for (`~old`, `~refused`, `~dropped`,
/// and any a later version adds), and not a label. This is the one test of it: what follows the section's dot
/// holds [`RESERVED`], which no label of the project may.
pub(crate) fn is_record(address: &str) -> bool {
    rollout_state::is_record_address(address)
}

/// What is said of a label in `section` that holds [`RESERVED`]: why, and how to rename it without losing what state
/// binds to it. Renaming it only in the file would make the next plan remove the item and create another.
pub(crate) fn reserved_label_message(section: &str, label: &str) -> String {
    let renamed = label.replace(RESERVED, "-");
    format!(
        "a label cannot hold `{RESERVED}` (found `{label}`): rollout keeps the entry a replacement left half done in state under the label with `{SUFFIX}` after it, so a label of the project with one could be taken for such a record. To rename it, change the label in the file and move what state binds to it, for each environment, with rollout state mv {section}.{label} {section}.{renamed} --env <name> (renamed in the file alone, the next plan removes the item and creates another)"
    )
}

/// What the list's row of the item a replacement made says of its review (`approved-when` on the kind's
/// `create`, "A replacement that waits for approval" in `docs/13`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Review {
    /// The row has the approved value, or the kind names none and a listed item is enough.
    Approved,
    /// The row has the value that says the item was refused.
    Refused(String),
    /// Neither: the item is still in review, or the row gives no status. The text is the status found.
    Pending(String),
}

/// The review of the item `row` is, by what the definition's `create` says.
pub(crate) fn review_of(
    definition: &rollout_resources::Definition,
    row: &serde_json::Value,
) -> Review {
    let Some(approval) = definition
        .create
        .as_ref()
        .and_then(|create| create.approved_when.as_ref())
    else {
        return Review::Approved;
    };
    match row.pointer(&approval.at) {
        Some(serde_json::Value::String(status)) if *status == approval.is => Review::Approved,
        Some(serde_json::Value::String(status))
            if approval.refused.as_deref() == Some(status.as_str()) =>
        {
            Review::Refused(status.clone())
        }
        Some(serde_json::Value::String(status)) => Review::Pending(status.clone()),
        _ => Review::Pending("no status".to_owned()),
    }
}

/// What an address that records the old entry of a replacement says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Leftover<'a> {
    /// The address of the label that was replaced.
    pub base: &'a str,
    /// The ID of the entry the replacement made, when the record says it (a record written before that has
    /// none: the entry is the one the label is bound to).
    pub new: Option<&'a str>,
    /// Whether the record was kept because the create's answer listed a failure: it then also waits for the
    /// new entry to hold what the project sets.
    pub refused: bool,
}

/// What a leftover record says, when `address` is one.
pub(crate) fn leftover_of(address: &str) -> Option<Leftover<'_>> {
    let (base, rest) = address.split_once(RESERVED)?;
    let (rest, refused) = match rest.strip_prefix(&REFUSED_SUFFIX[RESERVED.len_utf8()..]) {
        Some(rest) => (rest, true),
        None => (rest.strip_prefix(&SUFFIX[RESERVED.len_utf8()..])?, false),
    };
    let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    let new = match rest.strip_prefix(NEW_MARK) {
        Some(id) if !id.is_empty() => Some(id),
        Some(_) => return None,
        None if rest.is_empty() && !refused => None,
        None => return None,
    };
    (!base.is_empty() && !base.ends_with('.')).then_some(Leftover { base, new, refused })
}

/// What follows a label in the address that records the item a replacement made, when the label was bound back
/// to the old item (`rollout state bind --force`): the record is not a leftover, and the plan removes the item as
/// it removes any item the project does not have. `State::dropped_address` makes it.
const DROPPED_SUFFIX: &str = "~dropped";

/// The address of the label a record of the item a label bound back to the old item left is for, when `address`
/// is one (`s.hero~dropped=<ID>`, `s.hero~dropped2=<ID>`).
pub(crate) fn dropped_of(address: &str) -> Option<&str> {
    let (base, rest) = address.split_once(RESERVED)?;
    let rest = rest.strip_prefix(&DROPPED_SUFFIX[RESERVED.len_utf8()..])?;
    let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    let id = rest.strip_prefix(NEW_MARK)?;
    (!id.is_empty() && !base.is_empty() && !base.ends_with('.')).then_some(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_of_the_item_a_label_was_bound_back_from_is_no_leftover() {
        let mut state = State::new();
        let address = state.dropped_address("s.hero", "t-new");
        assert_eq!(address, "s.hero~dropped=t-new");
        assert_eq!(dropped_of(&address), Some("s.hero"));
        assert_eq!(leftover_of(&address), None);
        state.bind(&address, "t-new");
        let second = state.dropped_address("s.hero", "t-new");
        assert_eq!(second, "s.hero~dropped2=t-new");
        assert_eq!(dropped_of(&second), Some("s.hero"));
        assert_eq!(dropped_of("s.hero~old=t-new"), None);
        assert_eq!(dropped_of("s.hero~dropped"), None);
        assert_eq!(dropped_of("s.hero"), None);
    }

    #[test]
    fn every_kind_of_record_is_a_record_and_a_label_is_not() {
        for record in [
            "s.hero~old=t-new",
            "s.hero~old2=t-new",
            "s.hero~old",
            "s.hero~refused=t-new",
            "s.hero~dropped=t-new",
            "s.hero~dropped2=t-new",
            "s.hero~later=t-new",
        ] {
            assert!(is_record(record), "{record}");
        }
        for label in ["s.hero", "s.old", "s.dropped", "experience"] {
            assert!(!is_record(label), "{label}");
        }
    }

    #[test]
    fn a_record_says_its_label_and_the_entry_that_replaced_it() {
        let state = State::new();
        let address = leftover_address(
            &state,
            "localizationEntries.play",
            "t/Menu.Play//Play",
            false,
        );
        assert_eq!(address, "localizationEntries.play~old=t/Menu.Play//Play");
        assert_eq!(
            leftover_of(&address),
            Some(Leftover {
                base: "localizationEntries.play",
                new: Some("t/Menu.Play//Play"),
                refused: false
            })
        );
    }

    #[test]
    fn a_record_of_a_refused_create_says_so() {
        let mut state = State::new();
        let address = leftover_address(&state, "s.play", "t/A//A", true);
        assert_eq!(address, "s.play~refused=t/A//A");
        assert_eq!(
            leftover_of(&address),
            Some(Leftover {
                base: "s.play",
                new: Some("t/A//A"),
                refused: true
            })
        );
        state.bind(&address, "t/Old//Old");
        let second = leftover_address(&state, "s.play", "t/A//A", true);
        assert_eq!(second, "s.play~refused2=t/A//A");
        assert_eq!(leftover_of(&second).map(|l| l.refused), Some(true));
        // It always says its new entry: one that does not is no record.
        assert_eq!(leftover_of("s.play~refused"), None);
        assert_eq!(leftover_of("s.play~refused="), None);
    }

    #[test]
    fn a_record_of_a_second_replacement_has_its_own_address() {
        let mut state = State::new();
        let first = leftover_address(&state, "s.play", "t/A//A", false);
        state.bind(&first, "t/Old//Old");
        let second = leftover_address(&state, "s.play", "t/A//A", false);
        assert_eq!(second, "s.play~old2=t/A//A");
        assert_eq!(leftover_of(&second).map(|l| l.base), Some("s.play"));
    }

    #[test]
    fn an_older_record_has_no_new_entry() {
        assert_eq!(
            leftover_of("s.play~old"),
            Some(Leftover {
                base: "s.play",
                new: None,
                refused: false
            })
        );
        assert_eq!(leftover_of("s.play~old3").map(|l| l.new), Some(None));
    }

    #[test]
    fn an_address_that_is_not_a_record_is_not_taken_for_one() {
        for address in [
            "s.play",
            "s.old",
            "s.play~older",
            "s.play~old=",
            "s.~old",
            "s.play~",
        ] {
            assert_eq!(leftover_of(address), None, "{address}");
        }
    }
}

#[cfg(test)]
mod kept_old_tests {
    use super::*;

    /// `rollout state bind` records a started replacement's old item under the address the engine's own
    /// record has: the two are made in two crates, and must stay one.
    #[test]
    fn the_address_state_bind_makes_is_the_address_a_run_makes() {
        let mut state = State::new();
        for _ in 0..3 {
            let made = leftover_address(&state, "s.hero", "t-new", false);
            assert_eq!(made, state.kept_old_address("s.hero", "t-new"));
            assert!(leftover_of(&made).is_some());
            state.bind(&made, "t-old");
        }
    }
}
