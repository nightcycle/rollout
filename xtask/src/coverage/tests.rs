use std::{
    fs::FileTimes,
    time::{Duration, UNIX_EPOCH},
};

use serde_json::json;

use super::*;
use crate::tests::{Fixtures, args};

fn spec() -> Spec {
    Spec::from_value(json!({
        "servers": [{"url": "https://apis.roblox.com"}],
        "paths": {
            "/key": {"get": {"security": [{"roblox-api-key": []}]}},
            "/cookie": {"get": {"security": [{"roblox-legacy-cookie": []}]}},
            "/public": {"get": {"security": []}}
        }
    }))
    .unwrap()
}

fn definitions() -> Vec<Definition> {
    vec![
        Definition::from_yaml_str(
            r#"
kind: sample
section: samples
label: { from: item:/name }
list: { op: GET apis/key, items: /items, id: /id }
read:
  key: { op: GET apis/key }
  cookie: { op: GET apis/cookie }
  public: { op: GET apis/public }
create: { op: GET apis/key, body: json, id: /id }
update:
  key: { op: GET apis/key, body: json }
  cookie: { op: GET apis/cookie, body: json }
  on: { op: GET apis/key, body: none }
  off: { op: GET apis/cookie, body: none }
remove: { set: { cookieChoice: false } }
properties:
  key: { type: string, read: item:/name, write: key:/name, verified: verified }
  cookie: { type: integer, read: cookie:/count, write: cookie:/count, verified: probed }
  public: { type: number, read: public:/number }
  readonly: { type: boolean, read: key:/readonly, read-only: true }
  choice:
    type: enum
    values: [{ name: on }, { name: off }]
    read: key:/choice
    write-when: { on: on, off: off }
  cookieChoice:
    type: boolean
    read: key:/choice
    write-when: { true: off, false: off }
  flags:
    type: flags
    members:
      first: { read: key:/first, write: key:/first }
      second: { read: cookie:/second, write: cookie:/second }
  cookieFlags:
    type: flags
    members:
      first: { read: cookie:/first, write: cookie:/first }
  readFlags:
    type: flags
    members: { first: key:/first }
  copy:
    type: file
    read: key:/id
    import: [{ op: GET apis/cookie, body: true, lossy: true }]
  bestCopy:
    type: file
    read: key:/id
    import:
      - { op: GET apis/cookie, body: true }
      - { op: GET apis/key, body: true, lossy: true }
  publicCopy:
    type: file
    read: key:/id
    import: [{ op: GET apis/cookie, body: true, anonymous: true, lossy: true }]
  ordered:
    type: file
    read: key:/id
    import:
      - { op: GET apis/key, body: true, lossy: true }
      - { op: GET apis/public, body: true }
  original:
    type: file
    read: key:/id
    import: [{ op: GET apis/key, body: true }]
  noImport: { type: file, read: key:/id }
  unreadFile: { type: file }
  creation: { type: string, read: key:/creation, write: create:/creation }
  unread: { type: string }
  mixed: { type: string, read: [cookie:/name, key:/name], write: [cookie:/name, key:/name] }
"#,
        )
        .unwrap(),
        Definition::from_yaml_str(
            r#"
kind: singleton
singleton: true
read: { main: { op: GET apis/cookie, anonymous: true } }
create: { op: GET apis/cookie, body: json, id: /id }
properties:
  born: { type: string, read: main:/born, write: create:/born }
"#,
        )
        .unwrap(),
    ]
}

