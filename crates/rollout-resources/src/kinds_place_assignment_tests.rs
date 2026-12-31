//! Tests for the scoring configuration a place uses (`place.scoringConfiguration`). Roblox lists the
//! assignments of an experience as a map keyed by place ID, sets one with a POST that names the place
//! in its body as a number, and takes one away with a DELETE that names the place in its path. So the
//! property is read from the member of the map whose key is the place's ID, written by the first
//! call, and taken away by the second.

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;
use crate::spec_sample::response;

const PLACES: &str =
    "GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}/places";
const ASSIGN: &str = "POST apis/matchmaking-api/v1/matchmaking/scoring-configuration/place";
const UNASSIGN: &str =
    "DELETE apis/matchmaking-api/v1/matchmaking/scoring-configuration/place/{placeId}";
const READ: &str = "/placeScoringConfigurations/$id/id";

fn place() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/place.yml")).unwrap()
}

fn context(id: &str) -> ParamContext<'_> {
    ParamContext {
        id: Some(id),
        experience_id: Some("5"),
        parent_id: Some("5"),
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn sources(id: &str, assignments: Value) -> Sources {
    let mut sources = Sources::new();
    sources.set_item_id(id);
    sources.insert("assignments", assignments);
    sources
}

fn observed(definition: &Definition, sources: &Sources) -> (Observed, Warnings) {
    let mut warnings = Warnings::new();
    let value = observe_property(
        "scoringConfiguration",
        definition.property("scoringConfiguration").unwrap(),
        sources,
        "places.start",
        &mut warnings,
    );
    (value, warnings)
}

/// What the contract says of the definition against the embedded spec, apart from the list of
/// places: the spec's own response for it names no item, and a built-in overlay (`place-list-items`)
/// adds the fields the list returns, which these tests do not apply.
fn problems(definition: &Definition) -> Vec<ContractProblem> {
    validate(definition, &Spec::embedded().unwrap())
        .into_iter()
        .filter(|p| !p.location.starts_with("list."))
        .collect()
}

#[test]
fn the_definition_matches_the_pinned_spec_including_required_fields() {
    assert_eq!(problems(&place()), []);
}

#[test]
fn it_is_the_built_in_kind_of_that_name() {
    assert_eq!(builtin_definition("place").unwrap().unwrap(), place());
}

#[test]
fn the_assignments_are_one_read_of_the_experience_that_every_place_shares() {
    let definition = place();
    let source = definition.source("assignments").unwrap();
    assert_eq!(source.op, PLACES);
    assert_eq!(
        source.params,
        [("universeId".to_owned(), ParamValue::ExperienceId)]
    );
    // A key without the matchmaking scope makes this property unknown, not the whole place.
    assert!(source.optional);
    assert!(!source.anonymous);
    assert!(definition.source_is_shared("assignments"));
    // Only a property that is read needs it: a project that does not set the configuration of a
    // place makes no call for it.
    assert_eq!(
        sources_needed(&definition, Some(&["scoringConfiguration"])),
        ["assignments"]
    );
    assert_eq!(sources_needed(&definition, Some(&["name"])), ["main"]);
    assert!(!definition.read.iter().any(|(_, s)| s.anonymous));
}

#[test]
fn the_two_calls_take_the_place_as_a_number_in_the_body_and_in_the_path() {
    let definition = place();
    let find = |name: &str| {
        &definition
            .update
            .iter()
            .find(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("no update target {name}"))
            .1
    };
    let assign = find("assign");
    assert_eq!(assign.op, ASSIGN);
    assert_eq!(assign.body, BodyKind::Json);
    assert!(assign.params.is_empty());
    assert!(!assign.whole && assign.mask.is_none());
    assert_eq!(assign.fixed.len(), 1);
    assert_eq!(assign.fixed[0].0, "/placeId");
    assert_eq!(assign.fixed[0].1.value, ParamValue::Id);
    // The spec types it as an integer, and a place's ID is text here.
    assert!(assign.fixed[0].1.integer);
    let unassign = find("unassign");
    assert_eq!(unassign.op, UNASSIGN);
    assert_eq!(unassign.body, BodyKind::None);
    assert_eq!(unassign.params, [("placeId".to_owned(), ParamValue::Id)]);
    assert!(unassign.fixed.is_empty());
    // Neither call is a call another property writes to: they come after the place's own.
    let order: Vec<&str> = definition.update.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(order, ["main", "legacy", "publish", "assign", "unassign"]);
}

#[test]
fn the_property_is_read_from_the_places_own_member_and_taken_away_by_the_unassign() {
    let definition = place();
    let property = definition.property("scoringConfiguration").unwrap();
    assert_eq!(property.kind, PropertyKind::String);
    assert_eq!(
        property.read,
        [ReadRef {
            source: "assignments".to_owned(),
            pointer: READ.to_owned(),
        }]
    );
    assert_eq!(
        property.write,
        [WriteRef {
            target: "assign".to_owned(),
            pointer: "/scoringConfigurationId".to_owned(),
        }]
    );
    assert_eq!(property.unset.as_deref(), Some("unassign"));
    assert_eq!(property.write_targets(), ["assign", "unassign"]);
    // Roblox leaves out the member of a place that has no configuration (seen live on 2026-12-02:
    // the map was empty while no place had one), so a missing member is no configuration. The assign
    // call and the unassign call both round-tripped live that day, so the property is verified; what
    // the assign call does to a configuration the place already has was not tried, which the doubt says.
    assert_eq!(property.verified, Verified::Verified);
    assert!(!property.omitted_when_unset);
    assert_eq!(
        property.omitted_at.as_deref(),
        Some("/placeScoringConfigurations/$id")
    );
    assert!(!property.read_only && !property.undocumented && !property.recreate);
    assert_eq!(property.default, None);
    let doubt = property.doubt.as_deref().unwrap();
    assert!(doubt.contains("no list of errors"), "{doubt}");
    assert!(doubt.contains("nullable"), "{doubt}");
    assert!(doubt.contains("never sends null"), "{doubt}");
    // What is left in doubt after the live run: assigning over a configuration the place has was not
    // tried.
    assert!(
        doubt.contains("replaces a configuration the place already has"),
        "{doubt}"
    );
}

#[test]
fn the_other_properties_of_a_place_are_as_they_were() {
    let definition = place();
    let names: Vec<&str> = definition
        .properties
        .iter()
        .map(|(n, _)| n.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "name",
            "description",
            "maxPlayers",
            "serverFill",
            "reservedSlots",
            "allowCopying",
            "file",
            "scoringConfiguration",
        ]
    );
    for name in &names[..7] {
        let property = definition.property(name).unwrap();
        assert!(property.unset.is_none(), "{name}");
        assert!(
            property
                .write_targets()
                .iter()
                .all(|t| *t != "assign" && *t != "unassign"),
            "{name}"
        );
    }
}

