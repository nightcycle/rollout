use crate::truncate_chars;
use crate::warnings::{Warning, Warnings};
use serde_json::{Map, Value};

/// The result of reading one property.
#[derive(Debug, Clone, PartialEq)]
pub enum Lookup<T> {
    /// The value was there and usable.
    Known(T),
    /// The value is legitimately not there: missing key, index out of range, or JSON null.
    Absent,
    /// Something was there but could not be used. A warning was recorded.
    Unknown,
}

impl<T> Lookup<T> {
    pub fn known(self) -> Option<T> {
        match self {
            Lookup::Known(value) => Some(value),
            _ => None,
        }
    }

    pub fn is_known(&self) -> bool {
        matches!(self, Lookup::Known(_))
    }

    pub fn is_absent(&self) -> bool {
        matches!(self, Lookup::Absent)
    }

    pub fn is_unknown(&self) -> bool {
        matches!(self, Lookup::Unknown)
    }

    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Lookup<U> {
        match self {
            Lookup::Known(value) => Lookup::Known(f(value)),
            Lookup::Absent => Lookup::Absent,
            Lookup::Unknown => Lookup::Unknown,
        }
    }
}

/// What is at a pointer, before any typing. See `Reader::presence`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    /// A value that is not null.
    Present,
    /// The field is there, and null. A null parent counts too: the field is not set.
    Null,
    /// No such field: a key does not exist, an index is out of range, or a selection has no match.
    Missing,
    /// A step needed an object or array, but its parent was a different, non-null type.
    WrongShape,
}

/// One allowed value of an enumeration: its name and, optionally, its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Variant<'a> {
    pub name: &'a str,
    pub number: Option<i64>,
}

enum Walk<'v> {
    Found(&'v Value),
    /// The field, or a parent on the way to it, is there and null.
    Null,
    /// A key on the way does not exist, or an index is out of range.
    Absent,
    /// A non-null value had the wrong container type for the next step.
    WrongShape {
        at: String,
        expected: &'static str,
        found: String,
    },
    BadPointer,
}

fn describe(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(b) => format!("boolean {b}"),
        Value::Number(n) => format!("number {}", clip(&n.to_string())),
        Value::String(s) => format!("string \"{}\"", clip(s)),
        Value::Array(_) => "array".to_string(),
        Value::Object(_) => "object".to_string(),
    }
}

fn clip(text: &str) -> String {
    let short = truncate_chars(text, 60);
    if short.len() < text.len() {
        format!("{short}...")
    } else {
        short
    }
}

/// The text a selection step compares: a string by itself, a number by its plain decimal text, a
/// boolean as `true` or `false`. Anything else never matches.
fn selection_text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn unescape(segment: &str) -> String {
    segment.replace("~1", "/").replace("~0", "~")
}

/// Split a selection step `[name=value]` into its unescaped name and value. `None` when the
/// segment is not well formed.
fn parse_selection(raw: &str) -> Option<(String, String)> {
    let inner = raw.strip_prefix('[')?.strip_suffix(']')?;
    let (name, value) = inner.split_once('=')?;
    if name.is_empty() {
        return None;
    }
    Some((unescape(name), unescape(value)))
}

fn is_array_index(token: &str) -> bool {
    !token.is_empty()
        && token.bytes().all(|b| b.is_ascii_digit())
        && (token.len() == 1 || !token.starts_with('0'))
}

/// Resolve `pointer` under `root`. `base` is prepended to pointers named in warnings.
fn walk<'v>(root: &'v Value, pointer: &str, base: &str) -> Walk<'v> {
    let rest = if pointer.is_empty() {
        ""
    } else if let Some(rest) = pointer.strip_prefix('/') {
        rest
    } else {
        return Walk::BadPointer;
    };
    let mut current = root;
    let mut prefix = String::new();
    if !pointer.is_empty() {
        for raw in rest.split('/') {
            if raw.starts_with('[') {
                let Some((name, wanted)) = parse_selection(raw) else {
                    return Walk::BadPointer;
                };
                let next = match current {
                    Value::Null => return Walk::Null,
                    Value::Array(items) => items.iter().find(|item| {
                        item.as_object()
                            .and_then(|map| map.get(&name))
                            .and_then(selection_text)
                            .is_some_and(|text| text == wanted)
                    }),
                    other => {
                        return Walk::WrongShape {
                            at: format!("{base}{prefix}"),
                            expected: "array",
                            found: describe(other),
                        };
                    }
                };
                match next {
                    Some(value) => current = value,
                    None => return Walk::Absent,
                }
                prefix.push('/');
                prefix.push_str(raw);
                continue;
            }
            let token = unescape(raw);
            let index_step = is_array_index(&token);
            let next = match current {
                Value::Null => return Walk::Null,
                Value::Object(map) if !index_step => map.get(&token),
                Value::Array(items) if index_step => {
                    token.parse::<usize>().ok().and_then(|i| items.get(i))
                }
                other => {
                    return Walk::WrongShape {
                        at: format!("{base}{prefix}"),
                        expected: if index_step { "array" } else { "object" },
                        found: describe(other),
                    };
                }
            };
            match next {
                Some(value) => current = value,
                None => return Walk::Absent,
            }
            prefix.push('/');
            prefix.push_str(raw);
        }
    }
    if current.is_null() {
        Walk::Null
    } else {
        Walk::Found(current)
    }
}

/// What a pointer was looking for when a selection step on its way matched no element, in words:
/// `no element of /data has id 4242`. `None` when the pointer has no selection step that fails
/// this way (the walk may still be absent for another reason, or find the value).
fn selection_miss(root: &Value, pointer: &str, base: &str) -> Option<String> {
    let rest = pointer.strip_prefix('/')?;
    let mut current = root;
    let mut prefix = base.to_owned();
    for raw in rest.split('/') {
        if raw.starts_with('[') {
            let (name, wanted) = parse_selection(raw)?;
            let Value::Array(items) = current else {
                return None;
            };
            let found = items.iter().find(|item| {
                item.as_object()
                    .and_then(|map| map.get(&name))
                    .and_then(selection_text)
                    .is_some_and(|text| text == wanted)
            });
            match found {
                Some(value) => current = value,
                None => {
                    let place = if prefix.is_empty() {
                        "the response"
                    } else {
                        prefix.as_str()
                    };
                    return Some(format!("no element of {place} has {name} {wanted}"));
                }
            }
        } else {
            let token = unescape(raw);
            let next = match current {
                Value::Object(map) if !is_array_index(&token) => map.get(&token),
                Value::Array(items) if is_array_index(&token) => {
                    token.parse::<usize>().ok().and_then(|i| items.get(i))
                }
                _ => None,
            };
            current = next?;
        }
        prefix.push('/');
        prefix.push_str(raw);
    }
    None
}