#[test]
fn inline_definitions_cover_every_mark_type_write_binding_and_verification_level() {
    let block = render(&definitions(), &spec());
    assert!(block.starts_with(LEAD));
    assert!(block.contains("2 kinds, 20 properties: 18 documented, 1 probed, 1 verified."));
    let rows = block
        .lines()
        .filter(|line| line.starts_with("| `"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        rows,
        "\
| `key` | string | ✅ | ✅ | ✅ | verified |
| `cookie` | integer | 🍪 | 🍪 | 🍪 | probed |
| `public` | number | ✅ | ✅ | ❌ | documented |
| `readonly` | boolean | ❌ | ✅ | ❌ | documented |
| `choice` | enum | ✅ | ✅ | ✅ | documented |
| `cookieChoice` | boolean | ✅ | ✅ | 🍪 | documented |
| `flags` | flags | 🍪 | 🍪 | ✅ | documented |
| `cookieFlags` | flags | 🍪 | 🍪 | 🍪 | documented |
| `readFlags` | flags | ✅ | ✅ | ❌ | documented |
| `copy` | file | 🍪 (copy) | ✅ | ❌ | documented |
| `bestCopy` | file | ✅ (copy) | ✅ | ❌ | documented |
| `publicCopy` | file | ✅ (copy) | ✅ | ❌ | documented |
| `ordered` | file | ✅ (copy) | ✅ | ❌ | documented |
| `original` | file | ✅ | ✅ | ❌ | documented |
| `noImport` | file | ❌ | ✅ | ❌ | documented |
| `unreadFile` | file | ❌ | ❌ | ❌ | documented |
| `creation` | string | ✅ | ✅ | ✅ (at creation) | documented |
| `unread` | string | ❌ | ❌ | ❌ | documented |
| `mixed` | string | ✅ | ✅ | ✅ | documented |
| `born` | string | ✅ | ✅ | 🍪 (at creation) | documented |"
    );
    assert!(block.find("#### `samples`").unwrap() < block.find("#### `singleton`").unwrap());
    assert!(!block.contains("GET apis/"));
}

#[test]
fn cookie_list_reads_and_anonymous_overrides_use_doctor() {
    let mut definitions = definitions();
    let definition = &mut definitions[0];
    definition.list.as_mut().unwrap().op = "GET apis/cookie".to_owned();
    assert!(render(&definitions, &spec()).contains("| `key` | string | 🍪 | 🍪 | ✅ | verified |"));
    definitions[0].list.as_mut().unwrap().anonymous = true;
    assert!(render(&definitions, &spec()).contains("| `key` | string | ✅ | ✅ | ✅ | verified |"));
}

#[test]
fn lifecycle_covers_list_create_update_and_every_removal_combination() {
    let base = definitions().remove(0);
    let call = Definition::from_yaml_str(
        r#"
kind: other
singleton: true
read: { main: { op: GET apis/key } }
properties: {}
remove: { op: GET apis/key, body: none }
"#,
    )
    .unwrap()
    .remove;
    for (list, create, update, actions) in [
        (false, false, false, ""),
        (false, false, true, "Can be updated. "),
        (false, true, false, "Can be created. "),
        (false, true, true, "Can be created and updated. "),
        (true, false, false, "Can be listed. "),
        (true, false, true, "Can be listed and updated. "),
        (true, true, false, "Can be listed and created. "),
        (true, true, true, "Can be listed, created and updated. "),
    ] {
        for (remove, removal) in [
            (RemoveDef::None, "Removing one only drops it from state."),
            (
                base.remove.clone(),
                "Removing one sets `cookieChoice` to `false`.",
            ),
            (
                call.clone(),
                "Removing one calls Roblox, then drops it from state.",
            ),
        ] {
            let mut definition = base.clone();
            if !list {
                definition.list = None;
            }
            if !create {
                definition.create = None;
            }
            if !update {
                definition.update.clear();
            }
            definition.remove = remove;
            assert_eq!(
                lifecycle(&definition),
                format!(
                    "{actions}{}{}{}{removal}",
                    if list {
                        ""
                    } else {
                        "rollout cannot list this kind. "
                    },
                    if create {
                        ""
                    } else {
                        "rollout cannot create one. "
                    },
                    if update {
                        ""
                    } else {
                        "rollout cannot update one. "
                    },
                )
            );
        }
    }
}

#[test]
fn removing_sets_lists_all_values_without_guessing_api_semantics() {
    let mut definition = definitions().remove(0);
    definition.remove = RemoveDef::Set(vec![
        ("enabled".to_owned(), json!(false)),
        ("status".to_owned(), json!("archived")),
    ]);
    assert!(
        lifecycle(&definition)
            .ends_with("Removing one sets `enabled` to `false`, `status` to `\"archived\"`.")
    );
}

#[test]
fn replacement_preserves_every_byte_outside_the_block_and_round_trips_lf_and_crlf() {
    for newline in ["\n", "\r\n"] {
        let prefix = format!("\u{feff}Before 🍪\t  {newline}{BEGIN}{newline}");
        let suffix = format!("{END}{newline}\r\nAfter ✅  \t");
        let original = format!("{prefix}stale{newline}{suffix}");
        let updated = replacement(&original, "new\nblock").unwrap().unwrap();
        assert_eq!(
            updated,
            format!("{prefix}{newline}new{newline}block{newline}{newline}{suffix}")
        );
        assert!(replacement(&updated, "new\nblock").unwrap().is_none());
        assert!(replacement(&updated, "new\r\nblock").unwrap().is_none());
    }
}

#[test]
fn missing_reversed_inline_and_duplicate_markers_are_errors_and_never_written() {
    let fixtures = Fixtures::new();
    for (text, message) in [
        ("no markers".to_owned(), "coverage markers are missing"),
        (format!("{BEGIN}\n"), "coverage end marker is missing"),
        (format!("{END}\n"), "coverage begin marker is missing"),
        (
            format!("{END}\n{BEGIN}\n"),
            "coverage markers are in the wrong order",
        ),
        (
            format!("inline {BEGIN}\ninline {END}"),
            "coverage markers are missing",
        ),
        (
            format!("{BEGIN}\n{BEGIN}\n{END}\n"),
            "duplicate coverage begin marker",
        ),
        (
            format!("{BEGIN}\n{END}\n{END}\n"),
            "duplicate coverage end marker",
        ),
    ] {
        let path = fixtures.write("README.md", text.as_bytes());
        for check in [true, false] {
            let output = update_readme(Path::new(&path), "README.md", "new", check).unwrap();
            assert_eq!(output.exit_code, 1);
            assert_eq!(output.text, format!("README.md: {message}"));
            assert_eq!(fs::read(&path).unwrap(), text.as_bytes());
        }
    }
}

fn stamp(path: &Path) -> std::time::SystemTime {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_times(FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(123456)))
        .unwrap();
    file.metadata().unwrap().modified().unwrap()
}

