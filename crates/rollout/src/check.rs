//! Read-only verification of every built-in definition against one experience.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::Args;
use rollout_client::{Client, CookiePolicy, Credentials};
use rollout_engine::project::StateBackend;
use rollout_engine::{
    AuthMode, ContextRead, EngineError, Environment, Head, Project, ReadContext, git_head,
    list_items, read_context_full, read_sources, read_sources_status, select_environment,
    select_environment_for_head,
};
use rollout_http::{
    Clock, HttpRequest, HttpResponse, Method, RetryPolicy, Sender, Transport, TransportError,
};
use rollout_lenient::{Presence, Warnings};
use rollout_resources::{
    ContextValues, Definition, Observed, PropertyDef, PropertyKind, ReadRef, Sources,
    context_sources, labelling_uses_context, listing_uses_context, observe_property,
    reading_uses_context, scope_values, sources_needed,
};
use rollout_state::{State, StateError, StateStore, StoreError};
use serde_json::{Map, Value, json};

use crate::context::{definitions, open_state, read_project, require_state_key, resolve_fragments};

const MISSING_HINT: &str =
    "mark it omitted-when-unset, or point the read at the field's new name: rollout patch new";

#[derive(Debug, Args)]
pub struct CheckArgs {
    /// Also read state-bound and project-named items from this project directory.
    #[arg(long, value_name = "DIR")]
    project: Option<PathBuf>,
    /// The environment to check. Defaults to the one matching the git branch.
    #[arg(long, value_name = "NAME")]
    env: Option<String>,
    /// The universe to check, overriding the selected environment's universe.
    #[arg(long, value_name = "ID")]
    universe: Option<String>,
    /// Check only this kind (or section name). Repeat to select several kinds.
    #[arg(long, value_name = "KIND")]
    kind: Vec<String>,
    /// Maximum items to read per non-singleton kind, in its source's order.
    #[arg(long, value_name = "N", default_value_t = 5, value_parser = parse_limit)]
    limit: usize,
    /// Print one JSON report instead of text.
    #[arg(long)]
    json: bool,
}

fn parse_limit(text: &str) -> Result<usize, String> {
    text.parse::<usize>()
        .ok()
        .filter(|limit| *limit > 0)
        .ok_or_else(|| "--limit must be a positive integer".to_owned())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Ok,
    Unset,
    Missing,
    Unreadable,
    Unavailable,
}

impl Class {
    const ALL: [Self; 5] = [
        Self::Ok,
        Self::Unset,
        Self::Missing,
        Self::Unreadable,
        Self::Unavailable,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Unset => "unset",
            Self::Missing => "missing",
            Self::Unreadable => "unreadable",
            Self::Unavailable => "unavailable",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Ok => 0,
            Self::Unset => 1,
            Self::Missing => 2,
            Self::Unreadable => 3,
            Self::Unavailable => 4,
        }
    }
}

/// A classification deliberately carries no observed value or resource ID.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PropertyCheck {
    property: String,
    class: Class,
    pointer: String,
    reason: Option<String>,
}

/// Pure classification, independent of transport, state, or project configuration.
/// Defaults are ignored: a null with a default is still an unset live field.
/// Alternatives follow the observer: a value wins, then an unknown, then a null.
/// Flags require every member to be usable; one missing member is a finding.
fn classify(
    definition: &Definition,
    sources: &Sources,
    context: &ContextValues,
) -> Vec<PropertyCheck> {
    let mut sources = sources.clone();
    sources.set_context(context.clone());
    definition
        .properties
        .iter()
        // A sealed value is never read, so there is nothing to check.
        .filter(|(_, property)| !matches!(property.kind, PropertyKind::Sealed { .. }))
        .map(|(name, property)| {
            let flags = matches!(property.kind, PropertyKind::Flags { .. });
            let reads: Vec<_> = property
                .read_refs()
                .map(|reference| classify_reference(name, property, reference, flags, &sources))
                .collect();
            // For alternatives any usable value wins. For flags every member is required.
            let order = if flags {
                [
                    Class::Unreadable,
                    Class::Missing,
                    Class::Unavailable,
                    Class::Ok,
                    Class::Unset,
                ]
            } else {
                [
                    Class::Ok,
                    Class::Unreadable,
                    Class::Unavailable,
                    Class::Unset,
                    Class::Missing,
                ]
            };
            for class in order {
                if reads.iter().any(|read| read.class == class) {
                    let mut pointers = Vec::new();
                    let mut reasons = Vec::new();
                    for read in reads.iter().filter(|read| read.class == class) {
                        push_unique(&mut pointers, &read.pointer);
                        if let Some(reason) = &read.reason {
                            push_unique(&mut reasons, reason);
                        }
                    }
                    return PropertyCheck {
                        property: name.clone(),
                        class,
                        pointer: pointers.join(", "),
                        reason: (!reasons.is_empty()).then(|| reasons.join("; ")),
                    };
                }
            }
            PropertyCheck {
                property: name.clone(),
                class: Class::Unavailable,
                pointer: String::new(),
                reason: Some("the property has no read binding".to_owned()),
            }
        })
        .collect()
}

