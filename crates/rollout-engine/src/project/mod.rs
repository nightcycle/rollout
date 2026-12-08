//! Project file (`rollout.yml`) loading, serialization, environment selection,
//! override merging, dotted-path access, and git branch detection.

use std::path::Path;
use std::process::Command;

use rollout_resources::{Definition, PropertyKind};
use serde_json::{Map, Number as JsonNumber, Value};
use serde_yaml_ng::{Mapping as YamlMapping, Number as YamlNumber, Value as YamlValue};

mod include;

pub use include::{
    ChosenFragment, DiskFiles, EntryKind, FoundBy, INCLUDE_KEY, JSON_KEY, Origins, ProjectFiles,
    ResolvedProject, SectionInclude,
};

#[cfg(test)]
mod include_tests;

#[cfg(test)]
mod json_file_tests;

#[cfg(test)]
mod json_file_plan_tests;

/// The top-level key that names the sections of the kinds read on request (`observed.on-request`): `observe`.
pub const OBSERVE_KEY: &str = "observe";
#[cfg(test)]
mod tests;

#[cfg(test)]
mod observe_tests;

/// A loaded `rollout.yml` project file.
#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    /// Environments in file order.
    pub environments: Vec<Environment>,
    /// Authentication mode (`allow-cookie` by default).
    pub auth: AuthMode,
    /// Where each environment keeps its state, as the file says. `None` when the file has no
    /// `state` key, which means the data store: [`Project::state_backend`] gives what is used.
    /// The two are kept apart because a project that says nothing is not the same as one that
    /// chose, and a file that is written again must say again only what it said.
    pub state: Option<StateBackend>,
    /// The sections of kinds that are read only on request, which the project asks `plan` and `import` to read
    /// (`observe: [videoThumbnails]`, "A kind that is only observed" in `docs/13`). Empty when the file has no
    /// `observe`. Which names are sections of such kinds is judged by the engine, which has the definitions.
    pub observe: Vec<String>,
    /// Resource sections (`experience`, `places`, `passes`, ...) in file order.
    pub sections: Map<String, Value>,
}

/// One target Roblox experience declared under `environments`.
#[derive(Debug, Clone, PartialEq)]
pub struct Environment {
    pub name: String,
    pub universe: String,
    pub branches: Vec<String>,
    pub overrides: Option<Map<String, Value>>,
}

/// Controls whether cookie-authenticated properties are allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthMode {
    #[default]
    AllowCookie,
    KeyOnly,
}

/// The storage selected for every environment in a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StateBackend {
    /// A folder in the project, `.rollout/state/<env>/`.
    Local,
    /// A data store in the environment's experience. What a project gets when its file says
    /// nothing about state.
    #[default]
    DataStore,
}

/// Error returned while loading, saving, or selecting from a [`Project`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProjectError {
    #[error("invalid YAML: {0}")]
    Yaml(String),
    #[error("invalid project: {}", format_invalid(.location, .message))]
    Invalid { location: String, message: String },
    #[error("unknown environment `{}` (known: {})", .name, format_known(.known))]
    UnknownEnvironment { name: String, known: Vec<String> },
    #[error(
        "cannot tell which environment to use: this directory is not in a git repository, or git could not be run. Pass --env to choose one"
    )]
    NoGit,
    #[error(
        "cannot tell which environment to use: git is on a detached HEAD, so there is no branch to look up. Pass --env to choose one"
    )]
    DetachedHead,
}

