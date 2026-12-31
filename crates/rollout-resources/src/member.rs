//! `$id` as a pointer segment: the member of an object whose key is the item's own ID ("Reading a
//! member of a map" in `docs/13`).
//!
//! The reader of responses takes a segment of digits for a position in a list, so it cannot name
//! an object's member by a key made of digits, which a place's ID is. A pointer with this segment
//! is therefore read in two parts: the object is found by the pointer before the segment, the member
//! by the ID, and the rest of the pointer is read below the member.

use rbx_web::lenient::{Lookup, Presence, Reader, Warning, Warnings};
use serde_json::Value;

/// The segment that stands for the item's ID.
pub(crate) const ID_SEGMENT: &str = "$id";

/// A pointer split at its `$id` segment: the pointer to the object that holds the member (empty for
/// the response itself), and the pointer below the member (empty when the member itself is read).
/// `None` when the pointer has no such segment. Only a segment that is exactly `$id` counts.
pub(crate) fn split_id_segment(pointer: &str) -> Option<(&str, &str)> {
    pointer.match_indices("/$id").find_map(|(at, found)| {
        let rest = &pointer[at + found.len()..];
        (rest.is_empty() || rest.starts_with('/')).then(|| (&pointer[..at], rest))
    })
}

/// How many segments of the pointer are exactly `$id`.
pub(crate) fn id_segments(pointer: &str) -> usize {
    pointer
        .split('/')
        .skip(1)
        .filter(|segment| *segment == ID_SEGMENT)
        .count()
}

/// A key as a pointer segment.
pub(crate) fn escape_key(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// Where the walk to the member the ID names ended.
pub(crate) enum Walked<'v> {
    /// The member.
    Member(&'v Value),
    /// The object, or a step on the way to it, is null, or the member is: the field is not set.
    Null,
    /// A step on the way to the object, or the member, is not there.
    Missing,
    /// A step on the way to the object, or the object itself, is not what the pointer needs. A
    /// warning says which.
    WrongShape,
}

/// What a value is, as the reader of responses says it in a warning.
fn describe(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => format!("boolean {b}"),
        Value::Number(n) => format!("number {n}"),
        Value::String(s) => {
            let short: String = s.chars().take(60).collect();
            let more = if short.len() < s.len() { "..." } else { "" };
            format!("string \"{short}{more}\"")
        }
        Value::Array(_) => "array".to_owned(),
        Value::Object(_) => "object".to_owned(),
    }
}

/// Walk `before` (a pointer the reader of responses understands, so a selection step may be in it)
/// to the object that holds the member, and take the member named `id`. What is wrong on the way is
/// said in `warnings`, as the reader says it.
pub(crate) fn walk_to_member<'v>(
    root: &'v Value,
    before: &str,
    id: &str,
    context: &str,
    warnings: &mut Warnings,
) -> Walked<'v> {
    let holder: &'v Value = if before.is_empty() {
        root
    } else {
        let mut reader = Reader::new(root, context, warnings);
        match reader.value(before) {
            Lookup::Known(holder) => holder,
            Lookup::Absent => {
                return match reader.presence(before) {
                    Presence::Null => Walked::Null,
                    _ => Walked::Missing,
                };
            }
            Lookup::Unknown => return Walked::WrongShape,
        }
    };
    match holder {
        Value::Object(members) => match members.get(id) {
            None => Walked::Missing,
            Some(Value::Null) => Walked::Null,
            Some(member) => Walked::Member(member),
        },
        Value::Null => Walked::Null,
        other => {
            warnings.push(Warning {
                context: context.to_owned(),
                pointer: before.to_owned(),
                expected: "object".to_owned(),
                found: describe(other),
            });
            Walked::WrongShape
        }
    }
}

/// Read below the member the ID names. `read` is given a reader over the member and the pointer
/// below it. The warnings it records name the whole pointer, with the member's key in place of the
/// segment, so that a warning says where the value was.
pub(crate) fn read_below<T>(
    member: &Value,
    (before, after): (&str, &str),
    id: &str,
    context: &str,
    warnings: &mut Warnings,
    read: impl FnOnce(&mut Reader<'_, '_>, &str) -> Lookup<T>,
) -> Lookup<T> {
    let mut scratch = Warnings::new();
    let lookup = {
        let mut reader = Reader::new(member, context, &mut scratch);
        read(&mut reader, after)
    };
    let prefix = format!("{before}/{}", escape_key(id));
    for warning in scratch.iter() {
        warnings.push(Warning {
            context: warning.context.clone(),
            pointer: format!("{prefix}{}", warning.pointer),
            expected: warning.expected.clone(),
            found: warning.found.clone(),
        });
    }
    lookup
}