fn push_unique(values: &mut Vec<String>, value: &str) {
    if !values.iter().any(|seen| seen == value) {
        values.push(value.to_owned());
    }
}

fn classify_reference(
    name: &str,
    property: &PropertyDef,
    reference: &ReadRef,
    flag: bool,
    sources: &Sources,
) -> PropertyCheck {
    // Keep the definition's pointer, never the resolved context value.
    let mut result = PropertyCheck {
        property: name.to_owned(),
        class: Class::Unavailable,
        pointer: format!("{}:{}", reference.source, reference.pointer),
        reason: None,
    };
    if sources.get(&reference.source).is_none() {
        result.reason = Some(
            sources
                .failure(&reference.source)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("source `{}` was not read", reference.source)),
        );
        return result;
    }
    if let Err(reason) = sources.resolve(&reference.pointer) {
        result.reason = Some(reason);
        return result;
    }
    let mut single = property.clone();
    single.read = vec![reference.clone()];
    single.default = None;
    if flag {
        single.kind = PropertyKind::Boolean;
    }
    let mut warnings = Warnings::new();
    let observed = observe_property(name, &single, sources, "check", &mut warnings);
    // What is at the pointer, by the rules a read follows (a `$id` segment included).
    let presence = sources.presence(&reference.source, &reference.pointer);
    result.class = match observed {
        Observed::Known(_) => Class::Ok,
        Observed::Absent => Class::Unset,
        Observed::Unknown if presence == Some(Presence::Missing) => Class::Missing,
        Observed::Unknown => Class::Unreadable,
    };
    result.reason = match result.class {
        Class::Missing => Some("the response has no such field".to_owned()),
        Class::Unreadable => Some(match warnings.iter().next() {
            Some(warning) => {
                // Reader warnings describe scalars with their value. Retain only the type.
                let found = ["string", "number", "boolean", "array", "object", "null"]
                    .into_iter()
                    .find(|kind| warning.found.starts_with(kind))
                    .unwrap_or("an unusable value");
                format!("expected {}, found {found}", warning.expected)
            }
            None => "the reader could not use the field".to_owned(),
        }),
        _ => None,
    };
    result
}

#[derive(Debug)]
struct Finding {
    property: String,
    class: Class,
    pointers: Vec<String>,
    items: usize,
    reasons: Vec<String>,
}

#[derive(Debug)]
struct KindReport {
    kind: String,
    section: String,
    singleton: bool,
    source: &'static str,
    listed: usize,
    read: usize,
    status: &'static str,
    counts: [usize; 5],
    findings: Vec<Finding>,
    reason: Option<String>,
    /// Only labels supplied by the project, never identities read from Roblox or state.
    not_on_roblox: Vec<String>,
}

impl KindReport {
    fn new(definition: &Definition) -> Self {
        Self {
            kind: definition.kind.clone(),
            section: definition
                .section
                .as_ref()
                .unwrap_or(&definition.kind)
                .clone(),
            singleton: definition.singleton,
            source: item_source(definition),
            listed: 0,
            read: 0,
            status: "ok",
            counts: [0; 5],
            findings: Vec::new(),
            reason: None,
            not_on_roblox: Vec::new(),
        }
    }

