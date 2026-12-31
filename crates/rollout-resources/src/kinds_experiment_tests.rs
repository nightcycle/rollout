//! Tests for the experiment definition, loaded from its file, and for the two format extensions it needs: a
//! `wait` on `remove` ("Waiting for an operation" in `docs/13`) and `only-when` ("A write that waits for the item's
//! state"). Only a draft experiment is ever written, and nothing here has been run against Roblox.

use rbx_web::lenient::Warnings;
use rbx_web::spec::{ParamLocation, Spec};
use serde_json::{Value, json};

use super::*;

const BASE: &str = "apis/creator-configs-public-api/v1/experimentation/universes/{universeId}";

fn experiment() -> Definition {
    builtin_definition("experiment").unwrap().unwrap()
}

fn context() -> ParamContext<'static> {
    ParamContext {
        id: Some("exp-1"),
        experience_id: Some("123456789"),
        ..ParamContext::default()
    }
}

fn variants() -> Value {
    json!([
        {
            "variantMeta": {"label": "control", "isBaseline": true, "weight": 50},
            "configEntry": {"key": "welcome", "entryValue": "Hello", "description": "greeting"}
        },
        {
            "variantMeta": {"label": "friendly", "isBaseline": false, "weight": 50},
            "configEntry": {"key": "welcome", "entryValue": "Hi there!"}
        }
    ])
}

fn targeting() -> Value {
    json!([
        {"operand": {"attributeReference": "level"}},
        {"operand": {"literalValue": {"integerValue": 10}}},
        {"operator": "OPERATOR_GTE"}
    ])
}

fn desired() -> Vec<(String, Value)> {
    vec![
        ("name".to_owned(), json!("Greeting test")),
        (
            "description".to_owned(),
            json!("Which greeting keeps players"),
        ),
        ("exposurePercent".to_owned(), json!(20)),
        ("durationSeconds".to_owned(), json!(604_800)),
        ("productType".to_owned(), json!("inGameConfigs")),
        ("universeGoalMetric".to_owned(), json!("day1Retention")),
        ("inGameConfigVariants".to_owned(), variants()),
        ("targetingRule".to_owned(), targeting()),
    ]
}

/// What `GET .../experiments/{id}` answers for a draft with the values above.
fn read_body(state: &str) -> Value {
    json!({"experiment": {
        "id": "exp-1",
        "name": "Greeting test",
        "description": "Which greeting keeps players",
        "state": state,
        "exposurePercent": 20,
        "durationSeconds": 604_800,
        "experimentConfiguration": {
            "productType": "EXPERIMENT_PRODUCT_TYPE_IN_GAME_CONFIGS",
            "inGameConfigExperimentConfiguration": {"variants": variants()}
        },
        "targetingCriteria": {"rule": {"tokens": targeting()}},
        "universeMetricConfiguration": {"goalMetric": "UNIVERSE_EXPERIMENT_METRIC_DAY_1_RETENTION"}
    }})
}

fn observed(body: Value) -> (Vec<(String, Observed)>, Warnings) {
    let mut sources = Sources::new();
    sources.insert("main", body);
    let mut warnings = Warnings::new();
    let values = observe(
        &experiment(),
        &sources,
        "experiments.greeting",
        &mut warnings,
    );
    (values, warnings)
}

fn value_of<'a>(values: &'a [(String, Observed)], name: &str) -> &'a Observed {
    &values.iter().find(|(n, _)| n == name).unwrap().1
}

#[test]
fn the_definition_loads_passes_the_contract_and_is_a_child_of_the_experience() {
    let definition = experiment();
    assert_eq!(validate(&definition, &Spec::embedded().unwrap()), []);
    assert_eq!(definition.kind, "experiment");
    assert_eq!(definition.section.as_deref(), Some("experiments"));
    assert_eq!(definition.parent.as_deref(), Some("experience"));
    assert!(!definition.singleton);
    // The project's label is the address, and Roblox gives the ID: the name is a property.
    assert!(!definition.id_is_label());
    assert!(definition.id.is_none());
    assert!(definition.observed.is_none());
    assert!(definition.order.is_none());
    assert_eq!(
        definition.source("main").unwrap().op,
        format!("GET {BASE}/experiments/{{experimentId}}")
    );
    assert!(definition.property("name").unwrap().write.len() == 2);
}

#[test]
fn the_list_pages_by_offset_with_its_total_and_leaves_discarded_records_out() {
    let definition = experiment();
    let list = definition.list.as_ref().unwrap();
    assert_eq!(list.op, format!("GET {BASE}/experiments"));
    assert_eq!(list.items, "/experiments");
    assert_eq!(
        list.offset,
        Some(OffsetPage {
            param: "skip".to_owned(),
            size_param: "maxPageSize".to_owned(),
            size: 100,
            total: "/total".to_owned(),
        })
    );
    assert!(list.page.is_none() && list.one_page.is_none());
    // The offset, the size and the total are in the spec, as the contract checks.
    let spec = Spec::embedded().unwrap();
    let transport = &spec
        .operation(&format!("GET {BASE}/experiments"))
        .unwrap()
        .transports[0];
    for name in ["skip", "maxPageSize"] {
        let parameter = transport
            .parameters
            .iter()
            .find(|p| p.name == name)
            .unwrap();
        assert_eq!(parameter.location, ParamLocation::Query);
        assert!(!parameter.required);
    }
    // A discarded experiment is kept by Roblox with the state Deleted, and is not an experiment of the project.
    assert!(list.filters.is_empty());
    assert_eq!(
        list.except,
        [("/state".to_owned(), json!("EXPERIMENT_STATE_DELETED"))]
    );
}

