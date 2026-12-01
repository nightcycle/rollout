//! Read-only setup diagnostics, with an optional project and at most one check per credential.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use clap::Args;
use rollout_client::{Client, CookiePolicy, Credentials};
use rollout_engine::doctor::{
    Check, CookieProperty, CredentialReport, DoctorReport, check_credentials, cookie_properties,
    operations_used, properties_set, scopes_needed,
};
use rollout_engine::{AuthMode, current_branch, select_environment};
use rollout_http::{
    Clock, HttpRequest, HttpResponse, Method, RetryPolicy, Sender, Transport, TransportError,
};
use rollout_overlay::{Applied, Origin};
use rollout_resources::Definition;
use serde_json::{Value, json};

use crate::context::{definitions, read_project};

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// The project directory. A missing rollout.yml is fine.
    #[arg(long, value_name = "DIR", default_value = ".")]
    project: PathBuf,
    /// The environment to check. Defaults to the one matching the git branch.
    #[arg(long, value_name = "NAME")]
    env: Option<String>,
    /// The universe to check, overriding the selected environment's universe.
    #[arg(long, value_name = "ID")]
    universe: Option<String>,
    /// Inspect the setup without making credential requests.
    #[arg(long)]
    offline: bool,
    /// Print only the JSON report on stdout.
    #[arg(long)]
    json: bool,
}

pub(crate) async fn run<T: Transport, C: Clock>(
    args: DoctorArgs,
    credentials: Credentials,
    transport: T,
    clock: C,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    match diagnose(&args, credentials, transport, clock).await {
        Ok(report) => {
            let printed = if args.json {
                print_json(&report, out)
            } else {
                print_text(&report, out)
            };
            if let Err(error) = printed {
                let _ = writeln!(err, "error: cannot write doctor report: {error}");
                return 1;
            }
            i32::from(!report.healthy())
        }
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            1
        }
    }
}

struct Report {
    doctor: DoctorReport,
    environment: Option<String>,
    universe: Option<String>,
    definitions: Vec<Definition>,
    overlays: Vec<Applied>,
    has_project: bool,
    has_cookie: bool,
    policy: CookiePolicy,
}

impl Report {
    fn healthy(&self) -> bool {
        // Without a project, the cookie properties are a catalog, not requirements.
        self.doctor
            .healthy(!self.has_project || (self.has_cookie && self.policy == CookiePolicy::Allow))
    }

    fn result(&self) -> String {
        if let Some(operation) = self.doctor.unknown_operations.first() {
            return format!("unknown operation `{operation}`");
        }
        if let Some(credentials) = &self.doctor.credentials {
            for check in [&credentials.api_key, &credentials.cookie] {
                if let Check::Failed(message) = check {
                    return message.clone();
                }
            }
        }
        if self.has_project && !self.doctor.cookie_properties.is_empty() {
            if self.policy == CookiePolicy::KeyOnly {
                return "this project needs a cookie, but auth: key-only disables cookie auth."
                    .to_owned();
            }
            if !self.has_cookie {
                return "this project needs a cookie, and none is set.".to_owned();
            }
        }
        match self
            .overlays
            .iter()
            .filter(|entry| entry.is_stale())
            .count()
        {
            0 => "ok".to_owned(),
            1 => "ok, with 1 stale overlay".to_owned(),
            count => format!("ok, with {count} stale overlays"),
        }
    }
}

async fn diagnose<T: Transport, C: Clock>(
    args: &DoctorArgs,
    credentials: Credentials,
    transport: T,
    clock: C,
) -> Result<Report, String> {
    if let Some(universe) = &args.universe
        && (universe.is_empty() || !universe.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return Err("--universe must be a string of digits".to_owned());
    }
    let project = read_project(&args.project)?;
    let environment = if let Some(project) = &project {
        let branch = if args.env.is_none() {
            current_branch(&args.project)
        } else {
            None
        };
        select_environment(project, args.env.as_deref(), branch.as_deref())
            .map_err(|error| error.to_string())?
    } else {
        None
    };
    let universe = args
        .universe
        .clone()
        .or_else(|| environment.map(|environment| environment.universe.clone()));
    let sections = project.as_ref().map(|project| match environment {
        Some(environment) => project.resolved_sections(environment),
        None => project.sections.clone(),
    });
    let policy = if project
        .as_ref()
        .is_some_and(|project| project.auth == AuthMode::KeyOnly)
    {
        CookiePolicy::KeyOnly
    } else {
        CookiePolicy::Allow
    };

    let patches = args.project.join("patches");
    let loaded = rollout_overlay::load_spec(patches.is_dir().then_some(patches.as_path()))
        .map_err(|error| error.to_string())?;
    let definitions = definitions(&loaded.overlays)?;
    let operations = operations_used(&definitions, &loaded.spec);
    let scopes = scopes_needed(&operations);
    let only = sections
        .as_ref()
        .map(|sections| properties_set(&definitions, sections));
    let cookie_properties = cookie_properties(&definitions, &loaded.spec, only.as_deref());
    let unknown_operations = operations
        .iter()
        .filter(|operation| !operation.known)
        .map(|operation| operation.operation.clone())
        .collect();

    let has_api_key = credentials.api_key.is_some();
    let has_cookie = credentials.cookie.is_some();
    let credential_report = match (args.offline, universe.as_deref()) {
        (false, Some(universe)) => {
            let sender = Sender::new(
                CredentialTransport(transport),
                clock,
                RetryPolicy {
                    max_attempts: 1,
                    ..RetryPolicy::default()
                },
            );
            let client =
                Client::new(Arc::new(loaded.spec), sender, credentials).with_cookie_policy(policy);
            check_credentials(&client, universe, has_api_key, has_cookie, policy).await
        }
        (offline, _) => {
            let reason = if offline {
                "offline (--offline)"
            } else {
                "no universe selected; pass --universe or select an environment"
            };
            CredentialReport {
                api_key: Check::NotRun(reason.to_owned()),
                cookie: Check::NotRun(reason.to_owned()),
            }
        }
    };

    Ok(Report {
        doctor: DoctorReport {
            operations,
            scopes,
            cookie_properties,
            unknown_operations,
            credentials: Some(credential_report),
        },
        environment: environment.map(|environment| environment.name.clone()),
        universe,
        definitions,
        overlays: loaded.applied,
        has_project: project.is_some(),
        has_cookie,
        policy,
    })
}