#[test]
fn check_never_writes_and_current_files_are_not_rewritten() {
    let fixtures = Fixtures::new();
    for newline in ["\n", "\r\n"] {
        let original = format!("Before{newline}{BEGIN}{newline}old{newline}{END}{newline}After");
        let path = fixtures.write("README.md", original.as_bytes());
        let path = Path::new(&path);
        let old_stamp = stamp(path);
        let output = update_readme(path, "README.md", "new\nblock", true).unwrap();
        assert_eq!(output.exit_code, 1);
        assert_eq!(
            output.text,
            "README.md: coverage is out of date; run cargo xtask coverage"
        );
        assert_eq!(fs::read(path).unwrap(), original.as_bytes());
        assert_eq!(fs::metadata(path).unwrap().modified().unwrap(), old_stamp);
        let output = update_readme(path, "README.md", "new\nblock", false).unwrap();
        assert_eq!(output.exit_code, 0);
        assert_eq!(output.text, "README.md: coverage updated");
        let current = fs::read(path).unwrap();
        let old_stamp = stamp(path);
        for check in [false, true] {
            let output = update_readme(path, "README.md", "new\nblock", check).unwrap();
            assert_eq!(output.exit_code, 0);
            assert_eq!(output.text, "README.md: coverage already up to date");
            assert_eq!(fs::read(path).unwrap(), current);
            assert_eq!(fs::metadata(path).unwrap().modified().unwrap(), old_stamp);
        }
    }
}

