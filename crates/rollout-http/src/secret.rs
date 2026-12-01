use std::fmt;

/// A credential value that is never printed in `Debug` or `Display` output.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// Wrap a credential string.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Access the underlying credential value.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Return `true` if the secret is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

/// Replace every occurrence of every non-empty secret in `text` with `"[redacted]"`.
pub fn redact(text: &str, secrets: &[&Secret]) -> String {
    let mut needles: Vec<&str> = secrets
        .iter()
        .map(|secret| secret.expose())
        .filter(|value| !value.is_empty())
        .collect();

    if needles.is_empty() || text.is_empty() {
        return text.to_owned();
    }

    // Match longer secrets before shorter prefixes so overlapping secrets are
    // fully redacted without leaving a suffix behind.
    needles.sort_by_key(|needle| std::cmp::Reverse(needle.len()));
    needles.dedup();

    let mut output = String::with_capacity(text.len());
    let mut cursor = 0;

    while cursor < text.len() {
        let rest = &text[cursor..];
        if let Some(matched) = needles.iter().find(|needle| rest.starts_with(**needle)) {
            output.push_str("[redacted]");
            cursor += matched.len();
        } else if let Some(ch) = rest.chars().next() {
            output.push(ch);
            cursor += ch.len_utf8();
        } else {
            break;
        }
    }

    output
}
