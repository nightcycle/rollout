//! Round 53: `read.<source>.absent-only-if` (a 404 is believed only when a second call agrees, "An item that is never
//! gone" in `docs/13`, replacing round 52's `never-gone`) and `list.confirm-empty` ("A read that answers empty").

use rbx_web::spec::Spec;
use serde_json::json;

use super::*;

const REVISIONS: &str = "GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/revisions";

fn made_item(extra: &str) -> Result<Definition, DefinitionError> {
    Definition::from_yaml_str(&format!(
        "kind: thing\nsection: things\nid: label\nread:\n  main:\n    op: GET x/ID\n{extra}create: {{ op: PUT x/ID, body: json }}\nproperties:\n  p:\n    type: string\n    read: main:/p\n    write: [create:/p]\n"
    ))
}

fn absent(body: &str) -> String {
    format!("    absent-only-if: {body}\n")
}

#[test]
fn absent_only_if_parses_and_defaults_to_none() {
    let found = made_item(&absent(
        "{ op: GET y/ID, params: { universeId: $experience.id, repository: $id, MaxPageSize: 1 }, items: /revisions }",
    ))
    .unwrap();
    let source = found.source("main").unwrap();
    let rule = source.absent_only_if.clone().unwrap();
    assert_eq!(rule.op, "GET y/ID");
    assert_eq!(rule.items, "/revisions");
    assert_eq!(
        rule.params
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        vec!["universeId", "repository", "MaxPageSize"]
    );
    assert!(
        made_item("")
            .unwrap()
            .source("main")
            .unwrap()
            .absent_only_if
            .is_none()
    );
}

#[test]
fn absent_only_if_refuses_every_malformed_form() {
    for bad in [
        "absent-only-if: yes",
        "absent-only-if: { items: /revisions }",
        "absent-only-if: { op: GET y/ID }",
        "absent-only-if: { op: GET y/ID, items: '' }",
        "absent-only-if: { op: GET y/ID, items: revisions }",
        "absent-only-if: { op: GET y/ID, items: 3 }",
        "absent-only-if: { op: GET y/ID, items: /revisions, extra: 1 }",
        "absent-only-if: { op: GET y/ID, items: '/a/[id=$id]' }",
        "absent-only-if: { op: 3, items: /revisions }",
    ] {
        assert!(
            matches!(
                made_item(&format!("    {bad}\n")),
                Err(DefinitionError::Invalid { .. })
            ),
            "{bad}"
        );
    }
}

#[test]
fn absent_only_if_is_for_a_made_item_found_by_a_read_that_is_not_optional() {
    let rule = "absent-only-if: { op: GET y/ID, items: /revisions }";
    for bad in [
        // no create
        format!(
            "kind: thing\nsection: things\nid: label\nread:\n  main:\n    op: GET x/ID\n    {rule}\nproperties:\n  p:\n    type: string\n    read: main:/p\n"
        ),
        // a singleton
        format!(
            "kind: thing\nsingleton: true\nread:\n  main:\n    op: GET x/ID\n    {rule}\ncreate: {{ op: PUT x/ID, body: json }}\nproperties:\n  p:\n    type: string\n    read: main:/p\n    write: [create:/p]\n"
        ),
        // an optional source
        format!(
            "kind: thing\nsection: things\nid: label\nread:\n  main:\n    op: GET x/ID\n    optional: true\n    {rule}\ncreate: {{ op: PUT x/ID, body: json }}\nproperties:\n  p:\n    type: string\n    read: main:/p\n    write: [create:/p]\n"
        ),
    ] {
        assert!(
            matches!(
                Definition::from_yaml_str(&bad),
                Err(DefinitionError::Invalid { .. })
            ),
            "{bad}"
        );
    }
}

fn config_like(absent: &str) -> Definition {
    Definition::from_yaml_str(&format!(
        "kind: thing\nsection: things\nid: label\nparent: experience\nread:\n  main:\n    op: GET apis/creator-configs-public-api/v1/configs/universes/{{universeId}}/repositories/{{repository}}\n    params: {{ universeId: $experience.id, repository: $id }}\n    absent-only-if: {absent}\ncreate:\n  op: PUT apis/creator-configs-public-api/v1/configs/universes/{{universeId}}/repositories/{{repository}}/draft:overwrite\n  params: {{ universeId: $experience.id, repository: $id }}\n  body: json\nproperties:\n  v:\n    type: integer\n    read: main:/metadata/configVersion\n    read-only: true\n"
    ))
    .unwrap()
}

fn problems(absent: &str) -> Vec<(String, String)> {
    let spec = Spec::embedded().unwrap();
    validate(&config_like(absent), &spec)
        .into_iter()
        .filter(|p| p.location.contains("absent-only-if"))
        .map(|p| (p.kind, p.location))
        .collect()
}