#[test]
fn check_ignores_line_ending_differences_in_an_otherwise_current_block() {
    let fixtures = Fixtures::new();
    let mixed = format!("Before\r\n{BEGIN}\r\n\nnew\nblock\n\n{END}\r\nAfter");
    let path = fixtures.write("README.md", mixed.as_bytes());
    for check in [true, false] {
        assert_eq!(
            update_readme(Path::new(&path), "README.md", "new\nblock", check)
                .unwrap()
                .exit_code,
            0
        );
        assert_eq!(fs::read(&path).unwrap(), mixed.as_bytes());
    }
}

#[test]
fn empty_block_and_end_marker_without_final_newline_are_supported() {
    let text = format!("{BEGIN}\n{END}");
    assert_eq!(
        replacement(&text, "new").unwrap().unwrap(),
        format!("{BEGIN}\n\nnew\n\n{END}")
    );
}

#[test]
fn invalid_options_fail_before_loading_or_writing() {
    for arguments in [
        vec!["coverage", "--check", "--check"],
        vec!["coverage", "--readme"],
        vec!["coverage", "--readme", ""],
        vec!["coverage", "--readme", "--check"],
        vec!["coverage", "--readme", "one", "--readme", "two"],
        vec!["coverage", "--unknown"],
        vec!["coverage", "README.md"],
        vec!["coverage", "--check", "true"],
    ] {
        assert!(
            crate::run(&args(&arguments))
                .unwrap_err()
                .contains("Usage:")
        );
    }
}

#[test]
fn builtins_generate_in_order_with_overlays_and_repository_readme_is_current() {
    let block = builtin_block().unwrap();
    let definitions = rollout_resources::builtin().unwrap();
    let headings: Vec<_> = block
        .lines()
        .filter(|line| line.starts_with("#### "))
        .collect();
    let expected: Vec<_> = definitions
        .iter()
        .map(|definition| format!("#### `{}`", section(definition)))
        .collect();
    assert_eq!(headings, expected);
    assert_eq!(
        block.lines().filter(|line| line.starts_with("| `")).count(),
        definitions
            .iter()
            .map(|definition| definition.properties.len())
            .sum::<usize>()
    );
    let output = crate::run(&args(&["coverage", "--check"])).unwrap();
    assert_eq!(output.exit_code, 0, "{}", output.text);
    assert_eq!(output.text, "README.md: coverage already up to date");
}

#[test]
fn a_write_in_doubt_reads_its_level_then_in_doubt_and_is_counted_and_listed() {
    let mut definitions = definitions();
    // The doubts are set on the parsed definitions: `key` (verified) and `cookie` (probed) of the
    // first, `born` (documented) of the second.
    for (index, name, doubt) in [
        (0, "key", "It may be refused."),
        (0, "cookie", "The type may be wrong."),
        (1, "born", "Not tried."),
    ] {
        let definition = &mut definitions[index];
        let property = definition
            .properties
            .iter_mut()
            .find(|(property, _)| property == name)
            .map(|(_, property)| property)
            .unwrap();
        property.doubt = Some(doubt.to_owned());
    }
    let block = render(&definitions, &spec());
    assert!(
        block.contains("2 kinds, 20 properties: 18 documented, 1 probed, 1 verified, 3 in doubt.")
    );
    assert!(block.contains("| `key` | string | ✅ | ✅ | ✅ | verified, in doubt |"));
    assert!(block.contains("| `cookie` | integer | 🍪 | 🍪 | 🍪 | probed, in doubt |"));
    assert!(
        block.contains("| `born` | string | ✅ | ✅ | 🍪 (at creation) | documented, in doubt |")
    );
    assert!(block.contains("| `public` | number | ✅ | ✅ | ❌ | documented |"));
    assert!(block.ends_with(
        "\n\n**In doubt.**\n\n- `samples.key`: It may be refused.\n- `samples.cookie`: The type may be wrong.\n- `singleton.born`: Not tried."
    ));
    assert!(LEAD.contains("in doubt"));
    assert!(LEAD.contains("no live write has settled"));

    // Regenerating over a README that has the block is current; a stale one is not.
    let fixtures = Fixtures::new();
    let original = format!("Before\n{BEGIN}\nold\n{END}\nAfter");
    let path = fixtures.write("README.md", original.as_bytes());
    let path = Path::new(&path);
    assert_eq!(
        update_readme(path, "README.md", &block, true)
            .unwrap()
            .exit_code,
        1
    );
    assert_eq!(
        update_readme(path, "README.md", &block, false)
            .unwrap()
            .exit_code,
        0
    );
    let output = update_readme(path, "README.md", &block, true).unwrap();
    assert_eq!(output.exit_code, 0);
    assert_eq!(output.text, "README.md: coverage already up to date");
}

