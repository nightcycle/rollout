//! The old entry of a replacement that is left half done ("A replacement left half done" in `docs/13`).
//!
//! A replacement of an entry made of pieces makes the new entry, binds the label to it, and removes the old
//! one only once the table lists both as two rows. When the list does not show that, the label stands for the
//! new entry and the old one is still on Roblox. State records it under an address of its own, the label with
//! `~old` after it (`~old2` when that one is taken), so that the plan sees an entry no label stands for: the
//! plan removes it once the table lists the new entry, and says which entry is left until then.

use rollout_state::State;

/// What follows a label in the address that records the old entry of a replacement.
const SUFFIX: &str = "~old";

/// The address that records the old entry of the replacement of `address`: the first of `~old`, `~old2`, ...
/// that state does not bind, so that a second half-done replacement of the label does not lose the first.
pub(crate) fn leftover_address(state: &State, address: &str) -> String {
    let mut candidate = format!("{address}{SUFFIX}");
    let mut number = 2;
    while state.resource(&candidate).is_some() {
        candidate = format!("{address}{SUFFIX}{number}");
        number += 1;
    }
    candidate
}

/// The address of the label a leftover record belongs to, when `address` is one.
pub(crate) fn leftover_of(address: &str) -> Option<&str> {
    let trimmed = address.trim_end_matches(|c: char| c.is_ascii_digit());
    let base = trimmed.strip_suffix(SUFFIX)?;
    (!base.is_empty() && !base.ends_with('.')).then_some(base)
}
