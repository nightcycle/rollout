use serde_json::{Value, json};

use super::{Change, OperationChange, OperationSummary, SpecDiff, location_name};
use crate::{AuthSet, Period, RateLimit};

impl SpecDiff {
    /// JSON objects use camelCase keys. Each change has a camelCase `type` tag;
    /// locations and rate-limit periods are lowercase strings. Absent values
    /// are null. Authentication is an object of apiKey/cookie/oauth2 booleans.
    pub fn to_json(&self) -> Value {
        json!({
            "added": self.added.iter().map(summary_json).collect::<Vec<_>>(),
            "removed": self.removed.iter().map(summary_json).collect::<Vec<_>>(),
            "changed": self.changed.iter().map(|op| json!({
                "id": op.id,
                "changes": op.changes.iter().map(change_json).collect::<Vec<_>>()
            })).collect::<Vec<_>>(),
            "textOnly": self.text_only
        })
    }

    /// A compact issue body, with removed operations first and conservative
    /// field-rename hints. Every change occupies exactly one bullet line.
    pub fn to_markdown(&self) -> String {
        if self.is_empty() && self.text_only == 0 {
            return "No differences.".to_owned();
        }
        let mut lines = vec![format!(
            "{} added, {} removed, {} changed, {} with text-only edits.",
            self.added.len(),
            self.removed.len(),
            self.changed.len(),
            self.text_only
        )];
        if !self.removed.is_empty() {
            lines.extend([
                String::new(),
                format!("## Removed ({})", self.removed.len()),
            ]);
            lines.extend(self.removed.iter().map(|op| format!("- {}", code(&op.id))));
        }
        if !self.changed.is_empty() {
            lines.extend([
                String::new(),
                format!("## Changed ({})", self.changed.len()),
            ]);
            for op in &self.changed {
                lines.push(format!("### {}", code(&op.id)));
                let renames = likely_renames(op);
                for (position, change) in op.changes.iter().enumerate() {
                    lines.push(format!("- {}", change_markdown(change)));
                    for (_, before, after) in
                        renames.iter().filter(|(index, _, _)| *index == position)
                    {
                        lines.push(format!(
                            "- Likely rename: {} → {}",
                            code(before),
                            code(after)
                        ));
                    }
                }
            }
        }
        if !self.added.is_empty() {
            lines.extend([String::new(), format!("## Added ({})", self.added.len())]);
            for op in &self.added {
                let auth = if op.auth.api_key {
                    "API key"
                } else if op.auth.is_public() {
                    "public"
                } else if op.auth.cookie && !op.auth.oauth2 {
                    "cookie only"
                } else if op.auth.cookie {
                    "cookie or OAuth 2"
                } else {
                    "OAuth 2"
                };
                let mut line = format!("- {}, {auth}", code(&op.id));
                if let Some(stability) = &op.stability {
                    line.push_str(&format!(", {}", prose(stability)));
                }
                if let Some(summary) = &op.summary {
                    line.push_str(&format!(": {}", prose(summary)));
                }
                lines.push(line);
            }
        }
        lines.join("\n")
    }
}

fn auth_json(auth: AuthSet) -> Value {
    json!({ "apiKey": auth.api_key, "cookie": auth.cookie, "oauth2": auth.oauth2 })
}

fn period_name(period: Period) -> &'static str {
    match period {
        Period::Second => "second",
        Period::Minute => "minute",
        Period::Hour => "hour",
        Period::Day => "day",
    }
}

fn rate_json(limit: &Option<RateLimit>) -> Value {
    limit
        .map(|limit| json!({ "max": limit.max, "period": period_name(limit.period) }))
        .unwrap_or(Value::Null)
}

fn summary_json(op: &OperationSummary) -> Value {
    json!({ "id": op.id, "auth": auth_json(op.auth), "stability": op.stability, "summary": op.summary })
}

