//! The `rollout api` commands: `list`, `describe` and `call`.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use clap::{Args, Subcommand, ValueEnum};
use rollout_client::{
    AuthOverride, AuthUsed, CallBody, CallOptions, Client, ClientError, CookiePolicy, Credentials,
    PlannedRequest,
};
use rollout_http::{Body, Clock, RetryPolicy, Sender, Transport};
use rollout_lenient::Warnings;
use rollout_overlay::LoadedSpec;
use rollout_spec::{Operation, ParamLocation, Period, Spec};
use serde_json::{Map, Value, json};

#[derive(Debug, Args)]
pub struct ApiArgs {
    #[command(subcommand)]
    command: ApiCommand,
}

#[derive(Debug, Subcommand)]
enum ApiCommand {
    /// List every operation in the spec after built-in and project overlays.
    List(ListArgs),
    /// Show one operation in detail.
    Describe(DescribeArgs),
    /// Call an operation and print the response.
    Call(CallArgs),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum AuthFilter {
    Key,
    Cookie,
    Public,
}

impl AuthFilter {
    fn name(self) -> &'static str {
        match self {
            Self::Key => "key",
            Self::Cookie => "cookie",
            Self::Public => "public",
        }
    }
}

#[derive(Debug, Args)]
struct ListArgs {
    /// Keep operations whose ID, summary, alias or tags contain this text.
    #[arg(long)]
    filter: Option<String>,
    /// Keep operations whose best available auth is this.
    #[arg(long, value_enum)]
    auth: Option<AuthFilter>,
    /// Print one JSON array.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct DescribeArgs {
    /// An operation ID, alias or Roblox `operationId`.
    operation: String,
    /// Print JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct CallArgs {
    /// An operation ID, alias or Roblox `operationId`.
    operation: String,
    /// A parameter, as NAME=VALUE. Repeatable.
    #[arg(short = 'p', long = "param", value_name = "NAME=VALUE", value_parser = parse_param)]
    params: Vec<(String, Value)>,
    /// A JSON request body given inline.
    #[arg(long, value_name = "JSON", value_parser = parse_json_arg, conflicts_with = "body_file")]
    body: Option<Value>,
    /// A request body read from a file.
    #[arg(long, value_name = "PATH")]
    body_file: Option<PathBuf>,
    /// Content type for a non-JSON body file.
    #[arg(long, value_name = "TYPE")]
    content_type: Option<String>,
    /// Send no credential.
    #[arg(long)]
    anonymous: bool,
    /// Refuse to use the cookie.
    #[arg(long)]
    key_only: bool,
    /// Print what would be sent, and send nothing.
    #[arg(long)]
    dry_run: bool,
    /// Write the response body to a file instead of stdout.
    #[arg(long, value_name = "PATH")]
    output: Option<PathBuf>,
}

/// Parses `NAME=VALUE`. The value is JSON when it parses as a number,
/// boolean, null, array, object or quoted string, and plain text otherwise.
pub(crate) fn parse_param(text: &str) -> Result<(String, Value), String> {
    let Some((name, value)) = text.split_once('=') else {
        return Err(format!("`{text}` is not NAME=VALUE"));
    };
    if name.is_empty() {
        return Err(format!("`{text}` has no parameter name"));
    }
    let value = serde_json::from_str::<Value>(value).unwrap_or_else(|_| Value::from(value));
    Ok((name.to_owned(), value))
}

fn parse_json_arg(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|error| format!("not valid JSON: {error}"))
}

pub(crate) async fn run<T: Transport, C: Clock>(
    args: ApiArgs,
    loaded: LoadedSpec,
    credentials: Credentials,
    transport: T,
    clock: C,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    match args.command {
        ApiCommand::List(args) => list(&loaded.spec, &args, out, err),
        ApiCommand::Describe(args) => describe(&loaded, &args, out, err),
        ApiCommand::Call(args) => {
            call(loaded.spec, args, credentials, transport, clock, out, err).await
        }
    }
}

// ---------------------------------------------------------------- list

/// `key` if any transport accepts an API key, else `public` if any is public,
/// else `cookie`.
fn best_auth(op: &Operation) -> &'static str {
    if op.transports.iter().any(|t| t.auth.api_key) {
        "key"
    } else if op.transports.iter().any(|t| t.auth.is_public()) {
        "public"
    } else {
        "cookie"
    }
}

fn stability(op: &Operation) -> String {
    op.stability
        .as_deref()
        .map_or_else(|| "-".to_owned(), str::to_lowercase)
}