    fn add(&mut self, properties: Vec<PropertyCheck>) {
        self.read += 1;
        for property in properties {
            self.counts[property.class.index()] += 1;
            if matches!(property.class, Class::Ok | Class::Unset) {
                continue;
            }
            let index = match self.findings.iter().position(|finding| {
                finding.property == property.property && finding.class == property.class
            }) {
                Some(index) => index,
                None => {
                    self.findings.push(Finding {
                        property: property.property,
                        class: property.class,
                        pointers: Vec::new(),
                        items: 0,
                        reasons: Vec::new(),
                    });
                    self.findings.len() - 1
                }
            };
            let finding = &mut self.findings[index];
            finding.items += 1;
            push_unique(&mut finding.pointers, &property.pointer);
            if let Some(reason) = property.reason {
                push_unique(&mut finding.reasons, &reason);
            }
        }
        self.status = if self.mismatched() {
            "mismatch"
        } else if self.counts[Class::Unavailable.index()] > 0 {
            "unavailable"
        } else {
            "ok"
        };
    }

    fn mismatched(&self) -> bool {
        self.counts[Class::Missing.index()] + self.counts[Class::Unreadable.index()] > 0
    }

    fn unchecked(&self) -> bool {
        self.read == 0 || self.counts[Class::Unavailable.index()] > 0
    }

    fn to_json(&self) -> Value {
        let mut counts = serde_json::Map::new();
        for class in Class::ALL {
            counts.insert(class.name().to_owned(), json!(self.counts[class.index()]));
        }
        let mut findings: Vec<Value> = self
            .findings
            .iter()
            .map(|finding| {
                json!({
                    "property": finding.property,
                    "class": finding.class.name(),
                    "pointer": finding.pointers.join(", "),
                    "items": finding.items,
                    "of": self.read,
                    "reason": finding.reasons.join("; "),
                })
            })
            .collect();
        if let Some(reason) = &self.reason {
            // A failed list is a kind-level finding, with no property or pointer.
            findings.push(json!({
                "property": null, "class": "unavailable", "pointer": null,
                "items": 0, "of": self.read, "reason": reason,
            }));
        }
        let mut report = json!({
            "kind": self.kind, "section": self.section, "listed": self.listed,
            "read": self.read, "status": self.status, "counts": counts, "findings": findings,
            "source": self.source,
        });
        if !self.not_on_roblox.is_empty() {
            report["not_on_roblox"] = json!(self.not_on_roblox);
        }
        report
    }
}

struct Report {
    universe: String,
    environment: Option<String>,
    kinds: Vec<KindReport>,
}

impl Report {
    fn healthy(&self) -> bool {
        !self.kinds.iter().any(KindReport::mismatched)
    }

    fn to_json(&self) -> Value {
        json!({
            "universe": self.universe, "environment": self.environment,
            "kinds": self.kinds.iter().map(KindReport::to_json).collect::<Vec<_>>(),
            "healthy": self.healthy(),
        })
    }
}

pub(crate) async fn run<T: Transport, C: Clock>(
    args: CheckArgs,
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
    // Also redact local errors (for example a credential pasted into an argument or patch).
    let secrets: Vec<_> = credentials
        .api_key
        .iter()
        .chain(credentials.cookie.iter())
        .cloned()
        .collect();
    let mut buffer = Vec::new();
    let mut diagnostics = Vec::new();
    let outcome = match check(
        &args,
        lookup,
        credentials,
        transport,
        clock,
        &mut diagnostics,
    )
    .await
    {
        Ok(report) => {
            let printed = if args.json {
                serde_json::to_writer_pretty(&mut buffer, &report.to_json())
                    .map_err(std::io::Error::from)
                    .and_then(|()| writeln!(buffer))
            } else {
                print_text(&report, &mut buffer)
            };
            printed
                .map(|()| i32::from(!report.healthy()))
                .map_err(|error| format!("cannot write check report: {error}"))
        }
        Err(message) => Err(message),
    };
    let secrets: Vec<_> = secrets.iter().collect();
    let _ = write!(
        err,
        "{}",
        rollout_http::redact(&String::from_utf8_lossy(&diagnostics), &secrets)
    );
    match outcome {
        Ok(code) => {
            let safe = rollout_http::redact(&String::from_utf8_lossy(&buffer), &secrets);
            if let Err(error) = write!(out, "{safe}") {
                let _ = writeln!(err, "error: cannot write check report: {error}");
                return 1;
            }
            code
        }
        Err(message) => {
            let _ = writeln!(err, "error: {}", rollout_http::redact(&message, &secrets));
            1
        }
    }
}

