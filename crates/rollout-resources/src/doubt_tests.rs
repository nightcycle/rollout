#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::json;

use crate::{Definition, DefinitionError, builtin, builtin_definition, builtin_with_patches};

fn definition(property: &str) -> String {
    format!(
        "kind: thing\nsingleton: true\nread:\n  main: {{ op: 'GET x/{{id}}' }}\nupdate:\n  main: {{ op: 'PATCH x/{{id}}', body: json }}\nproperties:\n{property}"
    )
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

#[test]
fn a_doubt_is_parsed_onto_a_property_with_a_write_or_a_write_when() {
    let written = Definition::from_yaml_str(&definition(
        "  p: { type: string, read: 'main:/v', write: 'main:/v', doubt: 'It may be refused.' }\n  q: { type: string, read: 'main:/w', write: 'main:/w' }\n",
    ))
    .unwrap();
    assert_eq!(
        written.property("p").unwrap().doubt.as_deref(),
        Some("It may be refused.")
    );
    assert_eq!(written.property("q").unwrap().doubt, None);

    let chosen = Definition::from_yaml_str(&definition(
        "  p: { type: boolean, read: 'main:/v', write-when: { true: main, false: main }, doubt: 'Maybe.' }\n",
    ))
    .unwrap();
    assert_eq!(
        chosen.property("p").unwrap().doubt.as_deref(),
        Some("Maybe.")
    );
}

#[test]
fn an_empty_doubt_is_rejected_at_its_location() {
    let (location, message) = parse_err(&definition(
        "  p: { type: string, read: 'main:/v', write: 'main:/v', doubt: '' }\n",
    ));
    assert_eq!(location, "properties.p.doubt");
    assert_eq!(message, "must not be empty");
}

#[test]
fn a_doubt_that_is_not_text_is_rejected_at_its_location() {
    let (location, message) = parse_err(&definition(
        "  p: { type: string, read: 'main:/v', write: 'main:/v', doubt: 7 }\n",
    ));
    assert_eq!(location, "properties.p.doubt");
    assert!(message.starts_with("expected text"), "{message}");
}

#[test]
fn a_doubt_on_a_property_with_no_write_is_rejected_at_its_location() {
    let (location, message) = parse_err(&definition(
        "  p: { type: string, read: 'main:/v', doubt: 'Maybe.' }\n",
    ));
    assert_eq!(location, "properties.p.doubt");
    assert_eq!(
        message,
        "a doubt is about a write, and this property has none"
    );
}

#[test]
fn a_patch_can_add_a_doubt_and_a_null_removes_it() {
    let sentence = "Roblox's document says this is refused.";
    let add = json!({"properties": {"visibility": {"doubt": sentence}}});
    let definitions = builtin_with_patches(&[("experience", &add)]).unwrap();
    let experience = definitions.iter().find(|d| d.kind == "experience").unwrap();
    assert_eq!(
        experience.property("visibility").unwrap().doubt.as_deref(),
        Some(sentence)
    );

    // A property that already has one loses it to a null.
    let remove = json!({"properties": {"icon": {"doubt": null}}});
    let definitions = builtin_with_patches(&[("experience", &remove)]).unwrap();
    let experience = definitions.iter().find(|d| d.kind == "experience").unwrap();
    assert_eq!(experience.property("icon").unwrap().doubt, None);
    // The patch changes nothing else.
    let original = builtin().unwrap();
    let original = original.iter().find(|d| d.kind == "experience").unwrap();
    assert!(original.property("icon").unwrap().doubt.is_some());

    // A patch that adds one where there is no write is refused.
    let bad = json!({"properties": {"startPlace": {"doubt": sentence}}});
    assert!(builtin_with_patches(&[("experience", &bad)]).is_err());
}

#[test]
fn unresolved_built_in_doubts_carry_their_sentences_after_the_live_writes() {
    let icon = "Roblox's document says this upload refuses the source language (error 26, You can't update translations for source language), and it has no other upload for the source language.";
    let image = "Roblox's document says the upload, the order and the delete of a thumbnail each refuse the source language (errors 26 and 23, You can't update translations for source language). Its upload for the source language is another call, which rollout does not use yet.";
    let alt = "Roblox's document says this call refuses the source language (error 26, You can't update translations for source language).";
    let file = "Roblox's document says a file can be updated only for a Model or a Place. For an asset of another type, a changed file is sent the same way.";
    let expected = [
        ("experience", "icon", icon),
        ("thumbnail", "image", image),
        ("thumbnail", "altText", alt),
        ("asset", "file", file),
    ];
    for (kind, property, sentence) in expected {
        let definition = builtin_definition(kind).unwrap().unwrap();
        let found = definition.property(property).unwrap();
        assert_eq!(found.doubt.as_deref(), Some(sentence), "{kind}.{property}");
    }
    for name in [
        "genre",
        "avatar.type",
        "avatar.animation",
        "avatar.collision",
        "avatar.jointPositioning",
    ] {
        assert_eq!(
            builtin_definition("experience")
                .unwrap()
                .unwrap()
                .property(name)
                .unwrap()
                .doubt,
            None
        );
    }
    for (kind, count, sentence) in [
        (
            "playerAttribute",
            9,
            "An update must carry the whole default value and the whole value location: a live call with both was accepted on 2026-12-01, made by hand. rollout's own update has not been run since it began sending both.",
        ),
        (
            "serverAttribute",
            6,
            "The same call for a player attribute refused an update that sent only the changed field. rollout sends every field; this has not been tried.",
        ),
    ] {
        let definition = builtin_definition(kind).unwrap().unwrap();
        let mut updates = 0;
        for (name, property) in &definition.properties {
            if property.write.iter().any(|write| write.target == "main") {
                updates += 1;
                assert_eq!(property.doubt.as_deref(), Some(sentence), "{kind}.{name}");
            } else {
                assert_eq!(property.doubt, None, "{kind}.{name}");
            }
        }
        assert_eq!(updates, count);
    }
    // Four unresolved original doubts, fifteen untried attribute updates, the scoring
    // configuration's custom weights, seen only empty, and the update of a secret's domain alone.
    let count: usize = builtin()
        .unwrap()
        .iter()
        .flat_map(|d| &d.properties)
        .filter(|(_, p)| p.doubt.is_some())
        .count();
    assert_eq!(count, 21);
}