fn matches_filter(op: &Operation, needle: &str) -> bool {
    let needle = needle.to_lowercase();
    let has = |text: &str| text.to_lowercase().contains(&needle);
    has(&op.id)
        || op.summary.as_deref().is_some_and(has)
        || op.alias.as_deref().is_some_and(has)
        || op.tags.iter().any(|tag| has(tag))
}

const SUMMARY_WIDTH: usize = 72;

fn truncate(text: &str, width: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= width {
        return text;
    }
    let mut cut: String = text.chars().take(width.saturating_sub(3)).collect();
    cut.truncate(cut.trim_end().len());
    cut.push_str("...");
    cut
}

fn list(spec: &Spec, args: &ListArgs, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let ops: Vec<&Operation> = spec
        .operations()
        .filter(|op| args.auth.is_none_or(|auth| best_auth(op) == auth.name()))
        .filter(|op| {
            args.filter
                .as_deref()
                .is_none_or(|text| matches_filter(op, text))
        })
        .collect();

    if args.json {
        let items: Vec<Value> = ops
            .iter()
            .map(|op| {
                json!({
                    "id": op.id,
                    "auth": best_auth(op),
                    "stability": op.stability.as_deref().map(str::to_lowercase),
                    "summary": op.summary,
                    "alias": op.alias,
                    "tags": op.tags,
                    "deprecated": op.deprecated,
                })
            })
            .collect();
        let text = serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".to_owned());
        let _ = writeln!(out, "{text}");
    } else {
        let width = ops.iter().map(|op| stability(op).len()).max().unwrap_or(1);
        for op in &ops {
            let line = format!(
                "{:<6} {:<width$} {} {}",
                best_auth(op),
                stability(op),
                op.id,
                truncate(op.summary.as_deref().unwrap_or(""), SUMMARY_WIDTH),
            );
            let _ = writeln!(out, "{}", line.trim_end());
        }
    }
    let _ = writeln!(err, "{} operations", ops.len());
    0
}

// ------------------------------------------------------------ describe

fn auth_words(op_auth: &rollout_spec::AuthSet) -> Vec<&'static str> {
    let mut words = Vec::new();
    if op_auth.api_key {
        words.push("api key");
    }
    if op_auth.cookie {
        words.push("cookie");
    }
    if op_auth.oauth2 {
        words.push("oauth2");
    }
    if op_auth.is_public() {
        words.push("public");
    }
    words
}

fn location_name(location: ParamLocation) -> &'static str {
    match location {
        ParamLocation::Path => "path",
        ParamLocation::Query => "query",
        ParamLocation::Header => "header",
        ParamLocation::Cookie => "cookie",
    }
}

fn period_name(period: Period) -> &'static str {
    match period {
        Period::Second => "second",
        Period::Minute => "minute",
        Period::Hour => "hour",
        Period::Day => "day",
    }
}

fn describe_json(op: &Operation) -> Value {
    let transports: Vec<Value> = op
        .transports
        .iter()
        .map(|t| {
            json!({
                "url": format!("{}{}", t.base_url.trim_end_matches('/'), t.path),
                "auth": auth_words(&t.auth),
                "parameters": t.parameters.iter().map(|p| json!({
                    "name": p.name,
                    "in": location_name(p.location),
                    "required": p.required,
                })).collect::<Vec<_>>(),
                "request_content_types": t.request_content_types,
                "scopes": t.scopes,
                "rate_limit": t.rate_limit.map(|r| json!({
                    "max": r.max,
                    "period": period_name(r.period),
                })),
            })
        })
        .collect();
    json!({
        "id": op.id,
        "alias": op.alias,
        "summary": op.summary,
        "stability": op.stability.as_deref().map(str::to_lowercase),
        "deprecated": op.deprecated,
        "tags": op.tags,
        "transports": transports,
    })
}

fn suggestions(spec: &Spec, text: &str) -> Vec<String> {
    let whole = text.trim().to_lowercase();
    let segment = text
        .rsplit('/')
        .map(|part| part.trim().trim_matches(|c| c == '{' || c == '}'))
        .find(|part| !part.is_empty() && !part.contains('{'))
        .unwrap_or("")
        .to_lowercase();
    let mut found: Vec<String> = Vec::new();
    for needle in [&segment, &whole] {
        if needle.is_empty() {
            continue;
        }
        for op in spec.operations() {
            if op.id.to_lowercase().contains(needle.as_str()) && !found.contains(&op.id) {
                found.push(op.id.clone());
            }
        }
    }
    found.truncate(5);
    found
}