impl Project {
    /// Parse and validate a `rollout.yml` document.
    pub fn from_yaml_str(text: &str) -> Result<Project, ProjectError> {
        let raw: YamlValue =
            serde_yaml_ng::from_str(text).map_err(|err| ProjectError::Yaml(err.to_string()))?;

        let YamlValue::Mapping(root) = raw else {
            return Err(invalid(
                "",
                format!("document must be a map, found {}", yaml_kind(&raw)),
            ));
        };

        let mut environments: Option<Vec<Environment>> = None;
        let mut auth = AuthMode::default();
        let mut state = None;
        let mut observe = Vec::new();
        let mut sections = Map::new();

        for (key_val, value) in root {
            let YamlValue::String(key) = key_val else {
                return Err(invalid(
                    "",
                    format!(
                        "top-level keys must be strings, found {}",
                        yaml_kind(&key_val)
                    ),
                ));
            };

            match key.as_str() {
                "environments" => {
                    environments = Some(parse_environments(value)?);
                }
                "auth" => {
                    auth = parse_auth(value)?;
                }
                "state" => {
                    state = Some(match value.as_str() {
                        Some("local") => StateBackend::Local,
                        Some("datastore") => StateBackend::DataStore,
                        _ => return Err(invalid("state", "expected `local` or `datastore`")),
                    });
                }
                "observe" => {
                    observe = parse_observe(value)?;
                }
                INCLUDE_KEY => {
                    return Err(invalid(
                        INCLUDE_KEY,
                        "`$include` is not allowed at the top of the file; it goes under a section, or under a label in a section",
                    ));
                }
                _ => {
                    let YamlValue::Mapping(mapping) = value else {
                        return Err(invalid(
                            &key,
                            format!("section `{key}` must be a map, found {}", yaml_kind(&value)),
                        ));
                    };
                    let map = yaml_mapping_to_json_map(mapping, &key)?;
                    sections.insert(key, Value::Object(map));
                }
            }
        }

        let Some(environments) = environments else {
            return Err(invalid(
                "environments",
                "missing required `environments` map",
            ));
        };
        check_labels(&sections, "")?;

        Ok(Project {
            environments,
            auth,
            state,
            observe,
            sections,
        })
    }

    /// Where state is kept: what the file says, and the data store when it says nothing.
    pub fn state_backend(&self) -> StateBackend {
        self.state.unwrap_or_default()
    }

    /// The file as YAML: `environments`, then a non-default `auth` and a `state` the file set,
    /// then the sections in order. A `state` that was left out is left out again, and one that
    /// was set is written whichever it is: `state: local` must not be dropped as if it were the
    /// default, or the next read would take the project to the data store.
    pub fn to_yaml_string(&self) -> Result<String, ProjectError> {
        let mut root = YamlMapping::new();

        let mut envs_map = YamlMapping::new();
        for env in &self.environments {
            let mut env_map = YamlMapping::new();
            env_map.insert(
                YamlValue::String("universe".to_owned()),
                universe_to_yaml(&env.universe),
            );
            if !env.branches.is_empty() {
                let branches = env
                    .branches
                    .iter()
                    .cloned()
                    .map(YamlValue::String)
                    .collect();
                env_map.insert(
                    YamlValue::String("branches".to_owned()),
                    YamlValue::Sequence(branches),
                );
            }
            if let Some(overrides) = &env.overrides {
                env_map.insert(
                    YamlValue::String("overrides".to_owned()),
                    YamlValue::Mapping(json_map_to_yaml_mapping(overrides)),
                );
            }
            envs_map.insert(
                YamlValue::String(env.name.clone()),
                YamlValue::Mapping(env_map),
            );
        }
        root.insert(
            YamlValue::String("environments".to_owned()),
            YamlValue::Mapping(envs_map),
        );

        if self.auth == AuthMode::KeyOnly {
            root.insert(
                YamlValue::String("auth".to_owned()),
                YamlValue::String("key-only".to_owned()),
            );
        }

        if let Some(backend) = self.state {
            let word = match backend {
                StateBackend::Local => "local",
                StateBackend::DataStore => "datastore",
            };
            root.insert(
                YamlValue::String("state".to_owned()),
                YamlValue::String(word.to_owned()),
            );
        }

        if !self.observe.is_empty() {
            root.insert(
                YamlValue::String("observe".to_owned()),
                YamlValue::Sequence(
                    self.observe
                        .iter()
                        .cloned()
                        .map(YamlValue::String)
                        .collect(),
                ),
            );
        }

        for (name, value) in &self.sections {
            if matches!(
                name.as_str(),
                "environments" | "auth" | "state" | OBSERVE_KEY
            ) {
                return Err(invalid(name, format!("section name `{name}` is reserved")));
            }
            root.insert(YamlValue::String(name.clone()), json_to_yaml(value));
        }

        serde_yaml_ng::to_string(&YamlValue::Mapping(root))
            .map_err(|err| ProjectError::Yaml(err.to_string()))
    }

