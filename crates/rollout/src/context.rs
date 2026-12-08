//! What every command that works on a project needs: the project, the chosen
//! environment, the spec and resource definitions with overlays applied, a
//! client, and the environment's state. Shared by `plan`, `import` and `apply`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rollout_client::{Client, CookiePolicy, Credentials};
use rollout_engine::project::StateBackend;
use rollout_engine::{
    AuthMode, DiskFiles, Environment, Head, Origins, Project, ResolvedProject, SectionInclude,
    git_head, select_environment_for_head,
};
use rollout_http::{Clock, RetryPolicy, Sender, Transport};
use rollout_resources::Definition;
use rollout_state::{DataStoreBackend, DataStoreNames, FileStore, State, StateStore};
use serde_json::{Map, Value};

use crate::state_store::ProjectStore;

pub(crate) const DATA_STORE_KEY_ERROR: &str = "this project keeps its state in a Roblox data store, which needs ROLLOUT_API_KEY. Set it and grant the key read and write on the experience's data stores, or add `state: local` to rollout.yml to keep state in the project folder.";

/// Everything steps 1 to 5 produce.
pub(crate) struct Context<T: Transport, C: Clock> {
    pub(crate) dir: PathBuf,
    pub(crate) environment: Environment,
    /// The project's sections with every `$include` read and the environment's overrides applied:
    /// what is planned, applied and compared with.
    pub(crate) sections: Map<String, Value>,
    /// The project with every `$include` read, and no overrides applied. `rollout.yml` as written
    /// is the caller's own `Project`; this is the same project as the commands read it.
    pub(crate) resolved: Project,
    /// Which resources came from a fragment, for the messages that name it and for import.
    pub(crate) origins: Origins,
    /// What reading the fragments has to say that is no error: an `optional` include that found no
    /// file. The plan prints each.
    pub(crate) notes: Vec<String>,
    /// Every include under a section, as data, for import: the section each one adds labels to, its
    /// path as written and as it was searched, the variables it names, and whether it found files.
    pub(crate) section_includes: Vec<SectionInclude>,
    pub(crate) definitions: Vec<Definition>,
    /// The tables the other environments name, each with the environments that name it: entries of such a
    /// table are held in every environment that names it, since each needs a table of its own.
    pub(crate) other_tables: Vec<(String, String)>,
    pub(crate) unknown_tables: Vec<String>,
    pub(crate) client: Arc<Client<T, C>>,
    pub(crate) state: State,
    /// The store the state was read from, for commands that write it back.
    pub(crate) store: ProjectStore<T, C>,
    /// The version the state was read at; `None` when there was no state yet.
    pub(crate) state_version: Option<String>,
}

/// The outcome of loading a context.
pub(crate) enum Loaded<T: Transport, C: Clock> {
    Ready(Box<Context<T, C>>),
    /// No environment was named and none deploys from the current branch: nothing to do.
    NoEnvironment {
        branch: String,
        /// The project's environments, in file order.
        environments: Vec<String>,
    },
}

/// Loads the project in `dir`, chooses the environment (`env`, or else by git
/// branch), loads the spec and definitions with the project's overlays, builds
/// the client and reads the environment's state. Reads only; writes nothing.
/// Errors are the text to print after `error: `.
pub(crate) async fn load_context<T: Transport, C: Clock>(
    dir: &Path,
    env: Option<&str>,
    lookup: &dyn Fn(&str) -> Option<String>,
    credentials: Credentials,
    transport: T,
    clock: C,
    err: &mut dyn Write,
) -> Result<Loaded<T, C>, String> {
    let project = load_project(dir)?;
    let head = if env.is_none() {
        git_head(dir)
    } else {
        Head::Unavailable
    };
    let environment = match select_environment_for_head(&project, env, &head) {
        Ok(Some(environment)) => environment.clone(),
        Ok(None) => {
            let branch = match head {
                Head::Branch(branch) => branch,
                Head::Detached | Head::Unavailable => String::new(),
            };
            let environments = project
                .environments
                .iter()
                .map(|e| e.name.clone())
                .collect();
            return Ok(Loaded::NoEnvironment {
                branch,
                environments,
            });
        }
        Err(error) => return Err(error.to_string()),
    };
    let context = build_context(
        dir,
        &project,
        environment,
        lookup,
        credentials,
        transport,
        clock,
        err,
    )
    .await?;
    Ok(Loaded::Ready(Box::new(context)))
}