#[test]
fn the_call_that_takes_a_value_away_is_one_of_the_properties_write_targets() {
    let definition = Definition::from_yaml_str(
        r#"
kind: sample
singleton: true
read: { main: { op: GET apis/key } }
update:
  set: { op: GET apis/key, body: json }
  take: { op: GET apis/key, body: none }
properties:
  setting: { type: string, read: main:/setting, write: set:/setting, unset: take }
  plain: { type: string, read: main:/plain, write: set:/plain }
"#,
    )
    .unwrap();
    let targets = |name: &str| write_targets(definition.property(name).unwrap());
    assert_eq!(targets("setting"), ["set", "take"]);
    assert_eq!(targets("plain"), ["set"]);
}

#[test]
fn without_doubts_there_is_no_count_no_list_and_no_status_suffix() {
    let block = render(&definitions(), &spec());
    assert!(!block.contains("in doubt."));
    assert!(!block.contains("**In doubt.**"));
    assert!(!block.contains(", in doubt |"));
}

#[test]
fn the_built_in_readme_block_lists_the_remaining_doubts_in_table_order() {
    let block = builtin_block().unwrap();
    assert!(block.contains(
        "40 kinds, 335 properties: 215 documented, 36 probed, 84 verified, 31 in doubt."
    ));
    let list = block.split("**In doubt.**").nth(1).unwrap();
    let names: Vec<_> = list
        .lines()
        .filter_map(|line| line.strip_prefix("- `"))
        .filter_map(|line| line.split('`').next())
        .collect();
    assert_eq!(
        names,
        [
            "experience.visibility",
            "places.scoringConfiguration",
            "scoringConfigurations.customSignalWeights",
            "customSignals.type",
            "assets.creator.experience",
            "assets.file",
            "assets.published",
            "groupEvents.groupId",
            "adCampaigns.schedule.startTime",
            "adCampaigns.schedule.durationInDays",
            "adCampaigns.status",
            "adCampaigns.targeting",
            "adCampaigns.video.source",
            "homepageThumbnails.image",
            "homepagePersonalizations.thumbnails",
            "creatorStoreProducts.published",
            "creatorStoreProducts.basePrice.currencyCode",
            "creatorStoreProducts.basePrice.quantity.significand",
            "creatorStoreProducts.basePrice.quantity.exponent",
            "localizedThumbnails.language",
            "localizedThumbnails.altText",
            "localizationEntries.table",
            "localizationEntries.key",
            "localizationEntries.example",
            "localizationEntries.translations",
            "experiments.productType",
            "experiments.inGameConfigVariants",
            "experiments.matchmakingVariants",
            "experiments.targetingRule",
            "experiments.state",
            "experiments.scheduledStartTime"
        ]
    );
    assert_eq!(block.matches(", in doubt |").count(), 31);
}