    /// Look up an environment by name.
    pub fn environment(&self, name: &str) -> Option<&Environment> {
        self.environments.iter().find(|env| env.name == name)
    }

    /// The sections with the overrides of the environment of this name applied. The overrides are
    /// this project's own, so a project whose `$json` files are read (see `resolve_includes`) merges
    /// what its files hold, and no caller can hand it the overrides of another copy of the project.
    /// A name that is none of the project's environments applies none.
    pub fn resolved_sections(&self, environment: &str) -> Map<String, Value> {
        let mut sections = self.sections.clone();
        // The sections of the kinds the project asks to have read ride with the sections, so that `plan` and `import`,
        // which are given only these, see them; an environment's override of `observe` replaces the list.
        if !self.observe.is_empty() {
            sections.insert(
                OBSERVE_KEY.to_owned(),
                Value::Array(self.observe.iter().cloned().map(Value::String).collect()),
            );
        }
        if let Some(overrides) = self
            .environment(environment)
            .and_then(|environment| environment.overrides.as_ref())
        {
            merge_maps(&mut sections, overrides);
        }
        sections
    }
}

/// Which environment to use.
/// - `explicit` given: that environment, or `UnknownEnvironment`.
/// - otherwise, with a branch: the first environment, in file order, one of whose `branches`
///   patterns matches it.
/// - otherwise `Ok(None)`: nothing to do.
pub fn select_environment<'a>(
    project: &'a Project,
    explicit: Option<&str>,
    branch: Option<&str>,
) -> Result<Option<&'a Environment>, ProjectError> {
    if let Some(name) = explicit {
        if let Some(env) = project.environment(name) {
            return Ok(Some(env));
        }
        let known = project
            .environments
            .iter()
            .map(|env| env.name.clone())
            .collect();
        return Err(ProjectError::UnknownEnvironment {
            name: name.to_owned(),
            known,
        });
    }

    let Some(branch_name) = branch else {
        return Ok(None);
    };

    let matched = project.environments.iter().find(|env| {
        env.branches
            .iter()
            .any(|pattern| glob_match(pattern, branch_name))
    });
    Ok(matched)
}

/// `*` matches any run of characters, including `/` and the empty string.
/// `?` matches exactly one character. Everything else matches itself.
/// The whole text must match.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let txt: Vec<char> = text.chars().collect();

    let mut pi = 0usize;
    let mut ti = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < txt.len() {
        if pi < pat.len() && (pat[pi] == '?' || pat[pi] == txt[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == '*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < pat.len() && pat[pi] == '*' {
        pi += 1;
    }

    pi == pat.len()
}

/// Deep merge used for overrides: where both sides are maps, merge key by key; a `null` in `over`
/// removes the key; anything else in `over` replaces the base value. Lists are replaced, not
/// concatenated.
pub fn merge(base: &mut Value, over: &Value) {
    match (base, over) {
        (Value::Object(base_map), Value::Object(over_map)) => {
            merge_maps(base_map, over_map);
        }
        (base, over) => {
            *base = over.clone();
        }
    }
}

/// Read a value by a dotted path such as `"socialLinks.discord.title"`. A path segment never
/// contains a dot.
pub fn get_path<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    let parts = split_path(path)?;
    let mut current = value;
    for segment in parts {
        current = current.as_object()?.get(segment)?;
    }
    Some(current)
}

