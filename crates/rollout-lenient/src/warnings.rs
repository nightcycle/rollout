use std::fmt;

/// One thing that was not as expected.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Warning {
    /// Who was reading, e.g. "GET badges/v1/badges/{badgeId}".
    pub context: String,
    /// RFC 6901 pointer that was read, e.g. "/enabled".
    pub pointer: String,
    /// What was wanted: "boolean", "integer", "one of Public, Private", "a value".
    pub expected: String,
    /// Short description of what was there: "missing", "string \"yes\"", "object".
    pub found: String,
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {}: expected {}, found {}",
            self.context, self.pointer, self.expected, self.found
        )
    }
}

/// A collection of warnings, in the order they were recorded.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Warnings {
    items: Vec<Warning>,
}

impl Warnings {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, warning: Warning) {
        self.items.push(warning);
    }

    pub fn extend(&mut self, other: Warnings) {
        self.items.extend(other.items);
    }

    /// Drop each warning from `start` on that an earlier one (before or after `start`) already says.
    pub fn dedup_from(&mut self, start: usize) {
        let mut kept: Vec<Warning> = Vec::with_capacity(self.items.len());
        for (index, warning) in std::mem::take(&mut self.items).into_iter().enumerate() {
            if index >= start && kept.contains(&warning) {
                continue;
            }
            kept.push(warning);
        }
        self.items = kept;
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Warning> {
        self.items.iter()
    }

    /// Identical warnings collapsed, with a count, in order of first appearance.
    pub fn grouped(&self) -> Vec<(&Warning, usize)> {
        let mut groups: Vec<(&Warning, usize)> = Vec::new();
        for warning in &self.items {
            match groups.iter_mut().find(|(seen, _)| *seen == warning) {
                Some((_, count)) => *count += 1,
                None => groups.push((warning, 1)),
            }
        }
        groups
    }
}

impl<'a> IntoIterator for &'a Warnings {
    type Item = &'a Warning;
    type IntoIter = std::slice::Iter<'a, Warning>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(pointer: &str) -> Warning {
        Warning {
            context: "ctx".into(),
            pointer: pointer.into(),
            expected: "boolean".into(),
            found: "missing".into(),
        }
    }

    #[test]
    fn display_format() {
        assert_eq!(
            w("/a").to_string(),
            "ctx: /a: expected boolean, found missing"
        );
    }

    #[test]
    fn grouped_counts_in_first_appearance_order() {
        let mut ws = Warnings::new();
        assert!(ws.is_empty());
        ws.push(w("/b"));
        ws.push(w("/a"));
        ws.push(w("/b"));
        let mut other = Warnings::new();
        other.push(w("/a"));
        other.push(w("/b"));
        ws.extend(other);
        assert_eq!(ws.len(), 5);
        assert_eq!(ws.iter().count(), 5);
        let g = ws.grouped();
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].0.pointer, "/b");
        assert_eq!(g[0].1, 3);
        assert_eq!(g[1].0.pointer, "/a");
        assert_eq!(g[1].1, 2);
    }
}

#[cfg(test)]
mod dedup_tests {
    use super::*;

    fn w(pointer: &str) -> Warning {
        Warning {
            context: "c".into(),
            pointer: pointer.into(),
            expected: "x".into(),
            found: "y".into(),
        }
    }

    #[test]
    fn dedup_from_drops_repeats_after_the_start_only() {
        let mut all = Warnings::new();
        all.push(w("/a"));
        all.push(w("/a"));
        let start = all.len();
        all.push(w("/b"));
        all.push(w("/a"));
        all.push(w("/b"));
        all.dedup_from(start);
        let got: Vec<&str> = all.iter().map(|x| x.pointer.as_str()).collect();
        assert_eq!(got, vec!["/a", "/a", "/b"]);
    }
}