#[test]
fn create_update_and_discard_each_wait_for_the_operation_they_answer_with() {
    let definition = experiment();
    let poll = format!("GET {BASE}/operations/{{operationId}}");
    let create = definition.create.as_ref().unwrap();
    // The ID is read from the finished operation, not from the answer to the create.
    assert_eq!(create.id.as_deref(), Some("/operation/experiment/id"));
    let RemoveDef::Call(remove) = &definition.remove else {
        unreachable!("a discard is a call");
    };
    let (_, update) = &definition.update[0];
    for (name, target) in [
        ("create", create),
        ("update", update),
        ("remove", &**remove),
    ] {
        let wait = target
            .wait
            .as_ref()
            .unwrap_or_else(|| panic!("{name} waits"));
        assert_eq!(wait.op, poll, "{name}");
        assert_eq!(wait.operation, "/operation/operationId", "{name}");
        assert_eq!(wait.param, "operationId", "{name}");
        assert_eq!(
            wait.done,
            Done::Flag("/operation/done".to_owned()),
            "{name}"
        );
        // The whole error object: any of its fields being there says the operation failed.
        assert_eq!(wait.failed.as_deref(), Some("/operation/error"), "{name}");
    }
    // The update, and the three moves of the lifecycle, in the order they are made.
    assert_eq!(
        definition
            .update
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["main", "start", "schedule", "complete"]
    );
    // The document says the payload is a full replacement of the mutable fields.
    assert!(update.whole);
    assert!(update.mask.is_none());
    assert_eq!(
        update.op,
        format!("PATCH {BASE}/experiments/{{experimentId}}")
    );
    assert_eq!(
        remove.op,
        format!("DELETE {BASE}/experiments/{{experimentId}}")
    );
    assert_eq!(remove.body, BodyKind::None);
    assert!(remove.caution.as_deref().unwrap().contains("Deleted"));
    // Nothing is sent a second time to settle: no follow-up call anywhere.
    assert!(create.then.is_none() && update.then.is_none() && remove.then.is_none());
}

#[test]
fn every_property_reads_and_writes_the_fields_the_document_names() {
    let definition = experiment();
    let pointer = |name: &str| -> (String, Vec<String>) {
        let property = definition.property(name).unwrap();
        assert_eq!(property.read.len(), 1, "{name}");
        assert_eq!(property.read[0].source, "main", "{name}");
        (
            property.read[0].pointer.clone(),
            property
                .write
                .iter()
                .map(|w| format!("{}:{}", w.target, w.pointer))
                .collect(),
        )
    };
    let config = "/experimentConfiguration";
    let cases: [(&str, &str, &str); 8] = [
        ("name", "/experiment/name", "/name"),
        ("description", "/experiment/description", "/description"),
        (
            "exposurePercent",
            "/experiment/exposurePercent",
            "/exposurePercent",
        ),
        (
            "durationSeconds",
            "/experiment/durationSeconds",
            "/durationSeconds",
        ),
        (
            "productType",
            "/experiment/experimentConfiguration/productType",
            &format!("{config}/productType"),
        ),
        (
            "universeGoalMetric",
            "/experiment/universeMetricConfiguration/goalMetric",
            "/universeGoalMetric",
        ),
        (
            "inGameConfigVariants",
            "/experiment/experimentConfiguration/inGameConfigExperimentConfiguration/variants",
            &format!("{config}/inGameConfigExperimentConfiguration/variants"),
        ),
        (
            "matchmakingVariants",
            "/experiment/experimentConfiguration/matchmakingExperimentConfiguration/variants",
            &format!("{config}/matchmakingExperimentConfiguration/variants"),
        ),
    ];
    for (name, read, write) in cases {
        let (found_read, found_write) = pointer(name);
        assert_eq!(found_read, read, "{name}");
        assert_eq!(
            found_write,
            [format!("create:{write}"), format!("main:{write}")],
            "{name}"
        );
    }
    let (read, write) = pointer("targetingRule");
    assert_eq!(read, "/experiment/targetingCriteria/rule/tokens");
    assert_eq!(
        write,
        [
            "create:/targetingCriteria/rule/tokens",
            "main:/targetingCriteria/rule/tokens"
        ]
    );
    // The state is the lifecycle the project declares: its value chooses the call, and no field is written by it.
    let state = definition.property("state").unwrap();
    assert!(!state.read_only && state.write.is_empty());
    assert_eq!(
        state
            .write_when
            .iter()
            .map(|(key, call)| (
                key.as_str().unwrap_or_default(),
                call.target.as_str(),
                call.pointer.as_str()
            ))
            .collect::<Vec<_>>(),
        [
            ("running", "start", ""),
            ("scheduled", "schedule", ""),
            ("completed", "complete", ""),
        ]
    );
    // Two values are held with a reason, and none is written: nothing returns an experiment to a draft.
    assert_eq!(
        state
            .write_hold
            .iter()
            .map(|(key, _)| key.as_str().unwrap_or_default())
            .collect::<Vec<_>>(),
        ["draft", "deleted"]
    );
    assert_eq!(state.read[0].pointer, "/experiment/state");
    let PropertyKind::Enum { values } = &state.kind else {
        unreachable!("the state is an enum");
    };
    assert_eq!(
        values
            .iter()
            .map(|v| (v.name.as_str(), v.wire.as_str()))
            .collect::<Vec<_>>(),
        [
            ("draft", "EXPERIMENT_STATE_DRAFT"),
            ("scheduled", "EXPERIMENT_STATE_SCHEDULED"),
            ("running", "EXPERIMENT_STATE_RUNNING"),
            ("completed", "EXPERIMENT_STATE_COMPLETED"),
            ("cancelled", "EXPERIMENT_STATE_CANCELLED"),
            ("deleted", "EXPERIMENT_STATE_DELETED"),
        ]
    );
    // The enums carry the spec's own values.
    let spec = Spec::embedded().unwrap();
    for (property, schema) in [
        ("productType", "ExperimentProductType"),
        ("universeGoalMetric", "UniverseExperimentMetric"),
    ] {
        let PropertyKind::Enum { values } = &definition.property(property).unwrap().kind else {
            unreachable!("an enum");
        };
        let mut ours: Vec<String> = values.iter().map(|v| v.wire.clone()).collect();
        let mut theirs: Vec<String> = spec
            .pointer(&format!("/components/schemas/{schema}/enum"))
            .and_then(Value::as_array)
            .unwrap_or_else(|| panic!("{schema} in the spec"))
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        ours.sort();
        theirs.sort();
        assert_eq!(ours, theirs, "{property}");
    }
}