/// Set a value by a dotted path, creating intermediate maps. Returns `false`, and changes nothing,
/// if an intermediate value exists and is not a map.
pub fn set_path(value: &mut Value, path: &str, new: Value) -> bool {
    let Some(parts) = split_path(path) else {
        return false;
    };
    let Some((&last, parents)) = parts.split_last() else {
        return false;
    };

    if !value.is_object() {
        return false;
    }

    let mut check: &Value = value;
    for &segment in parents {
        let Some(map) = check.as_object() else {
            return false;
        };
        match map.get(segment) {
            Some(next) if next.is_object() => check = next,
            Some(_) => return false,
            None => break,
        }
    }

    let mut current = value;
    for &segment in parents {
        let Some(map) = current.as_object_mut() else {
            return false;
        };
        current = map
            .entry(segment.to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
    }

    let Some(map) = current.as_object_mut() else {
        return false;
    };
    map.insert(last.to_owned(), new);
    true
}

/// Remove a value by a dotted path, then remove any maps left empty by that. Returns the removed
/// value.
pub fn remove_path(value: &mut Value, path: &str) -> Option<Value> {
    let parts = split_path(path)?;
    remove_path_segments(value, &parts)
}

/// Every leaf under a map as `(dotted path, value)`, in order. A leaf is anything that is not a
/// map; an empty map is also a leaf.
pub fn leaves(value: &Value) -> Vec<(String, Value)> {
    leaves_where(value, &|_| false)
}

/// As [`leaves`], for a resource of this definition: a property of type `json` is one leaf with
/// its whole value, even when that value is a map, because the project reader must not split a
/// whole value into dotted names. The dotted path reached so far decides, so a `json` property
/// may itself be written with a dot in its name. A `sealed` property is one leaf too: its value is
/// the map `{ env: NAME }`.
pub fn leaves_for(definition: &Definition, value: &Value) -> Vec<(String, Value)> {
    leaves_where(value, &|path| {
        definition
            .property(path)
            .is_some_and(|p| matches!(p.kind, PropertyKind::Json | PropertyKind::Sealed { .. }))
    })
}

/// The groups of a kind's properties, as its definition gives them: every dotted prefix of a property's name that is
/// not itself a property (`conditionalRules`, from `conditionalRules.rules`). A group is no value of its own: a map
/// written at it holds some of the properties below it, and a `null` written at it takes them all away. A `json`
/// property is never a group, whatever its value holds, so a name is never looked at: only the definition tells the
/// two apart. Deepest first, then in file order.
pub fn groups_of(definition: &Definition) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for (name, _) in &definition.properties {
        let mut end = 0;
        for part in name.split('.') {
            end += part.len();
            if end >= name.len() {
                break;
            }
            let prefix = &name[..end];
            end += 1;
            if definition.property(prefix).is_none() && !found.iter().any(|g| g == prefix) {
                found.push(prefix.to_owned());
            }
        }
    }
    // A stable sort keeps file order among groups of one depth.
    found.sort_by_key(|group| std::cmp::Reverse(group.matches('.').count()));
    found
}

fn leaves_where(value: &Value, whole: &dyn Fn(&str) -> bool) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    let Some(map) = value.as_object() else {
        return out;
    };
    collect_leaves(map, "", whole, &mut out);
    out
}

/// Where git says `HEAD` is, for choosing an environment by branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Head {
    /// On this branch.
    Branch(String),
    /// In a repository, on no branch.
    Detached,
    /// Not in a repository, or git could not be run.
    Unavailable,
}

/// Where `HEAD` is in the repository that holds `directory`.
pub fn git_head(directory: &Path) -> Head {
    let Ok(output) = Command::new("git")
        .args(["symbolic-ref", "--short", "HEAD"])
        .current_dir(directory)
        .output()
    else {
        return Head::Unavailable;
    };
    if output.status.success() {
        let branch = String::from_utf8(output.stdout).unwrap_or_default();
        let trimmed = branch.trim();
        if trimmed.is_empty() {
            return Head::Detached;
        }
        return Head::Branch(trimmed.to_owned());
    }
    // `HEAD` is not a branch. Inside a work tree that means it is detached; elsewhere there is
    // no repository to ask.
    let inside = Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(directory)
        .output();
    match inside {
        Ok(found)
            if found.status.success()
                && String::from_utf8_lossy(&found.stdout).trim() == "true" =>
        {
            Head::Detached
        }
        _ => Head::Unavailable,
    }
}

