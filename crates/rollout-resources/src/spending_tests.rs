//! Tests for the guard on spending money ("A guard on spending" in `docs/13`): the `spends-money`
//! key of a create, the `money` key of a property, and the calls that carry them.
//!
//! The definition is written inline over the pinned spec's advertising operations: it is a
//! stand-in for any kind whose create or whose properties commit money, not a built-in kind.

use rbx_web::spec::Spec;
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
    assert_eq!(
        def.property("budget.amountMicros").unwrap().money,
        Money::Always
    );
    assert_eq!(
        def.property("autoReloadAdCreditEnabled").unwrap().money,
        Money::Always
    );
    assert_eq!(def.property("name").unwrap().money, Money::No);
    // A definition that says neither key spends nothing.
    let plain = Definition::from_yaml_str(
        &SPEND
            .replace("  spends-money: true\n", "")
            .replace("    money: true\n", ""),
    )
    .unwrap();
    assert!(!plain.create.as_ref().unwrap().spends_money);
    assert!(plain.properties.iter().all(|(_, p)| p.money == Money::No));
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

// ------------------------------------------------ `money` as a list of values (round 11, fix 5)

/// A property whose change commits money only when it is to one of the values `money` lists:
/// pausing a campaign saves money and resuming one spends it.
fn status_block(money: &str) -> String {
    format!(
        "  status:\n    type: enum\n    read: main:/status\n    money: {money}\n    write: main:/status\n    values:\n      - {{ name: active, wire: ACTIVE }}\n      - {{ name: paused, wire: PAUSED }}\n      - {{ name: cancelled, wire: CANCELLED, read-only: true }}\n"
    )
}

fn with_status(money: &str) -> String {
    format!("{SPEND}{}", status_block(money))
}

fn contract(text: &str) -> Vec<ContractProblem> {
    validate(
        &Definition::from_yaml_str(text).unwrap(),
        &Spec::embedded().unwrap(),
    )
}

#[test]
fn the_contract_accepts_money_that_lists_values_of_the_enum() {
    let problems = contract(&with_status("[active]"));
    assert!(problems.is_empty(), "{problems:?}");
    let problems = contract(&with_status("[active, paused]"));
    assert!(problems.is_empty(), "{problems:?}");
}

/// A definition whose `money` on `property` is as given, built by hand: loading refuses one that
/// names what the property has not got (round 12, fix 4), so the contract's rule, which stays, is
/// shown on a definition that was not loaded from text.
fn with_money_set_by_hand(property: &str, money: Money) -> Definition {
    let mut definition = Definition::from_yaml_str(&with_status("[active]")).unwrap();
    let (_, found) = definition
        .properties
        .iter_mut()
        .find(|(name, _)| name == property)
        .unwrap();
    found.money = money;
    definition
}

fn contract_of(definition: &Definition) -> Vec<ContractProblem> {
    validate(definition, &Spec::embedded().unwrap())
}

#[test]
fn the_contract_rejects_a_money_value_that_is_not_a_value_of_the_enum() {
    let definition = with_money_set_by_hand(
        "status",
        Money::To(vec!["active".to_owned(), "resumed".to_owned()]),
    );
    let problems = contract_of(&definition);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].kind, "bad-write");
    assert_eq!(problems[0].location, "properties.status.money");
    assert_eq!(
        problems[0].message,
        "`resumed` is not a value of `status`; its values are active, paused, cancelled"
    );
}

#[test]
fn the_contract_rejects_the_list_form_on_a_property_that_is_not_an_enum() {
    // `name` is text: there are no values for a list to name.
    let definition = with_money_set_by_hand("name", Money::To(vec!["active".to_owned()]));
    let problems = contract_of(&definition);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].kind, "bad-write");
    assert_eq!(problems[0].location, "properties.name.money");
    assert_eq!(
        problems[0].message,
        "a list of values after `money` needs an `enum` property, and `name` is not one"
    );
}

// ------------------------------------ the names are checked when a definition is loaded (fix 4)

#[test]
fn a_money_value_that_is_not_a_value_of_the_enum_fails_the_load_with_the_values_it_may_name() {
    let (location, message) = parse_err(&with_status("[active, resumed]"));
    assert_eq!(location, "properties.status.money");
    assert_eq!(
        message,
        "`resumed` is not a value of `status`; its values are active, paused, cancelled"
    );
    // The first name that is wrong is the one named.
    let (_, message) = parse_err(&with_status("[nope, resumed]"));
    assert!(message.starts_with("`nope` is not a value"), "{message}");
}

