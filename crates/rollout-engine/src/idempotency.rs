//! The key a create carries for `$idempotency` ("A key bound to the request" in `docs/13`).
//!
//! Roblox deduplicates a create by a UUID the caller makes up: the same key and body gives the
//! original item back, and a changed body under the same key is ignored. So the key must follow
//! the request. It is made from the experience, the address of the resource and the body the
//! create sends (without the field the key fills), hashed with SHA-256 and cut to the 128 bits of a
//! UUID. The same request gives the same key whoever sends it and whenever, so a create sent
//! again, by a retry or by a rerun after the answer was lost, is one item; a changed body gives a
//! new key, and so a new item.

use rollout_resources::{WriteBody, WriteCall};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Said at the start of what is hashed, so that nothing else's hash of the same bytes is this one.
const DOMAIN: &[u8] = b"rollout idempotency key v1\0";

/// The UUID for a create of `address` in `experience` whose body is `body`. `pointer` is the field
/// the key fills: it is left out of what is hashed, whether the body has it empty or not at all.
///
/// The text is a UUID of version 8, which is the version for a key made by the sender, with the
/// variant bits of RFC 9562.
pub(crate) fn key(experience: &str, address: &str, body: &Value, pointer: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(DOMAIN);
    // Each part is preceded by its length, so that no two requests hash the same bytes.
    for part in [experience, address] {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    let mut text = String::new();
    canonical(&without_field(body, pointer), &mut text);
    hasher.update(text.as_bytes());
    let digest = hasher.finalize();

    let mut bytes = [0u8; 16];
    for (slot, byte) in bytes.iter_mut().zip(digest.iter()) {
        *slot = *byte;
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        hex[0..4].concat(),
        hex[4..6].concat(),
        hex[6..8].concat(),
        hex[8..10].concat(),
        hex[10..16].concat()
    )
}

/// Make the key for a create call that has a place for one, and put it there. A call with no such
/// place is left as it is.
pub(crate) fn fill(call: &mut WriteCall, experience: &str, address: &str) -> Result<(), String> {
    let Some(pointer) = call.idempotency.clone() else {
        return Ok(());
    };
    let WriteBody::Json(body) = &call.body else {
        return Err(format!(
            "the body of `{}` is not JSON, so it has no field for an idempotency key",
            call.op
        ));
    };
    let made = key(experience, address, body, &pointer);
    call.set_idempotency_key(&made)
}

/// The body as it is hashed: a copy without the member at `pointer`.
fn without_field(body: &Value, pointer: &str) -> Value {
    let mut copy = body.clone();
    let Some((parent, last)) = pointer.rsplit_once('/') else {
        return copy;
    };
    let member = last.replace("~1", "/").replace("~0", "~");
    if let Some(Value::Object(map)) = copy.pointer_mut(parent) {
        map.remove(&member);
    }
    copy
}

/// Compact JSON with the members of every map in the order of their names. Two bodies that hold the
/// same things are the same text, whatever order a map's members were written in; a list is
/// ordered, and keeps its order.
fn canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut members: Vec<(&String, &Value)> = map.iter().collect();
            members.sort_by(|a, b| a.0.cmp(b.0));
            out.push('{');
            for (index, (name, member)) in members.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(name.clone()).to_string());
                out.push(':');
                canonical(member, out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}