#[test]
fn nothing_is_marked_verified_and_what_the_document_doubts_or_players_feel_is_said() {
    let definition = experiment();
    // The live run of 2026-12-04 made a round trip of these, and not of the matchmaking variants or the targeting
    // rule.
    for (name, property) in &definition.properties {
        let round_tripped = [
            "name",
            "description",
            "exposurePercent",
            "durationSeconds",
            "productType",
            "universeGoalMetric",
            "inGameConfigVariants",
        ]
        .contains(&name.as_str());
        let expected = if round_tripped {
            Verified::Verified
        } else {
            Verified::Documented
        };
        assert_eq!(property.verified, expected, "{name}");
    }
    let doubts: Vec<&str> = definition
        .properties
        .iter()
        .filter(|(_, p)| p.doubt.is_some())
        .map(|(n, _)| n.as_str())
        .collect();
    assert_eq!(
        doubts,
        [
            "productType",
            "inGameConfigVariants",
            "matchmakingVariants",
            "targetingRule",
            "state",
            "scheduledStartTime"
        ]
    );
    let cautions: Vec<&str> = definition
        .properties
        .iter()
        .filter(|(_, p)| p.caution.is_some())
        .map(|(n, _)| n.as_str())
        .collect();
    assert_eq!(
        cautions,
        [
            "exposurePercent",
            "inGameConfigVariants",
            "matchmakingVariants",
            "targetingRule",
            "state",
            "completeWith"
        ]
    );
    // The doubts say what the spec says: one baseline, weights that need not total 100, matchmaking errors.
    let in_game = definition.property("inGameConfigVariants").unwrap();
    let text = in_game.doubt.as_deref().unwrap();
    assert!(text.contains("exactly one") && text.contains("weights need not total 100"));
    // And the two rules found live that the plan cannot check.
    assert!(text.contains("leave `entryValue` out of the control"));
    assert!(text.contains("not published in the experience's config"));
    let matchmaking = definition.property("matchmakingVariants").unwrap();
    assert!(matchmaking.doubt.as_deref().unwrap().contains("unbalanced"));
    // Every sentence that is inferred says so.
    for name in ["exposurePercent", "inGameConfigVariants", "targetingRule"] {
        let caution = definition
            .property(name)
            .unwrap()
            .caution
            .as_deref()
            .unwrap();
        assert!(caution.starts_with("Inferred"), "{name}: {caution}");
    }
    // Nothing the project writes is a cookie matter: every operation takes a key.
    let spec = Spec::embedded().unwrap();
    for id in [
        format!("GET {BASE}/experiments"),
        format!("POST {BASE}/experiments"),
        format!("PATCH {BASE}/experiments/{{experimentId}}"),
        format!("DELETE {BASE}/experiments/{{experimentId}}"),
        format!("GET {BASE}/operations/{{operationId}}"),
    ] {
        let transport = &spec.operation(&id).unwrap().transports[0];
        assert!(transport.auth.api_key, "{id}");
    }
}