#[test]
fn the_operations_accept_the_credentials_and_scopes_the_spec_advertises() {
    let spec = Spec::embedded().unwrap();
    for (id, scope) in [
        (PLACES, "universe.matchmaking-configuration:read"),
        (ASSIGN, "universe.matchmaking-configuration:write"),
        (UNASSIGN, "universe.matchmaking-configuration:write"),
    ] {
        let operation = spec.operation(id).unwrap();
        let key = operation
            .transports
            .iter()
            .find(|t| t.auth.api_key)
            .unwrap_or_else(|| panic!("{id} takes no API key"));
        assert_eq!(key.scopes, [scope], "{id}");
        assert!(operation.transports.iter().any(|t| t.auth.cookie), "{id}");
        assert!(
            !operation.transports.iter().any(|t| t.auth.is_public()),
            "{id}"
        );
    }
}

// ------------------------------------------------------------------ reading

#[test]
fn a_response_built_from_the_schema_gives_the_configuration_of_the_place() {
    let spec = Spec::embedded().unwrap();
    let definition = place();
    // The schema's own shape: a map from place ID to a whole scoring configuration.
    let body = response(&spec, PLACES, "4242");
    assert_eq!(body["placeScoringConfigurations"]["4242"]["id"], "sample");
    let (value, warnings) = observed(&definition, &sources("4242", body.clone()));
    assert_eq!(value, Observed::Known(json!("sample")));
    assert!(warnings.is_empty(), "{warnings:?}");
    // Another place, with no member of its own: it has no configuration, and nothing is warned of.
    let other = sources("7", body);
    let (value, warnings) = observed(&definition, &other);
    assert_eq!(value, Observed::Absent);
    assert!(warnings.is_empty(), "{warnings:?}");
    let reference = &definition.property("scoringConfiguration").unwrap().read[0];
    assert_eq!(
        member_miss(&other, reference).as_deref(),
        Some("no member of /placeScoringConfigurations is named 7")
    );
}