fn change_json(change: &Change) -> Value {
    match change {
        Change::Auth { before, after } => {
            json!({ "type": "auth", "before": auth_json(*before), "after": auth_json(*after) })
        }
        Change::TransportAdded { base_url, path } => {
            json!({ "type": "transportAdded", "baseUrl": base_url, "path": path })
        }
        Change::TransportRemoved { base_url, path } => {
            json!({ "type": "transportRemoved", "baseUrl": base_url, "path": path })
        }
        Change::Stability { before, after } => {
            json!({ "type": "stability", "before": before, "after": after })
        }
        Change::Deprecated { date, note } => {
            json!({ "type": "deprecated", "date": date, "note": note })
        }
        Change::Undeprecated => json!({ "type": "undeprecated" }),
        Change::ParameterAdded {
            name,
            location,
            required,
        } => {
            json!({ "type": "parameterAdded", "name": name, "location": location_name(*location), "required": required })
        }
        Change::ParameterRemoved { name, location } => {
            json!({ "type": "parameterRemoved", "name": name, "location": location_name(*location) })
        }
        Change::ParameterRequiredChanged {
            name,
            location,
            required,
        } => {
            json!({ "type": "parameterRequiredChanged", "name": name, "location": location_name(*location), "required": required })
        }
        Change::RequestFieldAdded { field, kind } => {
            json!({ "type": "requestFieldAdded", "field": field, "kind": kind })
        }
        Change::RequestFieldRemoved { field, kind } => {
            json!({ "type": "requestFieldRemoved", "field": field, "kind": kind })
        }
        Change::RequestFieldRetyped {
            field,
            before,
            after,
        } => {
            json!({ "type": "requestFieldRetyped", "field": field, "before": before, "after": after })
        }
        Change::ResponseFieldAdded { field, kind } => {
            json!({ "type": "responseFieldAdded", "field": field, "kind": kind })
        }
        Change::ResponseFieldRemoved { field, kind } => {
            json!({ "type": "responseFieldRemoved", "field": field, "kind": kind })
        }
        Change::ResponseFieldRetyped {
            field,
            before,
            after,
        } => {
            json!({ "type": "responseFieldRetyped", "field": field, "before": before, "after": after })
        }
        Change::Scopes { before, after } => {
            json!({ "type": "scopes", "before": before, "after": after })
        }
        Change::RateLimit { before, after } => {
            json!({ "type": "rateLimit", "before": rate_json(before), "after": rate_json(after) })
        }
    }
}

fn change_markdown(change: &Change) -> String {
    match change {
        Change::Auth { before, after } => auth_markdown(*before, *after),
        Change::TransportAdded { base_url, path } => {
            format!("Transport added: {} {}", code(base_url), code(path))
        }
        Change::TransportRemoved { base_url, path } => {
            format!("Transport removed: {} {}", code(base_url), code(path))
        }
        Change::Stability { before, after } => {
            format!("Stability: {} → {}", optional(before), optional(after))
        }
        Change::Deprecated { date, note } => {
            let mut line = "Deprecated".to_owned();
            if let Some(date) = date {
                line.push_str(&format!(" ({})", prose(date)));
            }
            if let Some(note) = note {
                line.push_str(&format!(": {}", prose(note)));
            }
            line
        }
        Change::Undeprecated => "No longer deprecated".to_owned(),
        Change::ParameterAdded {
            name,
            location,
            required,
        } => format!(
            "Parameter added: {} ({}, {})",
            code(name),
            location_name(*location),
            requirement(*required)
        ),
        Change::ParameterRemoved { name, location } => format!(
            "Parameter removed: {} ({})",
            code(name),
            location_name(*location)
        ),
        Change::ParameterRequiredChanged {
            name,
            location,
            required,
        } => format!(
            "Parameter now {}: {} ({})",
            requirement(*required),
            code(name),
            location_name(*location)
        ),
        Change::RequestFieldAdded { field, kind } => {
            format!("Request field added: {} ({})", code(field), prose(kind))
        }
        Change::RequestFieldRemoved { field, kind } => {
            format!("Request field removed: {} ({})", code(field), prose(kind))
        }
        Change::RequestFieldRetyped {
            field,
            before,
            after,
        } => format!(
            "Request field retyped: {} ({} → {})",
            code(field),
            prose(before),
            prose(after)
        ),
        Change::ResponseFieldAdded { field, kind } => {
            format!("Response field added: {} ({})", code(field), prose(kind))
        }
        Change::ResponseFieldRemoved { field, kind } => {
            format!("Response field removed: {} ({})", code(field), prose(kind))
        }
        Change::ResponseFieldRetyped {
            field,
            before,
            after,
        } => format!(
            "Response field retyped: {} ({} → {})",
            code(field),
            prose(before),
            prose(after)
        ),
        Change::Scopes { before, after } => {
            format!("Scopes: {} → {}", scopes(before), scopes(after))
        }
        Change::RateLimit { before, after } => format!(
            "Rate limit: {} → {}",
            rate_markdown(before),
            rate_markdown(after)
        ),
    }
}