#[test]
fn a_create_sends_the_variants_and_targeting_as_json_at_the_fields_roblox_reads() {
    let (call, left) = plan_create(&experiment(), &desired(), &context()).unwrap();
    assert!(left.is_empty());
    assert_eq!(call.op, format!("POST {BASE}/experiments"));
    assert_eq!(call.params["universeId"], json!("123456789"));
    assert_eq!(
        call.body,
        WriteBody::Json(json!({
            "name": "Greeting test",
            "description": "Which greeting keeps players",
            "exposurePercent": 20,
            "durationSeconds": 604_800,
            "universeGoalMetric": "UNIVERSE_EXPERIMENT_METRIC_DAY_1_RETENTION",
            "experimentConfiguration": {
                "productType": "EXPERIMENT_PRODUCT_TYPE_IN_GAME_CONFIGS",
                "inGameConfigExperimentConfiguration": {"variants": variants()}
            },
            "targetingCriteria": {"rule": {"tokens": targeting()}}
        }))
    );
    let wait = call.wait.as_ref().unwrap();
    assert_eq!(wait.params["universeId"], json!("123456789"));
    assert_eq!(call.id_pointer.as_deref(), Some("/operation/experiment/id"));
    // The matchmaking branch is not in the body unless the project writes it.
    let WriteBody::Json(body) = &call.body else {
        unreachable!("json");
    };
    assert!(
        body.pointer("/experimentConfiguration/matchmakingExperimentConfiguration")
            .is_none()
    );
}

#[test]
fn an_update_and_a_discard_are_addressed_by_the_experiment_and_wait_for_their_operation() {
    let definition = experiment();
    let (calls, left) = plan_update(
        &definition,
        &[("exposurePercent".to_owned(), json!(40))],
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].op,
        format!("PATCH {BASE}/experiments/{{experimentId}}")
    );
    assert_eq!(calls[0].params["experimentId"], json!("exp-1"));
    assert_eq!(calls[0].params["universeId"], json!("123456789"));
    assert_eq!(
        calls[0].body,
        WriteBody::Json(json!({"exposurePercent": 40}))
    );
    assert!(calls[0].wait.is_some());
    let removal = plan_remove(&definition, &context()).unwrap().unwrap();
    assert_eq!(
        removal.op,
        format!("DELETE {BASE}/experiments/{{experimentId}}")
    );
    assert_eq!(removal.params["experimentId"], json!("exp-1"));
    assert_eq!(removal.body, WriteBody::None);
    let wait = removal.wait.as_ref().unwrap();
    assert_eq!(wait.params["universeId"], json!("123456789"));
    assert_eq!(wait.done, Done::Flag("/operation/done".to_owned()));
}

#[test]
fn a_draft_read_in_full_gives_every_value_in_the_form_the_project_uses() {
    let (values, warnings) = observed(read_body("EXPERIMENT_STATE_DRAFT"));
    assert!(warnings.is_empty(), "{warnings:?}");
    for (name, value) in desired() {
        assert_eq!(value_of(&values, &name), &Observed::Known(value), "{name}");
    }
    assert_eq!(value_of(&values, "state"), &Observed::Known(json!("draft")));
    // A matchmaking experiment has no in-game branch, and an in-game one has no matchmaking branch: null is not set.
    assert_eq!(value_of(&values, "matchmakingVariants"), &Observed::Absent);
}

#[test]
fn a_damaged_or_missing_field_makes_only_that_property_unknown_with_a_warning() {
    let damage = |at: &str, to: Value| -> Value {
        let mut body = read_body("EXPERIMENT_STATE_DRAFT");
        let (parent, last) = at.rsplit_once('/').unwrap();
        let target = body.pointer_mut(parent).unwrap().as_object_mut().unwrap();
        if to == Value::Null {
            target.remove(last);
        } else {
            target.insert(last.to_owned(), to);
        }
        body
    };
    let cases = [
        ("/experiment/name", json!({"first": "Greeting"}), "name"),
        (
            "/experiment/exposurePercent",
            json!("lots"),
            "exposurePercent",
        ),
        ("/experiment/durationSeconds", json!([1]), "durationSeconds"),
        (
            "/experiment/state",
            json!("EXPERIMENT_STATE_SOMETHING_NEW"),
            "state",
        ),
        ("/experiment/state", Value::Null, "state"),
        ("/experiment/name", Value::Null, "name"),
        (
            "/experiment/exposurePercent",
            Value::Null,
            "exposurePercent",
        ),
        (
            "/experiment/durationSeconds",
            Value::Null,
            "durationSeconds",
        ),
    ];
    for (at, to, which) in cases {
        let (values, warnings) = observed(damage(at, to.clone()));
        assert_eq!(value_of(&values, which), &Observed::Unknown, "{at} {to}");
        assert!(!warnings.is_empty(), "{at} {to}");
        // Every other property is read as it was.
        for (name, value) in desired() {
            if name == which {
                continue;
            }
            assert_eq!(
                value_of(&values, &name),
                &Observed::Known(value),
                "{at} {name}"
            );
        }
    }
    // A response with no `experiment` at all makes every property unknown, and says so once for the source's field.
    let (values, warnings) = observed(json!({"experiment": "gone"}));
    assert!(values.iter().all(|(n, o)| *o == Observed::Unknown
        || n == "matchmakingVariants"
        || n == "description"
        || n == "targetingRule"
        || n == "inGameConfigVariants"));
    assert!(!warnings.is_empty());
    // A failed read leaves them all unknown without guessing.
    let mut sources = Sources::new();
    sources.insert_failure("main", "HTTP 500");
    let mut warnings = Warnings::new();
    let values = observe(
        &experiment(),
        &sources,
        "experiments.greeting",
        &mut warnings,
    );
    assert!(values.iter().all(|(_, o)| *o == Observed::Unknown));
    // A description, a targeting rule and variants that Roblox leaves out are not set.
    let mut body = read_body("EXPERIMENT_STATE_DRAFT");
    let experiment_body = body.get_mut("experiment").unwrap().as_object_mut().unwrap();
    experiment_body.remove("description");
    experiment_body.remove("targetingCriteria");
    experiment_body.insert(
        "experimentConfiguration".to_owned(),
        json!({"productType": "EXPERIMENT_PRODUCT_TYPE_IN_GAME_CONFIGS"}),
    );
    let (values, warnings) = observed(body);
    assert!(warnings.is_empty(), "{warnings:?}");
    for name in ["description", "targetingRule", "inGameConfigVariants"] {
        assert_eq!(value_of(&values, name), &Observed::Absent, "{name}");
    }
}

