#![allow(dead_code)]
//! A small JSON Schema validator for the tests, for exactly the keywords the generator uses and no more: a keyword
//! it does not know is reported, so a generator that starts to use another fails here first. It is also built into
//! the tests of `xtask` and the `rollout` crate by path, which is why it stands alone in this file.
//!
//! Keywords: `$schema`, `title`, `description` and `definitions` (not checked), `$ref` (to `#/definitions/<name>`),
//! `type`, `properties`, `additionalProperties`, `required`, `items`, `enum`, `anyOf`, `not`, `pattern`, `minimum`.

use serde_json::Value;

const KEYWORDS: [&str; 15] = [
    "$schema",
    "title",
    "description",
    "definitions",
    "$ref",
    "type",
    "properties",
    "additionalProperties",
    "required",
    "items",
    "enum",
    "anyOf",
    "not",
    "pattern",
    "minimum",
];

/// What is wrong with `value` against `root`, each as `path: message`; empty when it is valid.
pub(crate) fn validate(root: &Value, value: &Value) -> Vec<String> {
    let mut errors = Vec::new();
    check(root, root, value, "$", &mut errors);
    errors
}

/// The keywords a schema uses that this validator does not know, anywhere in it.
pub(crate) fn unknown_keywords(schema: &Value) -> Vec<String> {
    let mut found = Vec::new();
    collect_keywords(schema, &mut found);
    found.sort();
    found.dedup();
    found
}

fn collect_keywords(schema: &Value, found: &mut Vec<String>) {
    let Value::Object(map) = schema else { return };
    for (key, value) in map {
        if !KEYWORDS.contains(&key.as_str()) {
            found.push(key.clone());
        }
        match key.as_str() {
            "properties" | "definitions" => {
                if let Value::Object(each) = value {
                    each.values()
                        .for_each(|child| collect_keywords(child, found));
                }
            }
            "additionalProperties" | "items" | "not" => collect_keywords(value, found),
            "anyOf" => {
                if let Value::Array(branches) = value {
                    branches
                        .iter()
                        .for_each(|child| collect_keywords(child, found));
                }
            }
            _ => {}
        }
    }
}

fn type_matches(name: &str, value: &Value) -> bool {
    match name {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "string" => value.is_string(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        "number" => value.is_number(),
        "integer" => match value {
            Value::Number(n) => {
                n.is_i64() || n.is_u64() || n.as_f64().is_some_and(|f| f.fract() == 0.0)
            }
            _ => false,
        },
        _ => false,
    }
}

fn check(root: &Value, schema: &Value, value: &Value, at: &str, errors: &mut Vec<String>) {
    let Value::Object(map) = schema else {
        errors.push(format!("{at}: the schema is not an object"));
        return;
    };
    for key in map.keys() {
        if !KEYWORDS.contains(&key.as_str()) {
            errors.push(format!(
                "{at}: the validator does not know the keyword {key}"
            ));
        }
    }
    if let Some(Value::String(target)) = map.get("$ref") {
        let found = target
            .strip_prefix("#/definitions/")
            .and_then(|name| root.get("definitions")?.get(name));
        match found {
            Some(inner) => check(root, inner, value, at, errors),
            None => errors.push(format!("{at}: cannot resolve {target}")),
        }
    }
    if let Some(wanted) = map.get("type") {
        let names: Vec<&str> = match wanted {
            Value::String(one) => vec![one.as_str()],
            Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if !names.iter().any(|name| type_matches(name, value)) {
            errors.push(format!(
                "{at}: expected {}, found {}",
                names.join(" or "),
                shown(value)
            ));
            return;
        }
    }
    if let Some(Value::Array(allowed)) = map.get("enum")
        && !allowed.contains(value)
    {
        errors.push(format!(
            "{at}: {} is not one of the allowed values",
            shown(value)
        ));
    }
    if let Some(Value::String(pattern)) = map.get("pattern")
        && let Value::String(text) = value
        && !Pattern::new(pattern).is_match(text)
    {
        errors.push(format!("{at}: {} does not match {pattern}", shown(value)));
    }
    if let Some(minimum) = map.get("minimum").and_then(Value::as_f64)
        && let Some(number) = value.as_f64()
        && number < minimum
    {
        errors.push(format!("{at}: {number} is less than {minimum}"));
    }
    if let Some(Value::Array(branches)) = map.get("anyOf") {
        let mut tried = Vec::new();
        let mut any = false;
        for branch in branches {
            let mut inner = Vec::new();
            check(root, branch, value, at, &mut inner);
            if inner.is_empty() {
                any = true;
                break;
            }
            tried.push(inner.join("; "));
        }
        if !any {
            errors.push(format!(
                "{at}: matches none of the alternatives ({})",
                tried.join(" | ")
            ));
        }
    }
    if let Some(inner) = map.get("not") {
        let mut found = Vec::new();
        check(root, inner, value, at, &mut found);
        if found.is_empty() {
            errors.push(format!("{at}: {} is not allowed here", shown(value)));
        }
    }
    if let Value::Object(members) = value {
        let properties = map.get("properties").and_then(Value::as_object);
        if let Some(Value::Array(required)) = map.get("required") {
            for name in required.iter().filter_map(Value::as_str) {
                if !members.contains_key(name) {
                    errors.push(format!("{at}: missing {name}"));
                }
            }
        }
        for (name, member) in members {
            let here = format!("{at}.{name}");
            if let Some(schema) = properties.and_then(|p| p.get(name)) {
                check(root, schema, member, &here, errors);
                continue;
            }
            match map.get("additionalProperties") {
                Some(Value::Bool(false)) => errors.push(format!("{here}: unknown property")),
                Some(extra @ Value::Object(_)) => check(root, extra, member, &here, errors),
                _ => {}
            }
        }
    }
    if let (Value::Array(items), Some(each)) = (value, map.get("items")) {
        for (index, item) in items.iter().enumerate() {
            check(root, each, item, &format!("{at}[{index}]"), errors);
        }
    }
}

fn shown(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() > 60 {
        format!("{}...", text.chars().take(60).collect::<String>())
    } else {
        text
    }
}

/// The part of regular expressions the schema uses: alternatives split by `|`, each a run of `^`, `$`, literal
/// characters, `.`, `\S`, `\d`, `\w`, an escaped character, and `[...]` sets with ranges, each followed by
/// nothing, `*`, `+` or `?`. A search, as `pattern` is: it must match somewhere unless it is anchored.
pub(crate) struct Pattern {
    alternatives: Vec<Alternative>,
}

struct Alternative {
    start: bool,
    end: bool,
    atoms: Vec<(Atom, Repeat)>,
}

enum Atom {
    Any,
    Char(char),
    NotSpace,
    Digit,
    Word,
    Set(Vec<(char, char)>),
}

#[derive(Clone, Copy)]
enum Repeat {
    Once,
    Star,
    Plus,
    Maybe,
}

impl Pattern {
    pub(crate) fn new(source: &str) -> Pattern {
        let mut alternatives = Vec::new();
        let mut current = String::new();
        let mut chars = source.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => {
                    current.push(ch);
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                }
                '|' => alternatives.push(Alternative::new(&std::mem::take(&mut current))),
                other => current.push(other),
            }
        }
        alternatives.push(Alternative::new(&current));
        Pattern { alternatives }
    }

    pub(crate) fn is_match(&self, text: &str) -> bool {
        let chars: Vec<char> = text.chars().collect();
        self.alternatives.iter().any(|alternative| {
            let starts: Vec<usize> = if alternative.start {
                vec![0]
            } else {
                (0..=chars.len()).collect()
            };
            starts
                .into_iter()
                .any(|from| alternative.matches_at(&chars, from, 0))
        })
    }
}