/// Credential checks use only the response status. Discard response bodies and
/// transport error details so even an error cannot expose an authenticated user's
/// identity or an echoed credential. Discarding headers also prevents the sender's
/// CSRF handshake, which otherwise retries independently of `max_attempts`.
struct CredentialTransport<T>(T);

impl<T: Transport> Transport for CredentialTransport<T> {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        if request.method != Method::Get {
            return Err(TransportError::Other(
                "doctor only permits GET requests".to_owned(),
            ));
        }
        let response = self.0.send(request).await.map_err(|error| match error {
            TransportError::Timeout => TransportError::Timeout,
            TransportError::Connect(_) => {
                TransportError::Connect("credential check could not connect".to_owned())
            }
            TransportError::Other(_) => {
                TransportError::Other("credential check could not be sent".to_owned())
            }
        })?;
        Ok(HttpResponse {
            status: response.status,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: if response.is_success() {
                b"{}".to_vec()
            } else {
                br#"{"message":"credential check failed"}"#.to_vec()
            },
        })
    }
}

fn print_json(report: &Report, out: &mut dyn Write) -> std::io::Result<()> {
    let mut value = report.doctor.to_json();
    value["environment"] = json!(report.environment);
    value["universe"] = json!(report.universe);
    value["overlays"] = Value::Array(
        report
            .overlays
            .iter()
            .map(|entry| {
                json!({
                    "name": entry.name,
                    "origin": entry.origin.to_string(),
                    "active": !entry.is_stale(),
                })
            })
            .collect(),
    );
    value["healthy"] = json!(report.healthy());
    serde_json::to_writer_pretty(&mut *out, &value)?;
    writeln!(out)
}

fn check_text(check: &Check) -> String {
    match check {
        Check::Ok(message) => format!("ok - {message}"),
        Check::Failed(message) => format!("failed - {message}"),
        Check::NotRun(message) => format!("not run - {message}"),
    }
}

fn property_address(property: &CookieProperty, definitions: &[Definition]) -> String {
    match definitions.iter().find(|entry| entry.kind == property.kind) {
        Some(definition) if !definition.singleton => format!(
            "{}.*.{}",
            definition.section.as_deref().unwrap_or(&definition.kind),
            property.property
        ),
        _ => format!("{}.{}", property.kind, property.property),
    }
}

fn print_text(report: &Report, out: &mut dyn Write) -> std::io::Result<()> {
    write!(out, "rollout doctor")?;
    if let Some(environment) = &report.environment {
        write!(out, ": {environment}")?;
    }
    if let Some(universe) = &report.universe {
        write!(out, " (universe {universe})")?;
    }
    writeln!(out, "\n\nCredentials")?;
    if let Some(credentials) = &report.doctor.credentials {
        writeln!(out, "  API key: {}", check_text(&credentials.api_key))?;
        let cookie = if matches!(&credentials.cookie, Check::NotRun(message) if message == "ROBLOSECURITY is not set")
        {
            "not set".to_owned()
        } else {
            check_text(&credentials.cookie)
        };
        writeln!(out, "  cookie:  {cookie}")?;
    }

    writeln!(
        out,
        "\nScopes the API key needs ({})",
        report.doctor.scopes.len()
    )?;
    if report.doctor.scopes.is_empty() {
        writeln!(out, "  none")?;
    }
    for scope in &report.doctor.scopes {
        writeln!(out, "  {scope}")?;
    }

    let properties = &report.doctor.cookie_properties;
    if report.has_project {
        if properties.is_empty() {
            writeln!(out, "\nnothing this project sets needs a cookie")?;
        } else {
            let noun = if properties.len() == 1 {
                "property"
            } else {
                "properties"
            };
            writeln!(
                out,
                "\nNeeds a cookie ({} {noun} this project sets)",
                properties.len()
            )?;
        }
    } else {
        writeln!(out, "\nProperties that need a cookie")?;
        if properties.is_empty() {
            writeln!(out, "  none")?;
        }
    }
    for property in properties {
        writeln!(
            out,
            "  {} - {}",
            property_address(property, &report.definitions),
            property.operation
        )?;
    }

    let built_in = report
        .overlays
        .iter()
        .filter(|entry| entry.origin == Origin::Builtin)
        .count();
    let project = report.overlays.len() - built_in;
    writeln!(out, "\nOverlays ({built_in} built-in, {project} project)")?;
    let stale: Vec<_> = report
        .overlays
        .iter()
        .filter(|entry| entry.is_stale())
        .collect();
    if stale.is_empty() {
        writeln!(out, "  all active")?;
    }
    for entry in stale {
        writeln!(
            out,
            "  {} ({}): stale: can be deleted",
            entry.name, entry.origin
        )?;
    }
    writeln!(out, "\nResult: {}", report.result())
}

#[cfg(test)]
#[path = "doctor_tests.rs"]
mod tests;