// ----------------------------------------------------------------------- the format: wait on remove

const REMOVE_WITH_WAIT: &str = "kind: thing
singleton: true
read:
  m:
    op: GET apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/experiments/{experimentId}
    params: { universeId: $experience.id, experimentId: $id }
remove:
  op: DELETE apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/experiments/{experimentId}
  params: { universeId: $experience.id, experimentId: $id }
  body: none
  wait:
    op: GET apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/operations/{operationId}
    params: { universeId: $experience.id }
    operation: /operation/operationId
    param: operationId
    done: /operation/done
    failed: /operation/error
properties:
  name: { type: string, read: 'm:/experiment/name' }
";

fn problems(text: &str) -> Vec<(String, String)> {
    let definition = Definition::from_yaml_str(text).unwrap();
    validate(&definition, &Spec::embedded().unwrap())
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect()
}

#[test]
fn a_wait_on_remove_loads_and_is_checked_against_the_spec_like_any_wait() {
    assert_eq!(problems(REMOVE_WITH_WAIT), []);
    let bad_done = REMOVE_WITH_WAIT.replace("done: /operation/done", "done: /operation/finished");
    assert_eq!(
        problems(&bad_done),
        [("bad-wait".to_owned(), "remove.wait.done".to_owned())]
    );
    let bad_operation = REMOVE_WITH_WAIT.replace(
        "operation: /operation/operationId",
        "operation: /operationId",
    );
    assert_eq!(
        problems(&bad_operation),
        [("bad-wait".to_owned(), "remove.wait.operation".to_owned())]
    );
    let bad_failed = REMOVE_WITH_WAIT.replace("failed: /operation/error", "failed: /operation/why");
    assert_eq!(
        problems(&bad_failed),
        [("bad-wait".to_owned(), "remove.wait.failed".to_owned())]
    );
    let bad_param = REMOVE_WITH_WAIT.replace("param: operationId", "param: wrongId");
    assert_eq!(
        problems(&bad_param),
        [("bad-wait".to_owned(), "remove.wait.param".to_owned())]
    );
    // Waiting only reads: a poll that is not a GET is refused, and a poll that does not exist is too.
    let not_a_get = REMOVE_WITH_WAIT.replace(
        "op: GET apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/operations/{operationId}",
        &format!("op: POST {}", "apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/experiments"),
    );
    assert!(problems(&not_a_get).contains(&("bad-wait".to_owned(), "remove.wait.op".to_owned())));
    // A removal's flag and a wait both say what the answer is, so they are not used together.
    let flagged = REMOVE_WITH_WAIT.replace(
        "  body: none
",
        "  body: none
  confirmed-by: /$id
",
    );
    match Definition::from_yaml_str(&flagged).unwrap_err() {
        DefinitionError::Invalid { location, message } => {
            assert_eq!(location, "remove.wait");
            assert!(message.contains("confirmed-by"), "{message}");
        }
        other => unreachable!("{other:?}"),
    }
    // A follow-up call after a removal is still not allowed.
    let then =
        REMOVE_WITH_WAIT.replace("  wait:\n", "  then: { op: POST x, body: none }\n  wait:\n");
    let error = Definition::from_yaml_str(&then).unwrap_err().to_string();
    assert!(error.contains("remove.then"), "{error}");
}

// ----------------------------------------------------------------------- the format: only-when

fn guarded(guard: &str) -> String {
    let text = include_str!("../../../resources/experiment.yml");
    let start = text.find("only-when:").unwrap();
    let end = text.find("create:\n").unwrap();
    format!("{}{}{}", &text[..start], guard, &text[end..])
}

const GUARD: &str = "only-when:\n  property: state\n  is: draft\n  text: Only a draft.\n\n";