/// Builds the context for a project and environment already in hand: loads the
/// spec and definitions with the project's overlays, reads the project's fragments, builds the
/// client and reads the environment's state. `project` is `rollout.yml` as it is written, and
/// `lookup` gives the environment variables that the paths of its `$include`s name. Reads only;
/// writes nothing.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn build_context<T: Transport, C: Clock>(
    dir: &Path,
    project: &Project,
    environment: Environment,
    lookup: &dyn Fn(&str) -> Option<String>,
    credentials: Credentials,
    transport: T,
    clock: C,
    err: &mut dyn Write,
) -> Result<Context<T, C>, String> {
    let backend = project.state_backend();
    require_state_key(backend, &credentials)?;

    let patches = dir.join("patches");
    let loaded = rollout_overlay::load_spec(patches.is_dir().then_some(patches.as_path()))
        .map_err(|error| error.to_string())?;
    let definitions = definitions(&loaded.overlays)?;
    // The fragments are read before anything is asked of Roblox or of the state store: a project
    // that does not resolve is not planned.
    let fragments = resolve_fragments(dir, project, &definitions, lookup)?;
    // What other environments name is worked out from this run's resolution, which is only as good as what does
    // not depend on a variable: see `tables_of_other_environments_from`.
    let others =
        rollout_engine::tables_of_other_environments_from(&definitions, &fragments, &environment);
    let ResolvedProject {
        project: resolved,
        origins,
        mut notes,
        section_includes,
    } = fragments;
    notes.extend(others.note());
    // From here the context holds the environment of the resolved project: its overrides have each `$json` replaced
    // by what its file holds, and everything that plans, applies or reports reads them so. Import's write-back reads
    // the overrides as `rollout.yml` writes them from the project it loaded, not from here.
    let environment = resolved
        .environment(&environment.name)
        .cloned()
        .unwrap_or(environment);
    // A warning and not one of `notes`: a job stops on a plan that has a note, and a person who means to leave a
    // section out of an environment must be able to.
    for warning in emptied_sections(&resolved, &environment) {
        let _ = writeln!(err, "warning: {warning}");
    }
    let sections = resolved.resolved_sections(&environment.name);
    let other_tables = others.tables;
    let unknown_tables = others.unknown;

    let spec = Arc::new(loaded.spec);
    let sender = Sender::new(transport, clock, RetryPolicy::default());
    let mut client = Client::new(spec, sender, credentials);
    if project.auth == AuthMode::KeyOnly {
        client = client.with_cookie_policy(CookiePolicy::KeyOnly);
    }

    let client = Arc::new(client);
    let store = open_state(dir, backend, &environment, Some(Arc::clone(&client)), err)?;
    let (state, state_version) = match store
        .read()
        .await
        .map_err(|error| format!("cannot read state: {error}"))?
    {
        Some(versioned) => (versioned.value, Some(versioned.version)),
        None => {
            // The data store has none. A project that has state in its folder and has not said where
            // its state lives stops here, before anything of Roblox's resources is read.
            stop_if_left_behind(dir, project, &environment.name).await?;
            (State::new(), None)
        }
    };

    Ok(Context {
        dir: dir.to_path_buf(),
        environment,
        sections,
        resolved,
        origins,
        notes,
        section_includes,
        definitions,
        other_tables,
        unknown_tables,
        client,
        state,
        store,
        state_version,
    })
}

/// The bytes of `rollout.yml` in `dir`, exactly as they are. `None` when there is no such file.
pub(crate) fn read_project_bytes(dir: &Path) -> Result<Option<Vec<u8>>, String> {
    let path = dir.join("rollout.yml");
    match std::fs::read(&path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("cannot read {}: {error}", path.display())),
    }
}

