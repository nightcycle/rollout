//! Read-only setup diagnostics, with an optional project and at most one check per credential.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use clap::Args;
use rollout_client::{Client, CookiePolicy, Credentials};
use rollout_engine::doctor::{
    AuthNeed, Check, CookieProperty, CookieWrite, CredentialReport, DoctorReport, OperationUse,
    check_credentials, check_state_store, cookie_properties, cookie_writes, operations_used,
    properties_set, scopes_needed, write_operations_for, write_operations_used,
};
use rollout_engine::project::StateBackend;
use rollout_engine::{AuthMode, Head, git_head, select_environment, select_environment_for_head};
use rollout_http::{
    Clock, HttpRequest, HttpResponse, Method, RetryPolicy, Sender, Transport, TransportError,
};
use rollout_overlay::Origin;
use rollout_resources::Definition;
use rollout_state::DataStoreNames;
use serde_json::{Value, json};

use crate::context::{definitions, emptied_sections, read_project, resolve_fragments};
use crate::patch::{OverlayStatus, overlay_statuses};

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
    lookup: &dyn Fn(&str) -> Option<String>,
    credentials: Credentials,
    transport: T,
    clock: C,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if crate::bad_universe(args.universe.as_deref(), err) {
        return crate::EXIT_USAGE;
    }
    match diagnose(&args, lookup, credentials, transport, clock).await {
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
    state: StateBackend,
    /// Whether the key can use the data store that holds the project's state. `None` when the
    /// project keeps its state in its folder, or there is no project.
    state_store: Option<Check>,
    doctor: DoctorReport,
    environment: Option<String>,
    universe: Option<String>,
    definitions: Vec<Definition>,
    overlays: Vec<OverlayStatus>,
    /// Every scope applying needs, not only those beyond what reading needs.
    write_scopes: Vec<String>,
    cookie_writes: Vec<CookieWrite>,
    has_project: bool,
    /// What `plan` would say of each environment's values; `None` when there is no project.
    values: Option<ProjectValues>,
    has_cookie: bool,
    policy: CookiePolicy,
    /// Doctor was to check against Roblox, but no universe was selected, so it checked nothing.
    nothing_checked: bool,
    /// Doctor was to check against Roblox, but `ROLLOUT_API_KEY` is not set: every Open Cloud call needs it.
    no_key: bool,
}

/// The project's values, judged for every environment as `plan` judges them before it reads anything.
/// The values only: a file a property names and the state are not opened here.
struct ProjectValues {
    /// How many environments the project has.
    environments: usize,
    /// Each environment `plan` would refuse, in the file's order, with the words `plan` prints.
    refused: Vec<(String, String)>,
    /// What reading each environment's overrides has to say that is no error (see `emptied_sections`).
    warnings: Vec<String>,
}

impl ProjectValues {
    fn check(&self) -> Check {
        if self.refused.is_empty() {
            let noun = if self.environments == 1 {
                "environment passes"
            } else {
                "environments pass"
            };
            Check::Ok(format!(
                "{} {noun} the checks `rollout plan` makes of the project's values",
                self.environments
            ))
        } else {
            let names: Vec<&str> = self.refused.iter().map(|(name, _)| name.as_str()).collect();
            let noun = if self.environments == 1 {
                "environment"
            } else {
                "environments"
            };
            Check::Failed(format!(
                "{} of {} {noun} would be refused by `rollout plan`: {}",
                names.len(),
                self.environments,
                names.join(", ")
            ))
        }
    }
}

/// Judges the values of every environment of the project as `plan` does, with no request: the sections
/// are resolved (fragments, then that environment's overrides) and given to the engine's own check.
fn judge_values(
    project_dir: &std::path::Path,
    resolved: &rollout_engine::ResolvedProject,
    definitions: &[Definition],
) -> ProjectValues {
    let mut refused = Vec::new();
    let mut warnings = Vec::new();
    for environment in &resolved.project.environments {
        warnings.extend(emptied_sections(&resolved.project, environment));
        let sections = resolved.project.resolved_sections(&environment.name);
        if let Err(error) = rollout_engine::check_sections(definitions, &sections) {
            refused.push((
                environment.name.clone(),
                crate::plan::engine_message(&error, &resolved.origins, environment, project_dir),
            ));
        }
    }
    ProjectValues {
        environments: resolved.project.environments.len(),
        refused,
        warnings,
    }
}

