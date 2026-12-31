#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Tests for what the document's words added to the definition format: properties of a form's
//! document that are not written together, `caution`, a read-only enum value and `sent-with`.

use rbx_web::lenient::Warnings;
use serde_json::{Value, json};

use crate::{
    Definition, DefinitionError, Observed, ParamContext, PropertyKind, RemoveDef, Sources,
    WriteBody, builtin, builtin_definition, builtin_with_patches, normalize_desired,
    observe_property, plan_update, sent_with, written_together,
};

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn context() -> ParamContext<'static> {
    ParamContext {
        id: Some("77"),
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn kind(kind: &str) -> Definition {
    builtin_definition(kind).unwrap().unwrap()
}

// ------------------------------------------------------------------------------- part 0

/// A form with a mask: a document in field `request`, with a link inside it.
const FORM: &str = r#"
kind: thing
singleton: true
read:
  main: { op: 'GET x/{id}' }
update:
  main:
    op: 'PATCH x/{id}'
    params: { id: $id }
    body: multipart
    mask: updateMask
properties:
  name: { type: string, read: 'main:/n', write: 'main:/request/displayName' }
  description: { type: string, read: 'main:/d', write: 'main:/request/description' }
  linkTitle: { type: string, read: 'main:/lt', write: 'main:/request/link/title' }
  linkUri: { type: string, read: 'main:/lu', write: 'main:/request/link/uri' }
  file: { type: file, read: 'main:/f', write: 'main:/fileContent' }
"#;

#[test]
fn two_properties_of_a_form_document_are_not_companions_unless_they_share_a_field_of_it() {
    let form = Definition::from_yaml_str(FORM).unwrap();
    assert!(written_together(&form, "name").is_empty());
    assert!(written_together(&form, "description").is_empty());
    assert!(written_together(&form, "file").is_empty());
}

#[test]
fn two_properties_under_one_field_of_a_form_document_are_still_sent_together() {
    let form = Definition::from_yaml_str(FORM).unwrap();
    assert_eq!(written_together(&form, "linkTitle"), ["linkUri"]);
    assert_eq!(written_together(&form, "linkUri"), ["linkTitle"]);
}

#[test]
fn a_json_target_still_groups_by_the_first_segment() {
    let text = FORM
        .replace("body: multipart", "body: json")
        .replace("write: 'main:/fileContent'", "write: 'main:/other'");
    let json = Definition::from_yaml_str(&text).unwrap();
    // Every property here is under `/request`, so all four are companions on a JSON target.
    assert_eq!(
        written_together(&json, "name"),
        ["description", "linkTitle", "linkUri"]
    );
}

#[test]
fn the_built_in_assets_rename_is_one_call_with_a_mask_of_the_name_alone() {
    let asset = kind("asset");
    assert!(written_together(&asset, "name").is_empty());
    assert!(written_together(&asset, "description").is_empty());
    let changed = vec![("name".to_owned(), json!("New"))];
    let (calls, left) = plan_update(&asset, &changed, &context()).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].params.get("updateMask"),
        Some(&json!("displayName"))
    );
    assert_eq!(calls[0].properties, ["name"]);
    let WriteBody::Multipart { fields, files } = &calls[0].body else {
        panic!("expected a form, found {:?}", calls[0].body);
    };
    assert!(files.is_empty());
    assert_eq!(
        fields,
        &[(
            "request".to_owned(),
            r#"{"assetId":"77","displayName":"New"}"#.to_owned()
        )]
    );
}

#[test]
fn no_other_built_in_definition_has_companions_that_the_change_removed() {
    // Only the asset's two properties were taken for companions through a form field: no
    // built-in kind but the asset has a multipart target with a mask.
    for definition in builtin().unwrap() {
        let masked_forms: Vec<&str> = definition
            .update
            .iter()
            .filter(|(_, t)| t.mask.is_some() && t.body == crate::BodyKind::Multipart)
            .map(|(n, _)| n.as_str())
            .collect();
        if definition.kind != "asset" {
            assert!(masked_forms.is_empty(), "{}", definition.kind);
        }
    }
}