/// The project that the bytes of `rollout.yml` in `dir` say, which the caller has read.
pub(crate) fn parse_project(dir: &Path, bytes: &[u8]) -> Result<Project, String> {
    let path = dir.join("rollout.yml");
    let text = std::str::from_utf8(bytes)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    Project::from_yaml_str(text).map_err(|error| format!("{}: {error}", path.display()))
}

/// Reads `rollout.yml` in `dir`. `None` when there is no such file.
pub(crate) fn read_project(dir: &Path) -> Result<Option<Project>, String> {
    read_project_bytes(dir)?
        .map(|bytes| parse_project(dir, &bytes))
        .transpose()
}

pub(crate) fn load_project(dir: &Path) -> Result<Project, String> {
    read_project(dir)?.ok_or_else(|| {
        format!(
            "no rollout.yml in {}; run `rollout import` to make one from an existing experience, or create the file",
            dir.display()
        )
    })
}

/// Reads the fragments the project's `$include`s name, and makes the project they make: the
/// project as the commands read it. `lookup` gives the environment variables the paths name. The
/// error is the text to print after `error: `, and names `rollout.yml`.
pub(crate) fn resolve_fragments(
    dir: &Path,
    project: &Project,
    definitions: &[Definition],
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<ResolvedProject, String> {
    project
        .resolve_includes(definitions, &DiskFiles::new(dir), lookup)
        .map_err(|error| format!("{}: {error}", dir.join("rollout.yml").display()))
}

/// As [`resolve_fragments`], for a command that has not loaded the definitions: they are loaded
/// only when the project has an `$include` or a `$json`, since they say which files a fragment may be
/// and which properties may take a value from a file. A project with neither is read as it is, with
/// no overlay read for it.
pub(crate) fn resolve_fragments_lazily(
    dir: &Path,
    project: &Project,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<ResolvedProject, String> {
    if !project.has_includes() && !project.has_json_files() {
        return resolve_fragments(dir, project, &[], lookup);
    }
    let patches = dir.join("patches");
    let loaded = rollout_overlay::load_spec(patches.is_dir().then_some(patches.as_path()))
        .map_err(|error| error.to_string())?;
    let definitions = definitions(&loaded.overlays)?;
    resolve_fragments(dir, project, &definitions, lookup)
}

/// What the plan says of a value that came from a fragment when it is an error: the address, then
/// the fragment, then the reason (`passes.vip.pric (from shop.passes.yml): unknown property; ...`).
/// A value that an environment's overrides set came from `rollout.yml`, so it names no fragment.
pub(crate) fn name_the_fragment(
    location: &str,
    message: &str,
    origins: &Origins,
    environment: &Environment,
) -> Option<String> {
    let (_, path) = origins.containing(location)?;
    let overridden = environment.overrides.as_ref().is_some_and(|overrides| {
        rollout_engine::get_path(&Value::Object(overrides.clone()), location).is_some()
    });
    (!overridden).then(|| format!("{location} (from {path}): {message}"))
}

/// What the plan says of a value that is an error when the environment's overrides set it: the address, then the
/// overrides, then the reason (`experience.genre (under environments.staging.overrides): unknown value; ...`). The
/// address alone is the one the shared section has too, and a person who looks there finds nothing wrong.
pub(crate) fn name_the_overrides(
    location: &str,
    message: &str,
    environment: &Environment,
) -> Option<String> {
    let overrides = environment.overrides.as_ref()?;
    set_by_overrides(overrides, location).then(|| {
        format!(
            "{location} (under environments.{}.overrides): {message}",
            environment.name
        )
    })
}

/// Whether the overrides give the value at `location` themselves.
///
/// The address is segments joined by dots, and a key of the overrides may itself hold dots (a label such as
/// `vip.gold`), so at each map the next key is one segment or several joined: every way is tried, the longest first,
/// and the overrides set the value if any way ends in "set". At the end of the address the value is set when it is no
/// map (a `null` counts: it took the value away, and an error there is about that); a map is merged with the shared
/// one, so what is wrong in it may be either's, and the overrides are not named for it. Before the end a map is walked
/// into, a `null` is not followed (it removed what was there, so an error further down is about something else), and
/// any other value replaced everything under it. A list index at the end of the address (`observe[0]`) is looked up
/// without it: the overrides set the list.
fn set_by_overrides(overrides: &Map<String, Value>, location: &str) -> bool {
    let segments: Vec<&str> = location.split('.').collect();
    sets_in(overrides, &segments)
}

fn sets_in(map: &Map<String, Value>, segments: &[&str]) -> bool {
    for taken in (1..=segments.len()).rev() {
        let key = segments[..taken].join(".");
        let rest = &segments[taken..];
        let found = map.get(&key).or_else(|| {
            // A list index is only ever the end of an address.
            rest.is_empty()
                .then(|| without_index(&key))
                .flatten()
                .and_then(|bare| map.get(bare))
        });
        let Some(value) = found else {
            continue;
        };
        let set = if rest.is_empty() {
            !value.is_object()
        } else {
            match value {
                Value::Object(inner) => sets_in(inner, rest),
                // It removed what was there: an error under it is about something else.
                Value::Null => false,
                _ => true,
            }
        };
        if set {
            return true;
        }
    }
    false
}

/// The key without the `[n]` that ends it, when one does.
fn without_index(key: &str) -> Option<&str> {
    let open = key.rfind('[')?;
    let digits = key[open + 1..].strip_suffix(']')?;
    (open > 0 && !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| &key[..open])
}

/// A warning for each whole section that the environment's overrides take away. A `null` there removes the section
/// from that environment, and a key with nothing under it is a `null` too: what is left when the one line under
/// `overrides.experience` is deleted. Nothing else would say so: the plan of an experience that is left out this way
/// is "no changes". `plan`, `apply` and `import` print each on standard error.
pub(crate) fn emptied_sections(project: &Project, environment: &Environment) -> Vec<String> {
    let Some(overrides) = &environment.overrides else {
        return Vec::new();
    };
    let name = &environment.name;
    overrides
        .iter()
        .filter(|(section, value)| value.is_null() && project.sections.contains_key(*section))
        .map(|(section, _)| {
            format!(
                "environments.{name}.overrides.{section} is null or has nothing under it. That takes the whole `{section}` section out of {name}, as if the project had none. If that is not meant, remove the line."
            )
        })
        .collect()
}

/// The built-in definitions with every overlay's resource patches applied.
pub(crate) fn definitions(
    overlays: &[rollout_overlay::Overlay],
) -> Result<Vec<Definition>, String> {
    let kinds: Vec<String> = rollout_resources::builtin()
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|definition| definition.kind)
        .collect();
    let mut patches: Vec<(&str, &Value)> = Vec::new();
    for kind in &kinds {
        for overlay in overlays {
            if let Some(patch) = overlay.resource_patch(kind) {
                patches.push((kind.as_str(), patch));
            }
        }
    }
    rollout_resources::builtin_with_patches(&patches).map_err(|error| error.to_string())
}

/// The folder that holds an environment's state when the project keeps it locally.
fn local_state_dir(dir: &Path, environment: &str) -> PathBuf {
    dir.join(".rollout").join("state").join(environment)
}

/// The single backend selection point, also used with explicit choices by push/pull.
pub(crate) fn open_state<T: Transport, C: Clock>(
    dir: &Path,
    backend: StateBackend,
    environment: &Environment,
    client: Option<Arc<Client<T, C>>>,
    err: &mut dyn Write,
) -> Result<ProjectStore<T, C>, String> {
    match backend {
        StateBackend::Local => {
            let path = local_state_dir(dir, &environment.name);
            let _ = writeln!(err, "state: local ({})", path.display());
            Ok(ProjectStore::Local(FileStore::new(path)))
        }
        StateBackend::DataStore => {
            let client = client.ok_or_else(|| DATA_STORE_KEY_ERROR.to_owned())?;
            let names = DataStoreNames::default();
            let _ = writeln!(
                err,
                "state: data store `{}` in universe {}",
                names.data_store, environment.universe
            );
            Ok(ProjectStore::DataStore(DataStoreBackend::new(
                client,
                &environment.universe,
                names,
            )))
        }
    }
}

/// What a project is told when it has state in its folder, none in its data store, and has not
/// said where its state lives. Three lines; the first follows `error: ` when it is printed.
pub(crate) fn left_behind_message(environment: &str) -> String {
    format!(
        "This project has state in .rollout/state/{environment}/ and none in its data store. Leaving out `state` in rollout.yml now means the data store.\nTo keep the state where it is, add `state: local` to rollout.yml.\nTo move it, run: rollout state push --env {environment}"
    )
}

/// Whether the project folder holds state for this environment. A state file that cannot be read
/// is still something somebody left there, so it counts: the point is not to walk away from state.
/// Reads only. It makes no folder and no lock file.
async fn holds_local_state(dir: &Path, environment: &str) -> bool {
    !matches!(
        FileStore::new(local_state_dir(dir, environment))
            .read()
            .await,
        Ok(None)
    )
}

/// A project whose file leaves out `state` keeps its state in a data store. When the data store
/// has none for this environment, and the project folder has some, the project is stopped, with
/// what to do, instead of being moved there without a word: the state in the folder would be left
/// behind, and the next apply would plan to create everything again.
///
/// The caller has found the data store empty. Nothing is read from Roblox here.
pub(crate) async fn stop_if_left_behind(
    dir: &Path,
    project: &Project,
    environment: &str,
) -> Result<(), String> {
    if project.state.is_none() && holds_local_state(dir, environment).await {
        return Err(left_behind_message(environment));
    }
    Ok(())
}

/// As [`stop_if_left_behind`], for a command that has opened the project's store and not read it
/// yet. The folder is looked at first, so a project with nothing in it asks the data store nothing
/// more than the command would.
pub(crate) async fn stop_if_left_behind_in<T: Transport, C: Clock>(
    dir: &Path,
    project: &Project,
    environment: &str,
    store: &ProjectStore<T, C>,
) -> Result<(), String> {
    if project.state.is_some() || !holds_local_state(dir, environment).await {
        return Ok(());
    }
    match store.read().await {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(left_behind_message(environment)),
        Err(error) => Err(format!("cannot read state: {error}")),
    }
}

pub(crate) fn require_state_key(
    backend: StateBackend,
    credentials: &Credentials,
) -> Result<(), String> {
    if backend == StateBackend::DataStore && credentials.api_key.is_none() {
        return Err(DATA_STORE_KEY_ERROR.to_owned());
    }
    Ok(())
}

/// State-only commands load neither credentials nor overlays for local state.
/// Transfers explicitly request DataStore even if the project's default is local.
pub(crate) fn state_client<T: Transport, C: Clock>(
    dir: &Path,
    project: &Project,
    backend: StateBackend,
    lookup: &dyn Fn(&str) -> Option<String>,
    transport: T,
    clock: C,
) -> Result<Option<Arc<Client<T, C>>>, String> {
    if backend == StateBackend::Local {
        return Ok(None);
    }
    let credentials = Credentials::from_lookup(lookup);
    require_state_key(backend, &credentials)?;
    let patches = dir.join("patches");
    let loaded = rollout_overlay::load_spec(patches.is_dir().then_some(patches.as_path()))
        .map_err(|error| error.to_string())?;
    let mut client = Client::new(
        Arc::new(loaded.spec),
        Sender::new(transport, clock, RetryPolicy::default()),
        credentials,
    );
    if project.auth == AuthMode::KeyOnly {
        client = client.with_cookie_policy(CookiePolicy::KeyOnly);
    }
    Ok(Some(Arc::new(client)))
}

/// What `plan` and `apply` say when no `--env` was given and the branch matches no environment.
pub(crate) fn no_environment_message(branch: &str, environments: &[String]) -> String {
    format!(
        "No environment deploys from branch `{branch}` (environments: {}). Nothing to do. Pass --env to choose one.",
        environments.join(", ")
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use serde_json::json;

    use super::*;

    fn environment(overrides: Value) -> Environment {
        Environment {
            name: "staging".to_owned(),
            universe: "200".to_owned(),
            branches: Vec::new(),
            overrides: overrides.as_object().cloned(),
        }
    }

    #[test]
    fn the_overrides_are_named_for_a_value_they_give_themselves() {
        let staging = environment(json!({
            "experience": {"genre": "invalid", "devices": ["desktop"], "socialLinks": {"discord": "x"}},
            "passes": {"vip": {"price": 5}, "gone": null},
        }));
        for location in [
            // A value that is no map, at the address.
            "experience.genre",
            "experience.devices",
            "passes.vip.price",
            // A value that is no map on the way to the address: it replaced everything under it.
            "experience.genre.deeper",
            "experience.socialLinks.discord.title",
            // A null at the end, which took the address away.
            "passes.gone",
        ] {
            assert_eq!(
                name_the_overrides(location, "why", &staging),
                Some(format!(
                    "{location} (under environments.staging.overrides): why"
                )),
                "{location}"
            );
        }
    }

    #[test]
    fn the_overrides_are_not_named_for_a_value_that_may_be_the_shared_sections() {
        let staging = environment(json!({
            "experience": {"genre": "invalid", "socialLinks": {"discord": {"title": "x"}}},
            "passes": {"vip": {"price": 5}},
        }));
        for location in [
            // Not in the overrides at all.
            "experience.voiceChat",
            "places.start.name",
            "passes.gold.price",
            // A map there is merged with the shared one, so what is wrong may be either's.
            "experience",
            "experience.socialLinks",
            "experience.socialLinks.discord",
            "passes.vip",
            // A sibling of what the overrides set.
            "passes.vip.name",
            "",
        ] {
            assert_eq!(
                name_the_overrides(location, "why", &staging),
                None,
                "{location}"
            );
        }
        // An environment with no overrides names none.
        let mut bare = staging;
        bare.overrides = None;
        assert_eq!(name_the_overrides("experience.genre", "why", &bare), None);
    }

    fn sets(overrides: Value, location: &str) -> bool {
        set_by_overrides(overrides.as_object().unwrap(), location)
    }

    #[test]
    fn a_null_on_the_way_is_not_followed_and_a_null_at_the_end_is_set() {
        let overrides = json!({"passes": {"gone": null, "vip": {"price": 5}}, "experience": null});
        // At the end: the null took the value away, and an error there is about that.
        assert!(sets(overrides.clone(), "passes.gone"));
        assert!(sets(overrides.clone(), "experience"));
        // Before the end: it removed what was there, so an error further down is about something else.
        assert!(!sets(overrides.clone(), "passes.gone.name"));
        assert!(!sets(overrides.clone(), "experience.voiceChat"));
        assert!(!sets(overrides, "passes.gone.deeper.still"));
    }

    #[test]
    fn a_scalar_or_a_list_where_a_map_belongs_set_everything_under_it() {
        let overrides = json!({"experience": {"genre": "x", "devices": ["desktop"]}, "passes": 5});
        assert!(sets(overrides.clone(), "experience.genre.deeper"));
        assert!(sets(overrides.clone(), "experience.devices.deeper"));
        assert!(sets(overrides, "passes.vip.price"));
    }

    #[test]
    fn a_map_at_the_end_is_merged_so_the_overrides_do_not_set_it() {
        let overrides = json!({"experience": {"socialLinks": {"discord": {"title": "x"}}}});
        assert!(!sets(overrides.clone(), "experience"));
        assert!(!sets(overrides.clone(), "experience.socialLinks"));
        assert!(!sets(overrides.clone(), "experience.socialLinks.discord"));
        assert!(sets(overrides, "experience.socialLinks.discord.title"));
    }

    #[test]
    fn a_key_with_dots_is_followed_whether_it_is_one_segment_or_several() {
        // A dotted key at the top of the overrides.
        assert!(sets(
            json!({"experience.visibility": "public"}),
            "experience.visibility"
        ));
        // A label with dots that the overrides add.
        let added = json!({"passes": {"v.i.p": {"pric": 5}}});
        assert!(sets(added.clone(), "passes.v.i.p.pric"));
        assert!(!sets(added.clone(), "passes.v.i.p"));
        assert!(!sets(added, "passes.v.i.p.name"));
        // The labels `vip` and `vip.gold`: a null for `vip` is another label than `vip.gold`.
        let nulled = json!({"passes": {"vip": null}});
        assert!(!sets(nulled.clone(), "passes.vip.gold.pric"));
        assert!(sets(nulled, "passes.vip"));
        // Both labels in the overrides: every way is tried, and any that ends in "set" is enough.
        let both = json!({"passes": {"vip": {"name": "x"}, "vip.gold": {"pric": 5}}});
        assert!(sets(both.clone(), "passes.vip.gold.pric"));
        assert!(!sets(both.clone(), "passes.vip.gold.name"));
        assert!(sets(both, "passes.vip.name"));
        // The longest key is tried first, and a shorter one that dead-ends does not hide it.
        let shadowed = json!({"passes": {"vip": null, "vip.gold": {"price": 5}}});
        assert!(sets(shadowed, "passes.vip.gold.price"));
        // A longer key that is there and does not set the value does not hide a shorter one that does.
        let hidden = json!({"passes": {"vip.gold": {"price": 5}, "vip": 5}});
        assert!(sets(hidden, "passes.vip.gold.name"));
        // A dotted key that holds a map is merged at the end.
        assert!(!sets(json!({"passes.vip": {"price": 5}}), "passes.vip"));
        assert!(sets(
            json!({"passes.vip": {"price": 5}}),
            "passes.vip.price"
        ));
    }

    #[test]
    fn a_list_index_at_the_end_is_looked_up_without_it() {
        let overrides = json!({"observe": ["nonsense"], "experience": {"devices": ["x"]}});
        assert!(sets(overrides.clone(), "observe[0]"));
        assert!(sets(overrides.clone(), "observe"));
        assert!(sets(overrides.clone(), "experience.devices[12]"));
        assert!(!sets(overrides.clone(), "places[0]"));
        // A key that is written with the index is found as it is.
        assert!(sets(json!({"odd[0]": 1}), "odd[0]"));
        // An index is no way in: nothing sits under a list item.
        assert!(!sets(overrides.clone(), "observe[0].deeper"));
        assert!(!sets(overrides, "[0]"));
    }

    #[test]
    fn a_warning_is_made_for_each_section_the_overrides_take_away_and_for_nothing_else() {
        let project = Project::from_yaml_str(
            "environments:\n  staging:\n    universe: 200\n    overrides:\n      experience:\n      passes: null\n      badges:\n      places:\n        start:\n      products:\n        coins:\n          price: 5\nexperience:\n  voiceChat: false\npasses:\n  vip:\n    name: VIP\nplaces:\n  start:\n    name: Start\nproducts:\n  coins:\n    name: Coins\n",
        )
        .unwrap();
        let staging = project.environment("staging").unwrap();
        // `badges` is no section of the project, so its null removes nothing. `places.start` is one label, and a
        // null for a label is what an override is for. `products` is merged.
        assert_eq!(
            emptied_sections(&project, staging),
            [
                "environments.staging.overrides.experience is null or has nothing under it. That takes the whole `experience` section out of staging, as if the project had none. If that is not meant, remove the line.",
                "environments.staging.overrides.passes is null or has nothing under it. That takes the whole `passes` section out of staging, as if the project had none. If that is not meant, remove the line.",
            ]
        );
        // What the warning says is what the project does: the sections are gone from the environment.
        let sections = project.resolved_sections("staging");
        assert!(!sections.contains_key("experience"));
        assert!(!sections.contains_key("passes"));
        assert!(sections.contains_key("places"));

        let mut bare = staging.clone();
        bare.overrides = None;
        assert!(emptied_sections(&project, &bare).is_empty());
    }
}
