//! Tests for the guard on spending money ("A guard on spending" in `docs/13`): the `spends-money`
//! key of a create, the `money` key of a property, and the calls that carry them.
//!
//! The definition is written inline over the pinned spec's advertising operations: it is a
//! stand-in for any kind whose create or whose properties commit money, not a built-in kind.

use rollout_spec::Spec;
use serde_json::{Value, json};

use super::*;

/// A campaign-like kind. The create spends money by its own key. `main` carries what costs
/// nothing and `money` carries what does, so that holding one call back leaves the other alone.
const SPEND: &str = r#"
kind: spend
section: spends
parent: experience
label:
  from: item:/name
list:
  op: GET apis/ads-management/v1/campaigns
  params: { targetUniverseIds: $experience.id }
  items: /campaigns
  id: /id
read:
  main:
    op: GET apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
create:
  op: POST apis/ads-management/v1/campaigns
  body: json
  id: /id
  spends-money: true
  fixed: { /targetUniverseId: $experience.id }
update:
  main:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
  money:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
properties:
  name:
    type: string
    read: main:/name
    write: [create:/name, main:/name]
  objective:
    type: string
    read: main:/objective
    write: create:/objective
  paymentType:
    type: string
    read: main:/paymentType
    write: create:/paymentType
  budget.type:
    type: string
    read: main:/budget/type
    write: create:/budget/type
  budget.amountMicros:
    type: string
    read: main:/budget/amountMicros
    money: true
    write: [create:/budget/amountMicros, money:/budget/amountMicros]
  schedule.startTime:
    type: time
    read: main:/schedule/startTime
    write: create:/schedule/startTime
  schedule.durationInDays:
    type: integer
    read: main:/schedule/durationInDays
    write: create:/schedule/durationInDays
  creativeAssetIds:
    type: json
    read: main:/creativeAssetIds
    write: create:/creativeAssetIds
  autoReloadAdCreditEnabled:
    type: boolean
    read: main:/autoReloadAdCreditEnabled
    money: true
    write: [create:/autoReloadAdCreditEnabled, money:/autoReloadAdCreditEnabled]
"#;

fn spend() -> Definition {
    Definition::from_yaml_str(SPEND).unwrap()
}