// ------------------------------------------------------------------------------- part 1

fn definition(property: &str) -> String {
    format!(
        "kind: thing\nsingleton: true\nread:\n  main: {{ op: 'GET x/{{id}}' }}\nupdate:\n  main: {{ op: 'PATCH x/{{id}}', body: json }}\nproperties:\n{property}"
    )
}

#[test]
fn a_caution_is_parsed_onto_a_property_with_a_write_or_a_write_when() {
    let written = Definition::from_yaml_str(&definition(
        "  p: { type: string, read: 'main:/v', write: 'main:/v', caution: 'It does more.' }\n  q: { type: string, read: 'main:/w', write: 'main:/w' }\n",
    ))
    .unwrap();
    assert_eq!(
        written.property("p").unwrap().caution.as_deref(),
        Some("It does more.")
    );
    assert_eq!(written.property("q").unwrap().caution, None);
    let chosen = Definition::from_yaml_str(&definition(
        "  p: { type: boolean, read: 'main:/v', write-when: { true: main, false: main }, caution: 'Also.' }\n",
    ))
    .unwrap();
    assert_eq!(
        chosen.property("p").unwrap().caution.as_deref(),
        Some("Also.")
    );
}

#[test]
fn a_caution_that_is_empty_or_not_text_or_has_no_write_is_rejected_at_its_location() {
    let (location, message) = parse_err(&definition(
        "  p: { type: string, read: 'main:/v', write: 'main:/v', caution: '' }\n",
    ));
    assert_eq!(location, "properties.p.caution");
    assert_eq!(message, "must not be empty");
    let (location, message) = parse_err(&definition(
        "  p: { type: string, read: 'main:/v', write: 'main:/v', caution: 7 }\n",
    ));
    assert_eq!(location, "properties.p.caution");
    assert!(message.starts_with("expected text"), "{message}");
    let (location, message) = parse_err(&definition(
        "  p: { type: string, read: 'main:/v', caution: 'No write.' }\n",
    ));
    assert_eq!(location, "properties.p.caution");
    assert_eq!(
        message,
        "a caution is about a write, and this property has none"
    );
}

const REMOVABLE: &str = "kind: thing\nsection: things\nlist: { op: 'GET x', items: /items, id: /id }\nlabel: { from: 'item:/name' }\nupdate:\n  main: { op: 'PATCH x/{id}', body: json }\nremove:\n  op: DELETE x/{id}\n  params: { id: $id }\n  body: none\n  caution: 'Permanent.'\nproperties:\n  name: { type: string, read: 'item:/name', write: 'main:/name' }\n";

#[test]
fn a_remove_call_takes_a_caution_and_the_other_calls_do_not() {
    let removable = Definition::from_yaml_str(REMOVABLE).unwrap();
    let RemoveDef::Call(target) = &removable.remove else {
        panic!("expected a remove call");
    };
    assert_eq!(target.caution.as_deref(), Some("Permanent."));

    let (location, message) = parse_err(&REMOVABLE.replace("caution: 'Permanent.'", "caution: ''"));
    assert_eq!(location, "remove.caution");
    assert_eq!(message, "must not be empty");
    let (location, _) = parse_err(&REMOVABLE.replace("caution: 'Permanent.'", "caution: 4"));
    assert_eq!(location, "remove.caution");

    let on_update = REMOVABLE.replace(
        "update:\n  main: { op: 'PATCH x/{id}', body: json }",
        "update:\n  main: { op: 'PATCH x/{id}', body: json, caution: 'No.' }",
    );
    let (location, message) = parse_err(&on_update);
    assert_eq!(location, "update.main.caution");
    assert_eq!(message, "`caution` is only allowed on `remove`");
}