/// What is at a pointer with a `$id` segment, before any typing, following the rules of
/// `Reader::presence`: the member below the object, then what is below the member.
pub(crate) fn presence_at(
    root: &Value,
    (before, after): (&str, &str),
    id: &str,
    context: &str,
) -> Presence {
    let mut scratch = Warnings::new();
    match walk_to_member(root, before, id, context, &mut scratch) {
        Walked::Member(member) => Reader::new(member, context, &mut scratch).presence(after),
        Walked::Null => Presence::Null,
        Walked::Missing => Presence::Missing,
        Walked::WrongShape => Presence::WrongShape,
    }
}

/// Whether the object that holds the member is there, as an object, and has no member named `id`.
pub(crate) fn holder_lacks(root: &Value, before: &str, id: &str) -> bool {
    let mut scratch = Warnings::new();
    let holder = if before.is_empty() {
        Some(root)
    } else {
        Reader::new(root, "member", &mut scratch)
            .value(before)
            .known()
    };
    matches!(holder, Some(Value::Object(members)) if !members.contains_key(id))
}

/// The segment that stands for the one member of an object, whatever its key (`wait.operation`:
/// "Waiting for an operation" in `docs/13`).
pub(crate) const ONLY_SEGMENT: &str = "$only";

/// A pointer split at its first segment that is exactly `segment`: the pointer to the object that
/// holds the member (empty for the document itself), and the pointer below the member (empty when
/// the member itself is read). `None` when the pointer has no such segment.
pub(crate) fn split_segment<'p>(pointer: &'p str, segment: &str) -> Option<(&'p str, &'p str)> {
    let marker = format!("/{segment}");
    pointer.match_indices(&marker).find_map(|(at, found)| {
        let rest = &pointer[at + found.len()..];
        (rest.is_empty() || rest.starts_with('/')).then(|| (&pointer[..at], rest))
    })
}

/// How many segments of the pointer are exactly `segment`.
pub(crate) fn count_segments(pointer: &str, segment: &str) -> usize {
    pointer
        .split('/')
        .skip(1)
        .filter(|found| *found == segment)
        .count()
}

/// What a read through a member of an object found ([`through_member`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Through<'v> {
    /// The value at the end of the pointer.
    Found(&'v Value),
    /// The object that holds the member is not there (or is null), has no such member, or the
    /// pointer below the member reaches nothing.
    Missing,
    /// What the pointer reaches before the member is not an object.
    NotAnObject,
    /// The segment is `$only` and the object has this many members instead of one.
    Members(usize),
}

/// Read a pointer in which one segment names a member of an object that the caller knows: `$id`
/// with the key `Some(id)`, or `$only` with `None`, which takes the object's one member, whatever
/// its key. Anything else of the pointer is read as RFC 6901 reads it, a segment of digits being a
/// key in an object. `segment` is `$id` or `$only`.
pub fn through_member<'v>(
    root: &'v Value,
    pointer: &str,
    segment: &str,
    key: Option<&str>,
) -> Through<'v> {
    let Some((before, after)) = split_segment(pointer, segment) else {
        return match root.pointer(pointer) {
            Some(found) => Through::Found(found),
            None => Through::Missing,
        };
    };
    let holder = if before.is_empty() {
        Some(root)
    } else {
        root.pointer(before)
    };
    let members = match holder {
        None | Some(Value::Null) => return Through::Missing,
        Some(Value::Object(members)) => members,
        Some(_) => return Through::NotAnObject,
    };
    let member = match key {
        Some(key) => match members.get(key) {
            Some(member) => member,
            None => return Through::Missing,
        },
        None => {
            let mut all = members.values();
            match (all.next(), all.next()) {
                (Some(only), None) => only,
                (None, _) => return Through::Members(0),
                (Some(_), Some(_)) => return Through::Members(members.len()),
            }
        }
    };
    if after.is_empty() {
        return Through::Found(member);
    }
    match member.pointer(after) {
        Some(found) => Through::Found(found),
        None => Through::Missing,
    }
}

/// The member of the object at `map` (a pointer, empty for the document itself) that the key names:
/// `None` when the object, or the member, is not there, or the member is null.
pub fn member_of<'v>(root: &'v Value, map: &str, key: &str) -> Option<&'v Value> {
    let holder = if map.is_empty() {
        root
    } else {
        root.pointer(map)?
    };
    holder
        .as_object()?
        .get(key)
        .filter(|member| !member.is_null())
}
