use crate::{collapse_whitespace, truncate_chars};
use serde_json::{Map, Value};
use std::fmt;

const EXCERPT_CHARS: usize = 300;
const JSON_EXCERPT_CHARS: usize = 120;
const MESSAGE_CHARS: usize = 500;

/// What could be made of an error response body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorInfo {
    /// Never empty.
    pub message: String,
    pub code: Option<String>,
    /// The first 300 characters of the body, whitespace collapsed.
    pub excerpt: String,
}

/// Why a body that should have been JSON was not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyProblem {
    Empty,
    Html { title: Option<String> },
    InvalidJson { detail: String, excerpt: String },
}

impl fmt::Display for BodyProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BodyProblem::Empty => write!(f, "empty response body"),
            BodyProblem::Html { title: Some(t) } => {
                write!(f, "expected JSON but got an HTML page titled \"{t}\"")
            }
            BodyProblem::Html { title: None } => write!(f, "expected JSON but got an HTML page"),
            BodyProblem::InvalidJson { detail, excerpt } => {
                write!(f, "invalid JSON ({detail}); body starts: {excerpt}")
            }
        }
    }
}

impl std::error::Error for BodyProblem {}

fn is_html_type(content_type: Option<&str>) -> bool {
    content_type.is_some_and(|c| c.to_ascii_lowercase().contains("html"))
}

/// Text between `<title>` and `</title>`, if any and non-empty.
fn html_title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let open = lower.find("<title")?;
    let after_open = open + lower.get(open..)?.find('>')? + 1;
    let close = after_open + lower.get(after_open..)?.find("</title")?;
    let raw = html.get(after_open..close)?;
    let text = collapse_whitespace(&decode_entities(raw));
    (!text.is_empty()).then_some(text)
}

fn decode_entities(text: &str) -> String {
    text.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    collapse_whitespace(&decode_entities(&out))
}

fn parse_body_text(text: &str) -> Result<Value, serde_json::Error> {
    serde_json::from_str(text)
}

/// Case-insensitive key lookup.
fn get_ci<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    map.get(key).or_else(|| {
        map.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    })
}

fn text_of(value: &Value) -> Option<String> {
    let text = match value {
        Value::String(s) => s.trim().to_string(),
        _ => return None,
    };
    (!text.is_empty()).then(|| truncate_chars(&text, MESSAGE_CHARS))
}

fn code_of(map: &Map<String, Value>) -> Option<String> {
    for key in ["code", "errorCode"] {
        match get_ci(map, key) {
            Some(Value::String(s)) if !s.trim().is_empty() => return Some(s.trim().to_string()),
            Some(Value::Number(n)) => return Some(n.to_string()),
            _ => {}
        }
    }
    None
}

/// A message from the direct keys of one object, with a code from the same place. `title` is not
/// one of them: in a problem body (RFC 7807) it is the status's generic name, such as
/// "Forbidden", and the specific message is in `detail` or in `errors`. See [`title_message`].
fn direct_message(map: &Map<String, Value>) -> Option<(String, Option<String>)> {
    for key in ["message", "detail", "errorMessage", "error"] {
        match get_ci(map, key) {
            Some(Value::String(s)) => {
                if let Some(t) = text_of(&Value::String(s.clone())) {
                    return Some((t, code_of(map)));
                }
            }
            Some(Value::Object(inner)) if key == "error" => {
                if let Some(m) = get_ci(inner, "message").and_then(text_of) {
                    return Some((m, code_of(inner).or_else(|| code_of(map))));
                }
            }
            _ => {}
        }
    }
    None
}

/// The `title` of one object, the last resort for its message.
fn title_message(map: &Map<String, Value>) -> Option<(String, Option<String>)> {
    get_ci(map, "title")
        .and_then(text_of)
        .map(|title| (title, code_of(map)))
}