/// The current git branch of `directory`, from `git symbolic-ref --short HEAD`. `None` if git is
/// missing, the directory is not a repository, or `HEAD` is detached; [`git_head`] tells those
/// apart.
pub fn current_branch(directory: &Path) -> Option<String> {
    match git_head(directory) {
        Head::Branch(branch) => Some(branch),
        Head::Detached | Head::Unavailable => None,
    }
}

/// Which environment to use when `--env` may be absent.
/// - `explicit` given: as [`select_environment`]; `head` is not looked at.
/// - otherwise on a branch: the first environment whose `branches` match it, or `Ok(None)`
///   when none does.
/// - otherwise (a detached `HEAD`, or no git): an error that says to pass `--env`, because the
///   environment cannot be chosen and doing nothing would hide that.
pub fn select_environment_for_head<'a>(
    project: &'a Project,
    explicit: Option<&str>,
    head: &Head,
) -> Result<Option<&'a Environment>, ProjectError> {
    if explicit.is_some() {
        return select_environment(project, explicit, None);
    }
    match head {
        Head::Branch(branch) => select_environment(project, None, Some(branch)),
        Head::Detached => Err(ProjectError::DetachedHead),
        Head::Unavailable => Err(ProjectError::NoGit),
    }
}

fn merge_maps(base: &mut Map<String, Value>, over: &Map<String, Value>) {
    for (key, over_val) in over {
        if over_val.is_null() {
            base.shift_remove(key);
        } else if let Some(base_val) = base.get_mut(key) {
            merge(base_val, over_val);
        } else if let Value::Object(over_nested) = over_val {
            let mut nested = Map::new();
            merge_maps(&mut nested, over_nested);
            base.insert(key.clone(), Value::Object(nested));
        } else {
            base.insert(key.clone(), over_val.clone());
        }
    }
}

fn split_path(path: &str) -> Option<Vec<&str>> {
    if path.is_empty() {
        return None;
    }
    let parts: Vec<&str> = path.split('.').collect();
    if parts.contains(&"") {
        return None;
    }
    Some(parts)
}

fn remove_path_segments(value: &mut Value, segments: &[&str]) -> Option<Value> {
    let (&first, rest) = segments.split_first()?;
    let map = value.as_object_mut()?;

    if rest.is_empty() {
        return map.shift_remove(first);
    }

    let child = map.get_mut(first)?;
    let removed = remove_path_segments(child, rest)?;
    let child_now_empty = child.as_object().is_some_and(Map::is_empty);
    if child_now_empty {
        map.shift_remove(first);
    }
    Some(removed)
}

fn collect_leaves(
    map: &Map<String, Value>,
    prefix: &str,
    whole: &dyn Fn(&str) -> bool,
    out: &mut Vec<(String, Value)>,
) {
    for (key, val) in map {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        match val {
            Value::Object(nested) if !nested.is_empty() && !whole(&path) => {
                collect_leaves(nested, &path, whole, out);
            }
            _ => {
                out.push((path, val.clone()));
            }
        }
    }
}

fn parse_environments(value: YamlValue) -> Result<Vec<Environment>, ProjectError> {
    let YamlValue::Mapping(map) = value else {
        return Err(invalid(
            "environments",
            format!("expected a map, found {}", yaml_kind(&value)),
        ));
    };
    if map.is_empty() {
        return Err(invalid(
            "environments",
            "must contain at least one environment",
        ));
    }

    let mut out = Vec::with_capacity(map.len());
    for (name_val, env_val) in map {
        let YamlValue::String(name) = name_val else {
            return Err(invalid(
                "environments",
                format!(
                    "environment names must be strings, found {}",
                    yaml_kind(&name_val)
                ),
            ));
        };
        if name.is_empty() {
            return Err(invalid(
                "environments",
                "environment name must not be empty",
            ));
        }
        out.push(parse_environment(name, env_val)?);
    }
    Ok(out)
}