#[test]
fn two_places_with_their_own_configurations_read_their_own() {
    let definition = place();
    let body = json!({"placeScoringConfigurations": {
        "4242": {"id": "casual"},
        "9001": {"id": "ranked"},
    }});
    for (id, expected) in [("4242", "casual"), ("9001", "ranked")] {
        assert_eq!(
            observed(&definition, &sources(id, body.clone())).0,
            Observed::Known(json!(expected)),
            "{id}"
        );
    }
}

#[test]
fn with_the_pointer_form_a_place_with_no_assignment_has_none() {
    // What the built-in definition says since the live read of 2026-12-02; a patch file that says it
    // again changes nothing.
    let patch = json!({"properties": {"scoringConfiguration": {
        "omitted-when-unset": "/placeScoringConfigurations/$id"
    }}});
    let definitions = builtin_with_patches(&[("place", &patch)]).unwrap();
    let definition = definitions.into_iter().find(|d| d.kind == "place").unwrap();
    let property = definition.property("scoringConfiguration").unwrap();
    assert_eq!(
        property.omitted_at.as_deref(),
        Some("/placeScoringConfigurations/$id")
    );
    let none = json!({"placeScoringConfigurations": {}});
    let (value, warnings) = observed(&definition, &sources("4242", none));
    assert_eq!(value, Observed::Absent);
    assert!(warnings.is_empty());
    // A null from the project is then the same as no assignment: nothing to change.
    assert_eq!(
        compare(property, &Value::Null, &Observed::Absent),
        Difference::Same
    );
    // The patched definition still matches the spec.
    assert_eq!(problems(&definition), []);
}

// ------------------------------------------------------------------ the calls

#[test]
fn a_configuration_is_assigned_by_the_post_with_the_place_as_a_number() {
    let definition = place();
    let changed = vec![("scoringConfiguration".to_owned(), json!("cfg-2"))];
    let (calls, left) = plan_update(&definition, &changed, &context("4242")).unwrap();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "assign");
    assert_eq!(call.op, ASSIGN);
    assert!(call.params.is_empty());
    assert_eq!(
        call.body,
        WriteBody::Json(json!({"placeId": 4242, "scoringConfigurationId": "cfg-2"}))
    );
    assert_eq!(call.properties, ["scoringConfiguration"]);
    assert!(!call.costs_robux && !call.spends_money);
    assert_eq!(missing_required(call, &Spec::embedded().unwrap()), []);
}

#[test]
fn a_configuration_is_taken_away_by_the_delete_that_names_the_place_in_its_path() {
    let definition = place();
    let changed = vec![("scoringConfiguration".to_owned(), Value::Null)];
    let (calls, left) = plan_update(&definition, &changed, &context("4242")).unwrap();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "unassign");
    assert_eq!(call.op, UNASSIGN);
    assert_eq!(call.params.len(), 1);
    assert_eq!(call.params.get("placeId"), Some(&json!("4242")));
    assert_eq!(call.body, WriteBody::None);
    assert_eq!(call.properties, ["scoringConfiguration"]);
    assert_eq!(missing_required(call, &Spec::embedded().unwrap()), []);
}

#[test]
fn a_place_id_that_is_not_digits_cannot_be_sent_as_a_number() {
    let definition = place();
    let changed = vec![("scoringConfiguration".to_owned(), json!("cfg-2"))];
    let error = plan_update(&definition, &changed, &context("start")).unwrap_err();
    assert!(error.contains("/placeId"), "{error}");
}

#[test]
fn changing_the_configuration_does_not_touch_the_places_other_calls() {
    // A change to the name and one to the configuration are two calls, each by its own target, in
    // the order the targets stand under `update`.
    let definition = place();
    let changed = vec![
        ("scoringConfiguration".to_owned(), json!("cfg-2")),
        ("name".to_owned(), json!("Harbor")),
    ];
    let (targets, left) = update_targets(&definition, &changed).unwrap();
    assert_eq!(targets, ["main", "assign"]);
    assert!(left.is_empty());
}
