//! Validation shared by the offline watcher commands.

use std::collections::BTreeMap;

use crate::USAGE;

pub(crate) fn usage(message: &str) -> String {
    format!("{message}\n\n{USAGE}")
}

pub(crate) fn options<'a>(
    args: &'a [String],
    allowed: &[&str],
) -> Result<BTreeMap<&'a str, &'a str>, String> {
    if !args.len().is_multiple_of(2) {
        return Err(usage("Every option needs a value."));
    }
    let mut options = BTreeMap::new();
    for pair in args.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = pair[1].as_str();
        if !allowed.contains(&flag) || value.is_empty() || value.starts_with("--") {
            return Err(usage(&format!("Invalid option or value: {flag:?}.")));
        }
        if options.insert(flag, value).is_some() {
            return Err(usage(&format!("Repeated option: {flag}.")));
        }
    }
    Ok(options)
}

pub(crate) fn required<'a>(
    options: &BTreeMap<&str, &'a str>,
    name: &str,
) -> Result<&'a str, String> {
    options
        .get(name)
        .copied()
        .ok_or_else(|| usage(&format!("Missing required option: {name}.")))
}

pub(crate) fn path(value: &str) -> Result<(), String> {
    if value.is_empty() || value.starts_with('-') {
        Err(usage("Expected a file or directory path."))
    } else {
        Ok(())
    }
}

pub(crate) fn commit(value: &str) -> Result<(), String> {
    if (7..=40).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(usage("Commits must be 7 to 40 hexadecimal characters."))
    }
}

pub(crate) fn date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if !matches!(bytes, [_, _, _, _, b'-', _, _, b'-', _, _]) {
        return false;
    }
    let (Some(year), Some(month), Some(day)) = (
        decimal(&bytes[..4]),
        decimal(&bytes[5..7]),
        decimal(&bytes[8..]),
    ) else {
        return false;
    };
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

// RFC 3339's numeric grammar, including fractions, numeric offsets, and its
// permitted lower-case t/z. Leap-second announcements are not checked offline.
pub(crate) fn timestamp(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() < 20 || !value.is_ascii() || !date(&value[..10]) {
        return false;
    }
    if !matches!(bytes[10], b'T' | b't') || bytes[13] != b':' || bytes[16] != b':' {
        return false;
    }
    if !bounded(&bytes[11..13], 23) || !bounded(&bytes[14..16], 59) || !bounded(&bytes[17..19], 60)
    {
        return false;
    }
    let mut zone = &bytes[19..];
    if zone.first() == Some(&b'.') {
        let digits = zone[1..].iter().take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 {
            return false;
        }
        zone = &zone[digits + 1..];
    }
    match zone {
        [b'Z' | b'z'] => true,
        [b'+' | b'-', _, _, b':', _, _] => bounded(&zone[1..3], 23) && bounded(&zone[4..6], 59),
        _ => false,
    }
}

fn bounded(bytes: &[u8], maximum: u32) -> bool {
    decimal(bytes).is_some_and(|value| value <= maximum)
}

fn decimal(bytes: &[u8]) -> Option<u32> {
    bytes.iter().try_fold(0_u32, |value, byte| {
        if byte.is_ascii_digit() {
            value.checked_mul(10)?.checked_add(u32::from(byte - b'0'))
        } else {
            None
        }
    })
}
