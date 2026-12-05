use std::{
    fs::FileTimes,
    time::{Duration, UNIX_EPOCH},
};

use rollout_engine::project::Project;
use rollout_resources::normalize_desired;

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

const SINGLETON: &str = "\
# One settings object.
kind: settings
singleton: true
read: { main: { op: GET apis/key } }
update: { main: { op: GET apis/key, body: json } }
properties:
  name: { type: string, read: main:/name, read-only: true }
  nested.enabled: { type: boolean, read: main:/enabled, write: main:/enabled, default: false }
  nested.amount: { type: number, read: main:/amount, write: main:/amount, default: 0.5, omitted-when-unset: true, undocumented: true }
";

const LABELLED: &str = "\
# A labelled item.
kind: item
section: items
label: { from: item:/name }
list: { op: GET apis/key, items: /items, id: /id }
read: { cookie: { op: GET apis/cookie } }
create: { op: GET apis/key, body: json, id: /id }
update: { cookie: { op: GET apis/cookie, body: json } }
remove: { set: { enabled: false, name: removed } }
properties:
  name: { type: string, read: item:/name, write: [create:/name, cookie:/name], default: '' }
  enabled: { type: boolean, read: cookie:/enabled, write: cookie:/enabled }
  count: { type: integer, read: item:/count, write: create:/count, default: 0 }
";

const NAMED: &str = "\
# A project-named repository.
# Repository labels: Alpha, Beta.
kind: repository
section: repositories
id: label
read: { main: { op: GET apis/key } }
properties:
  version: { type: integer, read: main:/version, read-only: true }
";

const ORDERED: &str = "\
# An ordered image.
kind: image
section: images
label: { from: item:/name }
list: { op: GET apis/key, items: /items, id: /id }
read:
  # With an API key this needs the example.language:read scope.
  language: { op: GET apis/key }
context: { language: 'language:/code' }
create: { op: GET apis/key, body: multipart, id: /id }
remove: { op: 'DELETE apis/images/{imageId}', body: none }
order: { op: POST apis/images/order, ids: /ids }
properties:
  image: { type: file, read: item:/id, extension: png, write: create:/file, recreate: true }
";

const PURCHASE: &str = "\
# A purchased item.
kind: purchase
section: purchases
read: { main: { op: GET apis/key } }
create: { op: GET apis/cookie, body: json, id: /id, costs-robux: true }
properties:
  price: { type: integer, read: main:/price, write: create:/price }
";

const WHOLE: &str = "\
# A repository of whole values.
kind: document
section: documents
id: label
read: { main: { op: GET apis/key } }
create: { op: GET apis/key, body: json }
update: { main: { op: GET apis/key, body: json, whole: true } }
properties:
  entries: { type: json, read: main:/entries, write: [create:/entries, main:/entries], default: {} }
  rules.order: { type: json, read: main:/order, write: [create:/order, main:/order], default: [] }
  title: { type: string, read: main:/title, write: [create:/title, main:/title] }
";

fn section_text(source: &str) -> String {
    let definition = Definition::from_yaml_str(source).unwrap();
    let comments = Comments::from_text(source);
    let page = render(&[definition], &[comments], &spec()).unwrap();
    page.strip_prefix(&format!("{INTRO}\n"))
        .unwrap()
        .strip_suffix(&format!("\n{CLOSING}"))
        .unwrap()
        .to_owned()
}

#[test]
fn singleton_section_is_exact_and_dotted_properties_nest() {
    assert_eq!(
        section_text(SINGLETON),
        "\
## `settings`

One settings object.

This is a singleton: it has no label, and its properties go directly under the section.

`rollout import` does not list this singleton.
rollout cannot create one.
Leaving this singleton out of the project removes nothing.
rollout does not manage the order of items.

```yaml
settings:
  nested:
    enabled: true
    amount: 1.5
```

| Property | Type | Values | Default | Notes |
|---|---|---|---|---|
| `name` | string |  |  | read-only |
| `nested.enabled` | boolean |  | `false` |  |
| `nested.amount` | number |  | `0.5` | Roblox leaves it out while unset; not documented by Roblox |
"
    );
}