fn parse_environment(name: String, value: YamlValue) -> Result<Environment, ProjectError> {
    let env_loc = format!("environments.{name}");
    let YamlValue::Mapping(map) = value else {
        return Err(invalid(
            &env_loc,
            format!("expected a map, found {}", yaml_kind(&value)),
        ));
    };

    let mut universe: Option<String> = None;
    let mut branches: Vec<String> = Vec::new();
    let mut overrides: Option<Map<String, Value>> = None;

    for (key_val, field_val) in map {
        let YamlValue::String(key) = key_val else {
            return Err(invalid(
                &env_loc,
                format!("keys must be strings, found {}", yaml_kind(&key_val)),
            ));
        };
        let field_loc = format!("{env_loc}.{key}");
        match key.as_str() {
            "universe" => {
                universe = Some(parse_universe(field_val, &field_loc)?);
            }
            "branches" => {
                branches = parse_branches(field_val, &field_loc)?;
            }
            // A key with nothing under it is no overrides, as when the key is left out: it is what is left
            // when the one line under it is deleted, and nothing is taken away by it.
            "overrides" => {
                overrides = match field_val {
                    YamlValue::Null => None,
                    other => Some(parse_overrides(other, &field_loc)?),
                };
            }
            INCLUDE_KEY => {
                return Err(invalid(
                    &field_loc,
                    "`$include` is not allowed under `environments`; an environment is written in rollout.yml",
                ));
            }
            _ => {
                return Err(invalid(
                    &field_loc,
                    format!("unknown key `{key}` in environment `{name}`"),
                ));
            }
        }
    }

    let Some(universe) = universe else {
        return Err(invalid(
            &format!("{env_loc}.universe"),
            "missing required `universe`",
        ));
    };

    Ok(Environment {
        name,
        universe,
        branches,
        overrides,
    })
}

fn parse_universe(value: YamlValue, location: &str) -> Result<String, ProjectError> {
    match value {
        YamlValue::Number(n) => {
            if let Some(u) = n.as_u64() {
                if u == 0 {
                    Err(invalid(
                        location,
                        "universe must be a positive integer, found 0",
                    ))
                } else {
                    Ok(u.to_string())
                }
            } else if n.is_i64() {
                Err(invalid(
                    location,
                    "universe must be a positive integer, found negative number",
                ))
            } else {
                Err(invalid(
                    location,
                    "universe must be a positive whole number, found float",
                ))
            }
        }
        YamlValue::String(s) => {
            if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit()) {
                Err(invalid(
                    location,
                    format!("universe must be a positive integer or string of digits, found `{s}`"),
                ))
            } else if s.chars().all(|c| c == '0') {
                Err(invalid(
                    location,
                    format!("universe must be positive, found `{s}`"),
                ))
            } else {
                Ok(s)
            }
        }
        other => Err(invalid(
            location,
            format!(
                "universe must be a positive integer or string of digits, found {}",
                yaml_kind(&other)
            ),
        )),
    }
}

fn parse_branches(value: YamlValue, location: &str) -> Result<Vec<String>, ProjectError> {
    let YamlValue::Sequence(items) = value else {
        return Err(invalid(
            location,
            format!("expected a list of strings, found {}", yaml_kind(&value)),
        ));
    };

    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.into_iter().enumerate() {
        let YamlValue::String(pattern) = item else {
            return Err(invalid(
                &format!("{location}.{idx}"),
                format!("expected a string, found {}", yaml_kind(&item)),
            ));
        };
        out.push(pattern);
    }
    Ok(out)
}