fn unknown_operation(spec: &Spec, text: &str, err: &mut dyn Write) -> i32 {
    let _ = writeln!(err, "error: unknown operation `{text}`");
    let found = suggestions(spec, text);
    if !found.is_empty() {
        let _ = writeln!(err, "did you mean one of these?");
        for id in found {
            let _ = writeln!(err, "  {id}");
        }
    }
    1
}

fn describe(
    loaded: &LoadedSpec,
    args: &DescribeArgs,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let spec = &loaded.spec;
    let Some(op) = spec.operation(&args.operation) else {
        return unknown_operation(spec, &args.operation, err);
    };
    let patches: Vec<_> = loaded
        .applied
        .iter()
        .filter(|applied| {
            applied.added_operations.contains(&op.id) || applied.changed_operations.contains(&op.id)
        })
        .collect();
    let undocumented = op.transports.iter().any(|transport| {
        spec.pointer(&transport.pointer)
            .and_then(|value| value.get("x-rollout-source"))
            .and_then(Value::as_str)
            == Some("undocumented")
    });
    if args.json {
        let mut value = describe_json(op);
        value["patched_by"] = json!(
            patches
                .iter()
                .map(|patch| json!({ "name": patch.name, "origin": patch.origin.to_string() }))
                .collect::<Vec<_>>()
        );
        value["undocumented"] = json!(undocumented);
        let text = serde_json::to_string_pretty(&value).unwrap_or_default();
        let _ = writeln!(out, "{text}");
        return 0;
    }
    let none = |list: &[String]| {
        if list.is_empty() {
            "-".to_owned()
        } else {
            list.join(", ")
        }
    };
    let _ = writeln!(out, "id:         {}", op.id);
    let _ = writeln!(out, "alias:      {}", op.alias.as_deref().unwrap_or("-"));
    let _ = writeln!(out, "summary:    {}", op.summary.as_deref().unwrap_or("-"));
    let _ = writeln!(out, "stability:  {}", stability(op));
    let _ = writeln!(
        out,
        "deprecated: {}",
        if op.deprecated { "yes" } else { "no" }
    );
    let _ = writeln!(out, "tags:       {}", none(&op.tags));
    if !patches.is_empty() {
        let names = patches
            .iter()
            .map(|patch| format!("{} ({})", patch.name, patch.origin))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(out, "patched by: {names}");
    }
    if undocumented {
        let _ = writeln!(out, "undocumented: yes");
    }
    for (index, t) in op.transports.iter().enumerate() {
        let _ = writeln!(out);
        let _ = writeln!(out, "transport {}:", index + 1);
        let _ = writeln!(
            out,
            "  url:          {} {}{}",
            op.method,
            t.base_url.trim_end_matches('/'),
            t.path
        );
        let _ = writeln!(out, "  auth:         {}", auth_words(&t.auth).join(", "));
        if t.parameters.is_empty() {
            let _ = writeln!(out, "  parameters:   -");
        } else {
            let _ = writeln!(out, "  parameters:");
            for p in &t.parameters {
                let _ = writeln!(
                    out,
                    "    {} ({}, {})",
                    p.name,
                    location_name(p.location),
                    if p.required { "required" } else { "optional" }
                );
            }
        }
        let _ = writeln!(out, "  content types: {}", none(&t.request_content_types));
        let _ = writeln!(out, "  scopes:       {}", none(&t.scopes));
        match t.rate_limit {
            Some(r) => {
                let _ = writeln!(
                    out,
                    "  rate limit:   {} per {}",
                    r.max,
                    period_name(r.period)
                );
            }
            None => {
                let _ = writeln!(out, "  rate limit:   -");
            }
        }
    }
    0
}

// ---------------------------------------------------------------- call

async fn call<T: Transport, C: Clock>(
    spec: Spec,
    args: CallArgs,
    credentials: Credentials,
    transport: T,
    clock: C,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let body = match load_body(&args) {
        Ok(body) => body,
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            return 1;
        }
    };
    let mut params = Map::new();
    for (name, value) in &args.params {
        params.insert(name.clone(), value.clone());
    }
    let options = CallOptions {
        auth: if args.anonymous {
            AuthOverride::Anonymous
        } else {
            AuthOverride::Auto
        },
        ..CallOptions::default()
    };

    let spec = Arc::new(spec);
    let sender = Sender::new(transport, clock, RetryPolicy::default());
    let mut client = Client::new(Arc::clone(&spec), sender, credentials);
    if args.key_only {
        client = client.with_cookie_policy(CookiePolicy::KeyOnly);
    }

    if args.dry_run {
        return match client.plan(&args.operation, &params, body, &options) {
            Ok(plan) => {
                print_plan(&plan, out);
                print_warnings(&plan.warnings, err);
                0
            }
            Err(error) => report_error(&spec, &error, err),
        };
    }

    match client.call(&args.operation, &params, body, &options).await {
        Ok(outcome) => {
            let code = print_response(&outcome, args.output.as_deref(), out, err);
            print_warnings(&outcome.warnings, err);
            code
        }
        Err(error) => report_error(&spec, &error, err),
    }
}

