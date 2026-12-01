//! Inspect the overlays already loaded for this command, and write a project patch.

use std::io::Write;
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use rollout_overlay::{LoadedSpec, Origin, Overlay};
use rollout_resources::{ContractProblem, Definition};

use crate::context::definitions;
use crate::import::rfc3339_utc;

#[derive(Debug, Args)]
pub struct PatchArgs {
    #[command(subcommand)]
    command: PatchCommand,
}

#[derive(Debug, Subcommand)]
enum PatchCommand {
    /// List overlays, exiting 1 if any patch no longer changes the spec or a definition.
    Check(CheckArgs),
    /// Write a patch that changes where one property is read from or written to.
    New(NewArgs),
}

#[derive(Debug, Args)]
struct CheckArgs {
    /// The project directory, whose patches folder is read. Default: the current directory.
    #[arg(long, value_name = "DIR")]
    project: Option<PathBuf>,
}

#[derive(Debug, Args)]
struct NewArgs {
    /// The patch's name: 1 to 64 letters, digits, `-` and `_`. It becomes patches/<name>.yml.
    name: String,
    /// The project directory. Its patches folder is created when missing.
    #[arg(long, value_name = "DIR", default_value = ".")]
    project: PathBuf,
    /// The property to change, as `<kind>.<property>`, such as `pass.price`.
    #[arg(long, value_name = "KIND.PROPERTY")]
    property: String,
    /// Where to read it from, as `source:/pointer`. Repeat for alternatives, in order.
    #[arg(long = "read", value_name = "SOURCE:/POINTER")]
    read: Vec<String>,
    /// Where to write it to, as `target:/pointer`. Repeat to write to several places.
    #[arg(long = "write", value_name = "TARGET:/POINTER")]
    write: Vec<String>,
    /// Mark the property as left out of the response by Roblox while it is not set, so a
    /// missing field reads as "not set" and not as unknown.
    #[arg(long)]
    omitted_when_unset: bool,
    /// Why the patch exists. By default, a line that states the change.
    #[arg(long, value_name = "TEXT")]
    reason: Option<String>,
    /// Replace the file if it exists.
    #[arg(long)]
    force: bool,
    /// Record today's date as the day the patch was verified. Use it once `rollout plan` has
    /// come back clean with the patch in place.
    #[arg(long)]
    verified: bool,
}

impl PatchArgs {
    /// True for `patch new`, which works on its own project, not the current directory's.
    pub(crate) fn is_new(&self) -> bool {
        matches!(self.command, PatchCommand::New(_))
    }

    /// True for `patch check --project <dir>`, which reads that project's patches.
    pub(crate) fn is_check_in_project(&self) -> bool {
        matches!(
            &self.command,
            PatchCommand::Check(CheckArgs { project: Some(_) })
        )
    }
}

pub(crate) fn run(
    args: PatchArgs,
    loaded: &LoadedSpec,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    match args.command {
        PatchCommand::Check(_) => check(loaded, out, err),
        PatchCommand::New(_) => crate::EXIT_USAGE,
    }
}

/// What `patch check` and `doctor` know about one overlay.
#[derive(Debug, Clone)]
pub(crate) struct OverlayStatus {
    pub(crate) name: String,
    pub(crate) origin: Origin,
    pub(crate) reason: String,
    /// The overlay has an `operations` or `spec` part.
    touches_spec: bool,
    /// The overlay has a `resources` part for a kind rollout knows.
    has_resources: bool,
    stale: bool,
}

impl OverlayStatus {
    /// True when the overlay changes neither the spec nor any definition, so it can be deleted.
    pub(crate) fn is_stale(&self) -> bool {
        self.stale
    }

    /// What to print after `stale - `.
    fn stale_text(&self) -> String {
        match (self.touches_spec, self.has_resources) {
            (true, false) => self.reason.clone(),
            (true, true) => {
                "changes neither the spec nor a definition; it can be deleted".to_owned()
            }
            (false, _) => "changes no definition; it can be deleted".to_owned(),
        }
    }
}