#[test]
fn the_guard_names_a_property_the_value_it_must_read_and_why() {
    let definition = experiment();
    // Two conditions, both to be met: the state, and the status of an operation in flight.
    assert_eq!(definition.only_when.len(), 2);
    let guard = &definition.only_when[0];
    assert_eq!(guard.property, "state");
    assert_eq!(guard.is, [json!("draft")]);
    assert!(!guard.unset_passes);
    assert!(guard.text.contains("rollout writes only drafts"));
    let status = &definition.only_when[1];
    assert_eq!(status.property, "operationalStatus");
    assert_eq!(status.is, [json!("ready")]);
    assert!(status.unset_passes);
    // The single form, a mapping, still loads, as one condition.
    let again = Definition::from_yaml_str(&guarded(GUARD)).unwrap();
    assert_eq!(again.only_when.len(), 1);
    assert_eq!(again.only_when[0].text, "Only a draft.");
    assert_eq!(again.only_when[0].is, [json!("draft")]);
    // Without the key there is no guard, and a kind that never had one loads as it did.
    let without = guarded("");
    assert!(
        Definition::from_yaml_str(&without)
            .unwrap()
            .only_when
            .is_empty()
    );
    assert!(
        builtin_definition("config")
            .unwrap()
            .unwrap()
            .only_when
            .is_empty()
    );
}

#[test]
fn a_guard_that_names_nothing_it_can_judge_is_refused_with_its_location() {
    let err = |guard: &str| -> (String, String) {
        match Definition::from_yaml_str(&guarded(guard)).unwrap_err() {
            DefinitionError::Invalid { location, message } => (location, message),
            other => unreachable!("{other:?}"),
        }
    };
    assert_eq!(
        err("only-when:\n  property: nothing\n  is: draft\n  text: x\n\n").0,
        "only-when.property"
    );
    // A value the property cannot have is refused as the project's own would be, with the property's message.
    let (location, message) = err("only-when:\n  property: state\n  is: frozen\n  text: x\n\n");
    assert_eq!(location, "only-when.is");
    assert!(message.contains("frozen"), "{message}");
    assert_eq!(
        err("only-when:\n  property: state\n  is: null\n  text: x\n\n").0,
        "only-when.is"
    );
    assert_eq!(
        err("only-when:\n  property: state\n  text: x\n\n").0,
        "only-when.is"
    );
    assert_eq!(
        err("only-when:\n  property: state\n  is: draft\n\n").0,
        "only-when.text"
    );
    assert_eq!(
        err("only-when:\n  property: state\n  is: draft\n  text: ' '\n\n").0,
        "only-when.text"
    );
    assert_eq!(
        err("only-when:\n  property: state\n  is: draft\n  text: x\n  also: 1\n\n").0,
        "only-when.also"
    );
    assert_eq!(err("only-when: draft\n\n").0, "only-when");
    // A guard reads the item afresh from a source, so a value that is a list row is no guard.
    let by_row = guarded(GUARD).replace("read: main:/experiment/state", "read: item:/state");
    match Definition::from_yaml_str(&by_row).unwrap_err() {
        DefinitionError::Invalid { location, message } => {
            assert_eq!(location, "only-when.property");
            assert!(message.contains("item"), "{message}");
        }
        other => unreachable!("{other:?}"),
    }
    // A property with no read has nothing to compare.
    // (The create's `starts-as` names `state` too, and it needs a read as well, so it goes.)
    let no_read = guarded(GUARD)
        .replace("  starts-as: { state: draft }\n", "")
        .replace(
            "    read: main:/experiment/state\n    default: draft\n    moves-on: [draft, scheduled, running, [completed, cancelled]]\n    write-when:",
            "    write-when:",
        );
    assert_ne!(no_read, guarded(GUARD));
    assert!(matches!(
        Definition::from_yaml_str(&no_read).unwrap_err(),
        DefinitionError::Invalid { ref location, .. } if location == "only-when.property"
    ));
    // A kind that replaces an item has no guard: the old item of a replacement is removed without a read.
    let replacing = guarded(GUARD).replace(
        "  name:\n    verified: verified\n    type: string\n",
        "  name:\n    verified: verified\n    type: string\n    recreate: true\n",
    );
    match Definition::from_yaml_str(&replacing).unwrap_err() {
        DefinitionError::Invalid { location, .. } => {
            assert_eq!(location, "properties.name.recreate");
        }
        other => unreachable!("{other:?}"),
    }
    // A kind with nothing to hold has no guard.
    let nothing = "kind: thing
singleton: true
read:
  m:
    op: GET apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/experiments/{experimentId}
    params: { universeId: $experience.id, experimentId: $id }
only-when: { property: state, is: draft, text: x }
properties:
  state: { type: string, read: 'm:/experiment/state', read-only: true }
";
    match Definition::from_yaml_str(nothing).unwrap_err() {
        DefinitionError::Invalid { location, .. } => assert_eq!(location, "only-when"),
        other => unreachable!("{other:?}"),
    }
}