#[test]
fn a_patch_can_add_and_remove_a_caution_on_a_property_and_a_remove_call() {
    let sentence = "Roblox's document says this does more.";
    let add = json!({"properties": {"archived": {"caution": sentence}}});
    let definitions = builtin_with_patches(&[("experience", &add)]).unwrap();
    let experience = definitions.iter().find(|d| d.kind == "experience").unwrap();
    assert_eq!(
        experience.property("archived").unwrap().caution.as_deref(),
        Some(sentence)
    );
    let remove = json!({"properties": {"voiceChat": {"caution": null}}});
    let definitions = builtin_with_patches(&[("experience", &remove)]).unwrap();
    let experience = definitions.iter().find(|d| d.kind == "experience").unwrap();
    assert_eq!(experience.property("voiceChat").unwrap().caution, None);
    // A patch that adds one where there is no write is refused.
    let bad = json!({"properties": {"startPlace": {"caution": sentence}}});
    assert!(builtin_with_patches(&[("experience", &bad)]).is_err());

    let remove_call = json!({"remove": {"caution": null}});
    let definitions = builtin_with_patches(&[("secret", &remove_call)]).unwrap();
    let secret = definitions.iter().find(|d| d.kind == "secret").unwrap();
    let RemoveDef::Call(target) = &secret.remove else {
        panic!("expected a remove call");
    };
    assert_eq!(target.caution, None);
    let add_call = json!({"remove": {"caution": sentence}});
    let definitions = builtin_with_patches(&[("pass", &add_call)]);
    // Only a kind with a `remove` call can take one.
    assert!(definitions.is_err());
}

#[test]
fn the_eighteen_built_in_cautions_carry_their_sentences() {
    let price = "Roblox's document says changing the price cancels all private server subscriptions, and unsetting it disables all active private servers.";
    let avatar = "Roblox's document lists, among this change's errors, a failure to shut down all instances of the game after changing the avatar type, which suggests the change shuts its servers down.";
    let language = "Roblox's document lists, among this change's errors, a failure to disable automatic translation status for languages, which suggests the change turns automatic translation off.";
    let voice = "Roblox's document says updating this value will not affect active servers.";
    let place = "Roblox's document says the experience's name and description can be updated by updating the root place's, so changing these on the root place changes the experience's.";
    let secret = "Roblox's document says deleting a secret is permanent and cannot be undone.";
    let domain = "Roblox refuses a change of domain that does not carry the value (seen live on 2026-12-01: Secret content required), so the value is sealed from its environment variable and sent again. If the variable holds a different value, the secret changes with the domain.";
    // The five of the ads, from the document alone.
    let budget = "Roblox's document says a budget increase takes effect at once, and a decrease on a running campaign is applied at the next midnight in the account's time zone.";
    let reload = "Roblox's document says ad credit is reloaded automatically when it runs low.";
    let resume = "Roblox's document says setting the status to ACTIVE runs or resumes the campaign, which raises its spend, and that only the campaign's owner may do so on another user's campaign.";
    let cancel = "Roblox's document says cancelling a campaign is permanent: any other edit to a cancelled campaign is refused, so it cannot be undone.";
    let archive = "Roblox's document says archiving a creative returns 409 if an enabled ad uses the asset; pause or archive that ad first.";
    // The document says nothing about getting a deleted thumbnail back, and the caution says so.
    let thumbnail = "Roblox's document does not say whether a deleted thumbnail can be recovered.";
    // The homepage thumbnail's says the same, and that it does not say what a thumbnail the active
    // personalization configuration shows is left as.
    let homepage = "Roblox's document does not say that a deleted thumbnail can be recovered, or what deleting one that the active personalization configuration shows does to that configuration.";
    // Nor about getting a deleted custom signal back.
    let signal = "Roblox's document does not say whether a deleted custom signal can be recovered.";
    // Nor about getting a deleted localization entry back, or its translations.
    let entry = "Roblox's document does not say whether a deleted entry can be recovered, or whether its translations go with it.";
    let expected = [
        ("adCampaign", "budget.amountMicros", budget),
        ("adCampaign", "autoReloadAdCreditEnabled", reload),
        ("adCampaign", "status", resume),
        ("secret", "domain", domain),
        ("experience", "privateServers.price", price),
        ("experience", "avatar.type", avatar),
        ("experience", "sourceLanguage", language),
        ("experience", "voiceChat", voice),
        ("place", "name", place),
        ("place", "description", place),
        (
            "place",
            "maxPlayers",
            "In a live check, changing the maximum players changed the reserved slots too.",
        ),
    ];
    for (kind_name, property, sentence) in expected {
        let found = kind(kind_name);
        assert_eq!(
            found.property(property).unwrap().caution.as_deref(),
            Some(sentence),
            "{kind_name}.{property}"
        );
    }
    let RemoveDef::Call(target) = &kind("secret").remove else {
        panic!("expected a remove call");
    };
    assert_eq!(target.caution.as_deref(), Some(secret));
    for (kind_name, sentence) in [
        ("adCampaign", cancel),
        ("adCreative", archive),
        ("localizedThumbnail", thumbnail),
        ("homepageThumbnail", homepage),
        ("customSignal", signal),
        ("localizationEntry", entry),
    ] {
        let RemoveDef::Call(target) = &kind(kind_name).remove else {
            panic!("expected a remove call");
        };
        assert_eq!(target.caution.as_deref(), Some(sentence), "{kind_name}");
    }
    // Only these eighteen, the five a draft experiment has (its exposure, its two sets of variants and its
    // targeting rule, and the discard) and the two of its lifecycle (the state, and the variant a completion rolls
    // out): `kinds_experiment_tests` pins them.
    let count: usize = builtin()
        .unwrap()
        .iter()
        .map(|d| {
            d.properties
                .iter()
                .filter(|(_, p)| p.caution.is_some())
                .count()
                + usize::from(matches!(&d.remove, RemoveDef::Call(t) if t.caution.is_some()))
        })
        .sum();
    assert_eq!(count, 25);
}