impl Report {
    fn healthy(&self) -> bool {
        // Without a project, the cookie properties are a catalog, not requirements.
        let cookie_available =
            !self.has_project || (self.has_cookie && self.policy == CookiePolicy::Allow);
        let state_store_works = !matches!(self.state_store, Some(Check::Failed(_)));
        let values_judged_sound = self
            .values
            .as_ref()
            .is_none_or(|values| values.refused.is_empty());
        self.doctor.healthy(cookie_available)
            && values_judged_sound
            && (cookie_available || self.cookie_writes.is_empty())
            && state_store_works
            && !self.nothing_checked
            && !self.no_key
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
        if let Some(Check::Failed(message)) = &self.state_store {
            return message.clone();
        }
        if let Some(values) = &self.values
            && let Check::Failed(message) = values.check()
        {
            return format!("{message}. See Project values.");
        }
        if self.nothing_checked || self.no_key {
            let pass = if self.has_project {
                "--env to choose an environment"
            } else {
                "--universe to choose an experience"
            };
            return match (self.no_key, self.nothing_checked) {
                (true, true) => format!(
                    "ROLLOUT_API_KEY is not set and no universe is selected, so nothing was checked against Roblox: set the key and pass {pass}, or pass --offline."
                ),
                (true, false) => "ROLLOUT_API_KEY is not set, so nothing that needs it was checked against Roblox: set it, or pass --offline.".to_owned(),
                _ => format!(
                    "nothing was checked against Roblox: no universe is selected. Pass {pass}."
                ),
            };
        }
        if self.has_project
            && !(self.doctor.cookie_properties.is_empty() && self.cookie_writes.is_empty())
        {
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
    lookup: &dyn Fn(&str) -> Option<String>,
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
    if project.is_none() && args.env.is_some() {
        return Err("--env requires a project with that environment".to_owned());
    }
    let environment = if let Some(project) = &project {
        // As `check` chooses: an explicit universe also works outside git, and without one the
        // environment must be tellable, as it must be for `plan` and `apply`.
        let head = if args.env.is_none() {
            git_head(&args.project)
        } else {
            Head::Unavailable
        };
        if args.universe.is_some() {
            let branch = match &head {
                Head::Branch(branch) => Some(branch.as_str()),
                _ => None,
            };
            select_environment(project, args.env.as_deref(), branch)
        } else {
            select_environment_for_head(project, args.env.as_deref(), &head)
        }
        .map_err(|error| error.to_string())?
    } else {
        None
    };
    let universe = args
        .universe
        .clone()
        .or_else(|| environment.map(|environment| environment.universe.clone()));
    let nothing_checked = !args.offline && universe.is_none();
    let no_key = !args.offline && credentials.api_key.is_none();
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
    let overlays = overlay_statuses(&loaded)?;
    // The sections are what the project says with its fragments in, as `plan` reads them: the
    // properties it sets are what decide the scopes and the cookie it needs.
    let resolved = match &project {
        Some(project) => Some(resolve_fragments(
            &args.project,
            project,
            &definitions,
            lookup,
        )?),
        None => None,
    };
    let values = resolved
        .as_ref()
        .map(|resolved| judge_values(&args.project, resolved, &definitions));
    let sections = resolved.as_ref().map(|resolved| match environment {
        Some(environment) => resolved.project.resolved_sections(&environment.name),
        None => resolved.project.sections.clone(),
    });
    // No project means no state to check: it is `Local`, which says nothing here.
    let state = project
        .as_ref()
        .map_or(StateBackend::Local, |project| project.state_backend());
    let mut operations = operations_used(&definitions, &loaded.spec);
    if state == StateBackend::DataStore {
        for id in rollout_state::DATA_STORE_OPERATIONS {
            let operation = loaded.spec.operation(id);
            let transport = operation.and_then(|op| op.transports.iter().find(|t| t.auth.api_key));
            operations.push(OperationUse {
                operation: operation.map_or_else(|| id.to_owned(), |op| op.id.clone()),
                used_by: vec!["state (data store)".to_owned()],
                auth: AuthNeed::Key,
                scopes: transport.map_or_else(Vec::new, |transport| transport.scopes.clone()),
                known: operation.is_some(),
            });
        }
    }
    let scopes = scopes_needed(&operations);
    let only = sections
        .as_ref()
        .map(|sections| properties_set(&definitions, sections));
    let cookie_properties = cookie_properties(&definitions, &loaded.spec, only.as_deref());
    let cookie_writes = cookie_writes(&definitions, &loaded.spec, only.as_deref());
    let write_operations = match &only {
        Some(only) => write_operations_for(&definitions, &loaded.spec, only),
        None => write_operations_used(&definitions, &loaded.spec),
    };
    let write_scopes = scopes_needed(&write_operations);
    let unknown_operations = operations
        .iter()
        .filter(|operation| !operation.known)
        .map(|operation| operation.operation.clone())
        .collect();

    let has_api_key = credentials.api_key.is_some();
    let has_cookie = credentials.cookie.is_some();
    let keeps_state_in_a_data_store = state == StateBackend::DataStore;
    let (credential_report, state_store) = match (args.offline, universe.as_deref()) {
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
            let credentials =
                check_credentials(&client, universe, has_api_key, has_cookie, policy).await;
            // After the credentials: it is one more read, with the key alone.
            let state_store = if keeps_state_in_a_data_store {
                Some(
                    check_state_store(&client, universe, &DataStoreNames::default(), has_api_key)
                        .await,
                )
            } else {
                None
            };
            (credentials, state_store)
        }
        (offline, _) => {
            let reason = if offline {
                "offline (--offline)"
            } else {
                "no universe selected; pass --universe or select an environment"
            };
            let report = CredentialReport {
                api_key: Check::NotRun(reason.to_owned()),
                cookie: Check::NotRun(reason.to_owned()),
            };
            let state_store = keeps_state_in_a_data_store.then(|| Check::NotRun(reason.to_owned()));
            (report, state_store)
        }
    };

    Ok(Report {
        state,
        state_store,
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
        overlays,
        write_scopes,
        cookie_writes,
        has_project: project.is_some(),
        values,
        has_cookie,
        policy,
        nothing_checked,
        no_key,
    })
}

/// Credential checks use only the response status. Discard response bodies and
/// transport error details so even an error cannot expose an authenticated user's
/// identity or an echoed credential. Discarding headers also prevents the sender's
/// CSRF handshake, which otherwise retries independently of `max_attempts`.
struct CredentialTransport<T>(T);

impl<T: Transport> Transport for CredentialTransport<T> {
    /// A wrapper answers for the transport it wraps: it does not make a request any shorter.
    fn request_limit(&self) -> std::time::Duration {
        self.0.request_limit()
    }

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
    if report.state == StateBackend::DataStore {
        value["state"] = json!("data store");
    }
    if let Some(check) = &report.state_store
        && let Some(credentials) = value.get_mut("credentials").and_then(Value::as_object_mut)
    {
        credentials.insert("stateStore".to_owned(), check.to_json());
    }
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
    value["writeScopes"] = json!(report.write_scopes);
    value["cookieWrites"] = Value::Array(
        report
            .cookie_writes
            .iter()
            .map(|write| {
                json!({
                    "kind": write.kind,
                    "property": write.property,
                    "operation": write.operation,
                    "target": write.target,
                })
            })
            .collect(),
    );
    if let Some(values) = &report.values {
        let mut check = values.check().to_json();
        check["refused"] = Value::Array(
            values
                .refused
                .iter()
                .map(|(environment, message)| {
                    json!({"environment": environment, "message": message})
                })
                .collect(),
        );
        value["projectValues"] = check;
        value["warnings"] = json!(values.warnings);
    }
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
    if report.state == StateBackend::DataStore {
        write!(out, "\nstate: data store")?;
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
    if let Some(check) = &report.state_store {
        writeln!(out, "  state:   {}", check_text(check))?;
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

    print_write_scopes(report, out)?;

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

    print_cookie_writes(report, out)?;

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
    if let Some(values) = &report.values {
        writeln!(out, "\nProject values")?;
        writeln!(out, "  {}", check_text(&values.check()))?;
        for (environment, message) in &values.refused {
            writeln!(out, "    {environment}: {message}")?;
        }
        for warning in &values.warnings {
            writeln!(out, "  warning: {warning}")?;
        }
    }
    writeln!(out, "\nResult: {}", report.result())
}

/// The scopes applying needs beyond those reading needs.
fn print_write_scopes(report: &Report, out: &mut dyn Write) -> std::io::Result<()> {
    let extra: Vec<&String> = report
        .write_scopes
        .iter()
        .filter(|scope| !report.doctor.scopes.contains(scope))
        .collect();
    if !extra.is_empty() {
        writeln!(
            out,
            "
Scopes the API key needs to apply ({})",
            extra.len()
        )?;
        for scope in extra {
            writeln!(out, "  {scope}")?;
        }
    }
    Ok(())
}

/// The properties only a cookie can write.
fn print_cookie_writes(report: &Report, out: &mut dyn Write) -> std::io::Result<()> {
    if !report.cookie_writes.is_empty() {
        let mut distinct: Vec<(&str, &str)> = Vec::new();
        for write in &report.cookie_writes {
            let pair = (write.kind.as_str(), write.property.as_str());
            if !distinct.contains(&pair) {
                distinct.push(pair);
            }
        }
        let noun = if distinct.len() == 1 {
            "property"
        } else {
            "properties"
        };
        if report.has_project {
            writeln!(
                out,
                "
Needs a cookie to write ({} {noun} this project sets)",
                distinct.len()
            )?;
        } else {
            writeln!(
                out,
                "
Needs a cookie to write ({} {noun})",
                distinct.len()
            )?;
        }
        for write in &report.cookie_writes {
            writeln!(
                out,
                "  {}.{} - {}",
                write.kind, write.property, write.operation
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "doctor_tests.rs"]
mod tests;