/// An integer-valued number or numeric string, as i128.
fn whole_number(value: &Value, allow_string: bool) -> Option<i128> {
    fn from_f64(f: f64) -> Option<i128> {
        // 2^64 is far above any i64/u64 we accept; the callers narrow further.
        if f.is_finite() && f.fract() == 0.0 && f.abs() < 1.8446744073709552e19 {
            Some(f as i128)
        } else {
            None
        }
    }
    match value {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i128::from(i))
            } else if let Some(u) = n.as_u64() {
                Some(i128::from(u))
            } else {
                n.as_f64().and_then(from_f64)
            }
        }
        Value::String(s) if allow_string => {
            let t = s.trim();
            match t.parse::<i128>() {
                Ok(i) => Some(i),
                Err(_) => t.parse::<f64>().ok().and_then(from_f64),
            }
        }
        _ => None,
    }
}

/// Reads properties out of one JSON value, recording warnings as it goes.
pub struct Reader<'v, 'w> {
    root: &'v Value,
    context: String,
    warnings: &'w mut Warnings,
    fallbacks: Vec<String>,
    warned_fallbacks: Vec<String>,
}

impl<'v, 'w> Reader<'v, 'w> {
    pub fn new(root: &'v Value, context: impl Into<String>, warnings: &'w mut Warnings) -> Self {
        Self {
            root,
            context: context.into(),
            warnings,
            fallbacks: Vec::new(),
            warned_fallbacks: Vec::new(),
        }
    }

    /// Where to look when a pointer is absent at the real root, e.g. `["/data", "/result"]`.
    pub fn with_fallback_roots(mut self, pointers: &[&str]) -> Self {
        self.fallbacks = pointers.iter().map(|p| (*p).to_string()).collect();
        self
    }

    fn warn(&mut self, pointer: &str, expected: &str, found: String) {
        self.warnings.push(Warning {
            context: self.context.clone(),
            pointer: pointer.to_string(),
            expected: expected.to_string(),
            found,
        });
    }