async fn check<T: Transport, C: Clock>(
    args: &CheckArgs,
    lookup: &dyn Fn(&str) -> Option<String>,
    credentials: Credentials,
    transport: T,
    clock: C,
    diagnostics: &mut dyn Write,
) -> Result<Report, String> {
    if args
        .universe
        .as_ref()
        .is_some_and(|id| id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err("--universe must be a string of digits".to_owned());
    }
    let dir = args.project.as_deref().unwrap_or_else(|| Path::new("."));
    let project = read_project(dir)?;
    if project.is_none() && args.env.is_some() {
        return Err("--env requires a project with that environment".to_owned());
    }
    let environment = match &project {
        Some(project) => {
            let head = if args.env.is_none() {
                git_head(dir)
            } else {
                Head::Unavailable
            };
            if args.universe.is_some() {
                // An explicit universe also works outside git, as doctor does.
                let branch = match &head {
                    Head::Branch(branch) => Some(branch.as_str()),
                    _ => None,
                };
                select_environment(project, args.env.as_deref(), branch)
            } else {
                select_environment_for_head(project, args.env.as_deref(), &head)
            }
            .map_err(|error| error.to_string())?
        }
        None => None,
    };
    let universe = args
        .universe
        .clone()
        .or_else(|| environment.map(|environment| environment.universe.clone()))
        .ok_or_else(|| {
            "no universe selected; pass --universe or select a project environment with --env"
                .to_owned()
        })?;
    let patches = dir.join("patches");
    let loaded = rollout_overlay::load_spec(patches.is_dir().then_some(patches.as_path()))
        .map_err(|error| error.to_string())?;
    let all = definitions(&loaded.overlays)?;
    // With `--project`, the project's names are read from it as the other commands read it, with
    // its fragments in: a project that does not resolve is an error, not a check of less.
    let resolved = match project.as_ref().filter(|_| args.project.is_some()) {
        Some(project) => Some(resolve_fragments(dir, project, &all, lookup)?),
        None => None,
    };
    for kind in &args.kind {
        if !all.iter().any(|definition| matches_kind(definition, kind)) {
            return Err(format!("unknown kind `{kind}`"));
        }
    }
    let definitions: Vec<_> = all
        .iter()
        .filter(|definition| {
            args.kind.is_empty() || args.kind.iter().any(|kind| matches_kind(definition, kind))
        })
        .collect();
    let policy = if project
        .as_ref()
        .is_some_and(|project| project.auth == AuthMode::KeyOnly)
    {
        CookiePolicy::KeyOnly
    } else {
        CookiePolicy::Allow
    };
    let state_key = project
        .as_ref()
        .map(|project| require_state_key(project.state_backend(), &credentials))
        .unwrap_or(Ok(()));
    let client = Arc::new(
        Client::new(
            Arc::new(loaded.spec),
            Sender::new(CheckTransport(transport), clock, RetryPolicy::default()),
            credentials,
        )
        .with_cookie_policy(policy),
    );
    let project_reads = match project.as_ref().zip(resolved.as_ref()) {
        Some((project, resolved)) => Some(ProjectReads {
            sections: environment
                .map(|environment| resolved.project.resolved_sections(environment))
                .ok_or_else(|| "no project environment selected; pass --env".to_owned()),
            // A list made for each item of the parent needs the parent's IDs, which only state holds.
            state: if definitions.iter().any(|definition| {
                item_source(definition) == "state" || definition.parent_section(&all).is_some()
            }) {
                read_state(
                    dir,
                    project,
                    environment,
                    Arc::clone(&client),
                    state_key,
                    diagnostics,
                )
                .await
            } else {
                Ok(State::new())
            },
        }),
        None => None,
    };
    let mut kinds = Vec::new();
    for definition in definitions {
        kinds.push(
            check_kind(
                &client,
                &all,
                definition,
                &universe,
                args.limit,
                project_reads.as_ref(),
            )
            .await,
        );
    }
    Ok(Report {
        universe,
        environment: environment.map(|environment| environment.name.clone()),
        kinds,
    })
}

fn matches_kind(definition: &Definition, kind: &str) -> bool {
    definition.kind == kind || definition.section.as_deref() == Some(kind)
}

fn item_source(definition: &Definition) -> &'static str {
    if definition.singleton || definition.list.is_some() {
        "list"
    } else if definition.id_is_label() {
        "project"
    } else {
        "state"
    }
}

struct ProjectReads {
    sections: Result<Map<String, Value>, String>,
    state: Result<State, String>,
}