fn parse_overrides(value: YamlValue, location: &str) -> Result<Map<String, Value>, ProjectError> {
    let YamlValue::Mapping(mapping) = value else {
        return Err(invalid(
            location,
            format!("expected a map, found {}", yaml_kind(&value)),
        ));
    };
    let overrides = yaml_mapping_to_json_map(mapping, location)?;
    // An override changes a value of the project by its address, whichever file the resource came
    // from, so there is nothing in it for a fragment to be. That is said where an include would go
    // (a section's own key, or a label's); a key of that name deeper in is a value's own, as it
    // was before fragments, and the checks of properties see it as they see any other.
    if let Some(found) = include::include_in_overrides(&overrides) {
        return Err(invalid(
            &join_location(location, &found),
            "`$include` is not allowed in overrides; an override changes a value by its address, whichever file the resource came from",
        ));
    }
    check_labels(&overrides, location)?;
    Ok(overrides)
}

/// The keys one level under each section are labels (or property names, for a section that is one
/// item): none may be empty or only white space, and none may hold `~`, which marks the record of a replacement
/// left half done ([`crate::leftover`]). Deeper keys belong to the values and are the
/// user's.
fn check_labels(sections: &Map<String, Value>, location: &str) -> Result<(), ProjectError> {
    for (section, value) in sections {
        let Value::Object(labels) = value else {
            continue;
        };
        if let Some(blank) = labels.keys().find(|label| label.trim().is_empty()) {
            return Err(invalid(
                &format!("{}.{blank:?}", join_location(location, section)),
                "a label cannot be empty",
            ));
        }
        if let Some(reserved) = labels
            .keys()
            .find(|label| label.contains(crate::leftover::RESERVED))
        {
            return Err(invalid(
                &format!("{}.{reserved:?}", join_location(location, section)),
                crate::leftover::reserved_label_message(section, reserved),
            ));
        }
    }
    Ok(())
}

/// `observe`: a list of section names, each a string. Whether each is a section of a kind that is read on request is
/// for the engine to say, which has the definitions.
fn parse_observe(value: YamlValue) -> Result<Vec<String>, ProjectError> {
    let YamlValue::Sequence(names) = value else {
        return Err(invalid(
            OBSERVE_KEY,
            format!(
                "expected a list of section names, found {}",
                yaml_kind(&value)
            ),
        ));
    };
    let mut out = Vec::new();
    for (position, name) in names.into_iter().enumerate() {
        match name {
            YamlValue::String(name) => out.push(name),
            other => {
                return Err(invalid(
                    &format!("{OBSERVE_KEY}[{position}]"),
                    format!("expected a section name, found {}", yaml_kind(&other)),
                ));
            }
        }
    }
    Ok(out)
}

fn parse_auth(value: YamlValue) -> Result<AuthMode, ProjectError> {
    let YamlValue::String(s) = value else {
        return Err(invalid(
            "auth",
            format!(
                "expected `key-only` or `allow-cookie`, found {}",
                yaml_kind(&value)
            ),
        ));
    };
    match s.as_str() {
        "allow-cookie" => Ok(AuthMode::AllowCookie),
        "key-only" => Ok(AuthMode::KeyOnly),
        _ => Err(invalid(
            "auth",
            format!("expected `key-only` or `allow-cookie`, found `{s}`"),
        )),
    }
}

fn yaml_mapping_to_json_map(
    mapping: YamlMapping,
    location: &str,
) -> Result<Map<String, Value>, ProjectError> {
    let mut map = Map::new();
    for (key_val, val) in mapping {
        let key = match key_val {
            YamlValue::String(key) => key,
            // A label may be a numeric ID, such as a translator's user ID, which YAML reads as a
            // number unless it is quoted. A key that is a whole number is read as its digits.
            other => match other.as_u64() {
                Some(number) => number.to_string(),
                None => {
                    return Err(invalid(
                        location,
                        format!(
                            "map keys must be text or whole numbers, found {}",
                            yaml_kind(&other)
                        ),
                    ));
                }
            },
        };
        if map.contains_key(&key) {
            return Err(invalid(
                &join_location(location, &key),
                "this key is written twice, once as a number and once as text",
            ));
        }
        let child_loc = join_location(location, &key);
        let json_val = yaml_to_json(val, &child_loc)?;
        map.insert(key, json_val);
    }
    Ok(map)
}