// ------------------------------------------------------------------------------- part 2

const VISIBLE: &str = "  v:\n    type: enum\n    read: 'main:/v'\n    write: 'main:/v'\n    values:\n      - { name: private, wire: Private }\n      - { name: moderated, wire: Moderated, read-only: true }\n";

#[test]
fn an_enum_value_may_be_read_only() {
    let parsed = Definition::from_yaml_str(&definition(VISIBLE)).unwrap();
    let PropertyKind::Enum { values } = &parsed.property("v").unwrap().kind else {
        panic!("expected an enum");
    };
    assert!(!values[0].read_only);
    assert!(values[1].read_only);
    let (location, message) = parse_err(&definition(
        &VISIBLE.replace("read-only: true", "read-only: 3"),
    ));
    assert_eq!(location, "properties.v.values[1].read-only");
    assert!(message.starts_with("expected"), "{message}");
}

#[test]
fn setting_a_read_only_value_is_refused_with_its_text_and_the_others_are_not() {
    let parsed = Definition::from_yaml_str(&definition(VISIBLE)).unwrap();
    let property = parsed.property("v").unwrap();
    assert_eq!(
        normalize_desired("v", property, &json!("moderated")),
        Err("moderated is set by Roblox and cannot be written".to_owned())
    );
    assert_eq!(
        normalize_desired("v", property, &json!("private")),
        Ok(json!("private"))
    );
    // The built-in event refuses it the same way.
    let event = kind("event");
    assert_eq!(
        normalize_desired(
            "visibility",
            event.property("visibility").unwrap(),
            &json!("moderated")
        ),
        Err("moderated is set by Roblox and cannot be written".to_owned())
    );
}

#[test]
fn a_read_only_value_is_read_like_any_other() {
    let parsed = Definition::from_yaml_str(&definition(VISIBLE)).unwrap();
    let property = parsed.property("v").unwrap();
    let mut sources = Sources::new();
    sources.insert("main", json!({"v": "Moderated"}));
    let mut warnings = Warnings::new();
    assert_eq!(
        observe_property("v", property, &sources, "thing", &mut warnings),
        Observed::Known(json!("moderated"))
    );
    assert!(warnings.is_empty());
}