fn load_body(args: &CallArgs) -> Result<CallBody, String> {
    if let Some(value) = &args.body {
        return Ok(CallBody::Json(value.clone()));
    }
    let Some(path) = &args.body_file else {
        return Ok(CallBody::None);
    };
    let data = std::fs::read(path)
        .map_err(|error| format!("cannot read body file {}: {error}", path.display()))?;
    Ok(match serde_json::from_slice::<Value>(&data) {
        Ok(value) => CallBody::Json(value),
        Err(_) => CallBody::Bytes {
            content_type: args
                .content_type
                .clone()
                .unwrap_or_else(|| "application/octet-stream".to_owned()),
            data,
        },
    })
}

fn report_error(spec: &Spec, error: &ClientError, err: &mut dyn Write) -> i32 {
    match error {
        ClientError::UnknownOperation { id } => return unknown_operation(spec, id, err),
        ClientError::Http {
            status, excerpt, ..
        } => {
            let _ = writeln!(err, "error: {error}");
            let _ = writeln!(err, "status: {status}");
            if !excerpt.is_empty() {
                let _ = writeln!(err, "{excerpt}");
            }
        }
        _ => {
            let _ = writeln!(err, "error: {error}");
        }
    }
    1
}

pub(crate) fn print_warnings(warnings: &Warnings, err: &mut dyn Write) {
    for (warning, count) in warnings.grouped() {
        let text = warning_text(warning);
        if count > 1 {
            let _ = writeln!(err, "warning: {text} (x{count})");
        } else {
            let _ = writeln!(err, "warning: {text}");
        }
    }
}

/// A warning as one line. A warning about a resource and not about a field of a response has no pointer, and
/// is not printed with an empty one between its colons.
fn warning_text(warning: &rollout_lenient::Warning) -> String {
    if warning.pointer.is_empty() {
        format!(
            "{}: expected {}, found {}",
            warning.context, warning.expected, warning.found
        )
    } else {
        warning.to_string()
    }
}

fn print_response(
    outcome: &rollout_client::CallOutcome,
    output: Option<&std::path::Path>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let bytes: Vec<u8> = match &outcome.json {
        Some(value) => {
            let mut text = serde_json::to_string_pretty(value).unwrap_or_default();
            text.push('\n');
            text.into_bytes()
        }
        None => outcome.body.clone(),
    };
    if let Some(path) = output {
        return match std::fs::write(path, &bytes) {
            Ok(()) => {
                let _ = writeln!(err, "wrote {} bytes to {}", bytes.len(), path.display());
                0
            }
            Err(error) => {
                let _ = writeln!(err, "error: cannot write {}: {error}", path.display());
                1
            }
        };
    }
    if outcome.json.is_none() && std::str::from_utf8(&bytes).is_err() {
        let _ = writeln!(
            err,
            "note: the response is binary ({} bytes); use --output PATH to save it",
            bytes.len()
        );
        return 0;
    }
    let _ = out.write_all(&bytes);
    0
}

fn is_secret_header(name: &str) -> bool {
    ["x-api-key", "cookie", "authorization"]
        .iter()
        .any(|secret| name.eq_ignore_ascii_case(secret))
}

fn print_plan(plan: &PlannedRequest, out: &mut dyn Write) {
    let request = &plan.request;
    let _ = writeln!(out, "{} {}", request.method, request.url);
    let credential = match plan.auth {
        AuthUsed::ApiKey => "API key",
        AuthUsed::Cookie => "cookie",
        AuthUsed::None => "none",
    };
    let _ = writeln!(out, "credential: {credential}");
    for (name, value) in &request.headers {
        let shown = if is_secret_header(name) {
            "[redacted]"
        } else {
            value.as_str()
        };
        let _ = writeln!(out, "{name}: {shown}");
    }
    match &request.body {
        None => {}
        Some(Body::Json(value)) => {
            let text = serde_json::to_string_pretty(value).unwrap_or_default();
            let _ = writeln!(out, "body (application/json):\n{text}");
        }
        Some(Body::Bytes { content_type, data }) => {
            let _ = writeln!(out, "body ({content_type}): {} bytes", data.len());
        }
    }
}
