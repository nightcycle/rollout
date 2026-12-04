//! The old entry of a replacement that is left half done ("A replacement left half done" in `docs/13`).
//!
//! A replacement of an entry made of pieces makes the new entry, binds the label to it, and removes the old
//! one only once the table lists both as two rows. When the list does not show that, or the create's answer
//! listed a failure, the label stands for the new entry and the old one is still on Roblox. State records it
//! under an address of its own, so that the plan sees an entry no label stands for and removes it once the
//! table lists the new entry, and says which entry is left until then.
//!
//! The address is the label's, `~old` (`~old2` when that one is taken), and `=` and the new entry's ID: the
//! record says which entry its replacement made, so that it never depends on the label, which may be renamed
//! (`rollout state mv`) or unbound while the record waits. rollout reserves `~` in labels, so a label of the
//! project and a record never meet. A record written before the ID was put in the address (`play~old`) is read
//! by its label, as it was.

use rollout_state::State;

/// What follows a label in the address that records the old entry of a replacement.
const SUFFIX: &str = "~old";

/// What follows `~old` (and its number) before the ID of the entry the replacement made.
const NEW_MARK: char = '=';

/// The character no label of the project may hold: it starts the record of a replacement left half done.
pub(crate) const RESERVED: char = '~';

/// The address that records the old entry of the replacement of `address`, which made the entry `new_id`:
/// the first of `~old=<ID>`, `~old2=<ID>`, ... that state does not bind, so that a second half-done
/// replacement of the label does not lose the first.
pub(crate) fn leftover_address(state: &State, address: &str, new_id: &str) -> String {
    let mut candidate = format!("{address}{SUFFIX}{NEW_MARK}{new_id}");
    let mut number = 2;
    while state.resource(&candidate).is_some() {
        candidate = format!("{address}{SUFFIX}{number}{NEW_MARK}{new_id}");
        number += 1;
    }
    candidate
}

/// What is said of a label that holds [`RESERVED`].
pub(crate) fn reserved_label_message(label: &str) -> String {
    format!(
        "a label cannot hold `{RESERVED}` (found `{label}`): rollout keeps the entry a replacement left half done in state under the label with `{SUFFIX}` after it, so a label of the project with one could be taken for such a record"
    )
}

/// What an address that records the old entry of a replacement says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Leftover<'a> {
    /// The address of the label that was replaced.
    pub base: &'a str,
    /// The ID of the entry the replacement made, when the record says it (a record written before that has
    /// none: the entry is the one the label is bound to).
    pub new: Option<&'a str>,
}

/// What a leftover record says, when `address` is one.
pub(crate) fn leftover_of(address: &str) -> Option<Leftover<'_>> {
    let (base, rest) = address.split_once(RESERVED)?;
    let rest = rest.strip_prefix(&SUFFIX[RESERVED.len_utf8()..])?;
    let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    let new = match rest.strip_prefix(NEW_MARK) {
        Some(id) if !id.is_empty() => Some(id),
        Some(_) => return None,
        None if rest.is_empty() => None,
        None => return None,
    };
    (!base.is_empty() && !base.ends_with('.')).then_some(Leftover { base, new })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_says_its_label_and_the_entry_that_replaced_it() {
        let state = State::new();
        let address = leftover_address(&state, "localizationEntries.play", "t/Menu.Play//Play");
        assert_eq!(address, "localizationEntries.play~old=t/Menu.Play//Play");
        assert_eq!(
            leftover_of(&address),
            Some(Leftover {
                base: "localizationEntries.play",
                new: Some("t/Menu.Play//Play")
            })
        );
    }

    #[test]
    fn a_record_of_a_second_replacement_has_its_own_address() {
        let mut state = State::new();
        let first = leftover_address(&state, "s.play", "t/A//A");
        state.bind(&first, "t/Old//Old");
        let second = leftover_address(&state, "s.play", "t/A//A");
        assert_eq!(second, "s.play~old2=t/A//A");
        assert_eq!(leftover_of(&second).map(|l| l.base), Some("s.play"));
    }

    #[test]
    fn an_older_record_has_no_new_entry() {
        assert_eq!(
            leftover_of("s.play~old"),
            Some(Leftover {
                base: "s.play",
                new: None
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