#[test]
fn an_enum_whose_every_value_is_read_only_on_a_writable_property_is_an_error_at_load() {
    let all = "  v:\n    type: enum\n    read: 'main:/v'\n    write: 'main:/v'\n    values:\n      - { name: a, read-only: true }\n      - { name: b, read-only: true }\n";
    let (location, message) = parse_err(&definition(all));
    assert_eq!(location, "properties.v.values");
    assert_eq!(
        message,
        "every value is read-only, so nothing can be written to this property"
    );
    // A property that is not written may have only values Roblox sets.
    let read = "  v:\n    type: enum\n    read: 'main:/v'\n    values:\n      - { name: a, read-only: true }\n";
    assert!(Definition::from_yaml_str(&definition(read)).is_ok());
}

#[test]
fn the_built_in_events_moderated_visibility_is_the_one_read_only_value() {
    let event = kind("event");
    let PropertyKind::Enum { values } = &event.property("visibility").unwrap().kind else {
        panic!("expected an enum");
    };
    let read_only: Vec<&str> = values
        .iter()
        .filter(|v| v.read_only)
        .map(|v| v.name.as_str())
        .collect();
    assert_eq!(read_only, ["moderated"]);
    let others: usize = builtin()
        .unwrap()
        .iter()
        .flat_map(|d| &d.properties)
        .filter_map(|(_, p)| match &p.kind {
            PropertyKind::Enum { values } => Some(values.iter().filter(|v| v.read_only).count()),
            _ => None,
        })
        .sum();
    // The events a group hosts have the same visibility, with the same one value.
    let group = kind("groupEvent");
    let PropertyKind::Enum { values } = &group.property("visibility").unwrap().kind else {
        panic!("expected an enum");
    };
    let read_only: Vec<&str> = values
        .iter()
        .filter(|v| v.read_only)
        .map(|v| v.name.as_str())
        .collect();
    assert_eq!(read_only, ["moderated"]);
    // The ads add five that Roblox reports and the API does not take: four objectives, and a
    // campaign that is cancelled. An experiment that is cancelled is read the same way.
    assert_eq!(others, 2 + 5 + 1);
}

// ------------------------------------------------------------------------------- part 3

const PAIR: &str = "  a: { type: boolean, read: 'main:/a', write: 'main:/a', sent-with: [b] }\n  b: { type: integer, read: 'main:/b', write: 'main:/b' }\n";

#[test]
fn a_sent_with_is_parsed_and_names_the_listed_properties_that_share_a_target() {
    let pair = Definition::from_yaml_str(&definition(PAIR)).unwrap();
    assert_eq!(pair.property("a").unwrap().sent_with, ["b"]);
    assert!(pair.property("b").unwrap().sent_with.is_empty());
    assert_eq!(sent_with(&pair, "a", false), ["b"]);
    // One-way: listing b on a does not send a when b changes.
    assert!(sent_with(&pair, "b", false).is_empty());
    // They share no create target.
    assert!(sent_with(&pair, "a", true).is_empty());
}

