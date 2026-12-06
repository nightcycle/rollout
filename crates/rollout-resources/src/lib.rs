//! Resource definitions: which operations read and write each property.
//!
//! See `docs/13-resource-definitions.md`. This crate parses definitions, checks them against
//! the spec, reads properties out of JSON that someone else fetched, and compares desired
//! values with what was read. It makes no network calls.

mod builtin;
mod chunked;
mod contract;
mod definition;
mod desired;
mod helpers;
mod id_pieces;
mod instant;
mod map_fields;
mod member;
mod observe;
mod plan;
mod required;
mod schema;
mod writes;

pub use builtin::{builtin, builtin_definition, builtin_description, builtin_with_patches};
pub use chunked::{
    ChunkDone, ChunkStart, ChunkUrl, ChunkedCall, ChunkedDef, MAX_CHUNKS, Md5Encoding,
    OperationCall, StartFile, chunk_plan,
};
pub use contract::{ContractProblem, validate, validate_blocked_by};
pub use definition::{
    AbsentOnlyIf, AsList, BlockedBy, CharClass, ConfirmEmpty, DEFAULT_OBSERVED_PAGES, Definition,
    DefinitionError, DraftCompare, EnumValue, FixedLabel, GoneWhen, Grade, IdPart, ImportSource,
    KeptWinner, LabelRule, ListDef, ListId, MembersNeed, Money, ObservedDef, OffsetPage, OnePage,
    PageDef, ParamValue, PropertyDef, PropertyKind, Publishes, ReadRef, Refusal, RefusalSource,
    ScopeDef, SourceDef, Translate, Unlisted, ValueRule, Verified, WriteGuard, filtered_by_list,
    filters_the_project_sets, list_filters_resolve, list_item_left_out, list_item_matches,
    unlisted_values,
};
pub use desired::{
    Difference, add_only_extra, canonical_uuid, check_desired, compare, hollow_members,
    is_variable_name, merge_extra, normalize_desired, normalize_observed, sealed_variable,
    value_eq,
};
pub use helpers::{
    ContextValues, FreshValue, GroupPlace, ParamContext, context_sources, create_names_in_params,
    create_params_unset, create_property_params, create_property_values, group_places,
    importing_uses_context, item_property_params, labelling_uses_context, listing_uses_context,
    new_item_id, param_properties, property_unavailable, property_value, read_failure,
    reading_uses_context, reads_item, resolve_context, resolve_params, resolve_pointer,
    resolve_pointer_for, scope_values, sources_needed, suggest_label, to_label,
    writing_uses_context,
};
pub use id_pieces::{
    canonical_id, escape_piece, id_piece, id_pieces_problem, join_pieces, split_pieces,
};
pub use instant::instant_key;
pub use member::{Through, member_of, through_member};
pub use observe::{
    AbsenceDoubt, Observed, Scheduled, Sources, keep_named_desired, member_miss, observe,
    observe_property, observe_property_origin, observe_scheduled,
};
pub use plan::{
    FilePart, NothingToPublishCall, ResetCall, ThenCall, ThenField, WaitCall, WriteBody, WriteCall,
    call_inputs, carry_held_text, create_carries_nothing, file_extension_problem, finish_then,
    fresh_reads, goes_out_unsaved, held_value, plan_create, plan_order, plan_remove, plan_update,
    plan_update_target, reported_failure, sent_with, then_reads, translate_entry, translate_label,
    update_targets, update_targets_in, wire_value, written_together,
};
pub use required::{MissingField, missing_required};
pub use schema::{CookieFacts, fragment_schemas, project_schema, render_schema, write_targets};
pub use writes::{
    Approval, BodyKind, Done, FixedValue, NothingToPublish, OrderDef, RemovalWarning, RemoveDef,
    ResetDef, TargetDef, ThenDef, UnknownWhen, WaitDef, WriteRef,
};