#[test]
fn a_signals_weight_is_reported_and_the_configurations_custom_weights_are_written() {
    let block = builtin_block().unwrap();
    let table = |section: &str| -> String {
        let after = block
            .split(&format!("#### `{section}`"))
            .nth(1)
            .unwrap_or_else(|| panic!("no table for {section}"));
        let end = ["\n#### ", "\n**"]
            .iter()
            .filter_map(|marker| after.find(marker))
            .min()
            .unwrap_or(after.len());
        after[..end].to_owned()
    };
    // Seen live on 2026-12-02: Roblox ignores a weight sent to a signal's own calls and takes it from
    // the configuration's update. So the configuration's custom weights are the written, imported
    // and compared value (written by rollout itself live, so `verified`, and in doubt about an entry for
    // a signal not made yet), and the signal's weight is read and shown, never imported as a setting
    // and never written.
    let configurations = table("scoringConfigurations");
    assert!(
        configurations
            .contains("| `customSignalWeights` | json | ✅ | ✅ | ✅ | verified, in doubt |"),
        "{configurations}"
    );
    let signals = table("customSignals");
    for line in [
        "| `scoringConfiguration` | string | ✅ | ✅ | ✅ (at creation) | verified |",
        "| `type` | enum | ✅ | ✅ | ✅ | verified, in doubt |",
        "| `weight` | number | ❌ | ✅ | ❌ | documented |",
        "| `description` | string | ✅ | ✅ | ✅ | verified |",
        "| `playerNumerical.playerAttribute` | string | ✅ | ✅ | ✅ | verified |",
        "| `playerNumerical.aggregation` | enum | ✅ | ✅ | ✅ | verified |",
        "| `playerNumerical.comparison` | enum | ✅ | ✅ | ✅ | verified |",
        "| `playerNumerical.maxRelevantDifference` | number | ✅ | ✅ | ✅ | verified |",
        "| `playerNumerical.constant` | number | ✅ | ✅ | ✅ | verified |",
        "| `serverNumerical.constant` | number | ✅ | ✅ | ✅ | documented |",
    ] {
        assert!(signals.contains(line), "{line}: {signals}");
    }
    // The place's configuration is verified, and still in doubt about assigning over another.
    let places = table("places");
    assert!(
        places.contains("| `scoringConfiguration` | string | ✅ | ✅ | ✅ | verified, in doubt |"),
        "{places}"
    );
}

#[test]
fn localization_entries_are_read_for_the_tables_the_project_names_and_need_no_cookie() {
    let block = builtin_block().unwrap();
    let after = block.split("#### `localizationEntries`").nth(1).unwrap();
    let table: String = after
        .split("\n#### ")
        .next()
        .unwrap()
        .split("\n**")
        .next()
        .unwrap()
        .to_owned();
    // Roblox lists an entry's table's entries a table at a time, and has no list of the tables.
    assert!(
        table.contains("Can be listed, created and updated. Roblox lists these a table at a time, so rollout reads the ones the project names. Removing one calls Roblox, then drops it from state."),
        "{table}"
    );
    // The entry ran live on 2026-12-03, its translations too (made, changed and taken away), and every write
    // takes a key: no property needs the cookie. The table and the identifier are set when an entry is made,
    // since Roblox has no call that changes them.
    for line in [
        "| `table` | uuid | ✅ | ✅ | ✅ (at creation) | verified, in doubt |",
        "| `key` | string | ✅ | ✅ | ✅ (at creation) | verified, in doubt |",
        "| `context` | string | ✅ | ✅ | ✅ (at creation) | verified |",
        "| `source` | string | ✅ | ✅ | ✅ (at creation) | verified |",
        "| `example` | string | ✅ | ✅ | ✅ | verified, in doubt |",
        "| `translations` | json | ✅ | ✅ | ✅ | verified, in doubt |",
    ] {
        assert!(table.contains(line), "{line}: {table}");
    }
    assert!(!table.contains('🍪'), "{table}");
    // A kind whose list is made once says nothing of tables.
    assert!(!block.contains("Roblox lists these a pass at a time"));
    assert_eq!(block.matches("at a time, so rollout reads").count(), 1);
}

#[test]
fn the_thumbnails_of_other_languages_are_read_with_the_cookie_and_written_with_a_key() {
    let block = builtin_block().unwrap();
    let after = block.split("#### `localizedThumbnails`").nth(1).unwrap();
    let table: String = after
        .split("\n#### ")
        .next()
        .unwrap()
        .split("\n**")
        .next()
        .unwrap()
        .to_owned();
    assert!(
        table.contains("Can be listed, created and updated. Removing one calls Roblox, then drops it from state."),
        "{table}"
    );
    // No API key can read the list (Roblox's document asks for a scope it does not offer a key),
    // so every property is read with the cookie; the writes accept a key, and the language and the
    // image are set when a thumbnail is created. The language is in the create's path and is not a
    // field of its body, and it is a write all the same.
    for line in [
        "| `language` | string | 🍪 | 🍪 | ✅ (at creation) | verified, in doubt |",
        "| `image` | file | ✅ | 🍪 | ✅ (at creation) | verified |",
        "| `altText` | string | 🍪 | 🍪 | ✅ | verified, in doubt |",
        "| `moderation` | enum | ❌ | 🍪 | ❌ | documented |",
    ] {
        assert!(table.contains(line), "{line}: {table}");
    }
}