#[test]
fn a_sent_with_that_is_wrong_is_rejected_at_its_location() {
    let cases = [
        (
            PAIR.replace("[b]", "[c]"),
            "properties.a.sent-with[0]",
            "there is no property `c`",
        ),
        (
            PAIR.replace("[b]", "[a]"),
            "properties.a.sent-with[0]",
            "a property cannot list itself",
        ),
        (
            PAIR.replace("[b]", "[b, b]"),
            "properties.a.sent-with[1]",
            "`b` is listed more than once",
        ),
        (
            PAIR.replace("[b]", "[]"),
            "properties.a.sent-with",
            "needs at least one property name",
        ),
        (
            PAIR.replace("[b]", "7"),
            "properties.a.sent-with",
            "expected a list, found 7",
        ),
        (
            PAIR.replace("[b]", "[7]"),
            "properties.a.sent-with[0]",
            "expected text, found 7",
        ),
        (
            PAIR.replace("write: 'main:/b'", "write: 'other:/b'"),
            "properties.a.sent-with[0]",
            "`b` writes to no target that `a` writes to",
        ),
        (
            PAIR.replace("write: 'main:/a', ", ""),
            "properties.a.sent-with",
            "`sent-with` is about a write, and this property has none",
        ),
    ];
    for (property, location, message) in cases {
        let text = format!(
            "kind: thing\nsingleton: true\nread:\n  main: {{ op: 'GET x/{{id}}' }}\nupdate:\n  main: {{ op: 'PATCH x/{{id}}', body: json }}\n  other: {{ op: 'PATCH y/{{id}}', body: json }}\nproperties:\n{property}"
        );
        assert_eq!(
            parse_err(&text),
            (location.to_owned(), message.to_owned()),
            "{property}"
        );
    }
}

#[test]
fn a_property_with_no_write_listed_shares_no_target() {
    let text = PAIR.replace(
        "  b: { type: integer, read: 'main:/b', write: 'main:/b' }",
        "  b: { type: integer, read: 'main:/b' }",
    );
    let (location, message) = parse_err(&definition(&text));
    assert_eq!(location, "properties.a.sent-with[0]");
    assert_eq!(message, "`b` writes to no target that `a` writes to");
}

#[test]
fn a_patch_can_add_and_remove_a_sent_with() {
    let add = json!({"properties": {"privateServers.price": {"sent-with": ["voiceChat"]}}});
    let definitions = builtin_with_patches(&[("experience", &add)]).unwrap();
    let experience = definitions.iter().find(|d| d.kind == "experience").unwrap();
    assert_eq!(
        experience
            .property("privateServers.price")
            .unwrap()
            .sent_with,
        ["voiceChat"]
    );
    let remove = json!({"properties": {"paidAccess.enabled": {"sent-with": null}}});
    let definitions = builtin_with_patches(&[("experience", &remove)]).unwrap();
    let experience = definitions.iter().find(|d| d.kind == "experience").unwrap();
    assert!(
        experience
            .property("paidAccess.enabled")
            .unwrap()
            .sent_with
            .is_empty()
    );
    // A name that is not a property is refused.
    let bad = json!({"properties": {"privateServers.price": {"sent-with": ["nope"]}}});
    assert!(builtin_with_patches(&[("experience", &bad)]).is_err());
}

#[test]
fn the_built_in_paid_access_lists_its_price_and_a_secrets_domain_lists_its_value() {
    let experience = kind("experience");
    assert_eq!(
        experience.property("paidAccess.enabled").unwrap().sent_with,
        ["paidAccess.price"]
    );
    // A change of a secret's domain must carry the value, which Roblox refuses it without.
    assert_eq!(
        kind("secret").property("domain").unwrap().sent_with,
        ["value"]
    );
    let listing: usize = builtin()
        .unwrap()
        .iter()
        .flat_map(|d| &d.properties)
        .filter(|(_, p)| !p.sent_with.is_empty())
        .count();
    assert_eq!(listing, 2);
}

#[test]
fn a_call_that_lists_a_property_is_planned_with_the_values_the_caller_gives() {
    let experience = kind("experience");
    let changed = vec![
        ("paidAccess.enabled".to_owned(), json!(true)),
        ("paidAccess.price".to_owned(), json!(5)),
    ];
    let (calls, _) = plan_update(&experience, &changed, &context()).unwrap();
    assert_eq!(calls.len(), 1);
    let body: Value = match &calls[0].body {
        WriteBody::Json(value) => value.clone(),
        other => panic!("expected JSON, found {other:?}"),
    };
    assert_eq!(body, json!({"isForSale": true, "price": 5}));
}