    /// Resolve a pointer, trying fallback roots. `Ok(None)` is absent; `Err(())` is unknown (warned).
    fn locate(&mut self, pointer: &str) -> Result<Option<&'v Value>, ()> {
        let root = self.root;
        match walk(root, pointer, "") {
            Walk::Found(v) => return Ok(Some(v)),
            Walk::WrongShape {
                at,
                expected,
                found,
            } => {
                self.warn(&at, expected, found);
                return Err(());
            }
            Walk::BadPointer => {
                self.warn(
                    pointer,
                    "a pointer starting with /",
                    "invalid pointer".into(),
                );
                return Err(());
            }
            Walk::Absent | Walk::Null => {}
        }
        for index in 0..self.fallbacks.len() {
            let Some(fallback) = self.fallbacks.get(index).cloned() else {
                continue;
            };
            let Walk::Found(inner) = walk(root, &fallback, "") else {
                continue;
            };
            match walk(inner, pointer, &fallback) {
                Walk::Found(v) => {
                    if !self.warned_fallbacks.contains(&fallback) {
                        self.warn(
                            &fallback,
                            "the value at the top level",
                            format!("the value under {fallback}"),
                        );
                        self.warned_fallbacks.push(fallback);
                    }
                    return Ok(Some(v));
                }
                Walk::WrongShape {
                    at,
                    expected,
                    found,
                } => {
                    self.warn(&at, expected, found);
                    return Err(());
                }
                Walk::BadPointer | Walk::Absent | Walk::Null => {}
            }
        }
        Ok(None)
    }

    /// What is at `pointer`, following the same rules as the typed lookups (fallback roots
    /// included). Records no warning.
    pub fn presence(&self, pointer: &str) -> Presence {
        let mut null = false;
        match walk(self.root, pointer, "") {
            Walk::Found(_) => return Presence::Present,
            Walk::WrongShape { .. } => return Presence::WrongShape,
            Walk::Null => null = true,
            Walk::Absent | Walk::BadPointer => {}
        }
        for fallback in &self.fallbacks {
            let Walk::Found(inner) = walk(self.root, fallback, "") else {
                continue;
            };
            match walk(inner, pointer, fallback) {
                Walk::Found(_) => return Presence::Present,
                Walk::WrongShape { .. } => return Presence::WrongShape,
                Walk::Null => null = true,
                Walk::Absent | Walk::BadPointer => {}
            }
        }
        if null {
            Presence::Null
        } else {
            Presence::Missing
        }
    }

    /// When `pointer` is missing because a selection step on its way matched no element, say what
    /// was looked for and where, such as `no element of /data has id 4242`. `None` otherwise.
    /// Records no warning.
    pub fn selection_miss(&self, pointer: &str) -> Option<String> {
        selection_miss(self.root, pointer, "").or_else(|| {
            self.fallbacks.iter().find_map(|fallback| {
                let Walk::Found(inner) = walk(self.root, fallback, "") else {
                    return None;
                };
                selection_miss(inner, pointer, fallback)
            })
        })
    }

    fn convert<T>(
        &mut self,
        pointer: &str,
        expected: &str,
        f: impl FnOnce(&'v Value) -> Option<T>,
    ) -> Lookup<T> {
        match self.locate(pointer) {
            Err(()) => Lookup::Unknown,
            Ok(None) => Lookup::Absent,
            Ok(Some(value)) => match f(value) {
                Some(t) => Lookup::Known(t),
                None => {
                    self.warn(pointer, expected, describe(value));
                    Lookup::Unknown
                }
            },
        }
    }

    pub fn value(&mut self, pointer: &str) -> Lookup<&'v Value> {
        self.convert(pointer, "a value", Some)
    }

    pub fn string(&mut self, pointer: &str) -> Lookup<String> {
        self.convert(pointer, "string", |v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            Value::Bool(b) => Some(b.to_string()),
            _ => None,
        })
    }

    pub fn integer(&mut self, pointer: &str) -> Lookup<i64> {
        self.convert(pointer, "integer", |v| {
            whole_number(v, true).and_then(|i| i64::try_from(i).ok())
        })
    }

    pub fn unsigned(&mut self, pointer: &str) -> Lookup<u64> {
        self.convert(pointer, "unsigned integer", |v| {
            whole_number(v, true).and_then(|i| u64::try_from(i).ok())
        })
    }

    pub fn number(&mut self, pointer: &str) -> Lookup<f64> {
        self.convert(pointer, "number", |v| match v {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.trim().parse::<f64>().ok().filter(|f| f.is_finite()),
            _ => None,
        })
    }

    pub fn boolean(&mut self, pointer: &str) -> Lookup<bool> {
        self.convert(pointer, "boolean", |v| match v {
            Value::Bool(b) => Some(*b),
            Value::String(s) => {
                let t = s.trim();
                if t.eq_ignore_ascii_case("true") {
                    Some(true)
                } else if t.eq_ignore_ascii_case("false") {
                    Some(false)
                } else {
                    None
                }
            }
            Value::Number(n) => match n.as_f64() {
                Some(0.0) => Some(false),
                Some(1.0) => Some(true),
                _ => None,
            },
            _ => None,
        })
    }

    pub fn id(&mut self, pointer: &str) -> Lookup<String> {
        self.convert(pointer, "id (integer or non-empty string)", |v| match v {
            Value::Number(_) => whole_number(v, false).map(|i| i.to_string()),
            Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
            _ => None,
        })
    }

    pub fn enumeration(&mut self, pointer: &str, variants: &[Variant<'_>]) -> Lookup<String> {
        let names: Vec<&str> = variants.iter().map(|v| v.name).collect();
        let expected = format!("one of {}", names.join(", "));
        self.convert(pointer, &expected, |v| {
            if let Value::String(s) = v {
                let t = s.trim();
                if let Some(found) = variants.iter().find(|x| x.name.eq_ignore_ascii_case(t)) {
                    return Some(found.name.to_string());
                }
            }
            let number = whole_number(v, true).and_then(|i| i64::try_from(i).ok())?;
            variants
                .iter()
                .find(|x| x.number == Some(number))
                .map(|x| x.name.to_string())
        })
    }

    pub fn array(&mut self, pointer: &str) -> Lookup<&'v Vec<Value>> {
        self.convert(pointer, "array", |v| v.as_array())
    }

    pub fn object(&mut self, pointer: &str) -> Lookup<&'v Map<String, Value>> {
        self.convert(pointer, "object", |v| v.as_object())
    }

    /// Turn `Absent` into `Unknown` and record a warning with found = "missing".
    pub fn require<T>(&mut self, pointer: &str, expected: &str, lookup: Lookup<T>) -> Lookup<T> {
        match lookup {
            Lookup::Absent => {
                self.warn(pointer, expected, "missing".to_string());
                Lookup::Unknown
            }
            other => other,
        }
    }

    /// Try each pointer in order; the first `Known` wins. Otherwise `Unknown` if any was
    /// unknown, else `Absent`.
    pub fn first_known<T>(
        &mut self,
        pointers: &[&str],
        mut read: impl FnMut(&mut Self, &str) -> Lookup<T>,
    ) -> Lookup<T> {
        let mut any_unknown = false;
        for pointer in pointers {
            match read(self, pointer) {
                Lookup::Known(t) => return Lookup::Known(t),
                Lookup::Unknown => any_unknown = true,
                Lookup::Absent => {}
            }
        }
        if any_unknown {
            Lookup::Unknown
        } else {
            Lookup::Absent
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Run `f` against a reader over `v`; return the result and the warnings.
    fn run<'v, T>(v: &'v Value, f: impl FnOnce(&mut Reader<'v, '_>) -> T) -> (T, Vec<Warning>) {
        let mut ws = Warnings::new();
        let out = {
            let mut r = Reader::new(v, "ctx", &mut ws);
            f(&mut r)
        };
        (out, ws.iter().cloned().collect())
    }

    fn one_warning(ws: &[Warning], pointer: &str, expected: &str, found: &str) {
        assert_eq!(ws.len(), 1, "{ws:?}");
        assert_eq!(ws[0].context, "ctx");
        assert_eq!(ws[0].pointer, pointer);
        assert_eq!(ws[0].expected, expected);
        assert_eq!(ws[0].found, found);
    }

    #[test]
    fn lookup_helpers() {
        let k: Lookup<i32> = Lookup::Known(3);
        assert!(k.is_known() && !k.is_absent() && !k.is_unknown());
        assert_eq!(k.clone().map(|x| x + 1), Lookup::Known(4));
        assert_eq!(k.known(), Some(3));
        let a: Lookup<i32> = Lookup::Absent;
        assert!(a.is_absent());
        assert_eq!(a.clone().map(|x| x + 1), Lookup::Absent);
        assert_eq!(a.known(), None);
        let u: Lookup<i32> = Lookup::Unknown;
        assert!(u.is_unknown());
        assert_eq!(u.clone().map(|x| x + 1), Lookup::Unknown);
        assert_eq!(u.known(), None);
    }

    // ---- value ----
    #[test]
    fn value_accepts_anything_non_null() {
        let v = json!({"a": [1], "b": "x", "c": null});
        let (r, ws) = run(&v, |r| (r.value("/a"), r.value("/b"), r.value("/c")));
        assert_eq!(r.0, Lookup::Known(&json!([1])));
        assert_eq!(r.1, Lookup::Known(&json!("x")));
        assert_eq!(r.2, Lookup::Absent);
        assert!(ws.is_empty());
    }

    // ---- string ----
    #[test]
    fn string_accepts() {
        let v = json!({"s": "hi", "n": 42, "f": 1.5, "b": true});
        let (r, ws) = run(&v, |r| {
            (
                r.string("/s"),
                r.string("/n"),
                r.string("/f"),
                r.string("/b"),
            )
        });
        assert_eq!(r.0, Lookup::Known("hi".into()));
        assert_eq!(r.1, Lookup::Known("42".into()));
        assert_eq!(r.2, Lookup::Known("1.5".into()));
        assert_eq!(r.3, Lookup::Known("true".into()));
        assert!(ws.is_empty());
    }

    #[test]
    fn string_rejects() {
        let v = json!({"o": {}, "a": []});
        let (r, ws) = run(&v, |r| (r.string("/o"), r.string("/a")));
        assert!(r.0.is_unknown() && r.1.is_unknown());
        assert_eq!(ws.len(), 2);
        assert_eq!(ws[0].pointer, "/o");
        assert_eq!(ws[0].expected, "string");
        assert_eq!(ws[0].found, "object");
        assert_eq!(ws[1].found, "array");
    }

    // ---- integer ----
    #[test]
    fn integer_accepts() {
        let v = json!({"i": -5, "f": 7.0, "s": " 12 ", "sf": "3.0", "big": 9223372036854775807i64});
        let (r, ws) = run(&v, |r| {
            (
                r.integer("/i"),
                r.integer("/f"),
                r.integer("/s"),
                r.integer("/sf"),
                r.integer("/big"),
            )
        });
        assert_eq!(r.0, Lookup::Known(-5));
        assert_eq!(r.1, Lookup::Known(7));
        assert_eq!(r.2, Lookup::Known(12));
        assert_eq!(r.3, Lookup::Known(3));
        assert_eq!(r.4, Lookup::Known(i64::MAX));
        assert!(ws.is_empty());
    }

    #[test]
    fn integer_rejects() {
        let v =
            json!({"f": 3.5, "s": "abc", "b": true, "huge": 18446744073709551615u64, "e": 1e30});
        let (r, ws) = run(&v, |r| {
            (
                r.integer("/f"),
                r.integer("/s"),
                r.integer("/b"),
                r.integer("/huge"),
                r.integer("/e"),
            )
        });
        assert!(r.0.is_unknown() && r.1.is_unknown() && r.2.is_unknown());
        assert!(r.3.is_unknown() && r.4.is_unknown());
        assert_eq!(ws.len(), 5);
        assert_eq!(ws[0].found, "number 3.5");
        assert_eq!(ws[0].expected, "integer");
        assert_eq!(ws[1].found, "string \"abc\"");
        assert_eq!(ws[2].found, "boolean true");
    }

    // ---- unsigned ----
    #[test]
    fn unsigned_accepts_and_rejects() {
        let v = json!({"a": 5, "b": "7", "c": 2.0, "max": 18446744073709551615u64, "neg": -1, "sneg": "-3", "x": null, "t": []});
        let (r, ws) = run(&v, |r| {
            (
                r.unsigned("/a"),
                r.unsigned("/b"),
                r.unsigned("/c"),
                r.unsigned("/max"),
                r.unsigned("/neg"),
                r.unsigned("/sneg"),
                r.unsigned("/t"),
            )
        });
        assert_eq!(r.0, Lookup::Known(5));
        assert_eq!(r.1, Lookup::Known(7));
        assert_eq!(r.2, Lookup::Known(2));
        assert_eq!(r.3, Lookup::Known(u64::MAX));
        assert!(r.4.is_unknown() && r.5.is_unknown() && r.6.is_unknown());
        assert_eq!(ws.len(), 3);
        assert_eq!(ws[0].pointer, "/neg");
        assert_eq!(ws[0].expected, "unsigned integer");
        assert_eq!(ws[0].found, "number -1");
        assert_eq!(ws[1].found, "string \"-3\"");
    }

    // ---- number ----
    #[test]
    fn number_accepts_and_rejects() {
        let v =
            json!({"a": 1, "b": 2.5, "c": " 3.25 ", "d": "nan", "e": "inf", "f": "x", "g": false});
        let (r, ws) = run(&v, |r| {
            (
                r.number("/a"),
                r.number("/b"),
                r.number("/c"),
                r.number("/d"),
                r.number("/e"),
                r.number("/f"),
                r.number("/g"),
            )
        });
        assert_eq!(r.0, Lookup::Known(1.0));
        assert_eq!(r.1, Lookup::Known(2.5));
        assert_eq!(r.2, Lookup::Known(3.25));
        assert!(r.3.is_unknown() && r.4.is_unknown() && r.5.is_unknown() && r.6.is_unknown());
        assert_eq!(ws.len(), 4);
        assert_eq!(ws[0].expected, "number");
        assert_eq!(ws[0].found, "string \"nan\"");
        assert_eq!(ws[3].found, "boolean false");
    }

    // ---- boolean ----
    #[test]
    fn boolean_accepts_and_rejects() {
        let v = json!({"t": true, "f": false, "st": "TRUE", "sf": "False", "n1": 1, "n0": 0,
                       "n2": 2, "s": "yes", "o": {}});
        let (r, ws) = run(&v, |r| {
            (
                r.boolean("/t"),
                r.boolean("/f"),
                r.boolean("/st"),
                r.boolean("/sf"),
                r.boolean("/n1"),
                r.boolean("/n0"),
                r.boolean("/n2"),
                r.boolean("/s"),
                r.boolean("/o"),
            )
        });
        assert_eq!(r.0, Lookup::Known(true));
        assert_eq!(r.1, Lookup::Known(false));
        assert_eq!(r.2, Lookup::Known(true));
        assert_eq!(r.3, Lookup::Known(false));
        assert_eq!(r.4, Lookup::Known(true));
        assert_eq!(r.5, Lookup::Known(false));
        assert!(r.6.is_unknown() && r.7.is_unknown() && r.8.is_unknown());
        assert_eq!(ws.len(), 3);
        assert_eq!(ws[0].found, "number 2");
        assert_eq!(ws[0].expected, "boolean");
        assert_eq!(ws[1].found, "string \"yes\"");
        assert_eq!(ws[2].found, "object");
    }

    // ---- id ----
    #[test]
    fn id_accepts_and_rejects() {
        let v =
            json!({"i": 123, "s": "abc-1", "f": 4.0, "e": "", "fl": 1.5, "b": true, "ws": "  "});
        let (r, ws) = run(&v, |r| {
            (
                r.id("/i"),
                r.id("/s"),
                r.id("/f"),
                r.id("/e"),
                r.id("/fl"),
                r.id("/b"),
                r.id("/ws"),
            )
        });
        assert_eq!(r.0, Lookup::Known("123".into()));
        assert_eq!(r.1, Lookup::Known("abc-1".into()));
        assert_eq!(r.2, Lookup::Known("4".into()));
        assert!(r.3.is_unknown() && r.4.is_unknown() && r.5.is_unknown() && r.6.is_unknown());
        assert_eq!(ws.len(), 4);
        assert_eq!(ws[0].pointer, "/e");
        assert_eq!(ws[0].found, "string \"\"");
        assert_eq!(ws[1].found, "number 1.5");
    }

    // ---- enumeration ----
    const VARIANTS: [Variant<'static>; 2] = [
        Variant {
            name: "Public",
            number: Some(0),
        },
        Variant {
            name: "Private",
            number: Some(1),
        },
    ];

    #[test]
    fn enumeration_accepts() {
        let v = json!({"a": "public", "b": "Private", "c": 1, "d": "0", "e": 1.0});
        let (r, ws) = run(&v, |r| {
            ["/a", "/b", "/c", "/d", "/e"].map(|p| r.enumeration(p, &VARIANTS))
        });
        assert_eq!(r[0], Lookup::Known("Public".into()));
        assert_eq!(r[1], Lookup::Known("Private".into()));
        assert_eq!(r[2], Lookup::Known("Private".into()));
        assert_eq!(r[3], Lookup::Known("Public".into()));
        assert_eq!(r[4], Lookup::Known("Private".into()));
        assert!(ws.is_empty());
    }

    #[test]
    fn enumeration_rejects() {
        let v = json!({"a": "Secret", "b": 7, "c": [], "d": "x1"});
        let (r, ws) = run(&v, |r| {
            ["/a", "/b", "/c", "/d"].map(|p| r.enumeration(p, &VARIANTS))
        });
        assert!(r.iter().all(Lookup::is_unknown));
        assert_eq!(ws.len(), 4);
        assert_eq!(ws[0].expected, "one of Public, Private");
        assert_eq!(ws[0].found, "string \"Secret\"");
        assert_eq!(ws[1].found, "number 7");
        assert_eq!(ws[2].found, "array");
    }

    // ---- array / object ----
    #[test]
    fn array_and_object() {
        let v = json!({"a": [1, 2], "o": {"k": 1}, "s": "x"});
        let (r, ws) = run(&v, |r| {
            (
                r.array("/a"),
                r.object("/o"),
                r.array("/o"),
                r.object("/s"),
                r.object("/a"),
            )
        });
        assert_eq!(r.0.known().map(|a| a.len()), Some(2));
        assert_eq!(r.1.known().map(|o| o.len()), Some(1));
        assert!(r.2.is_unknown() && r.3.is_unknown() && r.4.is_unknown());
        assert_eq!(ws.len(), 3);
        assert_eq!(ws[0].expected, "array");
        assert_eq!(ws[0].found, "object");
        assert_eq!(ws[1].expected, "object");
        assert_eq!(ws[1].found, "string \"x\"");
        assert_eq!(ws[2].found, "array");
    }

    #[test]
    fn found_is_truncated_to_sixty_characters() {
        let long = "é".repeat(200);
        let v = json!({ "s": long });
        let (_, ws) = run(&v, |r| r.integer("/s"));
        assert_eq!(ws.len(), 1);
        assert_eq!(ws[0].found, format!("string \"{}...\"", "é".repeat(60)));
    }

    // ---- path walking ----
    fn typed_lookups(r: &mut Reader<'_, '_>, pointer: &str) -> [(&'static str, Lookup<()>); 10] {
        [
            ("value", r.value(pointer).map(|_| ())),
            ("string", r.string(pointer).map(|_| ())),
            ("integer", r.integer(pointer).map(|_| ())),
            ("unsigned", r.unsigned(pointer).map(|_| ())),
            ("number", r.number(pointer).map(|_| ())),
            ("boolean", r.boolean(pointer).map(|_| ())),
            ("id", r.id(pointer).map(|_| ())),
            ("enumeration", r.enumeration(pointer, &[]).map(|_| ())),
            ("array", r.array(pointer).map(|_| ())),
            ("object", r.object(pointer).map(|_| ())),
        ]
    }

    #[test]
    fn every_lookup_distinguishes_wrong_shape_from_nothing_there() {
        let cases = [
            (
                "[name=wanted]/value",
                json!({"name": "wanted"}),
                "array",
                "object",
                json!([]),
            ),
            (
                "[name=wanted]/value",
                json!("text"),
                "array",
                "string \"text\"",
                json!([{"name": "other"}, 5, null]),
            ),
            (
                "[name=wanted]/value",
                json!(7),
                "array",
                "number 7",
                json!([]),
            ),
            (
                "[name=wanted]/value",
                json!(true),
                "array",
                "boolean true",
                json!([]),
            ),
            (
                "key/value",
                json!("text"),
                "object",
                "string \"text\"",
                json!({}),
            ),
            ("key/value", json!(7), "object", "number 7", json!({})),
            (
                "key/value",
                json!(false),
                "object",
                "boolean false",
                json!({}),
            ),
            ("key/value", json!([]), "object", "array", json!({})),
            ("0/value", json!({}), "array", "object", json!([])),
            (
                "0/value",
                json!({"0": {"value": 7}}),
                "array",
                "object",
                json!([]),
            ),
        ];
        for (suffix, wrong, expected, found, absent) in cases {
            let pointer = format!("/outer/a~1b/{suffix}");
            for (parent, presence, lookup) in [
                (wrong, Presence::WrongShape, Lookup::Unknown),
                (absent, Presence::Missing, Lookup::Absent),
                (Value::Null, Presence::Null, Lookup::Absent),
            ] {
                let body = json!({"outer": {"a/b": parent}});
                let (actual, warnings) = run(&body, |r| r.presence(&pointer));
                assert_eq!(actual, presence, "{pointer}: {body}");
                assert!(warnings.is_empty(), "presence must not warn");
                let (results, warnings) = run(&body, |r| typed_lookups(r, &pointer));
                for (name, actual) in &results {
                    assert_eq!(actual, &lookup, "{name} {pointer}: {body}");
                }
                if presence == Presence::WrongShape {
                    assert_eq!(warnings.len(), results.len());
                    for warning in warnings {
                        one_warning(&[warning], "/outer/a~1b", expected, found);
                    }
                } else {
                    assert!(warnings.is_empty(), "{pointer}: {warnings:?}");
                }
            }
        }
    }

    #[test]
    fn every_lookup_keeps_missing_null_and_out_of_range_absent() {
        let body = json!({"null": null, "array": [null], "empty": [], "object": {}});
        for (pointer, presence) in [
            ("/missing/child", Presence::Missing),
            ("/object/missing", Presence::Missing),
            ("/null", Presence::Null),
            ("/null/[name=wanted]/child", Presence::Null),
            ("/array/0/child", Presence::Null),
            ("/array/1", Presence::Missing),
            ("/array/184467440737095516160", Presence::Missing),
            ("/empty/[name=wanted]", Presence::Missing),
        ] {
            let (actual, warnings) = run(&body, |r| r.presence(pointer));
            assert_eq!(actual, presence, "{pointer}");
            assert!(warnings.is_empty());
            let (results, warnings) = run(&body, |r| typed_lookups(r, pointer));
            for (name, actual) in results {
                assert_eq!(actual, Lookup::Absent, "{name} {pointer}");
            }
            assert!(warnings.is_empty(), "{pointer}: {warnings:?}");
        }
    }

    #[test]
    fn wrong_shape_warnings_bound_the_value_excerpt_for_every_lookup() {
        let body = json!({"parent": "\u{e9}".repeat(200)});
        let found = format!("string \"{}...\"", "\u{e9}".repeat(60));
        for pointer in ["/parent/key", "/parent/0", "/parent/[name=wanted]"] {
            let (results, warnings) = run(&body, |r| typed_lookups(r, pointer));
            assert_eq!(warnings.len(), results.len());
            for (name, result) in results {
                assert_eq!(result, Lookup::Unknown, "{name} {pointer}");
            }
            for warning in warnings {
                assert_eq!(warning.found, found);
                assert!(warning.found.chars().count() <= 72);
                let fixed = warning.context.chars().count()
                    + warning.pointer.chars().count()
                    + warning.expected.chars().count();
                assert!(warning.to_string().chars().count() <= fixed + 100);
                one_warning(
                    &[warning],
                    "/parent",
                    if pointer.ends_with("/key") {
                        "object"
                    } else {
                        "array"
                    },
                    &found,
                );
            }
        }
    }

    #[test]
    fn presence_and_typed_lookups_agree_on_wrong_shape_under_fallback_roots() {
        for (body, at) in [
            (
                json!({"parent": "bad", "result": {"parent": {"key": 7}}}),
                "/parent",
            ),
            (
                json!({"parent": null, "result": {"parent": "bad"}}),
                "/result/parent",
            ),
        ] {
            let mut warnings = Warnings::new();
            let mut reader =
                Reader::new(&body, "ctx", &mut warnings).with_fallback_roots(&["/result"]);
            assert_eq!(reader.presence("/parent/key"), Presence::WrongShape);
            let results = typed_lookups(&mut reader, "/parent/key");
            assert_eq!(warnings.len(), results.len());
            for (name, result) in results {
                assert_eq!(result, Lookup::Unknown, "{name}");
            }
            for warning in &warnings {
                one_warning(
                    std::slice::from_ref(warning),
                    at,
                    "object",
                    "string \"bad\"",
                );
            }
        }
    }

    #[test]
    fn missing_key_is_absent_without_warning() {
        let v = json!({"a": {}});
        let (r, ws) = run(&v, |r| (r.string("/nope"), r.string("/a/b/c")));
        assert!(r.0.is_absent() && r.1.is_absent());
        assert!(ws.is_empty());
    }

    #[test]
    fn null_midway_and_at_end_is_absent() {
        let v = json!({"a": null, "b": {"c": null}});
        let (r, ws) = run(&v, |r| (r.string("/a/x"), r.string("/b/c"), r.string("/a")));
        assert!(r.0.is_absent() && r.1.is_absent() && r.2.is_absent());
        assert!(ws.is_empty());
    }

    #[test]
    fn index_out_of_range_is_absent() {
        let v = json!({"a": [10, 20]});
        let (r, ws) = run(&v, |r| {
            (
                r.integer("/a/1"),
                r.integer("/a/2"),
                r.integer("/a/-"),
                r.integer("/a/01"),
                r.integer("/a/x"),
            )
        });
        assert_eq!(r.0, Lookup::Known(20));
        assert!(r.1.is_absent());
        // These are keys, not array indices; the array has the wrong shape for them.
        assert!(r.2.is_unknown() && r.3.is_unknown() && r.4.is_unknown());
        assert_eq!(ws.len(), 3);
        for warning in ws {
            one_warning(&[warning], "/a", "object", "array");
        }
    }

    #[test]
    fn wrong_kind_midway_is_unknown_with_warning_at_offender() {
        let v = json!({"a": {"b": "text"}});
        let (r, ws) = run(&v, |r| r.string("/a/b/c"));
        assert!(r.is_unknown());
        one_warning(&ws, "/a/b", "object", "string \"text\"");
    }

    #[test]
    fn wrong_kind_at_root() {
        let v = json!(5);
        let (r, ws) = run(&v, |r| r.string("/a"));
        assert!(r.is_unknown());
        one_warning(&ws, "", "object", "number 5");
    }

    #[test]
    fn root_pointer() {
        let v = json!("hello");
        let (r, ws) = run(&v, |r| r.string(""));
        assert_eq!(r, Lookup::Known("hello".into()));
        assert!(ws.is_empty());
        let n = Value::Null;
        let (r, _) = run(&n, |r| r.value(""));
        assert!(r.is_absent());
    }

    #[test]
    fn pointer_escapes() {
        let v = json!({"a/b": 1, "m~n": 2, "~1": 3, "": 4});
        let (r, ws) = run(&v, |r| {
            (
                r.integer("/a~1b"),
                r.integer("/m~0n"),
                r.integer("/~01"),
                r.integer("/"),
            )
        });
        assert_eq!(r.0, Lookup::Known(1));
        assert_eq!(r.1, Lookup::Known(2));
        assert_eq!(r.2, Lookup::Known(3));
        assert_eq!(r.3, Lookup::Known(4));
        assert!(ws.is_empty());
    }

    #[test]
    fn invalid_pointer_warns() {
        let v = json!({"a": 1});
        let (r, ws) = run(&v, |r| r.integer("a"));
        assert!(r.is_unknown());
        assert_eq!(ws.len(), 1);
        assert_eq!(ws[0].pointer, "a");
    }

    // ---- require / first_known ----
    #[test]
    fn require_turns_absent_into_unknown() {
        let v = json!({"a": 1});
        let (r, ws) = run(&v, |r| {
            let l = r.boolean("/missing");
            let missing = r.require("/missing", "boolean", l);
            let l = r.integer("/a");
            let known = r.require("/a", "integer", l);
            (missing, known)
        });
        assert!(r.0.is_unknown());
        assert_eq!(r.1, Lookup::Known(1));
        one_warning(&ws, "/missing", "boolean", "missing");
    }

    #[test]
    fn require_passes_unknown_through_without_second_warning() {
        let v = json!({"a": "x"});
        let (r, ws) = run(&v, |r| {
            let l = r.integer("/a");
            r.require("/a", "integer", l)
        });
        assert!(r.is_unknown());
        assert_eq!(ws.len(), 1);
    }

    #[test]
    fn first_known_first_wins() {
        let v = json!({"a": true, "b": false});
        let (r, ws) = run(&v, |r| r.first_known(&["/a", "/b"], |r, p| r.boolean(p)));
        assert_eq!(r, Lookup::Known(true));
        assert!(ws.is_empty());
    }

    #[test]
    fn first_known_later_wins_even_after_unknown() {
        let v = json!({"a": "maybe", "c": false});
        let (r, ws) = run(&v, |r| {
            r.first_known(&["/a", "/b", "/c"], |r, p| r.boolean(p))
        });
        assert_eq!(r, Lookup::Known(false));
        assert_eq!(ws.len(), 1);
    }

    #[test]
    fn first_known_none_known() {
        let v = json!({"a": "maybe"});
        let (r, _) = run(&v, |r| r.first_known(&["/a", "/b"], |r, p| r.boolean(p)));
        assert!(r.is_unknown());
        let (r, ws) = run(&v, |r| r.first_known(&["/b", "/c"], |r, p| r.boolean(p)));
        assert!(r.is_absent());
        assert!(ws.is_empty());
        let (r, _) = run(&v, |r| r.first_known::<bool>(&[], |r, p| r.boolean(p)));
        assert!(r.is_absent());
    }

    // ---- envelopes ----
    #[test]
    fn envelope_at_root_has_no_warning() {
        let v = json!({"id": 1, "data": {"id": 2}});
        let mut ws = Warnings::new();
        let mut r = Reader::new(&v, "ctx", &mut ws).with_fallback_roots(&["/data"]);
        assert_eq!(r.integer("/id"), Lookup::Known(1));
        assert!(ws.is_empty());
    }

    #[test]
    fn envelope_under_fallback_warns_once() {
        let v = json!({"data": {"id": 2, "name": "n", "deep": {"x": 1}}});
        let mut ws = Warnings::new();
        {
            let mut r = Reader::new(&v, "ctx", &mut ws).with_fallback_roots(&["/data"]);
            for _ in 0..5 {
                assert_eq!(r.integer("/id"), Lookup::Known(2));
            }
            assert_eq!(r.string("/name"), Lookup::Known("n".into()));
            assert_eq!(r.integer("/deep/x"), Lookup::Known(1));
            assert!(r.integer("/other").is_absent());
        }
        let ws: Vec<_> = ws.iter().cloned().collect();
        one_warning(
            &ws,
            "/data",
            "the value at the top level",
            "the value under /data",
        );
    }

    #[test]
    fn envelope_second_fallback_and_per_root_warning() {
        let v = json!({"result": {"a": 1}, "data": {"b": 2}});
        let mut ws = Warnings::new();
        {
            let mut r = Reader::new(&v, "ctx", &mut ws).with_fallback_roots(&["/data", "/result"]);
            assert_eq!(r.integer("/a"), Lookup::Known(1));
            assert_eq!(r.integer("/b"), Lookup::Known(2));
            assert_eq!(r.integer("/a"), Lookup::Known(1));
        }
        assert_eq!(ws.len(), 2);
    }

    #[test]
    fn envelope_found_nowhere_is_absent() {
        let v = json!({"data": {"x": 1}});
        let mut ws = Warnings::new();
        let mut r = Reader::new(&v, "ctx", &mut ws).with_fallback_roots(&["/data", "/result"]);
        assert!(r.integer("/id").is_absent());
        assert!(ws.is_empty());
    }

    #[test]
    fn presence_tells_value_null_and_missing_apart() {
        let v = json!({"a": 1, "n": null, "o": {"k": false, "z": null}, "s": "text", "l": [1, null], "e": {}});
        let mut ws = Warnings::new();
        let r = Reader::new(&v, "ctx", &mut ws);
        assert_eq!(r.presence("/a"), Presence::Present);
        assert_eq!(r.presence("/o/k"), Presence::Present);
        assert_eq!(r.presence("/n"), Presence::Null);
        assert_eq!(r.presence("/o/z"), Presence::Null);
        assert_eq!(r.presence("/nope"), Presence::Missing);
        assert_eq!(r.presence("/nope/deeper"), Presence::Missing);
        assert_eq!(r.presence("/o/nope"), Presence::Missing);
        assert_eq!(r.presence("/l/0"), Presence::Present);
        assert_eq!(r.presence("/l/1"), Presence::Null);
        assert_eq!(r.presence("/l/2"), Presence::Missing);
        assert_eq!(r.presence("/s/x"), Presence::WrongShape);
        assert_eq!(r.presence("/a/x"), Presence::WrongShape);
        assert_eq!(r.presence("/n/x"), Presence::Null);
        assert_eq!(r.presence("/e/x"), Presence::Missing);
        assert_eq!(r.presence(""), Presence::Present);
        assert_eq!(r.presence("no-slash"), Presence::Missing);
        assert!(ws.iter().next().is_none());
        let null_root = Value::Null;
        let r = Reader::new(&null_root, "ctx", &mut ws);
        assert_eq!(r.presence(""), Presence::Null);
        assert_eq!(r.presence("/a"), Presence::Null);
    }

    #[test]
    fn presence_follows_fallback_roots_and_escapes() {
        let v = json!({"data": {"a": 1, "n": null}, "n": 5, "x/y": {"~k": 2}});
        let mut ws = Warnings::new();
        let r = Reader::new(&v, "ctx", &mut ws);
        assert_eq!(r.presence("/a"), Presence::Missing);
        assert_eq!(r.presence("/x~1y/~0k"), Presence::Present);
        let r = Reader::new(&v, "ctx", &mut ws).with_fallback_roots(&["/data", "/gone"]);
        assert_eq!(r.presence("/a"), Presence::Present);
        assert_eq!(r.presence("/b"), Presence::Missing);
        // Found at the real root wins over a null in a fallback.
        assert_eq!(r.presence("/n"), Presence::Present);
        let v2 = json!({"data": {"n": null}});
        let r = Reader::new(&v2, "ctx", &mut ws).with_fallback_roots(&["/data"]);
        assert_eq!(r.presence("/n"), Presence::Null);
        assert!(ws.iter().next().is_none());
    }

    #[test]
    fn selection_picks_the_first_match() {
        let v = json!({"data": [
            {"lang": "en", "id": 1},
            {"lang": "fr", "id": 2},
            {"lang": "fr", "id": 3}
        ]});
        let mut ws = Warnings::new();
        let mut r = Reader::new(&v, "ctx", &mut ws);
        assert_eq!(r.integer("/data/[lang=fr]/id"), Lookup::Known(2));
        assert_eq!(r.string("/data/[lang=en]/lang"), Lookup::Known("en".into()));
        assert_eq!(r.presence("/data/[lang=fr]/id"), Presence::Present);
        assert!(ws.iter().next().is_none());
    }

    #[test]
    fn selection_with_no_match_is_missing() {
        let v = json!({"data": [{"lang": "en"}, "text", 5, null, {"other": "fr"}]});
        let mut ws = Warnings::new();
        let mut r = Reader::new(&v, "ctx", &mut ws);
        assert_eq!(r.string("/data/[lang=FR]/lang"), Lookup::Absent);
        assert_eq!(r.string("/data/[lang=fr]/lang"), Lookup::Absent);
        assert_eq!(r.presence("/data/[lang=fr]/lang"), Presence::Missing);
        assert_eq!(r.presence("/data/[lang=fr]"), Presence::Missing);
        assert!(ws.iter().next().is_none());
    }

    #[test]
    fn a_selection_that_matches_nothing_says_what_was_looked_for_and_where() {
        let v = json!({"data": [{"id": 1}, {"id": "2"}], "top": [{"id": 7}]});
        let mut ws = Warnings::new();
        let r = Reader::new(&v, "ctx", &mut ws);
        assert_eq!(
            r.selection_miss("/data/[id=4242]/name").as_deref(),
            Some("no element of /data has id 4242")
        );
        assert_eq!(r.selection_miss("/data/[id=2]/name"), None);
        assert_eq!(r.selection_miss("/data/0/name"), None);
        assert_eq!(r.selection_miss("/missing/[id=1]"), None);
        assert_eq!(r.selection_miss("/data/[id=1]/x/[k=v]"), None);
        let top = json!([{"id": 1}]);
        let r = Reader::new(&top, "ctx", &mut ws);
        assert_eq!(
            r.selection_miss("/[id=9]").as_deref(),
            Some("no element of the response has id 9")
        );
        let nested = json!({"data": {"rows": [{"id": 1}]}});
        let r = Reader::new(&nested, "ctx", &mut ws).with_fallback_roots(&["/data"]);
        assert_eq!(
            r.selection_miss("/rows/[id=5]").as_deref(),
            Some("no element of /data/rows has id 5")
        );
        assert!(ws.is_empty());
    }

    #[test]
    fn selection_on_an_object_or_scalar_is_wrong_shape() {
        let v = json!({"obj": {"lang": "fr"}, "s": "text", "n": null, "list": []});
        let mut ws = Warnings::new();
        let mut r = Reader::new(&v, "ctx", &mut ws);
        assert_eq!(r.string("/obj/[lang=fr]"), Lookup::Unknown);
        assert_eq!(r.presence("/obj/[lang=fr]"), Presence::WrongShape);
        assert_eq!(r.string("/s/[lang=fr]"), Lookup::Unknown);
        assert_eq!(r.presence("/s/[lang=fr]"), Presence::WrongShape);
        assert_eq!(r.string("/n/[lang=fr]"), Lookup::Absent);
        assert_eq!(r.presence("/n/[lang=fr]"), Presence::Null);
        assert_eq!(r.presence("/list/[lang=fr]"), Presence::Missing);
        let warnings: Vec<_> = ws.iter().cloned().collect();
        assert_eq!(warnings.len(), 2);
        one_warning(&warnings[..1], "/obj", "array", "object");
        one_warning(&warnings[1..], "/s", "array", "string \"text\"");
    }

    #[test]
    fn selection_compares_numbers_booleans_and_strings_as_text() {
        let v = json!({"data": [
            {"k": 5, "v": "number"},
            {"k": true, "v": "bool"},
            {"k": "x", "v": "string"},
            {"k": null, "v": "null"},
            {"k": [1], "v": "array"}
        ]});
        let mut ws = Warnings::new();
        let mut r = Reader::new(&v, "ctx", &mut ws);
        assert_eq!(r.string("/data/[k=5]/v"), Lookup::Known("number".into()));
        assert_eq!(r.string("/data/[k=true]/v"), Lookup::Known("bool".into()));
        assert_eq!(r.string("/data/[k=x]/v"), Lookup::Known("string".into()));
        assert_eq!(r.string("/data/[k=null]/v"), Lookup::Absent);
        assert_eq!(r.string("/data/[k=[1]]/v"), Lookup::Absent);
        assert_eq!(r.string("/data/[k=5.0]/v"), Lookup::Absent);
        let v2 = json!({"data": [{"k": "5", "v": "text five"}]});
        let mut r = Reader::new(&v2, "ctx", &mut ws);
        assert_eq!(r.string("/data/[k=5]/v"), Lookup::Known("text five".into()));
    }

    #[test]
    fn selection_value_can_hold_a_slash_and_a_tilde() {
        let v = json!({"data": [{"path": "a/b", "v": 1}, {"path": "c~d", "v": 2}]});
        let mut ws = Warnings::new();
        let mut r = Reader::new(&v, "ctx", &mut ws);
        assert_eq!(r.integer("/data/[path=a~1b]/v"), Lookup::Known(1));
        assert_eq!(r.integer("/data/[path=c~0d]/v"), Lookup::Known(2));
        assert_eq!(r.presence("/data/[path=a~1b]/v"), Presence::Present);
    }

    #[test]
    fn selection_escapes_apply_to_the_name() {
        let v = json!({"data": [{"a/b": "x", "v": 1}]});
        let mut ws = Warnings::new();
        let mut r = Reader::new(&v, "ctx", &mut ws);
        assert_eq!(r.integer("/data/[a~1b=x]/v"), Lookup::Known(1));
    }

    #[test]
    fn a_malformed_selection_is_a_bad_pointer() {
        let v = json!({"data": [{"lang": "fr"}]});
        for pointer in [
            "/data/[lang=fr",
            "/data/[lang]",
            "/data/[=fr]",
            "/data/[lang=fr]x",
        ] {
            let mut ws = Warnings::new();
            let mut r = Reader::new(&v, "ctx", &mut ws);
            let found = r.string(pointer);
            assert_eq!(found, Lookup::Unknown, "{pointer}");
            assert_eq!(r.presence(pointer), Presence::Missing, "{pointer}");
            assert_eq!(ws.iter().count(), 1, "{pointer}");
        }
    }

    #[test]
    fn selection_can_be_followed_and_repeated() {
        let v = json!({"data": [
            {"lang": "fr", "items": [{"kind": "a", "name": "A1"}, {"kind": "b", "name": "B1"}]},
            {"lang": "en", "items": [{"kind": "b", "name": "B2"}]}
        ]});
        let mut ws = Warnings::new();
        let mut r = Reader::new(&v, "ctx", &mut ws);
        assert_eq!(
            r.string("/data/[lang=fr]/items/[kind=b]/name"),
            Lookup::Known("B1".into())
        );
        assert_eq!(
            r.string("/data/[lang=en]/items/[kind=b]/name"),
            Lookup::Known("B2".into())
        );
        assert_eq!(
            r.string("/data/[lang=en]/items/[kind=a]/name"),
            Lookup::Absent
        );
        assert_eq!(
            r.presence("/data/[lang=en]/items/[kind=a]/name"),
            Presence::Missing
        );
        assert_eq!(
            r.string("/data/[lang=fr]/items/1/name"),
            Lookup::Known("B1".into())
        );
    }

    #[test]
    fn selection_works_under_a_fallback_root() {
        let v = json!({"result": {"data": [{"lang": "fr", "id": 9}]}});
        let mut ws = Warnings::new();
        let mut r = Reader::new(&v, "ctx", &mut ws).with_fallback_roots(&["/result"]);
        assert_eq!(r.integer("/data/[lang=fr]/id"), Lookup::Known(9));
        assert_eq!(r.presence("/data/[lang=fr]/id"), Presence::Present);
    }
}