#[test]
fn the_wire_spelling_of_a_value_fails_the_load_and_says_which_name_to_write() {
    // `ACTIVE` is what the API calls `active`. Written as the wire value it names no value, and a
    // guard on a resume that names nothing would hold nothing.
    let (location, message) = parse_err(&with_status("[ACTIVE]"));
    assert_eq!(location, "properties.status.money");
    assert_eq!(
        message,
        "`ACTIVE` is not a value of `status`; its values are active, paused, cancelled. `ACTIVE` is how the API spells `active`: `money` names a value as rollout.yml does"
    );
}

#[test]
fn a_list_of_money_values_on_a_property_that_is_not_an_enum_fails_the_load() {
    let text = with(
        "    read: main:/name\n    write: [create:/name, main:/name]\n",
        "    read: main:/name\n    money: [active]\n    write: [create:/name, main:/name]\n",
    );
    let (location, message) = parse_err(&text);
    assert_eq!(location, "properties.name.money");
    assert_eq!(
        message,
        "a list of values after `money` needs an `enum` property, and `name` is not one"
    );
}

#[test]
fn money_that_names_real_values_still_loads() {
    for money in ["[active]", "[active, paused]", "[cancelled]"] {
        Definition::from_yaml_str(&with_status(money)).unwrap_or_else(|e| panic!("{money}: {e}"));
    }
}