fn yaml_to_json(value: YamlValue, location: &str) -> Result<Value, ProjectError> {
    match value {
        YamlValue::Null => Ok(Value::Null),
        YamlValue::Bool(b) => Ok(Value::Bool(b)),
        YamlValue::Number(n) => {
            if let Some(u) = n.as_u64() {
                Ok(Value::Number(JsonNumber::from(u)))
            } else if let Some(i) = n.as_i64() {
                Ok(Value::Number(JsonNumber::from(i)))
            } else if let Some(f) = n.as_f64() {
                match JsonNumber::from_f64(f) {
                    Some(num) => Ok(Value::Number(num)),
                    None => Err(invalid(
                        location,
                        "non-finite float cannot be represented in JSON",
                    )),
                }
            } else {
                Err(invalid(location, "unsupported YAML number"))
            }
        }
        YamlValue::String(s) => Ok(Value::String(s)),
        YamlValue::Sequence(seq) => {
            let mut items = Vec::with_capacity(seq.len());
            for (idx, item) in seq.into_iter().enumerate() {
                let child_loc = join_location(location, &idx.to_string());
                items.push(yaml_to_json(item, &child_loc)?);
            }
            Ok(Value::Array(items))
        }
        YamlValue::Mapping(mapping) => {
            yaml_mapping_to_json_map(mapping, location).map(Value::Object)
        }
        YamlValue::Tagged(_) => Err(invalid(location, "tagged YAML values are not supported")),
    }
}

fn universe_to_yaml(universe: &str) -> YamlValue {
    if let Ok(u) = universe.parse::<u64>()
        && u > 0
        && u.to_string() == universe
    {
        YamlValue::Number(YamlNumber::from(u))
    } else {
        YamlValue::String(universe.to_owned())
    }
}

fn json_map_to_yaml_mapping(map: &Map<String, Value>) -> YamlMapping {
    let mut out = YamlMapping::new();
    for (key, val) in map {
        out.insert(YamlValue::String(key.clone()), json_to_yaml(val));
    }
    out
}

fn json_to_yaml(value: &Value) -> YamlValue {
    match value {
        Value::Null => YamlValue::Null,
        Value::Bool(b) => YamlValue::Bool(*b),
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                YamlValue::Number(YamlNumber::from(u))
            } else if let Some(i) = n.as_i64() {
                YamlValue::Number(YamlNumber::from(i))
            } else if let Some(f) = n.as_f64() {
                YamlValue::Number(YamlNumber::from(f))
            } else {
                YamlValue::Null
            }
        }
        Value::String(s) => YamlValue::String(s.clone()),
        Value::Array(items) => YamlValue::Sequence(items.iter().map(json_to_yaml).collect()),
        Value::Object(map) => YamlValue::Mapping(json_map_to_yaml_mapping(map)),
    }
}

fn yaml_kind(value: &YamlValue) -> &'static str {
    match value {
        YamlValue::Null => "null",
        YamlValue::Bool(_) => "boolean",
        YamlValue::Number(_) => "number",
        YamlValue::String(_) => "string",
        YamlValue::Sequence(_) => "list",
        YamlValue::Mapping(_) => "map",
        YamlValue::Tagged(_) => "tagged value",
    }
}

fn join_location(parent: &str, segment: &str) -> String {
    if parent.is_empty() {
        segment.to_owned()
    } else {
        format!("{parent}.{segment}")
    }
}

fn invalid(location: &str, message: impl Into<String>) -> ProjectError {
    ProjectError::Invalid {
        location: location.to_owned(),
        message: message.into(),
    }
}

fn format_invalid(location: &str, message: &str) -> String {
    if location.is_empty() {
        message.to_owned()
    } else {
        format!("{location}: {message}")
    }
}

fn format_known(known: &[String]) -> String {
    if known.is_empty() {
        "none".to_owned()
    } else {
        known.join(", ")
    }
}