async fn read_state<T: Transport, C: Clock>(
    dir: &Path,
    project: &Project,
    environment: Option<&Environment>,
    client: Arc<Client<T, C>>,
    state_key: Result<(), String>,
    diagnostics: &mut dyn Write,
) -> Result<State, String> {
    state_key?;
    let environment = environment
        .ok_or_else(|| "no project environment selected; pass --env to read state".to_owned())?;
    let backend = project.state_backend();
    let store = open_state(dir, backend, environment, Some(client), diagnostics)?;
    match store.read().await {
        Ok(Some(versioned)) => Ok(versioned.value),
        Ok(None) if backend == StateBackend::Local => Ok(State::new()),
        Ok(None) => Err("cannot read state: the data store state entry does not exist".to_owned()),
        Err(error) => {
            // State versions, malformed contents and lock holders may come from Roblox.
            // Do not format those values into a report. I/O errors from the guarded client
            // already have value-free messages; local file errors describe paths/access.
            let reason = match error {
                StoreError::Io(reason) => reason,
                // The failure of a save, which reading state never makes: nothing of Roblox's is shown.
                StoreError::SaveUnknown { .. } => {
                    "a save of state that may have been made failed".to_owned()
                }
                StoreError::State(StateError::NewerFormat { .. }) => {
                    "the state format is newer than this version of rollout".to_owned()
                }
                StoreError::Corrupt(_) | StoreError::State(_) => "corrupt state storage".to_owned(),
                StoreError::Conflict { .. } => "the state version changed".to_owned(),
                StoreError::Locked { .. } => "state is locked".to_owned(),
                StoreError::LockDamaged(_) => "the lock record is damaged".to_owned(),
                StoreError::LockMoved { .. } => "the lock changed".to_owned(),
            };
            Err(format!("cannot read state: {reason}"))
        }
    }
}

