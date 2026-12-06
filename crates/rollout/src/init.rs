//! `rollout init`: write a small project starter without loading the spec or credentials.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use clap::Args;
use rollout_engine::{AuthMode, Environment, Project};
use serde_json::Map;

const PLACEHOLDER: &str = "YOUR_UNIVERSE_ID";

/// The first line of a new `rollout.yml`: the editor's language server (Red Hat's YAML extension) reads it and checks the
/// file against the schema of the version of rollout that wrote it, so the schema is the one that version reads. The
/// version is the crate's, taken when rollout is built. `rollout import` writes it too, into a `rollout.yml` it creates.
pub(crate) const SCHEMA_LINE: &str = concat!(
    "# yaml-language-server: $schema=https://raw.githubusercontent.com/nightcycle/rollout/v",
    env!("CARGO_PKG_VERSION"),
    "/schema/rollout.schema.json\n"
);

const EXAMPLES: &str = r#"
# auth: key-only # Reject properties that require a .ROBLOSECURITY cookie.

experience: {} # Remove {} when uncommenting settings below.
  # visibility: private # Allowed: public, private.
  # devices: [desktop, mobile, tablet] # Allowed: desktop, mobile, tablet, console, vr.
  # voiceChat: false # Allowed: true, false.

# passes:
#   vip:
#     name: VIP
#     price: 100
#     icon: assets/passes/vip.png

# badges:
#   welcome:
#     name: Welcome
#     icon: assets/badges/welcome.png

# Next: run rollout plan --env <name> to preview changes.
"#;

/// Where state lives, said outright so the file shows it: the data store is what a project that
/// says nothing gets, and the comment names the other choice.
const STATE: &str = "\n# State is kept in a data store in the experience. `state: local` keeps it in the project folder instead.\nstate: datastore\n";

#[derive(Debug, Args)]
pub struct InitArgs {
    /// The project directory; created if it does not exist.
    #[arg(long, value_name = "DIR", default_value = ".")]
    project: PathBuf,
    /// The environment to put in the starter file.
    #[arg(long, value_name = "NAME", default_value = "production", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    env: String,
    /// The experience's positive universe ID; otherwise a placeholder is written.
    #[arg(long, value_name = "ID", value_parser = universe_id)]
    universe: Option<String>,
    /// Replace an existing rollout.yml.
    #[arg(long)]
    force: bool,
}

pub(crate) fn run(args: InitArgs, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match run_inner(args, out) {
        Ok(()) => 0,
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            1
        }
    }
}

fn universe_id(value: &str) -> Result<String, String> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!(
            "--universe must be a string of digits, got `{value}`"
        ));
    }
    if value.bytes().all(|byte| byte == b'0') {
        return Err("--universe must be positive, not zero".to_owned());
    }
    Ok(value.to_owned())
}

fn starter(environment: &str, universe: &str) -> Result<String, String> {
    // Use the engine's serializer so arbitrary environment names and digit strings
    // are quoted correctly. A symbolic placeholder is rejected only when read later.
    let project = Project {
        environments: vec![Environment {
            name: environment.to_owned(),
            universe: universe.to_owned(),
            branches: Vec::new(),
            overrides: None,
        }],
        auth: AuthMode::default(),
        // Said below, after the environments, with the comment that goes with it.
        state: None,
        observe: Vec::new(),
        sections: Map::new(),
    };
    let environment = project
        .to_yaml_string()
        .map_err(|error| error.to_string())?;
    Ok(format!(
        "{SCHEMA_LINE}# Starting from an existing experience? Use `rollout import` instead.\n{environment}{STATE}{EXAMPLES}"
    ))
}

fn run_inner(args: InitArgs, out: &mut dyn Write) -> Result<(), String> {
    let text = starter(&args.env, args.universe.as_deref().unwrap_or(PLACEHOLDER))?;
    std::fs::create_dir_all(&args.project)
        .map_err(|error| format!("cannot create {}: {error}", args.project.display()))?;
    let path = args.project.join("rollout.yml");
    let mut options = OpenOptions::new();
    options.write(true);
    if args.force {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }
    let mut file = options.open(&path).map_err(|error| {
        if error.kind() == ErrorKind::AlreadyExists {
            "rollout.yml already exists; use --force to replace it".to_owned()
        } else {
            format!("cannot write {}: {error}", path.display())
        }
    })?;
    file.write_all(text.as_bytes())
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    writeln!(out, "Wrote rollout.yml").map_err(|error| error.to_string())?;
    if let Some(message) = complete_gitignore(&args.project)? {
        writeln!(out, "{message}").map_err(|error| error.to_string())?;
    }
    if args.universe.is_none() {
        writeln!(
            out,
            "First: replace {PLACEHOLDER} in rollout.yml with your universe ID."
        )
        .map_err(|error| error.to_string())?;
    }
    writeln!(out, "{}", next_line(&args.env, &args.project)).map_err(|error| error.to_string())
}

/// Init's last line: the command to run next, which a person can paste in the folder they ran init in. It names the
/// environment, and the project when init was given one, as the way-out commands do (`plan::engine_message`).
pub(crate) fn next_line(env: &str, project: &Path) -> String {
    let mut command = crate::plan::flag_with("--env", env);
    if project != Path::new(".") {
        command.push(' ');
        command.push_str(&crate::plan::flag_with(
            "--project",
            &project.to_string_lossy(),
        ));
    }
    format!("Next: set ROLLOUT_API_KEY, then run: rollout doctor {command}")
}

fn complete_gitignore(project: &Path) -> Result<Option<String>, String> {
    let path = project.join(".gitignore");
    let (existing, is_new) = match std::fs::read(&path) {
        Ok(bytes) => (bytes, false),
        Err(error) if error.kind() == ErrorKind::NotFound => (Vec::new(), true),
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    let missing: Vec<_> = [
        (".env", "# Local credentials."),
        (".rollout/", "# Local rollout state and cache."),
    ]
    .into_iter()
    .filter(|(pattern, _)| {
        !existing
            .split(|byte| *byte == b'\n')
            .any(|line| line.strip_suffix(b"\r").unwrap_or(line) == pattern.as_bytes())
    })
    .collect();
    if missing.is_empty() {
        return Ok(None);
    }
    let newline = if existing.windows(2).any(|pair| pair == b"\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut addition = String::new();
    if !existing.is_empty() && !existing.ends_with(b"\n") {
        addition.push_str(newline);
    }
    for (pattern, comment) in &missing {
        addition.push_str(&format!("{comment}{newline}{pattern}{newline}"));
    }
    let mut options = OpenOptions::new();
    options.append(true);
    if is_new {
        options.create_new(true);
    }
    options
        .open(&path)
        .and_then(|mut file| file.write_all(addition.as_bytes()))
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    Ok(Some(if is_new {
        "Wrote .gitignore".to_owned()
    } else {
        let names: Vec<_> = missing.iter().map(|(pattern, _)| *pattern).collect();
        format!("Added {} to .gitignore", names.join(" and "))
    }))
}

#[cfg(test)]
#[path = "init_tests.rs"]
mod tests;