#[test]
fn the_contract_checks_the_operation_the_parameters_and_the_pointer_of_absent_only_if() {
    let good = format!(
        "{{ op: \"{REVISIONS}\", params: {{ universeId: $experience.id, repository: $id, MaxPageSize: 1 }}, items: /revisions }}"
    );
    assert_eq!(problems(&good), Vec::new());
    // An operation the spec does not have.
    let found = problems("{ op: \"GET apis/nothing/{id}\", items: /revisions }");
    assert!(
        found
            .iter()
            .any(|(kind, loc)| kind == "unknown-operation" && loc == "read.main.absent-only-if.op"),
        "{found:?}"
    );
    // A parameter the operation does not have.
    let found = problems(&format!(
        "{{ op: \"{REVISIONS}\", params: {{ universeId: $experience.id, repository: $id, Nope: 1 }}, items: /revisions }}"
    ));
    assert!(
        found.iter().any(|(kind, loc)| kind == "unknown-parameter"
            && loc == "read.main.absent-only-if.params.Nope"),
        "{found:?}"
    );
    // A pointer that is not in the response.
    let found = problems(&format!(
        "{{ op: \"{REVISIONS}\", params: {{ universeId: $experience.id, repository: $id }}, items: /nothere }}"
    ));
    assert!(
        found
            .iter()
            .any(|(kind, loc)| kind == "unknown-pointer" && loc == "read.main.absent-only-if.items"),
        "{found:?}"
    );
}

fn listed(extra: &str) -> Result<Definition, DefinitionError> {
    Definition::from_yaml_str(&format!(
        "kind: thing\nsection: things
id: label\nlist:\n  op: GET x\n  items: /things\n  id: /id\n{extra}read:\n  main: {{ op: GET x/ID }}\nproperties:\n  p:\n    type: string\n    read: main:/p\n"
    ))
}

#[test]
fn a_list_confirm_empty_parses_at_the_items_pointer() {
    let found = listed("  confirm-empty: { at: [/things], after: 10 }\n").unwrap();
    let confirm = found.list.unwrap().confirm_empty.unwrap();
    assert_eq!(confirm.at, vec!["/things"]);
    assert_eq!(confirm.after, 10);
    assert!(listed("").unwrap().list.unwrap().confirm_empty.is_none());
    for bad in [
        // not the items pointer
        "  confirm-empty: { at: [/other], after: 10 }\n",
        "  confirm-empty: { at: [/things, /other], after: 10 }\n",
        // the forms `confirm-empty` of a read refuses
        "  confirm-empty: 10\n",
        "  confirm-empty: { at: [/things] }\n",
        "  confirm-empty: { at: [/things], after: 0 }\n",
        "  confirm-empty: { at: [/things], after: 61 }\n",
    ] {
        assert!(
            matches!(listed(bad), Err(DefinitionError::Invalid { .. })),
            "{bad}"
        );
    }
}

#[test]
fn the_built_in_config_says_what_makes_its_404_believed() {
    let config = builtin_definition("config").unwrap().unwrap();
    let published = config.source("published").unwrap();
    let rule = published.absent_only_if.clone().unwrap();
    assert!(rule.op.ends_with("/repositories/{repository}/revisions"));
    assert_eq!(rule.items, "/revisions");
    let page = rule
        .params
        .iter()
        .find(|(name, _)| name == "MaxPageSize")
        .map(|(_, value)| value.clone());
    assert_eq!(page, Some(ParamValue::Literal(json!(1))));
    // The confirmation of an empty read is still there, and the draft's read has neither.
    assert!(published.confirm_empty.is_some());
    let draft = config.source("draft").unwrap();
    assert!(draft.absent_only_if.is_none() && draft.confirm_empty.is_none());
    // No other built-in kind says it.
    for definition in builtin().unwrap() {
        if definition.kind != "config" {
            assert!(
                definition
                    .read
                    .iter()
                    .all(|(_, source)| source.absent_only_if.is_none()),
                "{}",
                definition.kind
            );
        }
    }
}

#[test]
fn the_built_in_experiment_confirms_an_empty_list_and_an_empty_read() {
    let experiment = builtin_definition("experiment").unwrap().unwrap();
    let list = experiment.list.clone().unwrap();
    let confirm = list.confirm_empty.unwrap();
    assert_eq!(confirm.at, vec![list.items.clone()]);
    assert_eq!(confirm.after, 10);
    let read = experiment
        .source("main")
        .unwrap()
        .confirm_empty
        .clone()
        .unwrap();
    assert_eq!(read.after, 10);
    assert!(read.at.iter().all(|pointer| pointer.ends_with("/variants")));
    assert_eq!(read.at.len(), 2);
    // A read with variants is not empty, and one with none is.
    let with = json!({"experiment": {"experimentConfiguration": {"inGameConfigExperimentConfiguration": {"variants": [{}]}}}});
    assert!(!read.is_empty(&with));
    assert!(read.is_empty(&json!({})));
    assert!(read.is_empty(&json!({"experiment": {"experimentConfiguration": {}}})));
}