async fn check_kind<T: Transport, C: Clock>(
    client: &Client<T, C>,
    all: &[Definition],
    definition: &Definition,
    universe: &str,
    limit: usize,
    project: Option<&ProjectReads>,
) -> KindReport {
    let mut report = KindReport::new(definition);
    let context = ReadContext {
        experience_id: universe,
        parent_id: (definition.parent.as_deref() == Some("experience")).then_some(universe),
    };
    let mut warnings = Warnings::new();
    // Check only reads: a context value that only a write uses (the key a secret is sealed to) is
    // not asked for.
    let reads_context = reading_uses_context(definition, None)
        || listing_uses_context(definition)
        || labelling_uses_context(definition);
    let mut ctx = if reads_context {
        read_context_full(
            client,
            definition,
            definition.singleton.then_some(universe),
            &context,
            &mut warnings,
        )
        .await
    } else {
        ContextRead::default()
    };
    // Nor is a source that no property reads and only that context value comes from.
    let read_by_properties = sources_needed(definition, None);
    let for_context = context_sources(definition);
    let names: Vec<_> = definition
        .read
        .iter()
        .map(|(name, _)| name.clone())
        .filter(|name| {
            reads_context || read_by_properties.contains(name) || !for_context.contains(name)
        })
        .collect();
    if definition.singleton {
        report.listed = 1;
        let sources = read_sources(
            client,
            definition,
            universe,
            &context,
            &ctx,
            None,
            &names,
            &mut warnings,
        )
        .await;
        report.add(classify(definition, &sources, &ctx.values));
        return report;
    }
    if definition.list.is_none() {
        let Some(project) = project else {
            report.status = "unavailable";
            report.reason = Some(
                "Roblox cannot list these, so there is nothing to read without rollout's state; pass --project to read the ones in rollout's state"
                    .to_owned(),
            );
            return report;
        };
        let ids: Result<Vec<&str>, &String> = if definition.id_is_label() {
            project.sections.as_ref().map(|sections| {
                sections
                    .get(&report.section)
                    .and_then(Value::as_object)
                    .into_iter()
                    .flat_map(|items| items.keys().map(String::as_str))
                    .collect()
            })
        } else {
            project.state.as_ref().map(|state| {
                let prefix = format!("{}.", report.section);
                state
                    .resources
                    .iter()
                    .filter(|(address, _)| address.starts_with(&prefix))
                    .map(|(_, resource)| resource.id.as_str())
                    .collect()
            })
        };
        let ids = match ids {
            Ok(ids) => ids,
            Err(reason) => {
                report.status = "unavailable";
                report.reason = Some(reason.clone());
                return report;
            }
        };
        report.listed = ids.len();
        report.status = if definition.id_is_label() {
            "none named in the project"
        } else {
            "no items in state"
        };
        // plan::identifying_source is private. Keep its rule here: the first
        // non-optional source in definition order, irrespective of its properties.
        let identify = definition
            .read
            .iter()
            .find(|(_, source)| !source.optional)
            .map(|(name, _)| name.as_str());
        for id in ids.into_iter().take(limit) {
            let (sources, statuses) = read_sources_status(
                client,
                definition,
                id,
                &context,
                &ctx,
                None,
                &names,
                &mut warnings,
            )
            .await;
            if definition.id_is_label()
                && identify.is_some_and(|source| {
                    statuses
                        .iter()
                        .any(|(name, status)| name == source && *status == 404)
                })
            {
                report.not_on_roblox.push(id.to_owned());
                if report.read == 0 {
                    report.status = "not on Roblox yet";
                }
            } else {
                report.add(classify(definition, &sources, &ctx.values));
            }
        }
        return report;
    }
    // A list made for each value is made for the values the project names and the ones state's items
    // carry, which check knows only with a project ("A list made for each value" in `docs/13`).
    if let Some(list) = &definition.list
        && let Some(scope) = &list.scope
        && let Some(section) = definition.parent_section(all)
    {
        // A list made for each item of the parent: the values are the IDs state binds under the parent's
        // section, which check knows only with a project.
        let Some(project) = project else {
            report.status = "unavailable";
            report.reason = Some(format!(
                "Roblox lists these a {name} at a time and offers no list of them, so there is nothing to read without rollout's state; pass --project to read the ones for the {parent} in rollout's state",
                name = scope.property,
                parent = definition.parent.as_deref().unwrap_or("parent")
            ));
            return report;
        };
        let prefix = format!("{section}.");
        let ids: Vec<&str> = match &project.state {
            Ok(state) => state
                .resources
                .iter()
                .filter(|(address, _)| address.starts_with(&prefix))
                .map(|(_, resource)| resource.id.as_str())
                .collect(),
            Err(reason) => {
                report.status = "unavailable";
                report.reason = Some(reason.clone());
                return report;
            }
        };
        let values = scope_values(list, Vec::<&Value>::new(), ids);
        if values.is_empty() {
            report.status = "none bound in state";
            return report;
        }
        ctx.scope = Some(values);
    } else if let Some(list) = &definition.list
        && let Some(scope) = &list.scope
    {
        let Some(project) = project else {
            report.status = "unavailable";
            report.reason = Some(format!(
                "Roblox lists these a {name} at a time and offers no list of them, so there is nothing to read without a project; pass --project to read the ones it names",
                name = scope.property
            ));
            return report;
        };
        let items = match &project.sections {
            Ok(sections) => sections.get(&report.section).and_then(Value::as_object),
            Err(reason) => {
                report.status = "unavailable";
                report.reason = Some(reason.clone());
                return report;
            }
        };
        let named: Vec<&Value> = items
            .into_iter()
            .flat_map(|items| items.values())
            .filter_map(|item| item.get(&scope.property))
            .collect();
        let prefix = format!("{}.", report.section);
        let ids: Vec<&str> = project
            .state
            .as_ref()
            .ok()
            .into_iter()
            .flat_map(|state| state.resources.iter())
            .filter(|(address, _)| address.starts_with(&prefix))
            .map(|(_, resource)| resource.id.as_str())
            .collect();
        let values = scope_values(list, named, ids);
        if values.is_empty() {
            report.status = "none named in the project";
            return report;
        }
        ctx.scope = Some(values);
    }
    let items = match list_items(client, definition, &context, &ctx, &mut warnings).await {
        Ok(items) => items,
        Err(error) => {
            report.status = "unavailable";
            let reason = match error {
                EngineError::List { message, .. } => message,
                other => other.to_string(),
            };
            // The pager's messages carry no text of the server's own (not its cursor), so what it
            // says is what is shown.
            report.reason = Some(format!("could not be listed: {reason}"));
            return report;
        }
    };
    report.listed = items.len();
    if items.is_empty() {
        report.status = "no items";
    }
    for item in items.iter().take(limit) {
        let sources = read_sources(
            client,
            definition,
            &item.id,
            &context,
            &ctx,
            Some(&item.item),
            &names,
            &mut warnings,
        )
        .await;
        report.add(classify(definition, &sources, &ctx.values));
    }
    report
}

