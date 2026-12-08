//! Loads a project, plans changes against live values, and imports.
//!
//! See `docs/02-architecture.md` and `docs/07-project-and-cli.md`.

pub mod apply;
mod blocked;
pub mod companions;
pub mod doctor;
mod groups;
mod idempotency;
pub mod import;
mod leftover;
pub mod observed;
mod other_tables;
pub mod plan;
pub mod project;
pub mod reader;
pub mod seal;
pub mod staging;

#[cfg(test)]
mod ad_tests;
#[cfg(test)]
mod add_only_tests;
#[cfg(test)]
mod asset_quota_tests;
#[cfg(test)]
mod asset_tests;
#[cfg(test)]
mod asset_version_tests;
#[cfg(test)]
mod chunked_tests;
#[cfg(test)]
mod config_revision_tests;
#[cfg(test)]
mod config_tests;
#[cfg(test)]
mod context_tests;
#[cfg(test)]
mod cookie_fallback_tests;
#[cfg(test)]
mod create_answer_tests;
#[cfg(test)]
mod custom_signal_identity_tests;
#[cfg(test)]
mod dashboard_tests;
#[cfg(test)]
mod experiment_tests;
#[cfg(test)]
mod group_event_tests;
#[cfg(test)]
mod homepage_store_tests;
#[cfg(test)]
mod homepage_upload_tests;
#[cfg(test)]
mod icon_tests;
#[cfg(test)]
mod idempotency_tests;
#[cfg(test)]
mod import_unsettled_tests;
#[cfg(test)]
mod incomplete_list_tests;
#[cfg(test)]
mod json_map_tests;
#[cfg(test)]
mod l10n_tests;
#[cfg(test)]
mod late_renewal_tests;
#[cfg(test)]
mod lease_tests;
#[cfg(test)]
mod list_failed_tests;
#[cfg(test)]
mod list_group_tests;
#[cfg(test)]
mod list_members_tests;
#[cfg(test)]
mod localization_entry_tests;
#[cfg(test)]
mod localized_thumbnail_tests;
#[cfg(test)]
mod matchmaking_tests;
#[cfg(test)]
mod merge_map_tests;
#[cfg(test)]
mod money_param_tests;
#[cfg(test)]
mod order_tests;
#[cfg(test)]
mod outcome_unknown_tests;
#[cfg(test)]
mod people_plugin_tests;
#[cfg(test)]
mod property_param_tests;
#[cfg(test)]
mod removal_order_tests;
#[cfg(test)]
mod report_fields_tests;
#[cfg(test)]
mod report_kinds_tests;
#[cfg(test)]
mod required_tests;
#[cfg(test)]
mod resume_tests;
#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod round26_tests;
#[cfg(test)]
mod round27_tests;
#[cfg(test)]
mod round28_tests;
#[cfg(test)]
mod round43_tests;
#[cfg(test)]
mod round44_tests;
#[cfg(test)]
mod round46_tests;
#[cfg(test)]
mod round47_tests;
#[cfg(test)]
mod round48_guard_tests;
#[cfg(test)]
mod round48_tests;
#[cfg(test)]
mod round49_tests;
#[cfg(test)]
mod round50_tests;
#[cfg(test)]
mod round51_tests;
#[cfg(test)]
mod round52_tests;
#[cfg(test)]
mod round53_tests;
#[cfg(test)]
mod round54_tests;
#[cfg(test)]
mod round55_tests;
#[cfg(test)]
mod round56_tests;
#[cfg(test)]
mod round57_sim;
#[cfg(test)]
mod round57_tests;
#[cfg(test)]
mod round58_tests;
#[cfg(test)]
mod round60_tests;
#[cfg(test)]
mod round62_tests;
#[cfg(test)]
mod round64_tests;
#[cfg(test)]
mod round66_tests;
#[cfg(test)]
mod round69_tests;
#[cfg(test)]
mod round75_tests;
#[cfg(test)]
mod scheduled_tests;
#[cfg(test)]
mod second_environment_tests;
#[cfg(test)]
mod secret_tests;
#[cfg(test)]
mod settle_tests;
#[cfg(test)]
mod shared_source_tests;
#[cfg(test)]
mod short_list_tests;
#[cfg(test)]
mod signal_id_tests;
#[cfg(test)]
mod spending_tests;
#[cfg(test)]
mod staging_tests;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod translation_report_tests;
#[cfg(test)]
mod unknown_save_tests;
#[cfg(test)]
mod unsaved_property_tests;
#[cfg(test)]
mod unset_companions_tests;
#[cfg(test)]
mod value_body_tests;
#[cfg(test)]
mod words_tests;

pub use apply::{
    ApplyInput, ApplyOptions, ApplyReport, NOT_PROTECTED_MESSAGE, OrderOutcome, OrderResult,
    Outcome, ResourceResult, STALE_PLAN_MESSAGE, apply, apply_plan, apply_plan_with, apply_with,
    show_value,
};
pub use companions::{Origin, SentWith, sent_along, sent_values};
pub use doctor::{
    AuthNeed, Check, CookieProperty, CookieWrite, CredentialReport, DoctorReport, OperationUse,
    check_credentials, cookie_properties, cookie_writes, operations_used, properties_set,
    scopes_needed, write_operations_for, write_operations_used,
};
pub use import::{
    Binding, ImportInput, ImportNote, ImportOptions, ImportResult, ImportedFile, LeftAlone, Merged,
    SkippedImport, apply_to_state, import, import_in_project, import_staged, merge_into_sections,
    merge_into_sections_for, merge_into_written_for, no_parent_bound_reason, unnamed_scope_reason,
};
pub use observed::{
    Observation, ObservedItem, is_observed_now, observe_kind, observe_requests, observed_values,
};
pub use other_tables::{
    OtherTables, tables_of_other_environments, tables_of_other_environments_from,
};
pub use plan::{
    Action, LiveFile, LockSeen, MoneyChange, Note, OrderPlan, Plan, PlanInput, PlannedUpload,
    PropertyChange, ResourcePlan, Skipped, THIS_ENVIRONMENT_FLAG, UnsettledCreate, check_sections,
    file_sha256, money_changes, plan, plan_for_apply, plan_guarded, plan_with, see_lock,
    spends_money,
};
pub use project::{
    AuthMode, ChosenFragment, DiskFiles, EntryKind, Environment, FoundBy, Head, INCLUDE_KEY,
    JSON_KEY, OBSERVE_KEY, Origins, Project, ProjectError, ProjectFiles, ResolvedProject,
    SectionInclude, current_branch, get_path, git_head, glob_match, leaves, leaves_for, merge,
    remove_path, select_environment, select_environment_for_head, set_path,
};
pub use reader::{
    ContextCache, ContextRead, EngineError, Gap, ItemRead, ListRead, Listing, LiveItem,
    ReadContext, SharedSources, Shortfall, VersionLog, list_items, list_items_noted,
    list_items_whole, list_read, list_read_per_scope, read_context, read_context_full, read_fresh,
    read_sources, read_sources_status,
};
pub use seal::{SealError, Sealing, Secret, seal};
pub use staging::{
    PlaceError, Placed, STAGING_MARKER, STALE_STAGING_SECONDS, Staging, remove_stale_staging,
};