#[test]
fn the_homepage_and_creator_store_kinds_say_what_they_can_do_and_show_no_cookie_mark() {
    let block = builtin_block().unwrap();
    let table = |section: &str| -> String {
        let after = block
            .split(&format!("#### `{section}`"))
            .nth(1)
            .unwrap_or_else(|| panic!("no table for {section}"));
        let end = ["\n#### ", "\n**"]
            .iter()
            .filter_map(|marker| after.find(marker))
            .min()
            .unwrap_or(after.len());
        after[..end].to_owned()
    };
    for (section, lifecycle, rows) in [
        (
            "homepageThumbnails",
            "Can be listed and created. rollout cannot update one. Removing one calls Roblox, then drops it from state.",
            5,
        ),
        (
            "homepagePersonalizations",
            "Can be listed and updated. rollout cannot create one. Removing one only drops it from state.",
            3,
        ),
        (
            "creatorStoreProducts",
            "Can be updated. rollout cannot list this kind. rollout cannot create one. Removing one sets `published` to `false`.",
            9,
        ),
    ] {
        let text = table(section);
        assert!(text.contains(lifecycle), "{section}: {text}");
        // Every operation of these kinds accepts a key, so no mark is a cookie.
        assert!(!text.contains('🍪'), "{section}: {text}");
        assert_eq!(
            text.lines().filter(|line| line.starts_with("| `")).count(),
            rows,
            "{section}"
        );
    }
}

#[test]
fn a_create_that_spends_money_says_so_in_the_sentence_about_the_kind() {
    let spending = Definition::from_yaml_str(
        r#"
kind: campaign
section: campaigns
label: { from: item:/name }
list: { op: GET apis/key, items: /items, id: /id }
read: { main: { op: GET apis/key } }
create: { op: GET apis/key, body: json, id: /id, spends-money: true }
properties:
  name: { type: string, read: item:/name, write: create:/name }
"#,
    )
    .unwrap();
    let quiet = Definition::from_yaml_str(
        r#"
kind: plain
section: plains
label: { from: item:/name }
list: { op: GET apis/key, items: /items, id: /id }
read: { main: { op: GET apis/key } }
create: { op: GET apis/key, body: json, id: /id }
properties:
  name: { type: string, read: item:/name, write: create:/name }
"#,
    )
    .unwrap();
    assert!(
        lifecycle(&spending).contains("Creating one spends money and needs `--allow-spending`.")
    );
    assert!(!lifecycle(&quiet).contains("spends money"));
    // The sentence is part of the block, under the kind it is about.
    let block = render(&[spending], &spec());
    assert!(block.contains("Can be listed and created."));
    assert!(block.contains("Creating one spends money and needs `--allow-spending`."));
}