/// Whether each overlay still does anything. A spec part is stale when it no longer changes the
/// spec. A definition part is stale when the definitions come out the same with and without it,
/// every other overlay applied either way. An overlay with both parts is stale only when both
/// are. The same judgement serves `patch check` and `doctor`.
pub(crate) fn overlay_statuses(loaded: &LoadedSpec) -> Result<Vec<OverlayStatus>, String> {
    let kinds: Vec<String> = rollout_resources::builtin()
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|definition| definition.kind)
        .collect();
    let all = definitions(&loaded.overlays)?;
    let mut out = Vec::with_capacity(loaded.overlays.len());
    for (index, (overlay, applied)) in loaded.overlays.iter().zip(&loaded.applied).enumerate() {
        let has_resources = kinds
            .iter()
            .any(|kind| overlay.resource_patch(kind).is_some());
        let spec_changes = applied.touches_spec && applied.changed;
        let definitions_change = has_resources && {
            let others: Vec<Overlay> = loaded
                .overlays
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .map(|(_, overlay)| overlay.clone())
                .collect();
            // A set of overlays that no longer loads without this one needs it.
            definitions(&others)
                .map(|without| without != all)
                .unwrap_or(true)
        };
        out.push(OverlayStatus {
            name: overlay.name.clone(),
            origin: overlay.origin,
            reason: overlay.reason.clone(),
            touches_spec: applied.touches_spec,
            has_resources,
            stale: !spec_changes && !definitions_change,
        });
    }
    Ok(out)
}

fn check(loaded: &LoadedSpec, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let statuses = match overlay_statuses(loaded) {
        Ok(statuses) => statuses,
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            return 1;
        }
    };
    let mut stale = false;
    for status in &statuses {
        let text = if status.is_stale() {
            stale = true;
            format!("stale - {}", status.stale_text())
        } else {
            format!("active - {}", status.reason)
        };
        let _ = writeln!(out, "{} ({}): {text}", status.name, status.origin);
    }
    i32::from(stale)
}

/// `rollout patch check --project <dir>`: reads `<dir>/patches`, and nothing else.
pub(crate) fn run_check_in_project(
    args: PatchArgs,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let PatchCommand::Check(args) = args.command else {
        return crate::EXIT_USAGE;
    };
    let Some(project) = args.project else {
        return crate::EXIT_USAGE;
    };
    let patches = project.join("patches");
    match rollout_overlay::load_spec(patches.is_dir().then_some(patches.as_path())) {
        Ok(loaded) => check(&loaded, out, err),
        Err(error) => {
            let _ = writeln!(err, "error: {error}");
            1
        }
    }
}

/// A failed command: its exit code and the text after `error: `.
struct Failure(i32, String);

fn usage(message: impl Into<String>) -> Failure {
    Failure(crate::EXIT_USAGE, message.into())
}

fn failed(message: impl Into<String>) -> Failure {
    Failure(1, message.into())
}

/// `rollout patch new`. `now` is the time in Unix seconds, for the `verified` date.
pub(crate) fn run_new(
    args: PatchArgs,
    now: &dyn Fn() -> u64,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let PatchCommand::New(args) = args.command else {
        return crate::EXIT_USAGE;
    };
    match new_patch(&args, now(), out) {
        Ok(()) => 0,
        Err(Failure(code, message)) => {
            let _ = writeln!(err, "error: {message}");
            code
        }
    }
}

/// What the patch file says.
struct Draft<'a> {
    kind: &'a str,
    property: &'a str,
    reason: String,
    verified: Option<String>,
    read: &'a [String],
    write: &'a [String],
    omitted_when_unset: bool,
    undocumented: bool,
}

impl Draft<'_> {
    fn render(&self) -> String {
        let mut text = format!("rollout-patch:\n  reason: {}\n", scalar(&self.reason));
        if let Some(date) = &self.verified {
            text.push_str(&format!("  verified: {date}\n"));
        }
        text.push_str(&format!(
            "resources:\n  {}:\n    properties:\n      {}:\n",
            scalar(self.kind),
            scalar(self.property)
        ));
        for (key, values) in [("read", self.read), ("write", self.write)] {
            match values {
                [] => {}
                [only] => text.push_str(&format!("        {key}: {}\n", scalar(only))),
                many => {
                    text.push_str(&format!("        {key}:\n"));
                    for value in many {
                        text.push_str(&format!("          - {}\n", scalar(value)));
                    }
                }
            }
        }
        if self.omitted_when_unset {
            text.push_str(
                "        omitted-when-unset: true
",
            );
        }
        if self.undocumented {
            text.push_str("        undocumented: true\n");
        }
        text
    }
}

/// A YAML scalar, quoted only when YAML needs it. Text that spans lines is double-quoted.
fn scalar(text: &str) -> String {
    match serde_yaml_ng::to_string(text) {
        Ok(yaml) if !yaml.trim_end().contains('\n') => yaml.trim_end().to_owned(),
        _ => serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned()),
    }
}

fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn join_names(names: &[String]) -> String {
    names.join(", ")
}

/// Checks `name:/pointer` against the names that may start it.
fn check_reference(flag: &str, text: &str, valid: &[String]) -> Result<(), Failure> {
    let names = join_names(valid);
    let (name, pointer) = text.split_once(':').ok_or_else(|| {
        failed(format!(
            "{flag} `{text}`: expected `name:/pointer`; valid names: {names}"
        ))
    })?;
    if name.is_empty() || name.contains('/') || !valid_pointer(pointer) {
        return Err(failed(format!(
            "{flag} `{text}`: expected `name:/pointer`; valid names: {names}"
        )));
    }
    if !valid.iter().any(|candidate| candidate == name) {
        return Err(failed(format!(
            "{flag} `{text}`: unknown name `{name}`; valid names: {names}"
        )));
    }
    Ok(())
}

/// RFC 6901: empty, or `/` segments in which `~` is followed by `0` or `1`.
fn valid_pointer(text: &str) -> bool {
    if text.is_empty() {
        return true;
    }
    if !text.starts_with('/') {
        return false;
    }
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '~' && !matches!(chars.next(), Some('0' | '1')) {
            return false;
        }
    }
    true
}

fn problem_key(problem: &ContractProblem) -> (String, String, String) {
    (
        problem.kind.clone(),
        problem.location.clone(),
        problem.message.clone(),
    )
}

/// The overlays as the project would load them with `extra` in place of any project
/// overlay of the same name: built-in first, then project files in name order.
fn overlays_with(existing: &[Overlay], extra: Option<Overlay>, name: &str) -> Vec<Overlay> {
    let mut built_in = Vec::new();
    let mut project = Vec::new();
    for overlay in existing {
        match overlay.origin {
            Origin::Builtin => built_in.push(overlay.clone()),
            Origin::Project if overlay.name != name => project.push(overlay.clone()),
            Origin::Project => {}
        }
    }
    project.extend(extra);
    project.sort_by(|left, right| left.name.cmp(&right.name));
    built_in.extend(project);
    built_in
}

fn new_patch(args: &NewArgs, now: u64, out: &mut dyn Write) -> Result<(), Failure> {
    if !valid_name(&args.name) {
        return Err(usage(format!(
            "`{}` is not a valid patch name; use 1 to 64 letters, digits, `-` and `_`",
            args.name
        )));
    }
    let (kind, property) = args
        .property
        .split_once('.')
        .filter(|(kind, property)| !kind.is_empty() && !property.is_empty())
        .ok_or_else(|| {
            usage(format!(
                "--property `{}` must look like `<kind>.<property>`, such as `pass.price`",
                args.property
            ))
        })?;
    if args.read.is_empty() && args.write.is_empty() && !args.omitted_when_unset {
        return Err(usage(
            "give at least one --read, --write or --omitted-when-unset",
        ));
    }
    if !args.project.is_dir() {
        return Err(failed(format!(
            "{} is not a directory",
            args.project.display()
        )));
    }
    let file = args
        .project
        .join("patches")
        .join(format!("{}.yml", args.name));
    if file.exists() && !args.force {
        return Err(failed(format!(
            "patches/{}.yml already exists; pass --force to replace it",
            args.name
        )));
    }

    let patches = args.project.join("patches");
    let loaded = rollout_overlay::load_spec(patches.is_dir().then_some(patches.as_path()))
        .map_err(|error| failed(error.to_string()))?;
    let existing = overlays_with(&loaded.overlays, None, &args.name);
    let before = definitions(&existing).map_err(failed)?;
    let definition = find_property(&before, kind, property)?;
    check_references(args, definition)?;

    let reason = args.reason.clone().unwrap_or_else(|| {
        default_reason(
            kind,
            property,
            &args.read,
            &args.write,
            args.omitted_when_unset,
        )
    });
    let mut draft = Draft {
        kind,
        property,
        reason,
        verified: args
            .verified
            .then(|| rfc3339_utc(now).chars().take(10).collect()),
        read: &args.read,
        write: &args.write,
        omitted_when_unset: args.omitted_when_unset,
        undocumented: false,
    };
    let baseline: Vec<_> = rollout_resources::validate(definition, &loaded.spec)
        .iter()
        .map(problem_key)
        .collect();
    let mut new_problems = new_problems(&draft, &loaded, &existing, &args.name, &baseline)?;
    let mut marked = false;
    if !new_problems.is_empty()
        && new_problems.iter().all(|problem| {
            matches!(
                problem.kind.as_str(),
                "unknown-pointer" | "unknown-write-pointer"
            )
        })
    {
        draft.undocumented = true;
        marked = true;
        new_problems = self::new_problems(&draft, &loaded, &existing, &args.name, &baseline)?;
    }
    if !new_problems.is_empty() {
        let mut message = format!("the patch would break the `{kind}` definition:");
        for problem in &new_problems {
            message.push_str(&format!("\n  {}: {}", problem.location, problem.message));
        }
        message.push_str("\nnothing was written");
        return Err(failed(message));
    }

    write_file(&file, &draft.render())?;
    if marked {
        let _ = writeln!(
            out,
            "The spec does not document that field, so the property is marked undocumented."
        );
    }
    let _ = writeln!(out, "Wrote patches/{}.yml", args.name);
    match &draft.verified {
        Some(date) => {
            let _ = writeln!(out, "Recorded verified: {date}.");
        }
        None => {
            let _ = writeln!(
                out,
                "Run rollout plan to check it. Once it comes back clean, run this command again with --verified --force to record the date."
            );
        }
    }
    Ok(())
}