#[test]
fn the_contract_check_says_what_loading_would_for_a_definition_built_another_way() {
    let spec = Spec::embedded().unwrap();
    let bad = |change: &dyn Fn(&mut Definition)| -> Vec<(String, String)> {
        let mut definition = experiment();
        change(&mut definition);
        validate(&definition, &spec)
            .into_iter()
            .map(|p| (p.kind, p.location))
            .collect()
    };
    let guard = |property: &str| WriteGuard {
        property: property.to_owned(),
        is: vec![json!("draft")],
        unset_passes: false,
        text: "x".to_owned(),
    };
    assert_eq!(
        bad(&|d| d.only_when = vec![guard("nothing")]),
        [("bad-guard".to_owned(), "only-when.property".to_owned())]
    );
    // A property with a write but no read, and one read from a list row.
    let found = bad(&|d| {
        d.only_when = vec![guard("state")];
        d.properties
            .iter_mut()
            .find(|(n, _)| n == "state")
            .unwrap()
            .1
            .read = Vec::new();
    });
    assert!(found.contains(&("bad-guard".to_owned(), "only-when.property".to_owned())));
    let found = bad(&|d| {
        d.only_when = vec![guard("state")];
        d.properties
            .iter_mut()
            .find(|(n, _)| n == "state")
            .unwrap()
            .1
            .read[0]
            .source = "item".to_owned();
    });
    assert!(found.contains(&("bad-guard".to_owned(), "only-when.property".to_owned())));
    let found = bad(&|d| {
        d.properties
            .iter_mut()
            .find(|(n, _)| n == "name")
            .unwrap()
            .1
            .recreate = true;
    });
    assert!(found.contains(&(
        "bad-guard".to_owned(),
        "properties.name.recreate".to_owned()
    )));
    let found = bad(&|d| {
        d.update.clear();
        d.remove = RemoveDef::None;
    });
    assert!(found.contains(&("bad-guard".to_owned(), "only-when".to_owned())));
}

#[test]
fn a_call_is_held_for_every_state_but_the_one_named_and_for_a_state_that_cannot_be_read() {
    let definition = experiment();
    let guard = &definition.only_when[0];
    assert_eq!(guard.hold_reason(&Observed::Known(json!("draft"))), None);
    for state in ["scheduled", "running", "completed", "cancelled", "deleted"] {
        let reason = guard
            .hold_reason(&Observed::Known(json!(state)))
            .unwrap_or_else(|| panic!("{state} is held"));
        assert!(
            reason.starts_with(&format!(
                "held: state is {state}, and rollout writes only while it is draft: "
            )),
            "{reason}"
        );
        assert!(reason.contains("rollout writes only drafts"), "{reason}");
    }
    {
        let (what, observed) = ("unknown", Observed::Unknown);
        let reason = guard.hold_reason(&observed).unwrap();
        assert!(
            reason.starts_with(
                "held: state could not be read, so rollout cannot tell whether it is draft"
            ),
            "{what}: {reason}"
        );
    }
    for observed in [Observed::Absent, Observed::Known(Value::Null)] {
        let reason = guard.hold_reason(&observed).unwrap();
        assert!(
            reason.starts_with("held: state is not set on Roblox"),
            "{reason}"
        );
    }
    // A state that is no value of the enum is read as unknown by the property itself, so it holds the call too.
    let (values, _) = observed(read_body("EXPERIMENT_STATE_SOMETHING_NEW"));
    assert!(guard.hold_reason(value_of(&values, "state")).is_some());
}

// ---------------------------------------------------------- round 38: several conditions, and `gone-when`

const SEVERAL: &str = "only-when:
  - { property: state, is: draft, text: First. }
  - { property: operationalStatus, is: [ready, updating], unset-passes: true, text: Second. }

";

#[test]
fn a_guard_may_hold_several_conditions_with_several_values_and_an_unset_that_passes() {
    let definition = Definition::from_yaml_str(&guarded(SEVERAL)).unwrap();
    assert_eq!(definition.only_when.len(), 2);
    let status = &definition.only_when[1];
    assert_eq!(status.is, [json!("ready"), json!("updating")]);
    assert!(status.unset_passes);
    assert_eq!(status.text, "Second.");
    // Any one of the values passes; another one does not, and the reason says every value that would.
    assert_eq!(status.hold_reason(&Observed::Known(json!("ready"))), None);
    assert_eq!(
        status.hold_reason(&Observed::Known(json!("updating"))),
        None
    );
    let reason = status
        .hold_reason(&Observed::Known(json!("starting")))
        .unwrap();
    assert!(
        reason.starts_with(
            "held: operationalStatus is starting, and rollout writes only while it is ready or updating: Second."
        ),
        "{reason}"
    );
    // An unset value passes where the condition says so, and holds where it does not. One that cannot be read never passes.
    assert_eq!(status.hold_reason(&Observed::Absent), None);
    assert_eq!(status.hold_reason(&Observed::Known(Value::Null)), None);
    assert!(status.hold_reason(&Observed::Unknown).is_some());
    assert!(
        definition.only_when[0]
            .hold_reason(&Observed::Absent)
            .is_some()
    );
}