#[test]
fn the_effective_spec_gives_the_thumbnails_of_other_languages_the_credentials_the_readme_shows() {
    // With the built-in patch files applied, as rollout reads the spec: no API key can read the
    // list or the source language (the scope Roblox's document asks for is not one it offers a
    // key), and each write takes a key and the cookie.
    let (definitions, spec) = builtin_inputs("coverage").unwrap();
    let kind: Vec<Definition> = definitions
        .into_iter()
        .filter(|definition| definition.kind == "localizedThumbnail")
        .collect();
    let uses = rollout_engine::doctor::operations_used(&kind, &spec);
    let auth = |suffix: &str| {
        uses.iter()
            .find(|used| used.operation.ends_with(suffix))
            .unwrap_or_else(|| panic!("no operation ends with {suffix}"))
            .auth
    };
    assert_eq!(
        auth("/game-thumbnails/games/{gameId}/images"),
        AuthNeed::Cookie
    );
    assert_eq!(auth("/source-language/games/{gameId}"), AuthNeed::Cookie);
    // The download of the thumbnail's file is asset delivery, which takes a key.
    assert_eq!(auth("/assetId/{assetId}"), AuthNeed::Key);
    // The upload and the alt text are the calls `doctor` lists as writes; the delete is a removal,
    // which it does not list, so it is read from the spec by its own ID.
    let writes = rollout_engine::doctor::write_operations_used(&kind, &spec);
    assert_eq!(writes.len(), 2);
    for used in &writes {
        assert_eq!(used.auth, AuthNeed::Key, "{}", used.operation);
        assert_eq!(
            used.scopes,
            ["legacy-universe:manage"],
            "{}",
            used.operation
        );
    }
    let delete = spec
        .operation("DELETE gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/{imageId}")
        .unwrap();
    let key = delete.transports.iter().find(|t| t.auth.api_key).unwrap();
    assert_eq!(key.scopes, ["legacy-universe:manage"]);
    assert!(delete.transports.iter().any(|t| t.auth.cookie));
}

#[test]
fn a_kind_that_writes_only_in_one_state_says_so_after_its_lifecycle_and_others_do_not() {
    let mut definition = Definition::from_yaml_str(
        r#"
kind: other
section: others
label: { from: item:/name }
list: { op: GET apis/key, items: /items, id: /id }
read: { main: { op: GET apis/key } }
create: { op: GET apis/key, body: json, id: /id }
update: { main: { op: GET apis/key, body: json } }
remove: { op: GET apis/key, body: none }
only-when: { property: state, is: draft, text: Only a draft. }
properties:
  name: { type: string, read: main:/name, write: [create:/name, main:/name] }
  state:
    type: enum
    read: main:/state
    read-only: true
    values: [{ name: draft, wire: DRAFT }, { name: running, wire: RUNNING }]
"#,
    )
    .unwrap();
    assert_eq!(
        lifecycle(&definition),
        "Can be listed, created and updated. Removing one calls Roblox, then drops it from state. An update or a removal is made only while `state` reads `draft`; an item in any other state, or one whose `state` cannot be read, is held and reported."
    );
    definition.only_when = Vec::new();
    assert_eq!(
        lifecycle(&definition),
        "Can be listed, created and updated. Removing one calls Roblox, then drops it from state."
    );
}

#[test]
fn a_kind_with_several_conditions_and_a_gone_value_says_each_after_its_lifecycle() {
    let definition = Definition::from_yaml_str(
        r#"
kind: other
section: others
label: { from: item:/name }
list: { op: GET apis/key, items: /items, id: /id }
read: { main: { op: GET apis/key } }
create: { op: GET apis/key, body: json, id: /id }
update: { main: { op: GET apis/key, body: json } }
remove: { op: GET apis/key, body: none }
only-when:
  - { property: state, is: draft, text: Only a draft. }
  - { property: status, is: [ready, idle], unset-passes: true, text: Not while busy. }
gone-when: { property: state, is: deleted }
properties:
  name: { type: string, read: main:/name, write: [create:/name, main:/name] }
  state:
    type: enum
    read: main:/state
    read-only: true
    values: [{ name: draft, wire: DRAFT }, { name: deleted, wire: DELETED }]
  status:
    type: enum
    read: main:/status
    read-only: true
    omitted-when-unset: true
    values: [{ name: ready, wire: READY }, { name: idle, wire: IDLE }, { name: busy, wire: BUSY }]
"#,
    )
    .unwrap();
    assert_eq!(
        lifecycle(&definition),
        "Can be listed, created and updated. Removing one calls Roblox, then drops it from state. An update or a removal is made only while `state` reads `draft` and `status` reads `ready` or `idle` (or is not set); an item that does not meet every condition, or one whose value cannot be read, is held and reported. An item whose `state` reads `deleted`, or whose read answers 404, is gone: removing it only forgets it, and nothing is sent."
    );
}