#[cfg(test)]
mod add_only_tests;
#[cfg(test)]
mod after_all_tests;
#[cfg(test)]
mod as_list_tests;
#[cfg(test)]
mod asset_tests;
#[cfg(test)]
mod assigned_tests;
#[cfg(test)]
mod builtin_tests;
#[cfg(test)]
mod carried_tests;
#[cfg(test)]
mod chunked_tests;
#[cfg(test)]
mod context_tests;
#[cfg(test)]
mod doubt_tests;
#[cfg(test)]
mod each_tests;
#[cfg(test)]
mod even_if_unsaved_tests;
#[cfg(test)]
mod example_label_tests;
#[cfg(test)]
mod filter_element_tests;
#[cfg(test)]
mod forgiveness_sweep_tests;
#[cfg(test)]
mod id_member_tests;
#[cfg(test)]
mod id_pieces_tests;
#[cfg(test)]
mod id_selection_tests;
#[cfg(test)]
mod idempotency_tests;
#[cfg(test)]
mod json_tests;
#[cfg(test)]
mod kinds_custom_signal_tests;
#[cfg(test)]
mod list_body_tests;
#[cfg(test)]
mod list_group_tests;
#[cfg(test)]
mod list_id_tests;
#[cfg(test)]
mod list_members_tests;
#[cfg(test)]
mod merge_tests;
#[cfg(test)]
mod omitted_at_tests;
#[cfg(test)]
mod order_tests;
#[cfg(test)]
mod property_param_tests;
#[cfg(test)]
mod read_only_note_tests;
#[cfg(test)]
mod remove_404_tests;
#[cfg(test)]
mod required_tests;
#[cfg(test)]
mod round49_tests;
#[cfg(test)]
mod round50_tests;
#[cfg(test)]
mod round52_tests;
#[cfg(test)]
mod round53_tests;
#[cfg(test)]
mod round62_tests;
#[cfg(test)]
mod scheduled_tests;
#[cfg(test)]
mod sealed_tests;
#[cfg(test)]
mod spec_sample;
#[cfg(test)]
mod spending_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod text_elements_tests;
#[cfg(test)]
mod unlisted_tests;
#[cfg(test)]
mod unset_is_tests;
#[cfg(test)]
mod unset_tests;
#[cfg(test)]
mod value_check_tests;

#[cfg(test)]
mod config_tests;
#[cfg(test)]
mod value_body_tests;
#[cfg(test)]
mod wire_money_tests;
#[cfg(test)]
mod words_tests;
#[cfg(test)]
mod write_tests;

#[cfg(test)]
mod kinds_ads_tests;
#[cfg(test)]
mod kinds_asset_metadata_tests;
#[cfg(test)]
mod kinds_asset_quota_tests;
#[cfg(test)]
mod kinds_asset_tests;
#[cfg(test)]
mod kinds_asset_version_tests;
#[cfg(test)]
mod kinds_config_revision_tests;
#[cfg(test)]
mod kinds_config_tests;
#[cfg(test)]
mod kinds_dashboard_tests;
#[cfg(test)]
mod kinds_events_tests;
#[cfg(test)]
mod kinds_experiment_tests;
#[cfg(test)]
mod kinds_group_event_tests;
#[cfg(test)]
mod kinds_homepage_tests;
#[cfg(test)]
mod kinds_icon_tests;
#[cfg(test)]
mod kinds_l10n_tests;
#[cfg(test)]
mod kinds_localization_entry_tests;
#[cfg(test)]
mod kinds_localized_thumbnail_tests;
#[cfg(test)]
mod kinds_media_tests;
#[cfg(test)]
mod kinds_ops_tests;
#[cfg(test)]
mod kinds_place_assignment_tests;
#[cfg(test)]
mod kinds_plugin_tests;
#[cfg(test)]
mod kinds_report_fields_tests;
#[cfg(test)]
mod kinds_report_kinds_tests;
#[cfg(test)]
mod kinds_store_product_tests;
#[cfg(test)]
mod kinds_translation_report_tests;
#[cfg(test)]
mod kinds_translator_tests;
#[cfg(test)]
mod lifecycle_tests;
#[cfg(test)]
mod new_kinds_tests;
#[cfg(test)]
mod round40_tests;
#[cfg(test)]
mod round41_tests;
#[cfg(test)]
mod round43_tests;
#[cfg(test)]
mod round44_tests;
#[cfg(test)]
mod round46_tests;
#[cfg(test)]
mod round59_tests;
#[cfg(test)]
mod schema_tests;
#[cfg(test)]
mod schema_validator;
#[cfg(test)]
mod upload_wait_tests;
