//! Loads a project, plans changes against live values, and imports.
//!
//! See `docs/02-architecture.md` and `docs/07-project-and-cli.md`.

pub mod apply;
pub mod doctor;
pub mod import;
pub mod plan;
pub mod project;
pub mod reader;

#[cfg(test)]
mod testing;

pub use apply::{
    ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply, apply_plan,
};
pub use doctor::{
    AuthNeed, Check, CookieProperty, CredentialReport, DoctorReport, OperationUse,
    check_credentials, cookie_properties, operations_used, properties_set, scopes_needed,
};
pub use import::{
    Binding, ImportInput, ImportOptions, ImportResult, ImportedFile, SkippedImport, apply_to_state,
    import, merge_into_sections,
};
pub use plan::{Action, Plan, PlanInput, PropertyChange, ResourcePlan, Skipped, file_sha256, plan};
pub use project::{
    AuthMode, Environment, Project, ProjectError, current_branch, get_path, glob_match, leaves,
    merge, remove_path, select_environment, set_path,
};
pub use reader::{EngineError, LiveItem, ReadContext, list_items, read_sources};