#[test]
fn labelled_creation_removal_settings_and_cookie_notes_are_exact() {
    assert_eq!(section_text(LABELLED), "\
## `items`

A labelled item.

The label is your choice. `rollout import` derives a label from `item` at `/name`, in lower camel case.

`rollout import` can discover items of this kind.
rollout can create one.
Removing one from the project sets `enabled` to `false`, `name` to `removed`, then drops it from state.
rollout does not manage the order of items.

```yaml
items:
  example:
    name: \"...\"
    enabled: true
    count: 1
```

| Property | Type | Values | Default | Notes |
|---|---|---|---|---|
| `name` | string |  | `\"\"` |  |
| `enabled` | boolean |  |  | needs a cookie to read; needs a cookie to write |
| `count` | integer |  | `0` | set at creation only |
");
}

#[test]
fn project_named_kind_without_a_list_uses_a_valid_name_and_empty_item() {
    assert_eq!(section_text(NAMED), "\
## `repositories`

A project-named repository.

The label **is** the item's name or ID on Roblox, exactly as written in the project, such as `Alpha`. Valid names: `Alpha`, `Beta`.

`rollout import` cannot discover items of this kind.
rollout cannot create one.
Removing one from the project only drops it from state.
rollout does not manage the order of items.

```yaml
repositories:
  Alpha: {}
```

| Property | Type | Values | Default | Notes |
|---|---|---|---|---|
| `version` | integer |  |  | read-only |
");
}

#[test]
fn order_replacement_removal_call_and_source_language_are_exact() {
    assert_eq!(section_text(ORDERED), "\
## `images`

An ordered image.

The label is your choice. `rollout import` derives a label from `item` at `/name`, in lower camel case.

`rollout import` can discover items of this kind.
rollout can create one.
Removing one from the project calls Roblox to remove it (`DELETE apis/images/{imageId}`), then drops it from state.
The order of items matters: rollout writes them in project order.
It needs the experience's source language; with an API key this needs the `example.language:read` scope.

```yaml
images:
  example:
    image: \"assets/example.png\"
```

| Property | Type | Values | Default | Notes |
|---|---|---|---|---|
| `image` | file | `png` |  | set at creation only; changing it replaces the item |
");
}

#[test]
fn purchase_guard_and_cookie_only_creation_are_exact() {
    assert_eq!(
        section_text(PURCHASE),
        "\
## `purchases`

A purchased item.

The label is your choice.

`rollout import` cannot discover items of this kind.
rollout can create one, but creating it can cost Robux and needs `--allow-purchases`.
Removing one from the project only drops it from state.
rollout does not manage the order of items.

```yaml
purchases:
  example:
    price: 1
```

| Property | Type | Values | Default | Notes |
|---|---|---|---|---|
| `price` | integer |  |  | needs a cookie to write; set at creation only |
"
    );
}

const CAMPAIGN: &str = "# A campaign-like item.
kind: campaign
section: campaigns
label: { from: item:/name }
list: { op: GET apis/key, items: /items, id: /id }
read: { main: { op: GET apis/key } }
create: { op: GET apis/key, body: json, id: /id, spends-money: true }
update: { main: { op: GET apis/key, body: json } }
properties:
  name: { type: string, read: main:/name, write: [create:/name, main:/name] }
  budget: { type: string, read: main:/budget, scheduled: main:/pending, scheduled-at: main:/when, money: true, write: [create:/budget, main:/budget] }
  ids: { type: json, add-only: true, read: main:/ids, write: [create:/ids, main:/ids] }
";

#[test]
fn spending_add_only_lists_and_scheduled_changes_are_exact() {
    assert_eq!(section_text(CAMPAIGN), "## `campaigns`

A campaign-like item.

The label is your choice. `rollout import` derives a label from `item` at `/name`, in lower camel case.

`rollout import` can discover items of this kind.
rollout can create one, but creating it spends money and needs `--allow-spending`.
Removing one from the project only drops it from state.
rollout does not manage the order of items.

```yaml
campaigns:
  example:
    name: \"...\"
    budget: \"...\"
    ids: []
```

| Property | Type | Values | Default | Notes |
|---|---|---|---|---|
| `name` | string |  |  |  |
| `budget` | string |  |  | spends money: a change to it needs `--allow-spending`; Roblox may apply a change later: a value it has queued is no change, and the plan says when it takes effect |
| `ids` | json |  |  | can only be added to: rollout adds the elements the project lists that Roblox lacks, and never removes one |
");
}

/// A map that Roblox merges into says so, and is not said to be written as one piece: its example is a
/// map, whatever its default says, and it is compared by the entries the project lists.
#[test]
fn a_map_that_is_merged_into_says_so_and_not_that_it_is_a_whole_value() {
    let merged = CAMPAIGN.replace(
        "  ids: { type: json, add-only: true, read: main:/ids, write: [create:/ids, main:/ids] }",
        "  ids: { type: json, merge: true, default: {}, read: main:/ids, write: [create:/ids, main:/ids] }",
    );
    let text = section_text(&merged);
    assert!(
        text.contains("| `ids` | json |  | `{}` | a map that Roblox merges into: rollout sets the entries the project lists and leaves every other entry as Roblox has it, so an update cannot take an entry away |"),
        "{text}"
    );
    assert!(!text.contains("a whole value"), "{text}");
    let definition = Definition::from_yaml_str(&merged).unwrap();
    let comments = Comments::from_text(&merged);
    let yaml = example(&definition, &comments).unwrap();
    assert!(
        yaml.contains(
            "    ids: {}
"
        ),
        "{yaml}"
    );
    assert_example(&definition, &yaml);
}

#[test]
fn a_create_that_costs_robux_and_spends_money_names_both_flags() {
    let both = CAMPAIGN.replace(
        "spends-money: true",
        "spends-money: true, costs-robux: true",
    );
    let text = section_text(&both);
    assert!(
        text.contains("rollout can create one, but creating it can cost Robux and needs `--allow-purchases`, and it spends money and needs `--allow-spending`.
"),
        "{text}"
    );
}

#[test]
fn the_example_of_an_add_only_list_is_a_list_whatever_its_default() {
    let definition = Definition::from_yaml_str(CAMPAIGN).unwrap();
    let comments = Comments::from_text(CAMPAIGN);
    let yaml = example(&definition, &comments).unwrap();
    assert!(
        yaml.contains(
            "    ids: []
"
        ),
        "{yaml}"
    );
    assert_example(&definition, &yaml);
}

#[test]
fn whole_json_values_and_written_together_companions_are_exact() {
    assert_eq!(section_text(WHOLE), "\
## `documents`

A repository of whole values.

The label **is** the item's name or ID on Roblox, exactly as written in the project.

`rollout import` cannot discover items of this kind.
rollout can create one.
Removing one from the project only drops it from state.
rollout does not manage the order of items.

```yaml
documents:
  example:
    entries: {}
    rules:
      order: []
    title: \"...\"
```

| Property | Type | Values | Default | Notes |
|---|---|---|---|---|
| `entries` | json |  | `{}` | written together with `rules.order`, `title`; a whole value: lists and maps are compared and written as one piece |
| `rules.order` | json |  | `[]` | written together with `entries`, `title`; a whole value: lists and maps are compared and written as one piece |
| `title` | string |  |  | written together with `entries`, `rules.order` |
");
}

#[test]
fn an_explicit_example_label_precedes_listed_names_in_both_example_and_sentence() {
    for source in [
        NAMED.to_owned(),
        NAMED.replace("# Repository labels: Alpha, Beta.\n", ""),
    ] {
        let source = source.replace("id: label\n", "id: label\nexample-label: es\n");
        let definition = Definition::from_yaml_str(&source).unwrap();
        let comments = Comments::from_text(&source);
        let yaml = example(&definition, &comments).unwrap();
        assert_eq!(yaml, "repositories:\n  es: {}\n");
        assert_example(&definition, &yaml);
        let names = if comments.names.is_empty() {
            ""
        } else {
            " Valid names: `Alpha`, `Beta`."
        };
        assert_eq!(
            naming(&definition, &comments),
            format!(
                "The label **is** the item's name or ID on Roblox, exactly as written in the project, such as `es`.{names}"
            )
        );
    }
}

#[test]
fn digits_labels_are_unquoted_yaml_keys_that_the_project_reads_as_text() {
    for label in ["156", "'156'", "0", "18446744073709551615"] {
        let source = NAMED.replace(
            "id: label\n",
            &format!("id: label\nexample-label: {label}\n"),
        );
        let definition = Definition::from_yaml_str(&source).unwrap();
        let comments = Comments::from_text(&source);
        let label = definition.example_label.as_deref().unwrap();
        let yaml = example(&definition, &comments).unwrap();
        assert_eq!(yaml, format!("repositories:\n  {label}: {{}}\n"));
        let project = Project::from_yaml_str(&format!(
            "environments: {{ test: {{ universe: 1 }} }}\n{yaml}"
        ))
        .unwrap();
        assert_eq!(project.sections["repositories"], json!({label: {}}));
        assert_eq!(
            naming(&definition, &comments),
            format!(
                "The label **is** the item's name or ID on Roblox, exactly as written in the project, such as `{label}`. Valid names: `Alpha`, `Beta`."
            )
        );
        assert_example(&definition, &yaml);
    }
    // The same rendering rule applies to a numeric name listed in the opening comment.
    let source = NAMED.replace("Alpha, Beta", "156, 157");
    let definition = Definition::from_yaml_str(&source).unwrap();
    let comments = Comments::from_text(&source);
    assert_eq!(
        example(&definition, &comments).unwrap(),
        "repositories:\n  156: {}\n"
    );
    assert_eq!(yaml_value(&json!("156")), "\"156\"");
}

#[test]
fn config_uses_its_first_listed_name_in_both_example_and_sentence() {
    let source = include_str!("../../../resources/config.yml");
    let definition = Definition::from_yaml_str(source).unwrap();
    assert_eq!(definition.example_label, None);
    let comments = Comments::from_text(source);
    let yaml = example(&definition, &comments).unwrap();
    assert_eq!(
        yaml,
        "configs:\n  InExperienceConfig:\n    entries: {}\n    conditionalRules:\n      rules: {}\n      rulesOrder: []\n"
    );
    assert_example(&definition, &yaml);
    assert_eq!(
        naming(&definition, &comments),
        "The label **is** the item's name or ID on Roblox, exactly as written in the project, such as `InExperienceConfig`. Valid names: `InExperienceConfig`, `DataStoresConfig`, `RecommendationServicesConfig`, `ExtendedServicesConfig`, `LeaderboardsConfig`, `JourneysConfig`."
    );
}

fn assert_example(definition: &Definition, yaml: &str) {
    // Exercise the real project YAML parser, with no additional dependency and no live calls.
    let project = Project::from_yaml_str(&format!(
        "environments: {{ test: {{ universe: 1 }} }}\n{yaml}"
    ))
    .unwrap();
    assert_eq!(project.sections.len(), 1);
    let section = &project.sections[coverage::section(definition)];
    let item = if definition.singleton {
        section
    } else {
        let items = section.as_object().unwrap();
        assert_eq!(items.len(), 1);
        items.values().next().unwrap()
    };
    let leaves = leaves_for(definition, item);
    assert_eq!(
        leaves.len(),
        definition
            .properties
            .iter()
            .filter(|(_, property)| writable(property))
            .count()
    );
    for (name, value) in leaves {
        let property = definition.property(&name).unwrap();
        assert!(writable(property), "{name}");
        normalize_desired(&name, property, &value).unwrap();
    }
}

#[test]
fn every_inline_shape_has_a_parseable_example_with_every_writable_property_and_no_others() {
    for source in [SINGLETON, LABELLED, NAMED, ORDERED, PURCHASE, WHOLE] {
        let definition = Definition::from_yaml_str(source).unwrap();
        let section = section_text(source);
        let yaml = section
            .split_once("```yaml\n")
            .unwrap()
            .1
            .split_once("```\n")
            .unwrap()
            .0;
        assert_example(&definition, yaml);
    }
}

#[test]
fn enums_flags_alternative_bindings_and_missing_write_targets_use_coverage_rules() {
    let source = "\
# An assortment of properties.
kind: assortment
singleton: true
read:
  key: { op: GET apis/key }
  cookie: { op: GET apis/cookie }
  public: { op: GET apis/cookie, anonymous: true }
update:
  key: { op: GET apis/key, body: json }
  cookie: { op: GET apis/cookie, body: json }
  on: { op: GET apis/cookie, body: none }
  off: { op: GET apis/cookie, body: none }
properties:
  mode:
    type: enum
    values: [{ name: first, wire: FIRST }, { name: second, number: 2 }]
    read: cookie:/mode
    write-when: { first: on, second: off }
    default: second
  flags:
    type: flags
    members:
      desktop: { read: cookie:/desktop, write: cookie:/desktop }
      mobile: { read: key:/mobile, write: key:/mobile }
    default: [mobile, desktop]
  cookieFlags:
    type: flags
    members: { desktop: { read: cookie:/desktop, write: cookie:/desktop } }
  mixed: { type: string, read: [cookie:/mixed, key:/mixed], write: [cookie:/mixed, key:/mixed] }
  public: { type: boolean, read: public:/public, write: key:/public }
  observed: { type: number, read: key:/observed }
  unknown: { type: string }
  file: { type: file, read: key:/id }
";
    let section = section_text(source);
    let rows = section
        .lines()
        .filter(|line| line.starts_with("| `"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        rows,
        "\
| `mode` | enum | `first`, `second` | `second` | needs a cookie to read; needs a cookie to write |
| `flags` | flags | `desktop`, `mobile` | `[desktop, mobile]` | needs a cookie to read |
| `cookieFlags` | flags | `desktop` |  | needs a cookie to read; needs a cookie to write |
| `mixed` | string |  |  |  |
| `public` | boolean |  |  |  |
| `observed` | number |  |  | read-only |
| `unknown` | string |  |  | read-only |
| `file` | file |  |  | read-only |"
    );
    let definition = Definition::from_yaml_str(source).unwrap();
    let yaml = example(&definition, &Comments::default()).unwrap();
    assert!(yaml.contains("mode: first\n"));
    assert!(yaml.contains("flags: [desktop]\n"));
    assert_example(&definition, &yaml);
}

#[test]
fn a_value_taken_away_by_another_call_says_which_call() {
    let source = "# A setting with a call of its own to take it away.
kind: settings
singleton: true
read: { main: { op: GET apis/key } }
update:
  set: { op: GET apis/key, body: json }
  take: { op: GET apis/key, body: none }
properties:
  setting: { type: string, read: main:/setting, write: set:/setting, unset: take }
  plain: { type: string, read: main:/plain, write: set:/plain }
";
    let section = section_text(source);
    let rows = section
        .lines()
        .filter(|line| line.starts_with("| `"))
        .collect::<Vec<_>>()
        .join(
            "
",
        );
    assert_eq!(
        rows,
        "| `setting` | string |  |  | set to `null` it is taken away by `GET apis/key`, and not by the call that sets it |
| `plain` | string |  |  |  |"
    );
}

#[test]
fn a_read_only_value_a_whole_call_carries_says_so() {
    let source = "# A setting that the update carries whole.
kind: settings
singleton: true
read: { main: { op: GET apis/key } }
update:
  main: { op: GET apis/key, body: json, whole: true }
properties:
  carried: { type: string, read: main:/carried, read-only: true, write: main:/carried }
  plain: { type: string, read: main:/plain, write: main:/plain }
  reported: { type: string, read: main:/reported, read-only: true }
";
    let section = section_text(source);
    let rows = section
        .lines()
        .filter(|line| line.starts_with("| `"))
        .collect::<Vec<_>>()
        .join(
            "
",
        );
    assert_eq!(
        rows,
        "| `carried` | string |  |  | read-only; every change to the item sends it with the value Roblox has, since that call replaces the item whole; written together with `plain` |
| `plain` | string |  |  | written together with `carried` |
| `reported` | string |  |  | read-only |"
    );
}

#[test]
fn a_read_only_value_with_a_sentence_says_where_it_is_set_instead() {
    let source = "# A setting that is set somewhere else.
kind: settings
singleton: true
read: { main: { op: GET apis/key } }
update:
  main: { op: GET apis/key, body: json }
properties:
  reported: { type: string, read: main:/reported, read-only: 'It is set under `other`.' }
  plain: { type: string, read: main:/plain, read-only: true }
  written: { type: string, read: main:/written, write: main:/written }
";
    let section = section_text(source);
    let rows = section
        .lines()
        .filter(|line| line.starts_with("| `"))
        .collect::<Vec<_>>()
        .join(
            "
",
        );
    assert_eq!(
        rows,
        "| `reported` | string |  |  | read-only: It is set under `other`. |
| `plain` | string |  |  | read-only |
| `written` | string |  |  |  |"
    );
}

#[test]
fn cookie_only_list_reads_and_anonymous_lists_follow_coverage() {
    let cookie = LABELLED.replace("list: { op: GET apis/key", "list: { op: GET apis/cookie");
    assert!(
        section_text(&cookie).contains("| `name` | string |  | `\"\"` | needs a cookie to read |")
    );
    let anonymous = cookie.replace(
        "list: { op: GET apis/cookie,",
        "list: { op: GET apis/cookie, anonymous: true,",
    );
    assert!(section_text(&anonymous).contains("| `name` | string |  | `\"\"` |  |"));
}

#[test]
fn masked_companions_follow_written_together_in_definition_order() {
    let source = SINGLETON
        .replace("body: json", "body: json, mask: updateMask")
        .replace("write: main:/enabled", "write: main:/nested/enabled")
        .replace("write: main:/amount", "write: main:/nested/amount");
    assert!(section_text(&source).contains(
        "| `nested.enabled` | boolean |  | `false` | written together with `nested.amount` |"
    ));
    assert!(section_text(&source).contains("| `nested.amount` | number |  | `0.5` | written together with `nested.enabled`; Roblox leaves it out while unset; not documented by Roblox |"));
}

#[test]
fn a_label_made_of_several_fields_names_each_of_them() {
    let two = LABELLED.replace(
        "label: { from: item:/name }",
        "label:
  from: [item:/name, item:/version]",
    );
    let definition = Definition::from_yaml_str(&two).unwrap();
    assert_eq!(
        naming(&definition, &Comments::default()),
        "The label is your choice. `rollout import` derives a label from `item` at `/name` and `item` at `/version`, in lower camel case."
    );
    let three = LABELLED.replace(
        "label: { from: item:/name }",
        "label:
  from: [item:/name, item:/version, item:/id]",
    );
    let definition = Definition::from_yaml_str(&three).unwrap();
    assert_eq!(
        naming(&definition, &Comments::default()),
        "The label is your choice. `rollout import` derives a label from `item` at `/name`, `item` at `/version` and `item` at `/id`, in lower camel case."
    );
}

#[test]
fn fixed_labels_fallbacks_and_missing_opening_comments() {
    let source = LABELLED.replace(
        "label: { from: item:/name }",
        "label:\n  fixed: [{ when: item:/root, equals: true, use: start }]\n  from: item:/name",
    );
    let definition = Definition::from_yaml_str(&source).unwrap();
    assert_eq!(
        naming(&definition, &Comments::default()),
        "The label is your choice. `rollout import` uses `start` when `item` at `/root` is `true`. `rollout import` otherwise derives a label from `item` at `/name`, in lower camel case."
    );
    let mut fixed_only = definition;
    fixed_only.label.as_mut().unwrap().from = None;
    assert_eq!(
        naming(&fixed_only, &Comments::default()),
        "The label is your choice. `rollout import` uses `start` when `item` at `/root` is `true`. If no label rule matches, `rollout import` uses `item`."
    );
    let no_comment = SINGLETON.strip_prefix("# One settings object.\n").unwrap();
    assert!(Comments::from_text(no_comment).description.is_none());
    assert!(section_text(no_comment).contains("This section describes the `settings` kind."));
    assert_eq!(
        Comments::from_text("\u{feff}\r\n# Description.\r\nkind: x\r\n# Later comment")
            .description
            .as_deref(),
        Some("Description.")
    );
    let comments = Comments::from_text(
        "# Description.\n# Valid names: `first`, `second`.\nkind: x\n# Other labels: ignored\n# Needs example:read and `example:write` scopes.\n# Needs example:read scope.",
    );
    assert_eq!(comments.names, ["first", "second"]);
    assert_eq!(comments.scopes, ["example:read", "example:write"]);
}

#[test]
fn language_without_scope_comments_and_calls_with_action_segments_are_not_guessed() {
    let source = ORDERED
        .replace(
            "  # With an API key this needs the example.language:read scope.\n",
            "",
        )
        .replace("DELETE apis/images/{imageId}", "POST apis/images/archive");
    let text = section_text(&source);
    assert!(text.contains("It needs the experience's source language.\n"));
    assert!(text.contains("calls Roblox to remove it (`POST apis/images/archive`)"));
    assert!(!text.contains("scope"));
}

#[test]
fn yaml_values_quote_ambiguous_scalars_and_markdown_escapes_table_delimiters() {
    for value in [
        json!(""),
        json!("null"),
        json!("true"),
        json!("123"),
        json!("on"),
        json!("a: b"),
        json!("a\nb"),
        json!("a\"b"),
        json!(null),
        json!(["one", "two"]),
        json!({"key": [true, "no"]}),
    ] {
        let text = yaml_value(&value);
        let project = Project::from_yaml_str(&format!(
            "environments: {{ test: {{ universe: 1 }} }}\nsettings:\n  value: {text}\n"
        ))
        .unwrap();
        assert_eq!(project.sections["settings"]["value"], value);
    }
    assert_eq!(code("a|b"), "`a\\|b`");
    assert_eq!(code("a`b"), "`` a`b ``");
    assert_eq!(code(" a "), "`  a  `");
}

#[test]
fn json_sample_shapes_use_defaults_without_inventing_inner_fields() {
    let definition = Definition::from_yaml_str(WHOLE).unwrap();
    let mut property = definition.property("entries").unwrap().clone();
    for (default, expected) in [
        (None, json!({})),
        (Some(json!({"a": 1})), json!({})),
        (Some(json!([1, 2])), json!([])),
        (Some(json!(null)), json!({})),
    ] {
        property.default = default;
        assert_eq!(sample(&property).unwrap(), expected);
    }
    property.kind = PropertyKind::File {
        extension: None,
        import: vec![],
        content_types: vec![],
    };
    assert_eq!(sample(&property).unwrap(), json!("assets/example.bin"));
}

#[test]
fn overlapping_properties_and_mismatched_comment_inputs_fail_cleanly() {
    let source = SINGLETON.replace("nested.enabled", "nested");
    let definition = Definition::from_yaml_str(&source).unwrap();
    assert!(
        example(&definition, &Comments::default())
            .unwrap_err()
            .contains("Cannot nest")
    );
    let source = WHOLE.replace("  title:", "  entries.title:");
    let definition = Definition::from_yaml_str(&source).unwrap();
    assert!(
        example(&definition, &Comments::default())
            .unwrap_err()
            .contains("Overlapping")
    );
    assert!(render(&[definition], &[], &spec()).is_err());
}

#[test]
fn raw_sources_match_declared_kinds_and_reject_duplicates_or_invalid_definitions() {
    let fixtures = Fixtures::new();
    fixtures.write("different-filename.yaml", SINGLETON.as_bytes());
    fixtures.write("README.md", b"not a resource");
    let sources = definition_sources(&fixtures.directory).unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources["settings"].1, SINGLETON);
    fixtures.write("duplicate.yml", SINGLETON.as_bytes());
    assert!(
        definition_sources(&fixtures.directory)
            .unwrap_err()
            .contains("More than one resource file")
    );
    fixtures.write("duplicate.yml", b"invalid definition");
    assert!(
        definition_sources(&fixtures.directory)
            .unwrap_err()
            .contains("Could not parse")
    );
}

fn stamp(path: &Path) -> std::time::SystemTime {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_times(FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(123456)))
        .unwrap();
    file.metadata().unwrap().modified().unwrap()
}

#[test]
fn stale_checks_never_write_and_updates_round_trip_lf_and_crlf() {
    let fixtures = Fixtures::new();
    for newline in ["\n", "\r\n"] {
        let old = format!("# Old{newline}{newline}Stale 🍪{newline}");
        let path = fixtures.write("reference.md", old.as_bytes());
        let path = Path::new(&path);
        let time = stamp(path);
        let new = "# New\n\nCurrent 🍪\n";
        let output = update_file(path, DEFAULT_PATH, new, true).unwrap();
        assert_eq!(output.exit_code, 1);
        assert_eq!(
            output.text,
            "docs/guide/reference.md is out of date; run cargo xtask reference"
        );
        assert_eq!(fs::read(path).unwrap(), old.as_bytes());
        assert_eq!(fs::metadata(path).unwrap().modified().unwrap(), time);
        assert_eq!(
            update_file(path, DEFAULT_PATH, new, false)
                .unwrap()
                .exit_code,
            0
        );
        let expected = new.replace('\n', newline);
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
        let time = stamp(path);
        for check in [true, false] {
            for generated in [new.to_owned(), new.replace('\n', "\r\n")] {
                let output = update_file(path, DEFAULT_PATH, &generated, check).unwrap();
                assert_eq!(output.exit_code, 0);
                assert_eq!(output.text, "docs/guide/reference.md is up to date");
                assert_eq!(fs::read_to_string(path).unwrap(), expected);
                assert_eq!(fs::metadata(path).unwrap().modified().unwrap(), time);
            }
        }
    }
}

#[test]
fn missing_files_are_stale_without_being_created_and_mixed_newlines_are_ignored() {
    let fixtures = Fixtures::new();
    let path = fixtures.directory.join("reference.md");
    assert_eq!(
        update_file(&path, DEFAULT_PATH, "new\n", true)
            .unwrap()
            .exit_code,
        1
    );
    assert!(!path.exists());
    assert_eq!(
        update_file(&path, DEFAULT_PATH, "new\n", false)
            .unwrap()
            .exit_code,
        0
    );
    assert_eq!(fs::read(&path).unwrap(), b"new\n");
    fs::write(&path, "one\r\ntwo\n").unwrap();
    for check in [true, false] {
        assert_eq!(
            update_file(&path, DEFAULT_PATH, "one\ntwo\n", check)
                .unwrap()
                .exit_code,
            0
        );
        assert_eq!(fs::read(&path).unwrap(), b"one\r\ntwo\n");
    }
    assert!(
        update_file(&fixtures.directory, "directory", "new", false)
            .unwrap_err()
            .contains("Could not read directory")
    );
}

#[test]
fn invalid_options_fail_before_loading_or_writing() {
    for arguments in [
        vec!["reference", "--check", "--check"],
        vec!["reference", "--out"],
        vec!["reference", "--out", ""],
        vec!["reference", "--out", "--check"],
        vec!["reference", "--out", "one", "--out", "two"],
        vec!["reference", "--unknown"],
        vec!["reference", "reference.md"],
        vec!["reference", "--check", "true"],
    ] {
        assert!(
            crate::run(&args(&arguments))
                .unwrap_err()
                .contains("Usage:")
        );
    }
}

#[test]
fn builtins_generate_in_order_every_example_parses_and_repository_page_is_current() {
    let (page, warnings) = builtin_page().unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let definitions = rollout_resources::builtin().unwrap();
    let headings: Vec<_> = page
        .lines()
        .filter(|line| line.starts_with("## `"))
        .collect();
    let expected: Vec<_> = definitions
        .iter()
        .map(|definition| format!("## `{}`", coverage::section(definition)))
        .collect();
    assert_eq!(headings, expected);
    assert_eq!(
        page.lines().filter(|line| line.starts_with("| `")).count(),
        definitions
            .iter()
            .map(|definition| definition.properties.len())
            .sum::<usize>()
    );
    let examples: Vec<_> = page
        .split("```yaml\n")
        .skip(1)
        .map(|text| text.split_once("```\n").unwrap().0)
        .collect();
    assert_eq!(examples.len(), definitions.len());
    for definition in &definitions {
        if let RemoveDef::Call(target) = &definition.remove {
            assert!(page.contains(&format!(
                "Removing one from the project calls Roblox to remove it ({}), then drops it from state.",
                code(&target.op)
            )), "{}", definition.kind);
        }
    }
    for (definition, yaml) in definitions.iter().zip(examples) {
        // A kind that is only observed is never written: its example is a comment saying so.
        if definition.observed.is_some() {
            // One read on request also says how to ask for it.
            let on_request = definition.observed.as_ref().is_some_and(|o| o.on_request);
            let section = coverage::section(definition);
            let expected = if on_request {
                format!(
                    "# {section} is reported and never written: leave it out as a section.
# To have it read, name it in a list at the top of rollout.yml:
observe: [{section}]
"
                )
            } else {
                format!(
                    "# {section} is reported and never written: leave it out of rollout.yml.
"
                )
            };
            assert_eq!(yaml, expected);
            continue;
        }
        assert_example(definition, yaml);
        if definition.id_is_label() {
            let project = Project::from_yaml_str(&format!(
                "environments: {{ test: {{ universe: 1 }} }}\n{yaml}"
            ))
            .unwrap();
            let labels = project.sections[coverage::section(definition)]
                .as_object()
                .unwrap();
            assert!(
                !labels.contains_key("example"),
                "{}: {yaml}",
                definition.kind
            );
        }
    }
    let output = crate::run(&args(&["reference", "--check"])).unwrap();
    assert_eq!(output.exit_code, 0, "{}", output.text);
    assert_eq!(output.text, "docs/guide/reference.md is up to date");
}

#[test]
fn a_list_made_for_each_value_and_a_map_kept_as_a_list_say_so_in_the_reference() {
    let (page, _) = builtin_page().unwrap();
    let section = page
        .split("## `localizationEntries`")
        .nth(1)
        .unwrap()
        .split("\n## ")
        .next()
        .unwrap();
    // Import reads the tables the project names, since Roblox has no list of them.
    assert!(section.contains("Roblox lists these a table at a time and has no list of the tables, so `rollout import` reads the items of each table the project names, and of each one state's items are in."), "{section}");
    // Every other kind still says what it said of its list.
    assert!(
        !section.contains("`rollout import` can discover items of this kind."),
        "{section}"
    );
    assert!(page.contains("`rollout import` can discover items of this kind."));
    // The translations are a map kept as a list: a `null` takes one away, unlike a map merged into.
    assert!(section.contains("a map that Roblox keeps as a list: rollout sets the entries the project lists, leaves every other entry as Roblox has it, and takes away an entry the project sets to `null`"), "{section}");
    assert!(
        !section.contains("so an update cannot take an entry away"),
        "{section}"
    );
    assert!(page.contains("so an update cannot take an entry away"));
    // The table and the identifier are set at creation, and changing one replaces the entry.
    for name in ["table", "key", "context", "source"] {
        let row = section
            .lines()
            .find(|line| line.starts_with(&format!("| `{name}` |")))
            .unwrap_or_else(|| panic!("no row for {name}"));
        assert!(
            row.contains("set at creation only; changing it replaces the item"),
            "{row}"
        );
    }
    assert!(!section.contains("needs a cookie"), "{section}");
}

#[test]
fn a_homepage_thumbnail_is_made_by_an_upload_and_removed_by_a_delete_and_says_so_in_the_reference()
{
    let (page, _) = builtin_page().unwrap();
    let section = page
        .split("## `homepageThumbnails`")
        .nth(1)
        .unwrap()
        .split(
            "
## ",
        )
        .next()
        .unwrap();
    // The label is the project's own: the ID is Roblox's to give, and import names a thumbnail after the kind.
    assert!(
        section.contains(
            "The label is your choice. `rollout import` derives a label from `item` at `/assetId`"
        ),
        "{section}"
    );
    assert!(
        !section.contains("The label **is** the item's name or ID"),
        "{section}"
    );
    assert!(section.contains("rollout can create one."), "{section}");
    // Removal calls the delete, with its caution, and does not only forget the label.
    assert!(
        section.contains("Removing one from the project calls Roblox to remove it (`DELETE apis/thumbnail-personalization-api/v1/universes/{universeId}/thumbnails`), then drops it from state. Roblox's document does not say that a deleted thumbnail can be recovered"),
        "{section}"
    );
    assert!(!section.contains("only drops it from state"), "{section}");
    // The example names a file, and the row says it is set at creation and replaces the thumbnail.
    assert!(
        section.contains("    image: \"assets/example.png\""),
        "{section}"
    );
    let row = section
        .lines()
        .find(|line| line.starts_with("| `image` |"))
        .unwrap();
    assert!(
        row.contains("set at creation only; changing it replaces the item; in doubt:"),
        "{row}"
    );
    assert!(
        row.contains("the upload's status has no failed state"),
        "{row}"
    );
    for name in ["assetId", "moderation", "status", "personalizationStatus"] {
        let row = section
            .lines()
            .find(|line| line.starts_with(&format!("| `{name}` |")))
            .unwrap_or_else(|| panic!("no row for {name}"));
        assert!(row.contains("read-only"), "{row}");
    }
}

#[test]
fn a_property_in_doubt_has_its_sentence_in_the_notes() {
    let mut definition = Definition::from_yaml_str(LABELLED).unwrap();
    for (name, property) in &mut definition.properties {
        if name == "count" {
            property.doubt = Some("Roblox may refuse it.".to_owned());
        }
    }
    let page = render(&[definition], &[Comments::from_text(LABELLED)], &spec()).unwrap();
    assert!(page.contains(
        "| `count` | integer |  | `0` | set at creation only; in doubt: Roblox may refuse it. |\n"
    ));
    assert!(page.contains("| `name` | string |  | `\"\"` |  |\n"));
}

#[test]
fn a_caution_follows_the_doubt_in_the_notes_of_a_property() {
    let mut definition = Definition::from_yaml_str(LABELLED).unwrap();
    for (name, property) in &mut definition.properties {
        if name == "count" {
            property.doubt = Some("Roblox may refuse it.".to_owned());
            property.caution = Some("Roblox's document says it does more.".to_owned());
        }
        if name == "name" {
            property.caution = Some("Roblox's document says so.".to_owned());
        }
    }
    let page = render(&[definition], &[Comments::from_text(LABELLED)], &spec()).unwrap();
    assert!(page.contains(
        "| `count` | integer |  | `0` | set at creation only; in doubt: Roblox may refuse it.; caution: Roblox's document says it does more. |
"
    ));
    assert!(page.contains(
        "| `name` | string |  | `\"\"` | caution: Roblox's document says so. |
"
    ));
}

const REMOVABLE: &str = "# A removable item.
kind: item
section: items
label: { from: item:/name }
list: { op: GET apis/key, items: /items, id: /id }
update: { main: { op: GET apis/key, body: json } }
remove: { op: GET apis/key, body: none, caution: \"Roblox's document says this is permanent.\" }
properties:
  name: { type: string, read: item:/name, write: main:/name }
";

#[test]
fn a_removes_caution_follows_the_sentence_that_says_what_removing_does() {
    let definition = Definition::from_yaml_str(REMOVABLE).unwrap();
    let page = render(&[definition], &[Comments::from_text(REMOVABLE)], &spec()).unwrap();
    assert!(
        page.contains(
            "Removing one from the project calls Roblox to remove it (`GET apis/key`), then drops it from state. Roblox's document says this is permanent.
"
        ),
        "{page}"
    );
}

#[test]
fn a_read_only_enum_value_is_marked_in_the_values_column() {
    let text = "# An item.
kind: item
section: items
label: { from: item:/name }
list: { op: GET apis/key, items: /items, id: /id }
update: { main: { op: GET apis/key, body: json } }
properties:
  name: { type: string, read: item:/name }
  visibility:
    type: enum
    read: item:/visibility
    write: main:/visibility
    values:
      - { name: private }
      - { name: moderated, read-only: true }
";
    let definition = Definition::from_yaml_str(text).unwrap();
    let page = render(&[definition], &[Comments::from_text(text)], &spec()).unwrap();
    assert!(
        page.contains("| `visibility` | enum | `private`, `moderated` (read-only) |"),
        "{page}"
    );
}

#[test]
fn money_that_lists_values_says_which_values_spend() {
    // `money: [active]` guards a change to `active` and no other: the page says so, and not that
    // every change needs the flag (round 11, fix 5).
    let listed = CAMPAIGN.replace(
        "\nproperties:\n",
        "\nproperties:\n  status: { type: enum, read: main:/status, money: [active], write: main:/status, values: [{ name: active, wire: ACTIVE }, { name: paused, wire: PAUSED }] }\n",
    );
    let text = section_text(&listed);
    assert!(
        text.contains(
            "| `status` | enum | `active`, `paused` |  | spends money: a change to `active` needs `--allow-spending`, and a change to any other value does not |\n"
        ),
        "{text}"
    );
    // Two values are joined with `or`.
    let two = listed.replace("money: [active]", "money: [active, paused]");
    assert!(
        section_text(&two).contains("spends money: a change to `active` or `paused` needs `--allow-spending`, and a change to any other value does not"),
        "{}",
        section_text(&two)
    );
    // `money: true` keeps its words.
    let always = listed.replace("money: [active]", "money: true");
    assert!(
        section_text(&always).contains("| `status` | enum | `active`, `paused` |  | spends money: a change to it needs `--allow-spending` |\n"),
        "{}",
        section_text(&always)
    );
}

#[test]
fn a_value_that_chooses_a_call_that_goes_last_says_so_with_the_definitions_sentence() {
    // `status: active` chooses `resume`, which goes after every other call of the item; `paused`
    // chooses `stop`, which does not (round 14, fix 1). The page says so of the value that waits,
    // and says nothing of the one that does not.
    let waits = CAMPAIGN.replace(
        "update: { main: { op: GET apis/key, body: json } }\nproperties:\n",
        "update:\n  stop: { op: GET apis/key, body: json }\n  main: { op: GET apis/key, body: json }\n  resume: { op: GET apis/key, body: json, after-all: \"resuming first would spend on the old values\" }\nproperties:\n  status: { type: enum, read: main:/status, money: [active], write-when: { paused: 'stop:/status', active: 'resume:/status' }, values: [{ name: active, wire: ACTIVE }, { name: paused, wire: PAUSED }] }\n",
    );
    let text = section_text(&waits);
    assert!(
        text.contains(
            "| `status` | enum | `active`, `paused` |  | spends money: a change to `active` needs `--allow-spending`, and a change to any other value does not; a change to `active` is sent after every other change to the item, and only if each was made and is in effect: resuming first would spend on the old values |\n"
        ),
        "{text}"
    );
    // A kind with no call that goes last says nothing of the sort.
    let nothing = waits.replace(
        ", after-all: \"resuming first would spend on the old values\"",
        "",
    );
    assert!(
        !section_text(&nothing).contains("is sent after every other change"),
        "{}",
        section_text(&nothing)
    );
}

#[test]
fn a_value_that_chooses_a_call_sent_when_the_id_could_not_be_saved_says_so() {
    // `status: paused` chooses `stop`, which goes out even when the save of a new item's ID failed
    // (round 16, fix 1); `active` chooses `resume`, which does not. The page says so of the value
    // whose call goes out, and of it alone.
    let sent = CAMPAIGN.replace(
        "update: { main: { op: GET apis/key, body: json } }
properties:
",
        "update:
  stop: { op: GET apis/key, body: json, even-if-unsaved: true }
  main: { op: GET apis/key, body: json }
  resume: { op: GET apis/key, body: json, after-all: \"resuming first would spend on the old values\" }
properties:
  status: { type: enum, read: main:/status, money: [active], write-when: { paused: 'stop:/status', active: 'resume:/status' }, values: [{ name: active, wire: ACTIVE }, { name: paused, wire: PAUSED }] }
",
    );
    let text = section_text(&sent);
    assert!(
        text.contains(
            "a change to `paused` is still sent when the save of a new item's ID fails, before the run stops"
        ),
        "{text}"
    );
    assert!(
        !text.contains("a change to `active` is still sent"),
        "{text}"
    );
    // A property written to such a call says so too.
    let written = sent.replace(
        "write: [create:/name, main:/name]",
        "write: [create:/name, stop:/name]",
    );
    assert!(
        section_text(&written).contains("a change to it is still sent when the save of a new item's ID fails, before the run stops"),
        "{}",
        section_text(&written)
    );
    // A kind with no such call says nothing of the sort.
    let nothing = sent.replace(", even-if-unsaved: true", "");
    assert!(
        !section_text(&nothing).contains("is still sent when the save"),
        "{}",
        section_text(&nothing)
    );
}

const NEVER_DELETED: &str = "# A removable item that Roblox never deletes.
kind: item
section: items
label: { from: item:/name }
list: { op: GET apis/key, items: /items, id: /id }
update: { main: { op: GET apis/key, body: json } }
remove: { op: GET apis/key, body: none, caution: \"Roblox's document says this is permanent.\", not-found-is-not-gone: \"A 404 means the caller cannot manage it.\" }
properties:
  name: { type: string, read: item:/name, write: main:/name }
";

#[test]
fn a_removal_whose_404_is_not_gone_says_so_after_its_caution() {
    let definition = Definition::from_yaml_str(NEVER_DELETED).unwrap();
    let page = render(
        &[definition],
        &[Comments::from_text(NEVER_DELETED)],
        &spec(),
    )
    .unwrap();
    assert!(
        page.contains(
            "Removing one from the project calls Roblox to remove it (`GET apis/key`), then drops it from state. Roblox's document says this is permanent. A 404 answer is not taken as the item being gone: the removal fails, and the item stays in state. A 404 means the caller cannot manage it.
"
        ),
        "{page}"
    );
    // A removal that does not say so keeps the line it had.
    let plain = Definition::from_yaml_str(REMOVABLE).unwrap();
    let page = render(&[plain], &[Comments::from_text(REMOVABLE)], &spec()).unwrap();
    assert!(!page.contains("404"), "{page}");
}

const TEXTUAL: &str = "# A kind with lists of text.
kind: textual
section: textuals
label: { from: item:/name }
list: { op: GET apis/key, items: /items, id: /id }
update: { main: { op: GET apis/key, body: json } }
properties:
  name: { type: string, read: item:/name, write: main:/name }
  ids: { type: json, text-elements: true, read: item:/ids, write: main:/ids }
  more: { type: json, text-elements: true, add-only: true, read: item:/more, write: main:/more }
";

#[test]
fn a_list_of_text_says_that_a_whole_number_is_written_as_its_digits() {
    let text = section_text(TEXTUAL);
    assert!(
        text.contains(
            "| `ids` | json |  |  | a list of text: a whole number in it is written as its digits; a whole value: lists and maps are compared and written as one piece |
"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "| `more` | json |  |  | can only be added to: rollout adds the elements the project lists that Roblox lacks, and never removes one; a list of text: a whole number in it is written as its digits |
"
        ),
        "{text}"
    );
}

#[test]
fn a_property_the_list_filters_says_that_such_an_item_is_not_created() {
    let source = LABELLED.replace(
        "list: { op: GET apis/key, items: /items, id: /id }",
        "list: { op: GET apis/key, items: /items, id: /id, except: { /count: 7 } }",
    );
    let text = section_text(&source);
    // `count` reads the field the list tests; `name` does not.
    assert!(text.contains(
        "| `count` | integer |  | `0` | set at creation only; rollout does not create an item with a value the kind's list leaves out |\n"
    ), "{text}");
    assert!(
        text.contains("| `name` | string |  | `\"\"` |  |\n"),
        "{text}"
    );
}

#[test]
fn a_property_the_create_takes_in_a_parameter_is_written_and_in_the_example() {
    // It has no `write`, and the project sets it: the create puts its value in the call's path.
    let source = LABELLED
        .replace(
            "create: { op: GET apis/key, body: json, id: /id }",
            "create: { op: GET apis/key, params: { code: $property.count }, body: json, id: /id }",
        )
        .replace(
            "count: { type: integer, read: item:/count, write: create:/count, default: 0 }",
            "count: { type: integer, read: item:/count }",
        );
    let text = section_text(&source);
    assert!(text.contains("    count: 1\n"), "{text}");
    assert!(
        text.contains("| `count` | integer |  |  | set at creation only |\n"),
        "{text}"
    );
    assert!(!text.contains("read-only"), "{text}");
}

#[test]
fn a_kind_that_writes_only_in_one_state_says_which_and_why_and_a_kind_without_the_key_does_not() {
    let guarded = CAMPAIGN
        .replace(
            "update: { main: { op: GET apis/key, body: json } }
",
            "update: { main: { op: GET apis/key, body: json } }
only-when: { property: state, is: draft, text: Only a draft is written. }
",
        )
        .replace(
            "properties:
",
            "properties:
  state: { type: enum, read: main:/state, read-only: true, values: [{ name: draft, wire: DRAFT }, { name: running, wire: RUNNING }] }
",
        );
    let text = section_text(&guarded);
    assert!(
        text.contains("rollout updates or removes one only while `state` reads `draft`: an item in any other state, or one whose `state` cannot be read, is held and reported, and nothing is sent for it. Only a draft is written.
"),
        "{text}"
    );
    assert!(!section_text(CAMPAIGN).contains("only while"));
}

const RULED: &str = "# A kind with a rule and empty values.
kind: ruled
section: ruleds
label: { from: item:/name }
list: { op: GET apis/key, items: /items, id: /id }
update: { main: { op: GET apis/key, body: json } }
properties:
  name:
    type: string
    read: item:/name
    write: main:/name
    check: { first: [letters], only: [letters, digits, \"_\"], max-length: 100, text: \"A name starts with a letter.\" }
  days:
    type: integer
    read: item:/days
    write: main:/days
    check: { min: 14, max: 60, text: \"Between 14 and 60 days.\" }
  parts: { type: json, unset-is: [\"\", null], assigned: [meta/partId], read: item:/parts, write: main:/parts }
";

#[test]
fn a_rule_and_the_empty_values_roblox_adds_are_said_in_the_reference() {
    let text = section_text(RULED);
    assert!(
        text.contains("checked before it is sent: the first character is a letter; only letters, digits and `_`; at most 100 characters. A name starts with a letter."),
        "{text}"
    );
    assert!(
        text.contains(
            "checked before it is sent: at least 14; at most 60. Between 14 and 60 days."
        ),
        "{text}"
    );
    assert!(
        text.contains("a member you leave out is the same as one Roblox gives as `\"\"` or `null`"),
        "{text}"
    );
    assert!(
        text.contains("Roblox assigns `meta/partId` in each item: leave it out, and whatever value Roblox has is no change"),
        "{text}"
    );
}

#[test]
fn a_kind_with_several_conditions_and_a_gone_value_says_each_with_its_reason() {
    let guarded = CAMPAIGN
        .replace(
            "update: { main: { op: GET apis/key, body: json } }
",
            "update: { main: { op: GET apis/key, body: json } }
only-when:
  - { property: state, is: draft, text: Only a draft is written. }
  - { property: status, is: [ready, idle], unset-passes: true, text: Not while busy. }
gone-when: { property: state, is: deleted }
",
        )
        .replace(
            "properties:
",
            "properties:
  state: { type: enum, read: main:/state, read-only: true, values: [{ name: draft, wire: DRAFT }, { name: deleted, wire: DELETED }] }
  status: { type: enum, read: main:/status, read-only: true, omitted-when-unset: true, values: [{ name: ready, wire: READY }, { name: idle, wire: IDLE }, { name: busy, wire: BUSY }] }
",
        );
    let text = section_text(&guarded);
    assert!(
        text.contains("rollout updates or removes one only while `state` reads `draft`: an item that reads another value, or one whose `state` cannot be read, is held and reported, and nothing is sent for it. Only a draft is written.\n"),
        "{text}"
    );
    assert!(
        text.contains("rollout updates or removes one only while `status` reads `ready` or `idle` (or is not set): an item that reads another value, or one whose `status` cannot be read, is held and reported, and nothing is sent for it. Not while busy.\n"),
        "{text}"
    );
    assert!(
        text.contains("An item whose `state` reads `deleted`, or whose read answers 404, is gone: removing it only forgets it, and nothing is sent to Roblox.\n"),
        "{text}"
    );
}