fn requirement(required: bool) -> &'static str {
    if required { "required" } else { "optional" }
}

fn optional(value: &Option<String>) -> String {
    value
        .as_deref()
        .map(prose)
        .unwrap_or_else(|| "none".to_owned())
}

fn scopes(values: &[String]) -> String {
    if values.is_empty() {
        "none".to_owned()
    } else {
        values
            .iter()
            .map(|value| code(value))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn rate_markdown(limit: &Option<RateLimit>) -> String {
    limit
        .map(|limit| format!("{}/{}", limit.max, period_name(limit.period)))
        .unwrap_or_else(|| "none".to_owned())
}

fn auth_markdown(before: AuthSet, after: AuthSet) -> String {
    let mut parts = Vec::new();
    for (had, has, name) in [
        (before.api_key, after.api_key, "an API key"),
        (before.cookie, after.cookie, "the cookie"),
        (before.oauth2, after.oauth2, "OAuth 2"),
    ] {
        if !had && has {
            parts.push(format!("Now accepts {name}"));
        }
        if had && !has {
            parts.push(format!("No longer accepts {name}"));
        }
    }
    if !before.is_public() && after.is_public() {
        parts.push("Now public".to_owned());
    }
    if before.is_public() && !after.is_public() {
        parts.push("No longer public".to_owned());
    }
    parts.join("; ")
}

fn likely_renames(op: &OperationChange) -> Vec<(usize, &str, &str)> {
    let mut result = Vec::new();
    for response in [false, true] {
        let mut added = Vec::new();
        let mut removed = Vec::new();
        for (index, change) in op.changes.iter().enumerate() {
            match change {
                Change::RequestFieldAdded { field, kind } if !response => {
                    added.push((index, field, kind))
                }
                Change::RequestFieldRemoved { field, kind } if !response => {
                    removed.push((index, field, kind))
                }
                Change::ResponseFieldAdded { field, kind } if response => {
                    added.push((index, field, kind))
                }
                Change::ResponseFieldRemoved { field, kind } if response => {
                    removed.push((index, field, kind))
                }
                _ => {}
            }
        }
        if let ([(add_index, after, add_kind)], [(remove_index, before, remove_kind)]) =
            (added.as_slice(), removed.as_slice())
            && add_kind == remove_kind
            && before.rsplit_once('/').map(|(parent, _)| parent)
                == after.rsplit_once('/').map(|(parent, _)| parent)
        {
            result.push((
                (*add_index).max(*remove_index),
                before.as_str(),
                after.as_str(),
            ));
        }
    }
    result
}

fn one_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn prose(value: &str) -> String {
    let mut result = String::new();
    for character in one_line(value).chars() {
        if matches!(character, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>') {
            result.push('\\');
        }
        result.push(character);
    }
    result
}

fn code(value: &str) -> String {
    let value = one_line(value);
    let ticks = value
        .split(|character| character != '`')
        .map(str::len)
        .max()
        .unwrap_or(0)
        + 1;
    let fence = "`".repeat(ticks);
    if value.starts_with('`') || value.ends_with('`') {
        format!("{fence} {value} {fence}")
    } else {
        format!("{fence}{value}{fence}")
    }
}