fn find_property<'a>(
    definitions: &'a [Definition],
    kind: &str,
    property: &str,
) -> Result<&'a Definition, Failure> {
    let Some(definition) = definitions.iter().find(|entry| entry.kind == kind) else {
        let kinds: Vec<String> = definitions.iter().map(|entry| entry.kind.clone()).collect();
        return Err(failed(format!(
            "unknown kind `{kind}`; kinds: {}",
            join_names(&kinds)
        )));
    };
    if definition.property(property).is_none() {
        let names: Vec<String> = definition
            .properties
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        return Err(failed(format!(
            "`{kind}` has no property `{property}`; properties: {}",
            join_names(&names)
        )));
    }
    Ok(definition)
}

fn check_references(args: &NewArgs, definition: &Definition) -> Result<(), Failure> {
    let mut sources = vec!["item".to_owned()];
    sources.extend(definition.read.iter().map(|(name, _)| name.clone()));
    for text in &args.read {
        check_reference("--read", text, &sources)?;
    }
    let mut targets = Vec::new();
    if definition.create.is_some() {
        targets.push("create".to_owned());
    }
    targets.extend(definition.update.iter().map(|(name, _)| name.clone()));
    for text in &args.write {
        check_reference("--write", text, &targets)?;
    }
    Ok(())
}

fn default_reason(
    kind: &str,
    property: &str,
    read: &[String],
    write: &[String],
    omitted_when_unset: bool,
) -> String {
    let mut parts = Vec::new();
    if !read.is_empty() {
        parts.push(format!("Read {kind}.{property} from {}.", read.join(", ")));
    }
    if !write.is_empty() {
        parts.push(format!("Write {kind}.{property} to {}.", write.join(", ")));
    }
    if omitted_when_unset {
        parts.push(format!(
            "Roblox leaves {kind}.{property} out of the response when it is not set."
        ));
    }
    parts.join(" ")
}

/// The problems the patch adds to its kind's definition, beyond those already there.
fn new_problems(
    draft: &Draft<'_>,
    loaded: &LoadedSpec,
    existing: &[Overlay],
    name: &str,
    baseline: &[(String, String, String)],
) -> Result<Vec<ContractProblem>, Failure> {
    let overlay = Overlay::from_yaml_str(name, Origin::Project, &draft.render())
        .map_err(|error| failed(error.to_string()))?;
    let overlays = overlays_with(existing, Some(overlay), name);
    let after = definitions(&overlays)
        .map_err(|error| failed(format!("the patch does not load: {error}")))?;
    let Some(definition) = after.iter().find(|entry| entry.kind == draft.kind) else {
        return Ok(Vec::new());
    };
    Ok(rollout_resources::validate(definition, &loaded.spec)
        .into_iter()
        .filter(|problem| !baseline.contains(&problem_key(problem)))
        .collect())
}

fn write_file(file: &Path, text: &str) -> Result<(), Failure> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| failed(format!("cannot create {}: {error}", parent.display())))?;
    }
    std::fs::write(file, text)
        .map_err(|error| failed(format!("cannot write {}: {error}", file.display())))
}

#[cfg(test)]
#[path = "patch_tests.rs"]
mod tests;
