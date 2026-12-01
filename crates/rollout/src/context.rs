//! What every command that works on a project needs: the project, the chosen
//! environment, the spec and resource definitions with overlays applied, a
//! client, and the environment's state. Shared by `plan`, `import` and `apply`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rollout_client::{Client, CookiePolicy, Credentials};
use rollout_engine::project::StateBackend;
use rollout_engine::{AuthMode, Environment, Head, Project, git_head, select_environment_for_head};
use rollout_http::{Clock, RetryPolicy, Sender, Transport};
use rollout_resources::Definition;
use rollout_state::{
    DataStoreBackend, DataStoreNames, FileStore, LockRecord, State, StateStore, StoreError,
};
use serde_json::{Map, Value};

use crate::state_store::ProjectStore;

pub(crate) const DATA_STORE_KEY_ERROR: &str =
    "this project keeps its state in a Roblox data store, which needs ROLLOUT_API_KEY";
pub(crate) const DATA_STORE_WARNING: &str = "warning: keeping state in a data store has not yet been checked against Roblox; keep a copy of rollout state show --json until it has.";

/// Everything steps 1 to 5 produce.
pub(crate) struct Context<T: Transport, C: Clock> {
    pub(crate) dir: PathBuf,
    pub(crate) environment: Environment,
    /// The project's sections with the environment's overrides applied.
    pub(crate) sections: Map<String, Value>,
    pub(crate) definitions: Vec<Definition>,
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
        credentials,
        transport,
        clock,
        err,
    )
    .await?;
    Ok(Loaded::Ready(Box::new(context)))
}

/// Builds the context for a project and environment already in hand: loads the
/// spec and definitions with the project's overlays, builds the client and
/// reads the environment's state. Reads only; writes nothing.
pub(crate) async fn build_context<T: Transport, C: Clock>(
    dir: &Path,
    project: &Project,
    environment: Environment,
    credentials: Credentials,
    transport: T,
    clock: C,
    err: &mut dyn Write,
) -> Result<Context<T, C>, String> {
    require_state_key(project.state, &credentials)?;
    let sections = project.resolved_sections(&environment);

    let patches = dir.join("patches");
    let loaded = rollout_overlay::load_spec(patches.is_dir().then_some(patches.as_path()))
        .map_err(|error| error.to_string())?;
    let definitions = definitions(&loaded.overlays)?;

    let spec = Arc::new(loaded.spec);
    let sender = Sender::new(transport, clock, RetryPolicy::default());
    let mut client = Client::new(spec, sender, credentials);
    if project.auth == AuthMode::KeyOnly {
        client = client.with_cookie_policy(CookiePolicy::KeyOnly);
    }

    let client = Arc::new(client);
    let store = open_state(
        dir,
        project.state,
        &environment,
        Some(Arc::clone(&client)),
        err,
    )?;
    let (state, state_version) = match store
        .read()
        .await
        .map_err(|error| format!("cannot read state: {error}"))?
    {
        Some(versioned) => (versioned.value, Some(versioned.version)),
        None => (State::new(), None),
    };

    Ok(Context {
        dir: dir.to_path_buf(),
        environment,
        sections,
        definitions,
        client,
        state,
        store,
        state_version,
    })
}

impl<T: Transport, C: Clock> Context<T, C> {
    /// The lock another run holds on this environment's state, if there is one and it has not
    /// expired. Read after the state and before anything is read from Roblox: a run that takes the
    /// lock before its first save and holds it past its last write is then either seen here, or
    /// its save is seen in the state this context read ("Concurrent runs" in `docs/06`). Reads
    /// the lock; takes nothing. A clock that cannot be read counts the lock as held.
    pub(crate) async fn lock_held_by_another(&self) -> Result<Option<LockRecord>, String> {
        let held = self.store.read_lock().await.map_err(|error| match error {
            StoreError::LockDamaged(_) => {
                crate::state::lock_damaged_message(&self.environment.name)
            }
            other => other.to_string(),
        })?;
        let wall = self.client.wall_secs();
        Ok(held.filter(|lock| wall.is_none_or(|wall| lock.expires_at > wall)))
    }
}

/// Reads `rollout.yml` in `dir`. `None` when there is no such file.
pub(crate) fn read_project(dir: &Path) -> Result<Option<Project>, String> {
    let path = dir.join("rollout.yml");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    Project::from_yaml_str(&text)
        .map(Some)
        .map_err(|error| format!("{}: {error}", path.display()))
}

pub(crate) fn load_project(dir: &Path) -> Result<Project, String> {
    read_project(dir)?.ok_or_else(|| {
        format!(
            "no rollout.yml in {}; run `rollout import` to make one from an existing experience, or create the file",
            dir.display()
        )
    })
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
            let path = dir.join(".rollout").join("state").join(&environment.name);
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
            let _ = writeln!(err, "{DATA_STORE_WARNING}");
            Ok(ProjectStore::DataStore(DataStoreBackend::new(
                client,
                &environment.universe,
                names,
            )))
        }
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
