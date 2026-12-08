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
    let add = json!({"properties": {"teamCreate": {"doubt": sentence}}});
    let definitions = builtin_with_patches(&[("experience", &add)]).unwrap();
    let experience = definitions.iter().find(|d| d.kind == "experience").unwrap();
    assert_eq!(
        experience.property("teamCreate").unwrap().doubt.as_deref(),
        Some(sentence)
    );

    // A property that already has one loses it to a null.
    let remove = json!({"properties": {"file": {"doubt": null}}});
    let definitions = builtin_with_patches(&[("asset", &remove)]).unwrap();
    let asset = definitions.iter().find(|d| d.kind == "asset").unwrap();
    assert_eq!(asset.property("file").unwrap().doubt, None);
    // The patch changes nothing else.
    let original = builtin().unwrap();
    let original = original.iter().find(|d| d.kind == "asset").unwrap();
    assert!(original.property("file").unwrap().doubt.is_some());

    // A patch that adds one where there is no write is refused.
    let bad = json!({"properties": {"startPlace": {"doubt": sentence}}});
    assert!(builtin_with_patches(&[("experience", &bad)]).is_err());
}

#[test]
fn unresolved_built_in_doubts_carry_their_sentences_after_the_live_writes() {
    let file = "Model content updates were accepted live for `.rbxmx` on 2026-12-05, through the API and then through rollout (an apply, then a plan with no changes). The guide's \".fbx only\" for updates disagrees with that. Other asset types are refused by the plan, from the spec and the guide.";
    // rollout's own write of the custom weights ran live on 2026-12-02: what is left is an entry for a
    // signal that does not exist yet.
    let custom = "Seen live on 2026-12-02: the update sets the weight of each signal the map names, and a signal the map leaves out keeps the weight it had (a map of no entries, sent for a signal at weight 1, left it at 1; a map naming only a, sent to a configuration with signals a and b, left b's weight as it was), so rollout compares the map as a merge and sends the entries that differ; not tried: an entry for a signal that does not exist yet.";
    // The three after those are from Roblox's document alone, not from a live write.
    let experience = "Roblox's document gives a creator's experienceId no description, and says only that one creator ID is set, according to the creator type; it does not say that an asset can be created for an experience.";
    let published = "Roblox's document describes `published` as whether to publish the version a request creates, and says to set it to true when a Place's content is updated; it does not say that a request which changes no content publishes the current revision, or that false withdraws it.";
    let group = "Roblox's document says a create without groupId is hosted by the authenticated user, and gives for a create the error `Caller lacks permission or quota is exhausted`; it does not say what permission in the group the caller needs, or whether an API key can host an event for a group.";
    // The five of an ad campaign are from the document too, and none has been tried: the test
    // account has no ad account.
    let schedule = "Roblox's document allows a schedule change only before the campaign starts, so a change to a campaign that has started may be refused.";
    let status = "The spec does not say a campaign can be created paused, so a status set for a new campaign is an update straight after the create, and Roblox's document says any other edit to a cancelled campaign is refused.";
    let targeting = "Roblox's update schema lists targeting, but its prose says targeting is fixed after creation and a request that includes it returns 400, so rollout writes it only when the campaign is created.";
    let video = "Roblox's document says a request with video returns 400 when the campaign's billing account does not allow it.";
    // The five of the homepage personalization and the Creator Store product are from the document
    // too, and none has been tried: a product is not part of the sandbox experience.
    let thumbnails = "Roblox's document says the update replaces the thumbnails of an active configuration, that up to five are supported, and lists a 404 for it without a reason, and it gives each thumbnail of a configuration a status of its own, Active or Inactive; it does not say whether the thumbnails must be approved, whether an empty list is accepted, whether their order is kept, or whether a thumbnail the update takes out stays listed as Inactive.";
    let distribution = "Roblox's document lists a rate limit on distributing an asset on the Creator Store, and does not say whether publishing a product counts against it or what the update answers when it is used up.";
    let currency = "Roblox's document says only a base price in USD can be set, and that a free product must still set the currency code to USD.";
    let significand = "Roblox's document says each product type supports only a fixed set of prices, lists them for a plugin alone ($0, then $4.99 to $249.99), and refers to a `productType` attribute that its schema does not have.";
    let exponent = "Roblox's document says the exponent must be -9, but its example of a free product uses an exponent of 0.";
    // The three of a thumbnail in another language are from the document and from the one upload
    // that was seen live (with no language); none of its own calls has been tried.
    let language = "Roblox's document lists error 53, Language is not supported for the game, for each call that names a language, and does not say what makes a language supported, or that a thumbnail's ID is unique across languages, which the list needs to tell which language a thumbnail is in.";
    let alt = "Roblox's document lists errors 19 (New name is null or whitespaces or new name/description is too long) and 20 (New name or description is moderated) for this call, and does not say what an empty text does or how long the text may be.";
    // The two that are left of a place's scoring configuration and a custom signal: the live check of
    // 2026-12-02 settled the rest (the assign call, the signal's configuration in the body of its update,
    // the weight), and tried neither assigning over a configuration the place has nor a change of type.
    let assign = "Roblox's document gives the assign call a summary and no list of errors, marks the configuration's ID nullable without saying what null does, and does not say whether it replaces a configuration the place already has; rollout takes a configuration away with the unassign call, and never sends null.";
    let signal_type = "Roblox's document gives these calls a summary and no description, lists no error for them, lists Invalid among the types, and does not say what an update does to a field it leaves out, whether a type can be changed, or whether the configuration of another type than the signal's may be sent; seen live on 2026-12-02 only for a player-numerical signal, whose update took the whole signal, so a change of type and the fields of the other types have not been written, and neither has an update that leaves out a weight the scoring configuration set (rollout never sends the weight).";
    // The four of a localization entry are from the document alone: nothing about it has been run
    // against Roblox.
    let table = "Roblox's document says that creating a table does not give any experience access to it and that more setup is needed, lists errors 3 (the table ID is invalid), 4 (the table does not exist) and 14 (the game ID is invalid) for the calls that name one, and a refusal for a caller without permission, and has no call that reads which tables an experience uses, so whether this experience may use this table is known only when a call is made. Seen live on 2026-12-03: the sandbox's automatic table, found with the autolocalization call, took every call; a table made by another means was not tried, and Roblox's call that makes a table answered 503 Feature is disabled.";
    let entry_key = "Roblox's document does not say whether an entry may have an empty key, context or source, whether an entry whose context is empty is the one that has none, which rollout sends as \"\" in a create, an update and a removal alike (an entry with a context and a source ran live on 2026-12-03; one with either empty has not), or whether the list shows entries of every format: every call says the format Legacy, which the list takes as its default. Seen live on 2026-12-03: the list gave the format as `null` in an entry's identifier, and the calls that named the entry with Legacy found it all the same; whether an entry in another format is listed, or is named by a call that says Legacy, is not known. It does not say whether Roblox compares the parts of an identifier without case, so a create whose ID differs from a listed entry's only in case (`play` beside `Play`) is held until a live run shows how Roblox compares keys.";
    let example = "Roblox's document does not say what an empty example does, or whether it clears one. A new example and a changed one ran live on 2026-12-03.";
    let translations = "Roblox's document does not say what an update does to a translation it leaves out, what the deletion flag does to a translation the entry does not have (rollout sends none: a locale the entry lacks is no change), or whether a translation's text may be empty. Seen live on 2026-12-03: a translation was made, changed and taken away through rollout and read back; a deletion sent with no text was refused (HTTP 500, An unknown error occurred) and the same deletion with the translation's text took it away, so rollout sends the text Roblox has beside the flag; an update that took a translation away and set the entry's example in one call did not write the example, so the translations to take away go in a call of their own, after the call that carries the other changes; and a create with a translation whose locale was not one of the experience's languages was answered 200 with the entry listed in failedEntriesAndTranslations (errorCode 0, LocalizationTargetNotSupported) while the entry was made with no translations, so a translation's locale must be one of the experience's languages (languages.<locale> in the project). The answer lists the entries and translations that failed, each with an error code and a message; rollout reads the entry back to see what was made, binds an entry the list shows, confirms each property the read shows written, and reports each it does not show as not written, with that error.";
    let expected = [
        ("asset", "file", file),
        ("scoringConfiguration", "customSignalWeights", custom),
        ("asset", "creator.experience", experience),
        ("asset", "published", published),
        ("groupEvent", "groupId", group),
        ("adCampaign", "schedule.startTime", schedule),
        ("adCampaign", "schedule.durationInDays", schedule),
        ("adCampaign", "status", status),
        ("adCampaign", "targeting", targeting),
        ("adCampaign", "video.source", video),
        ("homepagePersonalization", "thumbnails", thumbnails),
        ("creatorStoreProduct", "published", distribution),
        ("creatorStoreProduct", "basePrice.currencyCode", currency),
        (
            "creatorStoreProduct",
            "basePrice.quantity.significand",
            significand,
        ),
        (
            "creatorStoreProduct",
            "basePrice.quantity.exponent",
            exponent,
        ),
        ("localizedThumbnail", "language", language),
        ("localizedThumbnail", "altText", alt),
        ("place", "scoringConfiguration", assign),
        ("customSignal", "type", signal_type),
        ("localizationEntry", "table", table),
        ("localizationEntry", "key", entry_key),
        ("localizationEntry", "example", example),
        ("localizationEntry", "translations", translations),
    ];
    for (kind, property, sentence) in expected {
        let definition = builtin_definition(kind).unwrap().unwrap();
        let found = definition.property(property).unwrap();
        assert_eq!(found.doubt.as_deref(), Some(sentence), "{kind}.{property}");
    }
    // The icon and the thumbnails are read only, and the attributes' own updates ran live on
    // 2026-12-01 (a player attribute at 15:51, a server attribute at 16:07): none has a doubt.
    for name in [
        "genre",
        "avatar.type",
        "avatar.animation",
        "avatar.collision",
        "avatar.jointPositioning",
        "icon",
    ] {
        assert_eq!(
            builtin_definition("experience")
                .unwrap()
                .unwrap()
                .property(name)
                .unwrap()
                .doubt,
            None,
            "{name}"
        );
    }
    for kind in ["playerAttribute", "serverAttribute", "thumbnail"] {
        let definition = builtin_definition(kind).unwrap().unwrap();
        for (name, property) in &definition.properties {
            assert_eq!(property.doubt, None, "{kind}.{name}");
        }
    }
    // What is left: the asset's file, and the scoring configuration's custom weights, which were sent
    // by hand on 2026-12-02 and not yet by rollout, three that the document alone puts in doubt: an
    // asset's creator experience and its publication, and the group that hosts an event, and the five of
    // an ad campaign, and five more that the document alone puts in doubt: the thumbnails of a
    // homepage personalization, and the publication and base price of a Creator Store product, and
    // two more of a thumbnail in another language: its language and its alt text (the live upload on
    // 2026-12-02 settled its image's), and two that the live check of that day left: a place's scoring
    // configuration (assigning over one it has was not tried) and a custom signal's type (a change of
    // type was not tried). A custom signal's configuration and weight have none: the first was settled,
    // and the second has no write. A secret's domain has a caution instead: it is sent with the value.
    // And four that the document alone puts in doubt for a localization entry: its table, its key (which
    // stands for the three parts of its identifier), its example and its translations. And one more: a
    // homepage thumbnail's image (what an upload accepts, and what a failed upload looks like). And four
    // for a draft experiment: its product type, in-game variants, matchmaking variants and targeting rule
    // (`kinds_experiment_tests` pins them; the live run of 2026-12-04 settled the doubts of its name, exposure and
    // duration, which are rules the plan checks). And two for its lifecycle: the state, whose moves the spec says
    // little of, and the start time of a schedule.
    let count: usize = builtin()
        .unwrap()
        .iter()
        .flat_map(|d| &d.properties)
        .filter(|(_, p)| p.doubt.is_some())
        .count();
    // And one more: the activation of an experience, which Roblox refused with a 403 on 2026-12-07.
    assert_eq!(count, 31);
}