fn entry_message(entry: &Value) -> Option<(String, Option<String>)> {
    match entry {
        Value::String(_) => text_of(entry).map(|m| (m, None)),
        Value::Object(map) => direct_message(map).or_else(|| title_message(map)),
        _ => None,
    }
}

fn json_message(value: &Value) -> Option<(String, Option<String>)> {
    match value {
        Value::String(_) => text_of(value).map(|m| (m, None)),
        Value::Object(map) => {
            // A problem body may carry its code only in its `errors` entries.
            let first_entry_code = || match get_ci(map, "errors") {
                Some(Value::Array(entries)) => entries.iter().find_map(|entry| match entry {
                    Value::Object(inner) => code_of(inner),
                    _ => None,
                }),
                _ => None,
            };
            let top_code = code_of(map);
            if let Some((m, code)) = direct_message(map) {
                return Some((m, code.or(top_code).or_else(first_entry_code)));
            }
            if let Some(Value::Array(entries)) = get_ci(map, "errors") {
                for entry in entries {
                    if let Some((m, code)) = entry_message(entry) {
                        return Some((m, code.or(top_code)));
                    }
                }
            }
            title_message(map).map(|(m, code)| (m, code.or(top_code)))
        }
        Value::Array(entries) => entries.iter().find_map(entry_message),
        _ => None,
    }
}

/// Make sense of an error response body of unknown shape. Never fails.
pub fn decode_error_body(content_type: Option<&str>, body: &[u8]) -> ErrorInfo {
    let text = String::from_utf8_lossy(body);
    let excerpt = truncate_chars(&collapse_whitespace(&text), EXCERPT_CHARS);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return ErrorInfo {
            message: "empty response body".to_string(),
            code: None,
            excerpt,
        };
    }
    let looks_html = is_html_type(content_type) || trimmed.starts_with('<');
    let parsed = if looks_html {
        None
    } else {
        parse_body_text(trimmed).ok()
    };
    if let Some((message, code)) = parsed.as_ref().and_then(json_message) {
        return ErrorInfo {
            message,
            code,
            excerpt,
        };
    }
    let message = if looks_html {
        html_title(trimmed).unwrap_or_else(|| strip_tags(trimmed))
    } else {
        collapse_whitespace(trimmed)
    };
    let message = truncate_chars(&message, MESSAGE_CHARS);
    let message = if message.trim().is_empty() {
        excerpt.clone()
    } else {
        message
    };
    ErrorInfo {
        message: if message.is_empty() {
            "unreadable response body".to_string()
        } else {
            message
        },
        code: None,
        excerpt,
    }
}