/// Enforce GET even if a patch points a read at a write operation. Successful JSON must stay
/// intact for classification; failed bodies and transport details can echo identities/secrets.
/// Replace them with status-based reasons before the client or engine formats an error.
struct CheckTransport<T>(T);

impl<T: Transport> Transport for CheckTransport<T> {
    /// A wrapper answers for the transport it wraps: it does not make a request any shorter.
    fn request_limit(&self) -> std::time::Duration {
        self.0.request_limit()
    }

    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        if request.method != Method::Get {
            return Err(TransportError::Other(
                "check only permits GET requests".to_owned(),
            ));
        }
        let mut response = self.0.send(request).await.map_err(|error| match error {
            TransportError::Timeout => TransportError::Timeout,
            TransportError::Connect(_) => TransportError::Connect("could not connect".to_owned()),
            TransportError::Other(_) => {
                TransportError::Other("read request could not be sent".to_owned())
            }
        })?;
        if !response.is_success() {
            let message = match response.status {
                401 => "authentication failed",
                403 => "access denied (check credential scopes and permissions)",
                404 => "not found",
                429 => "rate limited",
                500..=599 => "service error",
                _ => "read request failed",
            };
            response.headers = vec![("content-type".to_owned(), "application/json".to_owned())];
            response.body = json!({"message": message}).to_string().into_bytes();
        }
        Ok(response)
    }
}

fn print_text(report: &Report, out: &mut dyn Write) -> std::io::Result<()> {
    write!(out, "rollout check")?;
    if let Some(environment) = &report.environment {
        write!(out, ": {environment}")?;
    }
    writeln!(out, " (universe {})\n", report.universe)?;
    for kind in &report.kinds {
        write!(out, "{}", kind.section)?;
        if !kind.singleton && (kind.read > 0 || !kind.not_on_roblox.is_empty()) {
            if kind.read == kind.listed {
                write!(out, " ({} read)", kind.read)?;
            } else {
                write!(out, " ({} of {} read)", kind.read, kind.listed)?;
            }
        }
        if let Some(reason) = &kind.reason {
            writeln!(out, ": unavailable - {reason}")?;
            continue;
        }
        if matches!(
            kind.status,
            "no items" | "no items in state" | "none named in the project" | "none bound in state"
        ) {
            writeln!(out, ": {}", kind.status)?;
            continue;
        }
        let counts: Vec<_> = Class::ALL
            .into_iter()
            .filter_map(|class| {
                let count = kind.counts[class.index()];
                (count > 0).then(|| format!("{count} {}", class.name()))
            })
            .collect();
        let summary = if kind.status == "not on Roblox yet" {
            kind.status.to_owned()
        } else {
            counts.join(", ")
        };
        writeln!(out, ": {summary}")?;
        for label in &kind.not_on_roblox {
            writeln!(out, "  {label}: not on Roblox yet")?;
        }
        for finding in &kind.findings {
            writeln!(
                out,
                "  {:<12} {}  {}  {} of {} items",
                finding.class.name(),
                finding.property,
                finding.pointers.join(", "),
                finding.items,
                kind.read
            )?;
            let reason = if finding.class == Class::Missing {
                MISSING_HINT.to_owned()
            } else {
                finding.reasons.join("; ")
            };
            writeln!(out, "               {reason}")?;
        }
    }
    let mismatched = report.kinds.iter().filter(|kind| kind.mismatched()).count();
    let unchecked = report.kinds.iter().filter(|kind| kind.unchecked()).count();
    let missing: usize = report
        .kinds
        .iter()
        .map(|kind| kind.counts[Class::Missing.index()])
        .sum();
    let unreadable: usize = report
        .kinds
        .iter()
        .map(|kind| kind.counts[Class::Unreadable.index()])
        .sum();
    let subject = if mismatched == 1 {
        "1 kind has".to_owned()
    } else {
        format!("{mismatched} kinds have")
    };
    let unchecked_noun = if unchecked == 1 { "kind" } else { "kinds" };
    writeln!(
        out,
        "\nResult: {subject} fields that do not match ({missing} missing, {unreadable} unreadable). {unchecked} {unchecked_noun} could not be checked."
    )
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