impl Alternative {
    fn new(source: &str) -> Alternative {
        let chars: Vec<char> = source.chars().collect();
        let mut index = 0;
        let mut start = false;
        let mut end = false;
        let mut atoms = Vec::new();
        if chars.first() == Some(&'^') {
            start = true;
            index = 1;
        }
        while index < chars.len() {
            let ch = chars[index];
            index += 1;
            let atom = match ch {
                '$' if index == chars.len() => {
                    end = true;
                    break;
                }
                '.' => Atom::Any,
                '\\' => {
                    let escaped = chars.get(index).copied().unwrap_or('\\');
                    index += 1;
                    match escaped {
                        'S' => Atom::NotSpace,
                        'd' => Atom::Digit,
                        'w' => Atom::Word,
                        other => Atom::Char(other),
                    }
                }
                '[' => {
                    let mut ranges = Vec::new();
                    while index < chars.len() && chars[index] != ']' {
                        let low = chars[index];
                        index += 1;
                        if chars.get(index) == Some(&'-')
                            && chars.get(index + 1).is_some_and(|c| *c != ']')
                        {
                            ranges.push((low, chars[index + 1]));
                            index += 2;
                        } else {
                            ranges.push((low, low));
                        }
                    }
                    index += 1;
                    Atom::Set(ranges)
                }
                other => Atom::Char(other),
            };
            let repeat = match chars.get(index) {
                Some('*') => Repeat::Star,
                Some('+') => Repeat::Plus,
                Some('?') => Repeat::Maybe,
                _ => Repeat::Once,
            };
            if !matches!(repeat, Repeat::Once) {
                index += 1;
            }
            atoms.push((atom, repeat));
        }
        Alternative { start, end, atoms }
    }

    fn matches_at(&self, text: &[char], at: usize, atom: usize) -> bool {
        let Some((what, repeat)) = self.atoms.get(atom) else {
            return !self.end || at == text.len();
        };
        let fits = |position: usize| text.get(position).is_some_and(|ch| what.accepts(*ch));
        match repeat {
            Repeat::Once => fits(at) && self.matches_at(text, at + 1, atom + 1),
            Repeat::Maybe => {
                (fits(at) && self.matches_at(text, at + 1, atom + 1))
                    || self.matches_at(text, at, atom + 1)
            }
            Repeat::Star | Repeat::Plus => {
                let least = usize::from(matches!(repeat, Repeat::Plus));
                let mut count = 0;
                while fits(at + count) {
                    count += 1;
                }
                (least..=count)
                    .rev()
                    .any(|taken| self.matches_at(text, at + taken, atom + 1))
            }
        }
    }
}

impl Atom {
    fn accepts(&self, ch: char) -> bool {
        match self {
            Atom::Any => true,
            Atom::Char(want) => *want == ch,
            Atom::NotSpace => !ch.is_whitespace(),
            Atom::Digit => ch.is_ascii_digit(),
            Atom::Word => ch.is_ascii_alphanumeric() || ch == '_',
            Atom::Set(ranges) => ranges.iter().any(|(low, high)| *low <= ch && ch <= *high),
        }
    }
}