/// Parse a body that should be JSON, or say why it was not.
pub fn parse_json_body(content_type: Option<&str>, body: &[u8]) -> Result<Value, BodyProblem> {
    let text = String::from_utf8_lossy(body);
    let trimmed = text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if trimmed.is_empty() {
        return Err(BodyProblem::Empty);
    }
    if is_html_type(content_type) || trimmed.starts_with('<') {
        return Err(BodyProblem::Html {
            title: html_title(trimmed),
        });
    }
    parse_body_text(trimmed).map_err(|e| BodyProblem::InvalidJson {
        detail: e.to_string(),
        excerpt: truncate_chars(&collapse_whitespace(&text), JSON_EXCERPT_CHARS),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(ct: Option<&str>, body: &str) -> ErrorInfo {
        decode_error_body(ct, body.as_bytes())
    }

    #[test]
    fn message_keys_in_any_case() {
        for (body, want) in [
            (r#"{"message":"a"}"#, "a"),
            (r#"{"Message":"b"}"#, "b"),
            (r#"{"title":"c"}"#, "c"),
            (r#"{"Title":"d"}"#, "d"),
            (r#"{"detail":"e"}"#, "e"),
            (r#"{"errorMessage":"f"}"#, "f"),
            (r#"{"ERRORMESSAGE":"g"}"#, "g"),
            (r#"{"error":"h"}"#, "h"),
            (r#"{"error":{"message":"i","code":"X1"}}"#, "i"),
        ] {
            assert_eq!(info(Some("application/json"), body).message, want, "{body}");
        }
        assert_eq!(
            info(None, r#"{"error":{"Message":"i","code":"X1"}}"#)
                .code
                .as_deref(),
            Some("X1")
        );
    }

    /// A problem body in the shape of RFC 7807, as Roblox's ads API answers: `title` is the
    /// status's generic name, and `detail` and the entries of `errors` say what is wrong. Seen
    /// live on 2026-12-01: `{"title":"Forbidden","status":403,"detail":"No ad account is
    /// associated with this user.","errors":[{"code":"PERMISSION_DENIED","message":"No ad
    /// account is associated with this user.","reason":"BILLING_ACCOUNT_REQUIRED"}]}` was
    /// reported as "Forbidden".
    #[test]
    fn a_generic_title_gives_way_to_the_detail_and_to_the_errors() {
        let live = r#"{"title":"Forbidden","status":403,"detail":"No ad account is associated with this user.","errors":[{"code":"PERMISSION_DENIED","message":"No ad account is associated with this user.","reason":"BILLING_ACCOUNT_REQUIRED"}]}"#;
        let i = info(Some("application/problem+json"), live);
        assert_eq!(i.message, "No ad account is associated with this user.");
        assert_eq!(i.code.as_deref(), Some("PERMISSION_DENIED"));
        // Without a detail, the first entry of `errors` with a message is the message.
        let i = info(
            None,
            r#"{"title":"Bad Request","errors":[{"code":"X","message":"name is too long"}]}"#,
        );
        assert_eq!(i.message, "name is too long");
        // A title alone is still the message.
        assert_eq!(info(None, r#"{"title":"Forbidden"}"#).message, "Forbidden");
    }

    #[test]
    fn errors_array_of_objects_first_usable() {
        let i = info(
            None,
            r#"{"errors":[{"code":0},{"code":5,"message":"bad"},{"message":"later"}]}"#,
        );
        assert_eq!(i.message, "bad");
        assert_eq!(i.code.as_deref(), Some("5"));
        let i = info(None, r#"{"Errors":[{"Message":"cap"}]}"#);
        assert_eq!(i.message, "cap");
        assert_eq!(i.code, None);
    }

    #[test]
    fn errors_array_of_strings() {
        let i = info(None, r#"{"errors":["", "first real", "second"]}"#);
        assert_eq!(i.message, "first real");
    }

    #[test]
    fn code_at_top_level_and_variants() {
        let i = info(None, r#"{"message":"m","code":"Forbidden"}"#);
        assert_eq!(i.code.as_deref(), Some("Forbidden"));
        let i = info(None, r#"{"message":"m","errorCode":17}"#);
        assert_eq!(i.code.as_deref(), Some("17"));
        let i = info(None, r#"{"code":9,"errors":[{"message":"m"}]}"#);
        assert_eq!(i.code.as_deref(), Some("9"));
        let i = info(
            None,
            r#"{"code":9,"errors":[{"message":"m","code":"inner"}]}"#,
        );
        assert_eq!(i.code.as_deref(), Some("inner"));
    }

    #[test]
    fn html_with_title() {
        let i = info(
            Some("text/html"),
            "<html><HEAD><Title>\n 502 Bad Gateway &amp; more </Title></HEAD><body>x</body></html>",
        );
        assert_eq!(i.message, "502 Bad Gateway & more");
        assert_eq!(i.code, None);
    }

    #[test]
    fn html_without_title_strips_tags() {
        let i = info(
            None,
            "<html><body><h1>Too  many</h1><p>requests</p></body></html>",
        );
        assert_eq!(i.message, "Too many requests");
    }

    #[test]
    fn html_with_nothing_still_has_message() {
        let i = info(Some("text/html"), "<html><body></body></html>");
        assert!(!i.message.is_empty());
    }

    #[test]
    fn plain_text() {
        let i = info(Some("text/plain"), "  Service\n  unavailable \n");
        assert_eq!(i.message, "Service unavailable");
        assert_eq!(i.excerpt, "Service unavailable");
    }

    #[test]
    fn empty_body() {
        for body in ["", "   \n"] {
            let i = info(None, body);
            assert_eq!(i.message, "empty response body");
            assert_eq!(i.excerpt, "");
        }
    }

    #[test]
    fn non_utf8_bytes() {
        let i = decode_error_body(None, &[0xff, 0xfe, b'o', b'k', 0x80]);
        assert!(!i.message.is_empty());
        assert!(i.message.contains("ok"));
    }

    #[test]
    fn json_without_known_message_falls_back_to_text() {
        let i = info(None, r#"{"foo": 1}"#);
        assert_eq!(i.message, r#"{"foo": 1}"#);
        let i = info(None, "[1,2]");
        assert_eq!(i.message, "[1,2]");
        let i = info(None, r#""just a string""#);
        assert_eq!(i.message, "just a string");
    }

    #[test]
    fn deeply_nested_body() {
        let body = format!("{}1{}", "[".repeat(5000), "]".repeat(5000));
        let i = info(None, &body);
        assert!(!i.message.is_empty());
        let body = format!("{}{}", r#"{"a":"#.repeat(5000), "}".repeat(5000));
        let i = info(None, &body);
        assert!(!i.message.is_empty());
        assert!(parse_json_body(None, body.as_bytes()).is_err());
    }

    #[test]
    fn very_long_body() {
        let body = format!("{{\"message\":\"{}\"}}", "é".repeat(100_000));
        let i = info(None, &body);
        assert_eq!(i.excerpt.chars().count(), 300);
        assert_eq!(i.message.chars().count(), 500);
        let text = "word ".repeat(100_000);
        let i = info(None, &text);
        assert_eq!(i.excerpt.chars().count(), 300);
        assert!(!i.message.is_empty());
    }

    #[test]
    fn excerpt_collapses_whitespace() {
        let i = info(None, "{\n  \"message\":   \"x\"\n}");
        assert_eq!(i.excerpt, "{ \"message\": \"x\" }");
    }

    #[test]
    fn parse_ok() {
        let v = parse_json_body(Some("application/json"), br#" {"a":1} "#).ok();
        assert_eq!(v, Some(serde_json::json!({"a": 1})));
    }

    #[test]
    fn parse_empty() {
        assert_eq!(parse_json_body(None, b""), Err(BodyProblem::Empty));
        assert_eq!(parse_json_body(None, b" \n"), Err(BodyProblem::Empty));
    }

    #[test]
    fn parse_html() {
        let r = parse_json_body(
            Some("text/html; charset=utf-8"),
            b"<html><title>Oops</title></html>",
        );
        assert_eq!(
            r,
            Err(BodyProblem::Html {
                title: Some("Oops".into())
            })
        );
        let r = parse_json_body(None, b"  <!DOCTYPE html><p>x</p>");
        assert_eq!(r, Err(BodyProblem::Html { title: None }));
        let r = parse_json_body(Some("TEXT/HTML"), b"plain");
        assert!(matches!(r, Err(BodyProblem::Html { .. })));
    }

    #[test]
    fn parse_invalid_json() {
        let body = format!("{{\"a\": {}", "x".repeat(500));
        let Err(BodyProblem::InvalidJson { detail, excerpt }) =
            parse_json_body(None, body.as_bytes())
        else {
            panic!("expected InvalidJson");
        };
        assert!(!detail.is_empty());
        assert_eq!(excerpt.chars().count(), 120);
        let p = BodyProblem::InvalidJson { detail, excerpt };
        assert!(!p.to_string().contains('\n'));
        assert_eq!(BodyProblem::Empty.to_string(), "empty response body");
    }
}