#[test]
fn a_guard_that_is_a_list_says_which_condition_is_wrong() {
    let err = |guard: &str| -> (String, String) {
        match Definition::from_yaml_str(&guarded(guard)).unwrap_err() {
            DefinitionError::Invalid { location, message } => (location, message),
            other => unreachable!("{other:?}"),
        }
    };
    assert_eq!(
        err("only-when:\n  - { property: state, is: draft, text: x }\n  - { property: nothing, is: draft, text: x }\n\n").0,
        "only-when[1].property"
    );
    assert_eq!(
        err("only-when:\n  - { property: state, is: [draft, frozen], text: x }\n\n").0,
        "only-when[0].is"
    );
    assert_eq!(err("only-when: []\n\n").0, "only-when");
    assert_eq!(
        err("only-when:\n  - { property: state, is: [], text: x }\n\n").0,
        "only-when[0].is"
    );
    assert_eq!(
        err(
            "only-when:\n  - { property: state, is: draft, unset-passes: yes please, text: x }\n\n"
        )
        .0,
        "only-when[0].unset-passes"
    );
}

#[test]
fn operational_status_is_read_only_and_a_missing_one_is_unset_not_unknown() {
    let (values, warnings) = observed(read_body("EXPERIMENT_STATE_DRAFT"));
    assert_eq!(value_of(&values, "operationalStatus"), &Observed::Absent);
    assert!(
        warnings.is_empty(),
        "{:?}",
        warnings.iter().collect::<Vec<_>>()
    );
    let mut body = read_body("EXPERIMENT_STATE_DRAFT");
    body["experiment"]["operationalStatus"] = json!("OPERATIONAL_STATUS_STARTING");
    let (values, _) = observed(body);
    assert_eq!(
        value_of(&values, "operationalStatus"),
        &Observed::Known(json!("starting"))
    );
    assert!(
        experiment()
            .property("operationalStatus")
            .unwrap()
            .read_only
    );
}

#[test]
fn gone_when_names_a_property_and_the_value_that_says_the_item_is_gone() {
    let definition = experiment();
    let gone = definition.gone_when.as_ref().unwrap();
    assert_eq!(gone.property, "state");
    assert_eq!(gone.is, json!("deleted"));
    assert!(gone.says_gone(&Observed::Known(json!("deleted"))));
    assert!(!gone.says_gone(&Observed::Known(json!("draft"))));
    assert!(!gone.says_gone(&Observed::Unknown));
    assert!(!gone.says_gone(&Observed::Absent));
    assert_eq!(gone.reason(), "state reads deleted");
    // A kind without the key has none.
    assert!(
        builtin_definition("config")
            .unwrap()
            .unwrap()
            .gone_when
            .is_none()
    );
    let (values, _) = observed(read_body("EXPERIMENT_STATE_DELETED"));
    assert!(gone.says_gone(value_of(&values, "state")));
}

#[test]
fn a_gone_when_that_names_nothing_it_can_judge_is_refused_with_its_location() {
    let with = |gone: &str| {
        let text = include_str!("../../../resources/experiment.yml");
        let start = text.find("gone-when:").unwrap();
        let end = text.find("create:\n").unwrap();
        format!("{}{}{}", &text[..start], gone, &text[end..])
    };
    let err = |gone: &str| -> (String, String) {
        match Definition::from_yaml_str(&with(gone)).unwrap_err() {
            DefinitionError::Invalid { location, message } => (location, message),
            other => unreachable!("{other:?}"),
        }
    };
    assert_eq!(
        err("gone-when:\n  property: nothing\n  is: deleted\n\n").0,
        "gone-when.property"
    );
    let (location, message) = err("gone-when:\n  property: state\n  is: vanished\n\n");
    assert_eq!(location, "gone-when.is");
    assert!(message.contains("vanished"), "{message}");
    assert_eq!(
        err("gone-when:\n  property: state\n  is: null\n\n").0,
        "gone-when.is"
    );
    assert_eq!(err("gone-when:\n  property: state\n\n").0, "gone-when.is");
    assert_eq!(
        err("gone-when:\n  property: state\n  is: deleted\n  also: 1\n\n").0,
        "gone-when.also"
    );
    assert_eq!(err("gone-when: deleted\n\n").0, "gone-when");
    // The property is read from a source, as a guard's is.
    let by_row = with("gone-when: { property: state, is: deleted }\n\n")
        .replace("read: main:/experiment/state", "read: item:/state");
    match Definition::from_yaml_str(&by_row).unwrap_err() {
        DefinitionError::Invalid { location, .. } => assert!(
            location == "gone-when.property" || location == "only-when[0].property",
            "{location}"
        ),
        other => unreachable!("{other:?}"),
    }
}

#[test]
fn the_contract_check_reports_a_gone_when_and_a_condition_of_a_list_built_another_way() {
    let spec = Spec::embedded().unwrap();
    let bad = |change: &dyn Fn(&mut Definition)| -> Vec<(String, String)> {
        let mut definition = experiment();
        change(&mut definition);
        validate(&definition, &spec)
            .into_iter()
            .map(|p| (p.kind, p.location))
            .collect()
    };
    assert_eq!(
        bad(&|d| d.gone_when = Some(GoneWhen {
            property: "nothing".to_owned(),
            is: json!("deleted"),
        })),
        [("bad-guard".to_owned(), "gone-when.property".to_owned())]
    );
    assert_eq!(
        bad(&|d| d.only_when[1].property = "nothing".to_owned()),
        [("bad-guard".to_owned(), "only-when[1].property".to_owned())]
    );
}
