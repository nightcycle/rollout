//! Loads a project, plans changes against live values, and imports.
//!
//! See `docs/02-architecture.md` and `docs/07-project-and-cli.md`.

pub mod project;

pub use project::{
    AuthMode, Environment, Project, ProjectError, current_branch, get_path, glob_match, leaves,
    merge, remove_path, select_environment, set_path,
};
