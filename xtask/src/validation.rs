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
