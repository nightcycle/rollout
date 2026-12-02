//! Forgiving reads of JSON values: one property at a time, with warnings instead of failures.
//!
//! See the "Forgiving decode" section of `docs/04-api-client.md`.
//!
//! Nothing in this crate panics on any input.

mod body;
mod reader;
mod warnings;

pub use body::{BodyProblem, ErrorInfo, decode_error_body, parse_json_body};
pub use reader::{Lookup, Presence, Reader, Variant};
pub use warnings::{Warning, Warnings};

/// Collapse runs of whitespace to single spaces and trim the ends.
pub(crate) fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first `max` characters of `text`, cut on a character boundary.
pub(crate) fn truncate_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}