/// A patch file is merged into the definition's text before it is parsed, so the check holds for
/// what a project's patch makes of a built-in definition.
#[test]
fn a_patch_file_that_writes_the_wire_value_in_money_fails_the_load() {
    let patch = json!({"properties": {"status": {"money": ["ACTIVE"]}}});
    let error = builtin_with_patches(&[("adCampaign", &patch)]).unwrap_err();
    match error {
        DefinitionError::Invalid { location, message } => {
            assert_eq!(location, "properties.status.money");
            assert!(
                message.starts_with("`ACTIVE` is not a value of `status`"),
                "{message}"
            );
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn a_patch_file_that_restates_the_values_with_other_names_fails_the_load() {
    // `values` is a list, which a merge patch replaces whole. `money` still says `active`, and
    // nothing is called that any more: the guard on a resume would silently hold nothing.
    let patch = json!({"properties": {"status": {"values": [
        {"name": "running", "wire": "ACTIVE"},
        {"name": "stopped", "wire": "PAUSED"},
        {"name": "ended", "wire": "CANCELLED", "read-only": true}
    ]}}});
    let error = builtin_with_patches(&[("adCampaign", &patch)]).unwrap_err();
    match error {
        DefinitionError::Invalid { location, message } => {
            assert_eq!(location, "properties.status.money");
            assert_eq!(
                message,
                "`active` is not a value of `status`; its values are running, stopped, ended"
            );
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn a_patch_file_that_names_real_values_loads_and_changes_what_is_held() {
    let patch = json!({"properties": {"status": {"money": ["active", "paused"]}}});
    let patched = builtin_with_patches(&[("adCampaign", &patch)])
        .unwrap()
        .into_iter()
        .find(|d| d.kind == "adCampaign")
        .unwrap();
    assert_eq!(
        patched.property("status").unwrap().money,
        Money::To(vec!["active".to_owned(), "paused".to_owned()])
    );
}

#[test]
fn money_as_a_list_parses_to_the_values_it_names() {
    let def = Definition::from_yaml_str(&with_status("[active]")).unwrap();
    assert_eq!(
        def.property("status").unwrap().money,
        Money::To(vec!["active".to_owned()])
    );
    let def = Definition::from_yaml_str(&with_status("[active, paused]")).unwrap();
    assert_eq!(
        def.property("status").unwrap().money,
        Money::To(vec!["active".to_owned(), "paused".to_owned()])
    );
    // `true` and `false` are what they were, and the list form is marked as money.
    let def = Definition::from_yaml_str(&with_status("true")).unwrap();
    assert_eq!(def.property("status").unwrap().money, Money::Always);
    let def = Definition::from_yaml_str(&with_status("false")).unwrap();
    assert_eq!(def.property("status").unwrap().money, Money::No);
    assert!(Money::To(vec!["active".to_owned()]).is_marked());
    assert!(Money::Always.is_marked());
    assert!(!Money::No.is_marked());
}

#[test]
fn a_list_of_money_values_names_at_least_one_value_and_only_text() {
    for (money, message) in [
        (
            "[]",
            "the list of values that commit money is empty; name them, or leave `money` out",
        ),
        (
            "[1]",
            "expected true or false, or a list of value names, found 1 in the list",
        ),
        (
            "[[active]]",
            "expected true or false, or a list of value names, found [\"active\"] in the list",
        ),
        (
            "[\"\"]",
            "expected true or false, or a list of value names, found \"\" in the list",
        ),
        (
            "active",
            "expected true or false, or a list of value names, found \"active\"",
        ),
    ] {
        let (location, found) = parse_err(&with_status(money));
        assert_eq!(location, "properties.status.money", "{money}");
        assert_eq!(found, message, "{money}");
    }
}

#[test]
fn a_list_of_money_values_is_about_a_write_like_any_money() {
    let text = with_status("[active]").replace("    write: main:/status\n", "");
    let (location, message) = parse_err(&text);
    assert_eq!(location, "properties.status.money");
    assert_eq!(
        message,
        "`money` is about a write, and this property has none"
    );
}

/// Round 14, fix 2. This was `Money::commits`, which compared the project's value, by name, with the
/// names the list gives. A change is judged by the wire value it would send now, which takes the
/// property's values to say (`PropertyDef::commits_money`).
#[test]
fn a_change_commits_money_only_to_a_value_the_list_names() {
    let definition = Definition::from_yaml_str(&with_status("[active]")).unwrap();
    let resume = definition.property("status").unwrap();
    assert!(resume.commits_money(&json!("active")));
    assert!(!resume.commits_money(&json!("paused")));
    // A value that is not a name is judged by what it would send: nothing in the enum is called
    // `ACTIVE`, so it is sent as it is, and that is the wire value of the value the list names.
    assert!(resume.commits_money(&json!("ACTIVE")));
    assert!(!resume.commits_money(&json!("CANCELLED")));
    assert!(!resume.commits_money(&json!(true)));
    assert!(!resume.commits_money(&Value::Null));
    // `true` is every value, and no mark none.
    let always = Definition::from_yaml_str(&with_status("true")).unwrap();
    let always = always.property("status").unwrap();
    assert!(always.commits_money(&json!("paused")));
    assert!(always.commits_money(&Value::Null));
    let never = Definition::from_yaml_str(&with_status("false")).unwrap();
    assert!(
        !never
            .property("status")
            .unwrap()
            .commits_money(&json!("active"))
    );
}

/// The list may name more than one value, and a value that is not listed does not commit money.
#[test]
fn a_list_of_two_values_commits_money_to_each_and_to_no_other() {
    let definition = Definition::from_yaml_str(&with_status("[active, cancelled]")).unwrap();
    let status = definition.property("status").unwrap();
    assert!(status.commits_money(&json!("active")));
    assert!(status.commits_money(&json!("cancelled")));
    assert!(!status.commits_money(&json!("paused")));
}

/// A list of names on a property that is not an enum cannot be judged, and a guard that cannot
/// judge holds. Loading refuses such a definition, so this one is built by hand.
#[test]
fn a_list_of_values_on_a_property_with_no_values_holds_the_change() {
    let definition = with_money_set_by_hand("name", Money::To(vec!["active".to_owned()]));
    let name = definition.property("name").unwrap();
    assert!(name.commits_money(&json!("Autumn")));
    assert!(name.commits_money(&json!("active")));
}

#[test]
fn a_call_carries_money_only_when_it_writes_a_value_that_commits_it() {
    let def = Definition::from_yaml_str(&with_status("[active]")).unwrap();
    let call = |items: &[(&str, Value)]| plan_update_target(&def, &desired(items), "main", &ctx());
    // Resuming: the call spends.
    assert!(call(&[("status", json!("active"))]).unwrap().spends_money);
    // Pausing does not.
    assert!(!call(&[("status", json!("paused"))]).unwrap().spends_money);
    // A call is held as a whole: a name written with the resume is held with it, and with a pause
    // it is not.
    let resumed_and_renamed =
        call(&[("name", json!("Autumn")), ("status", json!("active"))]).unwrap();
    assert!(resumed_and_renamed.spends_money);
    assert_eq!(resumed_and_renamed.properties, ["name", "status"]);
    assert!(
        !call(&[("name", json!("Autumn")), ("status", json!("paused"))])
            .unwrap()
            .spends_money
    );
    // `money: true` stays what it was: either way it goes.
    let always = Definition::from_yaml_str(&with_status("true")).unwrap();
    for to in ["active", "paused"] {
        let call = plan_update_target(&always, &desired(&[("status", json!(to))]), "main", &ctx())
            .unwrap();
        assert!(call.spends_money, "{to}");
    }
}