fn with(from: &str, to: &str) -> String {
    assert!(SPEND.contains(from), "`{from}` is not in the definition");
    SPEND.replacen(from, to, 1)
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn ctx() -> ParamContext<'static> {
    ParamContext {
        id: Some("77"),
        experience_id: Some("5"),
        parent_id: Some("5"),
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

#[test]
fn the_definition_is_valid_against_the_pinned_spec() {
    let problems = validate(&spend(), &Spec::embedded().unwrap());
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn spends_money_and_money_parse_and_default_to_false() {
    let def = spend();
    assert!(def.create.as_ref().unwrap().spends_money);
    assert!(def.update.iter().all(|(_, target)| !target.spends_money));
    assert!(def.property("budget.amountMicros").unwrap().money);
    assert!(def.property("autoReloadAdCreditEnabled").unwrap().money);
    assert!(!def.property("name").unwrap().money);
    // A definition that says neither key spends nothing.
    let plain = Definition::from_yaml_str(
        &SPEND
            .replace("  spends-money: true\n", "")
            .replace("    money: true\n", ""),
    )
    .unwrap();
    assert!(!plain.create.as_ref().unwrap().spends_money);
    assert!(plain.properties.iter().all(|(_, p)| !p.money));
}

#[test]
fn spends_money_is_a_key_of_create_only() {
    for (from, to, location) in [
        (
            "    params: { id: $id }\n    body: json\n  money:",
            "    params: { id: $id }\n    body: json\n    spends-money: true\n  money:",
            "update.main.spends-money",
        ),
        (
            "properties:\n",
            "remove:\n  op: PATCH apis/ads-management/v1/campaigns/{id}\n  params: { id: $id }\n  body: json\n  spends-money: true\nproperties:\n",
            "remove.spends-money",
        ),
    ] {
        let (found, message) = parse_err(&with(from, to));
        assert_eq!(found, location);
        assert_eq!(message, "`spends-money` is only allowed on `create`");
    }
    let (location, message) = parse_err(&with("spends-money: true", "spends-money: yes please"));
    assert_eq!(location, "create.spends-money");
    assert!(message.starts_with("expected true or false"), "{message}");
}

#[test]
fn money_is_about_a_write() {
    // A property that nothing writes has no change to guard.
    let (location, message) = parse_err(&with(
        "    money: true\n    write: [create:/autoReloadAdCreditEnabled, money:/autoReloadAdCreditEnabled]\n",
        "    money: true\n",
    ));
    assert_eq!(location, "properties.autoReloadAdCreditEnabled.money");
    assert_eq!(
        message,
        "`money` is about a write, and this property has none"
    );
    let (location, message) = parse_err(&with("    money: true\n", "    money: 1\n"));
    assert_eq!(location, "properties.budget.amountMicros.money");
    assert!(message.starts_with("expected true or false"), "{message}");
}

#[test]
fn a_create_call_spends_money_by_its_target_key() {
    let def = spend();
    // Only the name is set, which is free: the create is a spend all the same.
    let (call, left) = plan_create(&def, &desired(&[("name", json!("Summer"))]), &ctx()).unwrap();
    assert!(left.is_empty());
    assert!(call.spends_money);
}

#[test]
fn a_create_call_spends_money_when_it_carries_a_money_property_whatever_its_target_says() {
    let text = with("  spends-money: true\n", "");
    let def = Definition::from_yaml_str(&text).unwrap();
    let free = plan_create(&def, &desired(&[("name", json!("Summer"))]), &ctx())
        .unwrap()
        .0;
    assert!(!free.spends_money);
    let costly = plan_create(
        &def,
        &desired(&[
            ("name", json!("Summer")),
            ("budget.amountMicros", json!("5000000")),
        ]),
        &ctx(),
    )
    .unwrap()
    .0;
    assert!(costly.spends_money);
}

#[test]
fn an_update_call_spends_money_only_when_it_carries_a_money_property() {
    let def = spend();
    let name =
        plan_update_target(&def, &desired(&[("name", json!("New"))]), "main", &ctx()).unwrap();
    assert!(!name.spends_money);
    let budget = plan_update_target(
        &def,
        &desired(&[("budget.amountMicros", json!("7000000"))]),
        "money",
        &ctx(),
    )
    .unwrap();
    assert!(budget.spends_money);
    assert_eq!(budget.properties, ["budget.amountMicros"]);
    // Two properties in separate targets make two calls, and only one of them spends.
    let (calls, left) = plan_update(
        &def,
        &desired(&[
            ("name", json!("New")),
            ("budget.amountMicros", json!("7000000")),
        ]),
        &ctx(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(
        calls
            .iter()
            .map(|c| (c.target.as_str(), c.spends_money))
            .collect::<Vec<_>>(),
        [("main", false), ("money", true)]
    );
}

#[test]
fn a_call_that_is_not_a_create_or_an_update_spends_nothing() {
    let def = spend();
    let remove = Definition::from_yaml_str(&with(
        "properties:\n",
        "remove:\n  op: PATCH apis/ads-management/v1/campaigns/{id}\n  params: { id: $id }\n  body: json\n  fixed: { /status: CANCELLED }\nproperties:\n",
    ))
    .unwrap();
    assert!(!plan_remove(&remove, &ctx()).unwrap().unwrap().spends_money);
    assert!(plan_remove(&def, &ctx()).unwrap().is_none());
}

#[test]
fn a_money_property_chosen_by_its_value_makes_the_call_it_chooses_spend() {
    let text = r#"
kind: switch
singleton: true
read:
  main:
    op: GET apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
update:
  activate:
    op: POST apis/cloud/v2/universes/{universeId}:restartServers
    params: { universeId: $id }
    body: none
  deactivate:
    op: POST apis/cloud/v2/universes/{universeId}/memory-store:flush
    params: { universeId: $id }
    body: none
properties:
  running:
    type: boolean
    read: main:/active
    money: true
    write-when: { true: activate, false: deactivate }
"#;
    let def = Definition::from_yaml_str(text).unwrap();
    let on = plan_update_target(
        &def,
        &desired(&[("running", json!(true))]),
        "activate",
        &ctx(),
    )
    .unwrap();
    assert!(on.spends_money);
    assert_eq!(on.properties, ["running"]);
    // The property is money, whichever value chooses the call.
    let off = plan_update_target(
        &def,
        &desired(&[("running", json!(false))]),
        "deactivate",
        &ctx(),
    )
    .unwrap();
    assert!(off.spends_money);
}
