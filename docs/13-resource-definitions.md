# Resource definition format

This is the reference for the files under `resources/`. [05-resources.md](05-resources.md) explains why they exist; this file says exactly what goes in one.

Status: **Proposed**, written 2026-12-01. Reads (milestone M4) are implemented and checked live. Writes (milestone M5) are specified at the end and not yet implemented.

## Where definitions live

- One YAML file per resource kind in `resources/` at the repository root: `experience.yml`, `place.yml`, `pass.yml`, `product.yml`, `badge.yml`.
- They are compiled into the binary. A project can patch them later (M7).
- They are data. No Rust code names a Roblox endpoint or field.

## A complete example

```yaml
kind: badge
section: badges              # the key in rollout.yml. Omitted for a singleton.
parent: experience

label:
  from: main:/name           # import turns this into a label, e.g. "First Capture" -> firstCapture

list:
  op: GET badges/v1/universes/{universeId}/badges
  params: { universeId: $experience.id, limit: 100 }
  anonymous: true            # labelled cookie-only in the spec; answers without credentials
  items: /data
  id: /id
  page: { param: cursor, next: /nextPageCursor }

read:
  main:
    op: GET badges/v1/badges/{badgeId}
    params: { badgeId: $id }
    anonymous: true

properties:
  name:
    type: string
    read: main:/name
  description:
    type: string
    read: main:/description
    default: ""
  enabled:
    type: boolean
    read: main:/enabled
  icon:
    type: file
    read: main:/iconImageId
    extension: png
    import:
      - op: GET apis/asset-delivery-api/v1/assetId/{assetId}
        params: { assetId: $value }
        location: /location
      - op: GET thumbnails/v1/badges/icons
        params: { badgeIds: $id, size: 150x150, format: Png }
        location: /data/0/imageUrl
        lossy: true
```

## Top-level keys

| Key | Required | Meaning |
|---|---|---|
| `kind` | yes | The unique name of the resource kind. |
| `section` | unless `singleton` | The key in `rollout.yml` that holds a map from label to properties. |
| `singleton` | no | `true` when there is exactly one, with no label. The experience is the only one. |
| `parent` | no | The kind this one belongs to. Gives params access to `$parent.id`. |
| `label` | unless `singleton` | How import names an existing item. See "Labels". |
| `list` | unless `singleton` | How to find every existing item. |
| `context` | no | Values read once and used to address other calls. See "Context values". |
| `read` | unless every property reads from `item` | One or more named sources of live values. A kind Roblox can only list, with no call that reads one item, leaves `read` out and reads every property from `item`. |
| `properties` | yes | The properties, in the order they are written to `rollout.yml`. |
| `create`, `update`, `remove` | no | How the resource is written. See "Writes". |
| `order` | no | How the order of the kind's items is written. See "Order". |
| `id` | no | `label` when an item's Roblox ID is the name it has in the project. See "Items named by the project". `pieces` when the ID is made of several texts, each of which may hold a `/` or be empty, and is taken apart again by the calls on the item. See "An ID made of pieces". |
| `observed` | no | `{ sort, show, pages }`: the kind is reported and never written. See "A kind that is only observed". |
| `only-when` | no | `{ property, is, unset-passes, text }`, or a list of them that must all be met: an update or a removal of an item is made only while each property, read from Roblox, has one of the values `is` (a value or a list; a value that is not set passes with `unset-passes: true`). A hold is a note of the plan. See "A write that waits for the item's state". |
| `gone-when` | no | `{ property, is }`: a value that, read from Roblox, says the item is no longer on Roblox, as a 404 does; a removal of such an item only forgets it. See "An item that is gone". |
| `forget-when` | no | `{ property, is, text }`: a value that, read from Roblox, says an item is finished (`state` is `completed` or `cancelled`): Roblox keeps it, and a removal of it only forgets it, with nothing sent and no note a job stops on. See "An item that is finished". |
| `blocked-by` | no | `{ kind, repositories, running, uses, property, confirm-empty-after, call, draft, freed-by, kept, text, doubt }`: what Roblox refuses a whole write of an item for while another kind's item runs, and the partial call made instead; `kept` (optional) is what keeps the winner a finished item rolled out. See "A write that is refused while another item runs" and "A winner a completion rolled out". |
| `example-label` | no | For a kind named by the project: a label that is valid for it, such as `es` for a language or `156` for a translator. The generated reference uses it in the kind's example. It changes nothing rollout does. |

Unknown keys anywhere in a definition are an error, so a typo is caught. So are a `default` that does not fit its property's type, a `default` on a `file` property, and an empty list where one or more entries are needed.

## Sources

A source is one call whose response properties are read from.

```yaml
read:
  cloud:
    op: GET apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
  public:
    op: GET develop/v1/universes/{universeId}
    params: { universeId: $id }
```

| Key | Meaning |
|---|---|
| `op` | An operation ID from the spec. |
| `params` | Parameter name to value. See "Parameter values". |
| `anonymous` | `true` sends no credential, whatever the spec says. Use only where a live check showed the endpoint is public. |
| `optional` | `true` means a failure of this source (for example no cookie) makes its properties unknown, not the whole read. |
| `version-at` | A pointer to the field of the response that holds the version of what it describes, a whole number that never goes down. A response with one lower than a read of the same item earlier in the run, or with none after a read of it showed one, is not read: every property it gives is unknown, with a warning. A response with none, when the run has seen none for the item and source, is read as it is. See "A read whose version goes backwards". |
| `confirm-empty` | `{ at: [pointers], after: seconds }`: a response with nothing (absent, `null`, an empty map or an empty list) at every pointer is read once more `after` seconds later, whichever read it is, and the later read is the one used. A later read that cannot be read, or whose version went backwards, makes the read unreadable. A response with anything at any pointer is not delayed, and neither is a failure or a 404. See "A read that answers empty". |
| `absent-only-if` | `{ op, params, items }`: a 404 from this read is believed only when a second call agrees. When the read answers 404, `op` is called with `params`; the 404 stands when that call answers 404 or its response has no member at the pointer `items` (missing, `null` or empty). When the list has a member the 404 is wrong: the read is unreadable and the item is held. When the call cannot be read the item is held. Needs a `create` and a read that is not `optional`; not for a singleton. See "An item that is never gone". |

A source whose `params` do not use `$id` gives the same answer for every item of the kind. Within one plan, apply, import or check it is called once and its response is shared, and so is its failure. The read that confirms a write is still made afresh.

Two source names are built in:

- `item`: the item as it appeared in the `list` response. Use it when the list already returns everything, to avoid one call per item.
- Every name under `read`.

A source is only called when a property that will be read is bound to it.

`item` is reserved: a source under `read` cannot use that name, and `item` cannot be used in a definition with no `list`. A `read` with an empty pointer, such as `main:`, means the whole source.

## Context values

Some calls are addressed by a value that another call returns. An experience's icon is stored per language, so reading or uploading the icon needs the experience's source language first.

```yaml
read:
  language:
    op: GET gameinternationalization/v1/source-language/games/{gameId}
    params: { gameId: $id }
  icons:
    op: GET gameinternationalization/v1/game-icon/games/{gameId}
    params: { gameId: $id }
context:
  language: language:/languageCode
```

`context` maps a name to a read, written as a property's `read` is. The value is then available as `$context.<name>`:

- in the `params` of any other source, of `list`, of a write target and of an `import` entry;
- in `fixed`;
- in a selection step of a pointer (below).

Rules:

- The source a context value reads from is an ordinary entry under `read`. Its own `params` must not use `$context`: context values do not chain. In a kind with a `list`, they must not use `$id` either, so the value is the same for every item and is read once for the kind.
- The value must be text or a number. It is used as text.
- A context value that cannot be read (the source failed, the field is missing or null) takes everything that uses it with it, each with the reason: a source is failed, so its properties are unknown; a list cannot be listed; a write is not made, and its resource is reported as failed. Nothing is guessed.
- A context value is read at most once for a kind in a run, before anything is written. The plan carries the values it read, and the apply uses those for every call it makes; any the plan did not need are read before the first write. Each value is kept or lost on its own: one that failed is read again before the first write, and the ones that were read stay as the plan had them. If an apply changes the very property a context value reads, as changing the source language would, the calls that follow in that run still use the value read at the start.
- A context value cannot read from `item`: it would differ from one item to the next.
- `rollout check` and `rollout import` read a kind's context only when a read, the list or a label rule uses it. A value only a write uses, such as the key a secret is sealed to, is read by `plan` and `apply`.

## Selecting from an array

A pointer segment written `[name=value]` picks, from an array, the first element whose member `name` equals `value`. The value is a constant, `$context.<name>` or `$id`. Members are compared as text, exactly: `5` equals `"5"`, and case matters.

```yaml
properties:
  icon:
    type: file
    read: icons:/data/[languageCode=$context.language]/imageId
    omitted-when-unset: true
```

- A selection step may appear in a property's `read`, a `flags` member's read, a label rule, `list.items` and an `import` entry's `location`. It may not appear in a `write` or a `fixed` pointer, or in a context value's own read.
- When no element matches, the field is missing, as any other missing field is, and the reason a property is skipped for it says what was looked for: `no element of /data has id 4242`; a selection on a non-null value that is not an array is unknown, with a warning naming that value's pointer and saying an array was expected. An icon that was never uploaded for a language has no element, which is why the example says `omitted-when-unset`.
- `$id` is the item's own ID. Use it to pick the item's row from what a source returns for the whole experience: the automatic translation settings of every language come in one list, and a language reads its own with `translation:/data/[languageCode=$id]/isAutomaticTranslationEnabled`. It is allowed in a property's `read`, a `flags` member's read and an `import` entry's `location`; not in `list.items` or a label rule, where the item has no ID yet, not in an `import` entry's `url`, and not for a singleton. When no row matches, the field is missing, as for any selection: the setting is skipped as unreadable, and is not taken to be unset.
- A segment that begins with `[` is always a selection step. A member whose real name begins with `[` cannot be named.
- Everything else about pointers is RFC 6901, with two exceptions: the selection step above, and the segment `$id` below.

## Reading a member of a map

Status: **Proposed**, written 2026-12-02 (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

Roblox lists an experience's matchmaking assignments as a map keyed by place ID: `placeScoringConfigurations`, whose member `"4242"` is the scoring configuration place 4242 uses. A selection step picks an array element by a field it holds. A pointer segment written `$id` picks an object member by its key, and the key is the item's own ID.

```yaml
properties:
  scoringConfiguration:
    type: string
    read: assignments:/placeScoringConfigurations/$id/id
```

- **What it reads.** `/placeScoringConfigurations/$id/id` is the `id` of the member of `placeScoringConfigurations` whose key is this item's ID, compared exactly as text (case matters). The rest of the pointer goes on below that member, as any pointer does, and a pointer that ends at the segment reads the member itself.
- **A key of digits is a key.** Every other step of a pointer takes a segment of digits for a position in a list. The segment `$id` never does: it names a member of an object, whatever the ID looks like, which is how a place's ID, `4242`, can name one.
- **Where it may appear.** Where a selection step by `$id` may: in a property's `read` (and in each alternative of one), in a `flags` member's read, in the pointers of `scheduled` and `scheduled-at`, and in the pointer form of `omitted-when-unset` (below). Not in `list.groups`, `list.items` or `list.id`, a label rule, a `context` value, a write or `fixed` pointer, an `import` entry's `location` or `url` (a response is read there with the pointer as it is written), and not for a singleton. Loading refuses each, with its location: where the segment is not read it would name a member called `$id`, which no field of Roblox's is, so a pointer that holds one there is a mistake. A pointer has one `$id` segment at most. The one other place that reads it is `confirmed-by` of a `remove` call, in the answer to the call and with the item's ID ("A removal whose answer says whether it was made"). A segment that is only like it (`$ids`, `a$id`) is a member name as any other, and a member whose real name is exactly `$id` cannot be named, as one that begins with `[` cannot.
- **When the object has no such member.** The field is missing, as any missing field is: the property is unknown, with a warning that names the pointer (`/placeScoringConfigurations/$id/id`: the field to be in the response, found no such field), and the reason it is skipped says what was looked for: `no member of /placeScoringConfigurations is named 4242`. A map that is not there at all is a missing field too. A null map or a null member is a null: the field is not set. A map that is not an object (a list, text, a number) is unknown, with a warning that expected `object`.
- **`omitted-when-unset`.** `true` makes a missing field not set, a missing map included. The pointer form `omitted-when-unset: /placeScoringConfigurations/$id` names the one field Roblox leaves out, and so says only a place with no member is not set: the property is not set when the map is there, as an object, and has no member for this item. A map that is missing, or is not an object, and a member that is there without what is read below it, stay unknown. The segment may stand anywhere in the pointer (`/placeScoringConfigurations/$id/signalWeights/Age`). This is the form to use where the response lists only what is set.
- **With no ID.** An item that has no ID yet cannot be read by it: the property is unknown, and the reason is `` `$id` is not known: the item has no ID yet ``.
- **A warning names the member.** A value below the member that cannot be used is reported at its whole pointer, with the member's key in place of the segment: `/placeScoringConfigurations/4242/id`.
- **The contract.** The field before the segment is typed as an object in the response schema (`unknown-pointer`: `` names a member of `/x` by `$id`, which the response of `op` types array, not an object ``), and what follows is checked in the schema of the object's members where the spec describes them (`additionalProperties`), which the flattened list of a response's fields leaves out (`unknown-pointer`, as for any pointer). The pointer of `omitted-when-unset` must still be the start of every pointer the property reads (`bad-read`).

## `list`

| Key | Meaning |
|---|---|
| `op`, `params`, `anonymous` | As for a source. |
| `items` | Pointer to the array of items in the response. A missing array means no items, and proves nothing of any item ("A list in groups"). With `groups`, a pointer inside one group. With `$key` in `id`, the object whose members are the items. |
| `groups` | Optional. Pointer to the array of groups, when the response holds its items inside groups. See "A list in groups". |
| `keep` | Optional, and only with `groups`. A map from a name to a pointer inside the group: each item keeps that field of its group, as a member of the name. Or `$key`, when `items` names an object: the item keeps the key of the member it is. See "A list in groups". |
| `id` | Pointer, within one item, to its Roblox ID. Or `$key`, when `items` names an object: the key of each member is its ID. Or a list of two or more of those, joined by `/`: an ID made of several pieces. See "A list over a map's members". |
| `page` | Optional. `param` is the request parameter that carries the cursor; `next` is the pointer to the next cursor in the response. A list ends at a missing, null or empty cursor. It also ends at a cursor that was already used or returned in this read, but only when two things are true: the page that brought it lists nothing that was not already listed, and the pages read since that cursor was first followed include one with no rows (a page with no list field counts, since Roblox leaves an empty list out). That is a list that has come round through its end. Roblox's list of secrets does this (seen live on 2026-12-01): with one secret, the secret and a cursor, then an empty page and another cursor, then the first page again; with none, every page is empty and has the same cursor. A server that ignores the cursor and answers with the first page again comes round with no empty page on the way: what is on the pages it never gives is not known, so that list fails (`the page cursor came back with nothing new and the list never reached an empty page; it does not end`), as does a list whose cursor comes back with rows not listed before (`the page cursor came back with rows not listed before; the list does not end`). An unreadable list is safe, and a short one called whole is not. A page that lists nothing new with a cursor not seen before is followed. A row is the row already listed when it has the same ID and the same values at the list's `where` and `except` pointers, which are what tell two rows with one ID apart (a user and a group among the translators): it is listed once, as first read, even if some other field of it changed between two pages of one read. A row with no usable ID is compared whole. A cursor that is there and is not text fails the list too (`could not list <kind>: the next-page cursor could not be read (<what was found>)`): ending there would call a short list whole. No list is followed for more than 1,000 pages. There is no per-list key for any of this, and `last` under `page` is an unknown key. `rollout check` lists through the same pager. A list that has no cursor has one of two other forms: `page: { offset: Skip, size: MaxPageSize, total: /total }`, see "A list that pages by offset", or `page: { size: MaxPageSize }`, one call, see "A list that is one page". |
| `scope` | Optional. `{ param, property }`: the list is made once for each value of a property of the kind, with the value in the request parameter `param`, and each item keeps the value as a member named like the property. For a kind whose list needs a value that Roblox gives no list of (a localization table's ID), the project names the values. `of-parent: true` makes the values the IDs state binds under the parent kind instead (an asset's versions). See "A list made for each value" and "A list made for each item of the parent". |
| `where` | Optional. A map from pointer to value. Only items whose field at each pointer equals the value, compared as text, are items of this kind. Use it when one list mixes kinds, as the experience's media list mixes images and videos. A missing field does not match. A value may be `$context.<name>`. |
| `except` | Optional. A map from pointer to value, written as `where` is. An item whose field at any of these pointers equals the value, compared as text, is not an item of this kind. A missing or null field does not match, so the item stays. A value may be `$context.<name>`: Roblox lists an experience's source language among its translations, and `except: { /languageCode: $context.language }` leaves it out. When a context value a filter uses cannot be read, the list fails with the reason: no item is taken to be there or not there. |
| `confirm-empty` | Optional. `{ at: [the items pointer], after: seconds }`: a list that yields no item is read again `after` seconds later, where a survey of the kind (a config's `blocked-by`) needs a finished item's winner to be seen and rollout's state holds an item of the kind; the later list is the one used. `at` must be the list's `items` pointer. See "A read that answers empty". |

### A list in groups

Status: **Proposed**, written 2026-12-02 (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

Roblox lists an experience's thumbnails by language: the response is a list of languages, each holding its own list of thumbnails, and a thumbnail does not say its language, the group around it does. `groups` says where the groups are, `items` then says where the items are inside one group, and `keep` says which fields of its group an item keeps.

```yaml
list:
  op: GET gameinternationalization/v1/game-thumbnails/games/{gameId}/images
  params: { gameId: $experience.id }
  groups: /data                       # one element for each language
  items: /mediaAssets                 # inside each group
  keep: { language: /languageCode }   # each item keeps its group's language
  id: /mediaAssetId
  except: { /language: $context.language }
```

- **The items are the elements of every group's list.** They come group after group in the order the response gives them, each as Roblox gave it with one member added for each entry of `keep`: the name is the member's name, and its value is what is at the pointer inside the group (a null stays null; a group with no such field gives its items no such member, and a property that reads it is unknown, with a warning, as for any field that is not there). Nothing else of the group is kept, and nor is its list of items. An item that is not an object keeps nothing. Without `groups`, `items` is the pointer to the array of items in the response, as it always was.
- **A kept member is a field of the item.** `id`, `where`, `except`, the `label` rules and a property's `read: item:/language` read it as any other field, and so does an `import` entry's `url`. A group's own field is kept by its pointer inside the group; the key of a member is kept with `$key` ("A list over a map's members"). `groups` and `items` may select (`[name=value]`), as `items` does, and may not select by `$id`. With `groups`, `items` names a field of the group: an empty pointer would make the group the item.
- **A group is left out by leaving out its items.** `where` and `except` test a kept member, so `except: { /language: $context.language }` leaves out the source language. The items of a group that is left out are still among the rows Roblox returned, as any row left out is, so the list shows an item gone only when no group has it.
- **An item is in one group.** An ID that two groups of the list both hold, among the items the kind keeps, fails the list: ``the ID `2` is listed in two groups of the response, and an item's ID must belong to one group: rollout cannot tell which one this item is in``. The call that follows would name the wrong group. An ID that a left-out group shares with a kept one is no clash. Rows are told apart by their ID, the fields `where` and `except` test, and what they keep, so a page that comes round again is still listed once. The spec does not say that the IDs of Roblox's thumbnails are unique across languages.
- **A group with no list of items** has no items, and proves nothing of any item, as a page with no list field proves nothing: Roblox leaves an empty list out. A group whose `items` is there and is not a list, and a group that is not an object (null included), fail the list, with the group's position (`group 2 of the response is not an object (it is null)`): a list cannot be partial.
- **What a list that proves nothing is not allowed to say.** The items found are those of the parts of the response that were there, so an item that is not among them may be in the part that was not: a group without its list of items, a page without its list field. The plan makes no create for an item of a kind named by the project that such a list does not show, and skips it instead, with the reason and the missing field (``could not tell whether signals.skill exists: group 1 of the response has no `/customSignals`, and a list with its items missing proves nothing of an item it does not show``), and warns once for the kind that the response lacked its list there. An item the list does show is read as it always was. **A bound item** (a label that state binds to an ID) that the list does not show is told the same way: the plan skips it with one entry named `(list)`, `could not tell whether customSignals.casual exists: group 1 of the response has no `/customSignals`, and a list with its items missing proves nothing of an item it does not show`, in place of the words for an item that is gone (`Roblox's list no longer has it`, said for each of its properties), and warns once for the kind; apply sends nothing for it and neither forgets nor removes it. What the project sets that is read from a source of its own, in a kind that also reads from its list, is planned as it was, and what is read from the list says why it cannot be. A removal says nothing for a list that was not read in full either (see "A property's value in a parameter"), and a complete list, an empty one included, is as it was: an item it does not show is not there.
- **Pages.** A page's groups are read in order, and their items follow those of the page before. The cursor is read from the response, not from a group.
- **The contract.** `groups`, `items` (inside a group) and every pointer of `keep` (inside a group) are in the response schema (`unknown-pointer` at `list.groups`, `list.items` and `list.keep.<name>`). Every pointer into an item (`id`, `where`, `except`, every property's `read: item:/...`, the label) is checked in an item that has the kept names as fields, with the type of the group field each keeps. A kept name that is a field of the item already would hide it, and is a problem (`bad-list` at `list.keep.<name>`). `keep` without `groups` is an error when the definition is loaded, as is a kept name that is not letters, digits, `_` and `-` starting with a letter, and a pointer that is not a field of the group.
- **A call into a group this environment does not list is held (round 27).** For a kind whose calls name the group in their paths (`group_places`: a piece of the ID the create makes that the list keeps from its group, which the create names in its parameters; a custom signal's `scoringConfiguration`), a create, an update, a replacement or a removal whose group is not among the groups the experience's own list returned is held, whatever state binds: a project shared by several environments names one environment's configuration in a shared label (`cfg-prod-casual`), and staging's run would otherwise call `POST .../scoring-configuration/cfg-prod-casual/signals` with staging's credentials, and bind production's ID. The group is the project's value for a create and a replacement (and the old item's, from its ID, for a replacement, an update and a removal), compared without case; the groups are every group the list returned, one with no items included (`Listing.groups`). Nothing is sent, the resource's action is `none`, and it skips with `(<property>)`: ``customSignals.casual names scoringConfiguration `cfg-prod-casual`, which is not one of this experience's (this experience's list has cfg-stage-ranked, cfg-stage-casual), so nothing is sent to it from here ... This environment needs its own value for scoringConfiguration: give it as an override, with environments.<environment>.overrides.customSignals.casual.scoringConfiguration set to one of this experience's, or take the label out of this environment's project``. A list that cannot tell (it failed, or its response lacked its list of groups) holds nothing here; the plan's own "could not tell" says so. A removal of an item in a group the list lacks is held too, since Roblox lists the group's items with it and the item is gone or never was this environment's: forget it with `rollout state unbind <address>`. **The advice depends on whose binding it is (round 28).** When the group that is not listed is the old item's (a removal, or an update or a replacement of an item bound to another environment's group), an override cannot help: for a removal the label is already out of the project, and for an update the binding stays whatever the project says. The skip then says ``<address> is bound to an item of that scoringConfiguration, which is another environment's: forget the binding with rollout state unbind <address>, and the next plan judges the label again``, and the next plan holds a create into a group this environment lacks with the override advice. The override advice stays for a create and for a replacement whose new value is the one not listed. The import's `(label)` note for an item it gives no shared label (more than one could take it) says what the next plan then does: for such a kind, that it holds the create of each label that stays unbound, whose group this environment does not list, and says to give the label its own group as an override; for another kind, that it creates each such label from the project's values, in the place the project names for it. Not run against Roblox.

### A list over a map's members

Status: **Proposed**, written 2026-12-02 and changed the same day, after the fifteenth reading (see [11-decisions.md](11-decisions.md)). The key as an ID was run against Roblox that day; the ID joined from a configuration's ID and a name has not been.

Roblox returns a scoring configuration's custom signals as a map keyed by the signal's name: `customSignals`, whose member `"skill"` is the signal called skill. A signal is addressed by its configuration and its name, and the document does not say that a name is unique across configurations, so the name alone is not an ID: the ID is the configuration's ID and the name, joined. `$key` stands for the key of the member in `id`, and `keep` can keep it as a field:

```yaml
list:
  op: GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}
  params: { universeId: $experience.id }
  groups: /scoringConfigurations                           # one element for each configuration
  items: /customSignals                                    # a map, inside each group
  keep: { scoringConfiguration: /id, signalName: $key }    # each signal keeps its configuration's ID and its name
  id: [/scoringConfiguration, $key]                        # its ID is the two, joined by `/`
```

- **The items are the members, in the order of the response,** each as Roblox gave it, with the members `keep` adds in a list in groups. An item is the member's value: the key is no field of it unless `keep` keeps it (`signalName: $key` makes it the field `/signalName`, as text). A member that is not an object is an item too, and keeps nothing. The items are the members of an object exactly when `id` uses `$key`; without it, `items` is the array it always was.
- **An ID of several pieces.** `id` written as a list (two or more pieces) is made of its pieces in order, joined by `/`: each piece is a pointer into the item (a kept member included) or `$key`, and `$key` is one piece at most. `[/scoringConfiguration, $key]` gives `cfg-1/skill`. A piece is usable when it has some text (a string that is not empty or only white space, or a whole number), as a single `id` pointer is. A row with a piece that is not usable is a row with no usable ID, as an element of an array can be: it is skipped, with a warning, and a list asked whether an item is gone cannot say it is. Two different sets of pieces can join to one text (a name that holds `/`, beside an ID that holds one too), and rollout cannot tell them apart: that is one ID in two places, which "In groups, an ID belongs to one group" fails, so that nothing is sent for such a list. Roblox's configuration IDs are not known to hold a `/`.
- **The key is a piece.** A key is usable when it has some text (not empty, not only white space). `$key` is the whole of `id` or one piece of it, and is no expression anywhere else (not in `items`, a filter's pointer or a property's `read`): the member's own fields are read from `item`, and its key is read from the field `keep` gives it. `keep: { name: $key }` is refused unless `id` uses `$key`, at `list.keep.<name>`: the items would be elements of an array, which have no key to keep.
- **`where` and `except` test the member's fields,** as they test an element's.
- **When the map is not there.** A page, or a group, with no map, or a null one, has no items and proves nothing of any item, as an array that is not there does (Roblox leaves an empty list out). An empty map is a whole list of no items. A value that is not an object fails the list (`/scoringConfiguration/customSignals in the response is not a map`, and, in a group, `in group 2 of the response`).
- **In groups, an ID belongs to one group.** The rule of a list in groups holds for the ID the pieces make: the same ID in two groups fails the list, since a call that names the item names its group as well, and rollout could not tell which is meant. With the configuration's ID in the ID, two configurations that both hold a signal called `skill` are two IDs and no clash (`cfg-0/skill` and `cfg-1/skill`); the rule is for one ID that two different rows both make (the pieces of two rows that join to one text). A group listed twice, with the same pieces, is the row already listed, as it is for any list (a row is the row already listed when it has the same ID and the same values at what the list tells rows apart by, and what it keeps).
- **The contract.** `items` is typed as an object where the spec types it, and `$key` in `id` with anything else there is a problem (`bad-list` at `list.id`: `` `$key` in `id` lists the members of an object, and `/x` is array in the response of `op` ``); an object at `items` with no `$key` in `id` is one too (`bad-list` at `list.items`: its members are the items only when `id` uses `$key`). Each pointer piece of `id` is checked in an item that has the kept names as fields (`unknown-pointer` at `list.id[<i>]`, or `list.id` for a single pointer), and a kept key is a field of type text (`bad-list` at `list.keep.<name>` when the item has a field of that name already, which a kept member would hide). Every pointer into an item (a property's read, a label, `where`, `except`, a kept member) is checked in the schema of the object's members where the spec describes them (`unknown-pointer`), which the flattened list of a response's fields leaves out.

### A create the list would not show

Status: **Proposed**, written 2026-12-02 (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

`where` and `except` say which of Roblox's items are items of the kind. An item the project describes that would not be one is an item rollout could never find again: the list would not have it, and every run would create it afresh. The experience's source language is the case at hand: Roblox lists it among the languages, and its thumbnails are another kind's, which Roblox refuses every write for.

When the project sets a property whose `read` is the field that one of them tests (`read: item:/language` beside `except: { /language: $context.language }`), the property is held to it:

- **A create or a replacement whose value the list leaves out is not made.** Under `except` the value is the one the list leaves out; under `where` it is any other than the one it keeps. The plan skips the create, under the property: ``language is en, which the list of this kind leaves out (except /language: the context value `language`, en), so the localizedThumbnail would never be listed and every run would create it again: set localizedThumbnails.hero.language to another value``. A replacement is skipped whole, and its old item is kept. Apply does not send it either, from the context the plan carried. The values are compared as the list's own filters compare them, as text, an enum by its wire value.
- **A context value the filter needs, and cannot be read,** holds the create too, with the reason: ``could not tell whether the list would show it: context value `language` could not be read: HTTP 403``. Nothing is guessed. The context is read only when the project sets such a property.
- **What is not judged.** A property the project does not set, one that reads another field, and an item that exists (it came from the list). None of the other built-in kinds has a property that reads a field its `where` or `except` tests, so none is held by this; a project that names the source language under `languages`, `translations` or `icons` is still planned as a create on every run, since the label of those is their ID and no property reads the field.

### A create the list shows under another ID

Status: **Proposed**, written 2026-12-02 after the fifteenth reading (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

A create's `id` is a pointer to the new item's ID in the answer. The create of a custom signal answers with the whole scoring configuration, which does not say which signal is the new one, and the signal's ID is made of two values the project sets (the configuration's ID and the name), the pieces the list's `id` is made of. A create may say so:

```yaml
create:
  op: POST apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}/signals
  params: { scoringConfigurationId: $property.scoringConfiguration }
  body: json
  id: [$property.scoringConfiguration, $property.name]
```

- **What it is.** `id` written as `$property.<name>` expressions (one written alone, or a list) makes the new item's ID of the project's values of those properties, as a parameter takes them (`$property.<name>` in `params`), joined by `/` in the order written. The answer is not read for an ID, and the ID is the one the list will give the item: apply binds it, reads the item by it to confirm, and calls the item by it afterwards.
- **The project must set every piece.** A create without one is a skip, under the property: `a customSignal cannot be created without it: the new item's ID is made of it; set customSignals.skill.name` (the reason for a property that is in a parameter says `Roblox's call takes it in a parameter` instead; a property that is both says that). Apply checks again. A replacement, which makes a new item, needs every piece too.
- **The ID an item has is the ID one label stands for.** A create whose ID is one that another label of the section is bound to is not bound a second time ("Creates that were started" under "What `apply` does with them"): the item is already managed under that label.
- **The contract.** Each piece is a property of the kind (`unknown-property` at `create.id[<i>]`) that the project can set and a parameter can take (`bad-expression`, as for `$property.<name>` in a create's `params`), and that `create` carries: written to it, or named in one of its parameters (`bad-id`: ``` `name` is not written to `create`, so the new item's ID would be made of a value the create does not send ```). With a `list`, the pieces are the pieces of its `id`, in number and in order, each the property that reads the field the list's piece is (`bad-id` at `create.id`, or `create.id[<i>]`): `id: [$property.scoringConfiguration, $property.name]` against `id: [/scoringConfiguration, $key]` with `keep: { signalName: $key }`, where `scoringConfiguration` reads `item:/scoringConfiguration` and `name` reads `item:/signalName`, so that the ID the create records is the ID the list gives. **Loading checks this part too** (the number of pieces, a key the list keeps, and the property each place names, an unknown one included), patch files applied, and refuses a definition that does not agree, at the same place and with the same reason: only the contract check said so before, which `plan` and `apply` do not run, so a project patch that changed one side (the list's `id` back to the key alone, a property that reads another field) loaded, and every create bound an ID the list never gives. The contract check says the same of a definition built another way. A kind with `id: label` has no such `id` (`bad-id`), and an update target and a `remove` call have none (loading refuses it, at `update.<target>.id` and at `remove.id`). A pointer and expressions are not mixed in one `id`.

### A create whose ID the plan looks up

Status: **Proposed**, written 2026-12-02 after the sixteenth reading's finding 2 and the live probe P5 (see [11-decisions.md](11-decisions.md)). Roblox's refusal was seen live; the plan's look-up has not been run against Roblox.

A create whose `id` is made of the project's values (above) has the new item's ID before anything is sent: `cfg-0/skill` for the signal `skill` of the configuration `cfg-0`. The plan looks that ID up, for a create and for the create a replacement makes, and plans none for an ID that is not free. Seen live (P5), Roblox refuses a create under a name the configuration already has (`HTTP 400: Key already exists in map (Parameter 'key')`) and changes nothing, so a create sent for an ID that is taken only fails, after the fact. The cases, in this order, each a skip with the name `(create)` unless said:

- **Another label of the section holds the ID in state.** A label the plan removes or replaces holds it too. Nothing is created or replaced, and the skip names that label: `customSignals.first holds the ID cfg-0/skill, which this label would make from its scoringConfiguration and name, and two labels cannot stand for one customSignal, so nothing is created. If this label is customSignals.first under a new name, move the binding with rollout state mv customSignals.first customSignals.second and take customSignals.first out of rollout.yml; otherwise take one of the two labels out of rollout.yml, or change the scoringConfiguration or the name of one of them.` When the holder has left the project, so that this plan removes it, the skip says so and gives the move first and a second apply after it (a rename in `rollout.yml` alone is a removal and a create). For a replacement it says that the label is not replaced and the item it is bound to stays, and gives no move, which a bound label cannot take.
- **Two labels of the project make the ID.** Neither is created or replaced, and each skip names them all: `customSignals.first and customSignals.second make the same ID, cfg-0/skill, from their scoringConfiguration and name, and two labels cannot stand for one customSignal, so nothing is created or replaced for either. Take one of the two labels out of rollout.yml, or change the scoringConfiguration or the name of one of them.`
- **The kind's list shows the ID and no label holds it.** Roblox has the item already, made by hand or by another project: `Roblox has the customSignal cfg-0/skill already and no label stands for it, so nothing is created: adopt it with rollout state bind customSignals.casual cfg-0/skill, or change what makes the ID (the scoringConfiguration and the name) to make another one.` For a replacement, whose label is bound, the command carries `--force`, and a second command records the item the label is bound to as one no label stands for, so that the next apply removes it and the replacement is finished (`rollout state bind customSignals.casual~old <old ID>`; leave it out to keep that item on Roblox, unmanaged: "A replacement removes the old item once the new one is listed"). Nothing is adopted by the plan or by apply: a label is bound only by `rollout import` or by `rollout state bind`, as for every kind whose ID comes from state.
- **The list cannot tell.** It failed, or its response lacked its list of items (a page, or a group of a list in groups: "A list in groups"): nothing says the item is not there, so no create is planned, as for a kind named by the project. The skip is named `(list)`: `could not tell whether the customSignal cfg-0/skill exists: <why>`, and a gap is warned of once for the kind. A list with a gap that still shows the ID says Roblox has it: the item is there.
- **A replacement onto its own ID.** A replacement whose new values give the ID its own label is bound to (a patch file marks a property that is not part of the ID `recreate`) is skipped: it would make a second item under one ID.

A skip is no change (`rollout plan --detailed-exitcode` does not count it), and a replacement that is skipped is skipped whole: its old item stays. An ID that is free is a create, as it was. The plan reads the kind's list once, shared with every other read of the kind in the plan, and only when a label would create or replace; a kind with no `list` is looked up in state and in the project alone.

**The check at apply stays.** A create answered with an ID that another label of the section is bound to still binds nothing and fails the resource ("Creates that were started" under "What `apply` does with them"): a plan cannot see a binding made after it.

### An ID made of pieces

Status: **Proposed**, written 2026-12-03 (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

An entry of a localization table is identified by its table and the three texts of its identifier: key, context and source. Any of them may hold a `/`, and any may be empty (an entry the game scraped has no key, and most entries have no context). Joined by `/` as they are, two entries could make one ID (`a/b` and `c`, against `a` and `b/c`), which a list in groups fails and any other list would take for one row, and an empty text is a piece that "A list over a map's members" calls unusable. A kind says `id: pieces`, and its ID is made so that neither happens:

```yaml
kind: localizationEntry
id: pieces
list:
  id: [/table, /identifier/key, /identifier/context, /identifier/source]
create:
  id: [$property.table, $property.key, $property.context, $property.source]
update:
  main:
    params: { tableId: $id.0 }
    fixed:
      /entries/0/identifier/key: $id.1
      /entries/0/identifier/context: $id.2
      /entries/0/identifier/source: $id.3
```

- **The ID.** The pieces of the list's `id` (two or more, each a pointer into the item, a kept member included, or `$key`), in order, each written with `%` as `%25` and `/` as `%2F`, joined by `/`. `T/a%2Fb/c` is the entry of table `T` with the key `a/b` and the context `c`. Two different sets of pieces never make one ID, and an ID is taken apart again by splitting it at each `/` and writing `%25` as `%` and `%2F` as `/`. A `%` that does not begin either is itself, so an ID typed by hand with a stray `%` still gives its piece. A kind that does not say `id: pieces` joins its pieces as they are, and keeps what "A list over a map's members" says of two sets that make one text.
- **An empty piece is a piece.** With `id: pieces` a piece is any text, the empty text and a text of white space included (`T/k//s` has an empty third piece), and so is the key of a member. A pointer's field that is null, or missing from an object that is there, is the empty text: Roblox leaves out what an entry has none of. A field whose parent is missing, or is not an object (a row with no `identifier`), is no piece: the row has no usable ID, and the list cannot be read in full (see "A list in groups"). A field that is there and is neither text nor a whole number is no piece either, with a warning that names the pointer. A whole number is its digits.
- **A create's pieces.** `create.id` names the properties, as before ("A create the list shows under another ID"), and the project must set each. With `id: pieces`, a piece the project leaves out whose property has a `default` is that default: an entry with no context has an empty one. The plan, the look-up of the new ID and the call take the default, and the create's body carries that default too: an update and a removal name the item by every piece of its ID, an empty one as `""`, so a create names it by every piece as well, and the three calls name one item alike. A property the create takes in a parameter (the table) is still the project's to set, whatever its default. The contract check allows a default on a property that is a piece of the ID and nothing else.
- **A create that names no piece of the identifier is a skip.** The scope (the table) says where an item is and not which one it is. A create whose every other piece is empty or left out would make an item with no identifier, which Roblox may take for nothing, and its ID (`T///`) is one no item has. The plan skips it, and so a replacement to such a value: ``a localizationEntry with none of key, context or source set has no identifier, so nothing is created for it: set at least one of localizationEntries.seed.key, localizationEntries.seed.context or localizationEntries.seed.source``. Nothing is sent.
- **`$id.<n>`.** In the `params` and the `fixed` of an update target and of `remove`, the n-th piece of the item's ID, counted from 0 and taken apart as above, as text. A call on an item that exists is then built from the ID alone (a removal reads the item's table first, to see that the list shows the ID: see below), and not from a `$property.<name>`, which reads the item afresh, would list the whole table for each call. If the ID has fewer pieces (a binding made by hand), the call is not made and the resource fails with the reason, `the ID `lonely` has 1 piece and `$id.1` needs at least 2 (parameter `x`)`. An ID with more pieces than the list's `id` has is as much a problem: a `/` left unescaped in a part makes more pieces, and `$id.1` to `$id.3` then name another item. The number of pieces must be the list's: a plan holds such an item, with a skip that says ``the ID `T/menu/play//Play` has 5 pieces, and the ID of a localizationEntry has 4: a `/` inside a part is written `%2F`, and an ID with another number of pieces would name another item``, and gives the commands that bind or forget it (`rollout state bind <address> <id> --force`, `rollout state unbind <address>`); an apply checks it again before it sends anything. A removal that would have been planned is held the same way. `$id.<n>` is refused where there is no item yet (in a create, a source, the list, a follow-up call: ``` `$id.<n>` is only allowed in the `params` and `fixed` of a call on an existing item: an update target and `remove` ```), and so is `$id.` followed by anything but digits, a sign, or a leading zero (`$id.01`).
- **Loading refuses what would not work.** `id: pieces` needs a `list` whose `id` has two or more pieces (`list.id`, or `id` for a kind with no list), a `create` whose `id` is made of properties (`create.id`), and is not for a singleton (`id`). A `$id.<n>` in a kind without `id: pieces` is refused at the expression, and so is one beyond the ID's pieces (`` `$id.4` is the piece at position 4, and the ID has 4 pieces (the first is `$id.0`) ``), and one in a create. The contract check says the same of a definition built another way (`bad-id`, and `bad-expression` at the call), and checks a `$id.<n>` in a `fixed` against the request schema as it checks `$id`: a field typed as an integer needs `type: integer`.
- **A label import never takes for another item.** `rollout import` names a found item after its key and gives it a label the project and state do not already use. For a kind whose create makes the item's ID from the project's values, a label of the project that state does not bind is another item's, or the stand-in that names a table (`seed`): import gives a found item such a label only when the label's values make the found item's ID, and then it is the label the item gets, whatever its key would have suggested. Any other found item is given a new label (`seed2`, `play2`), as for a label state holds. So taking the stand-in out of the file, as the guide says, removes nothing that exists, and a label that names an entry still to be made is not bound to another entry, which the next plan would replace. A custom signal is such a kind (its ID is its configuration's and its name), and the rule is the same for it. A kind whose create does not say its ID so is labelled as it was.
- **Import names an item by its file only where the service serves the bytes that were uploaded (round 30; not for a homepage thumbnail, round 31).** For a kind whose `create` has an `identity` (a file the item is made from), a found item that state gives no label takes, before the label rule above, the label of the project in its section that state does not bind and whose file property names a file in the project with the same bytes as the file Roblox serves for the item (downloaded once for the item, and kept for its own import, so no image is fetched twice); the project's own file is then recorded. **Roblox re-encodes a homepage thumbnail's image** (asset delivery gave a 1024 by 576 palette PNG, 166 bytes, for a 1920 by 1080 RGB PNG of 7,765 bytes, seen on the sandbox on 2026-12-04), so for an image the person supplied the bytes never match: the rule finds nothing (it still finds a file that an earlier import downloaded, whose bytes are what Roblox serves: after state is lost, or in a second environment, such a label is bound to its thumbnail), and neither the guide nor any other document may promise it for one. It stays for a kind whose service serves what was uploaded. An item no label's file holds is named by the label rule (`homepageThumbnail`, `homepageThumbnail2`), and rollout never binds a found item to a label by guess. **What import says instead (round 31):** for each label of the project, in a section of such a kind in which this import bound an item under a label of its own, that names a file and that state does not bind, import adds a note at the label's address and its file property (`<address>.image: no item is bound to this label, so the next plan uploads its file as a new item. Import does not choose an item for it: Roblox re-encodes an image it is given ...`). It names what the next plan does (an upload, and for a replacement the deletion of nothing until the new item is approved), why import did not choose, and the commands that adopt an item without uploading: `rollout state mv <section>.<the label import gave the item> <address>`, then `rollout state bind <address> <ID> --file-is-current`, and the label import wrote taken out of `rollout.yml` (with one item found, the commands are given whole; with several, the items are listed and the commands have placeholders). No note is made for a label that is bound, that names no file, or when this import bound no item of the section under a label of its own (there is nothing to adopt). The skip import gives for the record of a replacement that waits (the item is recorded as `<label>~old=<new ID>` and left out of `rollout.yml`) says what each kind waits for: for a kind with `replace-after-listed`, "once the list shows the new item", and with `approved-when`, "once the list shows the item the label is bound to approved by Roblox's review"; for an entry in a table, "once the table lists the new entry".
- **In a second environment, the shared label is each environment's, and an import never guesses** (round 26, **Proposed**). An additional import (`rollout import --env <name>` into a project that describes another environment, which is every import of a project with two environments, the first environment's re-import included) compares what it finds with the shared sections as that environment sees them, and the label's values make the first environment's ID (`cfg-prod/skill`), not the ID of the item found in this one (`cfg-stage/skill`). The found item takes a label in this order, and the first rule that applies decides:
  1. **A label whose values make the item's ID as they are takes it,** the first such label in project order. Nothing else is tried for an item some label makes exactly, and a label that an item makes exactly is never taken by another (two labels of one name in two tables or two configurations are not crossed).
  2. **Otherwise a label takes it by substitution, only when it is certain.** The label's values make the item's ID once the item's own values are put in for the pieces of the ID that say where the item is (the value a list made for each value is made for, a table; a value the list keeps from the group an item sits in, a scoring configuration), which the import writes into that environment's overrides; and **the label's own place is not one this environment lists** (a table the import listed, or a scoring configuration Roblox returned, whether or not an item is in it). A label whose place the environment has is the item there that its values make, or none: it is never moved to an item of another place, so the re-import of the first environment never moves a label still to be made to another configuration. The other pieces (a signal's name, an entry's key, context and source) must be the label's own, so a signal of another name gets a new label as before.
  3. **When more than one could, none does.** When more than one label could take the item by substitution, or one label could take more than one item found, no label takes it: the item is given a new label (`skill`, `skill2`), and the import says so in a note (`(label)`) that names the labels and the commands that settle it (`rollout state bind <label> <id>` and the override). Nothing is bound on a guess.

  The override import then writes makes the label's ID the item's, and the plan for that environment has no changes, as "Importing a second environment" in the guide says. In any other import the rule above stands unchanged.
- **Two things seen live on 2026-12-03, and in the code since round 25.** Deleting a translation needs its text sent with the delete flag (without it Roblox answers HTTP 500: "A map kept as a list"), and a create whose translation Roblox refuses still makes the entry, so a failed create can leave an entry behind ("A failure inside a success"). A third was seen on the second live run and is in the code since round 26: an update that took a translation away did not write the example sent with it, so the translations to take away go in a call of their own, after the call that carries the other changes ("Taking entries away in a call of their own").
- **A removal built from the pieces reads first.** A removal that `$id.<n>` addresses names the item by what the ID says, so it is not sent on the ID's word. For a kind with `id: pieces` and a scoped list, the apply reads the item's list (its table, and no other) before a `remove` call, as a removal that uses `$property` does, and sends the deletion only when the list shows the ID. The read is the table's whole list, every page of it, so it costs one request for each page, not one request. The apply keeps a listing it made of a table (complete, and only then) for the next removal in the same table, with the entry just removed taken out of it: a removal that succeeded does not change whether another entry is listed, and removals come after every create, update and replacement. Any other write the apply sends, and a removal that failed, empties what it kept, so a listing is used only while nothing but removals has been sent since it was made, and a removal after anything else reads the table again. An ID the complete list does not show is forgotten, as for any kind (a warning says it was already gone), and a list that cannot say (it failed, or a row had no usable ID) holds the removal: the resource fails, nothing is sent, and the message gives `rollout state unbind <address>` for a table that is gone for good.
- **A replacement removes the old item once the new one is listed, and never when a failure was listed** (round 26 widened it). Roblox's table update may make an entry or change one, and nothing in its document says a create of an entry that exists is refused: a create may be an upsert, and a key that Roblox matches more loosely than rollout compares (a key changed only in its case, which has not been run) would write the entry and then delete it. For a kind with `id: pieces`, the apply reads the list after the create and removes the old item only when the list shows the new ID and the old ID as two rows. **And it removes nothing when the answer to the create, or to a call that completed the new entry, listed a failure ("A failure inside a success"), whatever the list shows:** Roblox makes the entry with only some of what was sent (seen live: with no translations), and the old entry may be the only place the rest is kept. In both cases the old one is kept and the resource fails with ``the replacement is not finished: the new entry (ID <new>) is recorded and <address> is bound to it, and the old entry (ID <old>) was kept and not removed, because <why>``; for a listed failure the reason says the answer to the create listed it, with the list. The label stays bound to the new entry, and the old entry is **recorded** in state under an address of its own: the label, `~old` (`~old2` when that is taken) or, **for a record kept because the create's answer listed a failure, `~refused`** (`~refused2`), `=` and **the ID of the entry the replacement made** (`localizationEntries.play~old=<table>/Menu.Play//Play`, `localizationEntries.play~refused=<table>/Menu.Play//Play`). The record says its own new entry, so it does not depend on the label, which may be renamed (`rollout state mv`) or unbound while it waits. rollout reserves `~` in labels, so a label of the project and a record never meet: a label that holds `~` is refused, with its location, when the file is loaded and again by the plan (``a label cannot hold `~` ...``), and in a fragment's name. A record is a removal of the old entry that **waits until the table lists the entry the replacement made, whatever its label is now**: until then the plan holds it with `(remove)`, says which entry is left and why (`the table does not list the new entry <new>`), and gives the ways out: wait, and the next plan removes the old entry (the apply reads the table first, as for every removal); `rollout state unbind <record>` to leave the old entry on Roblox unmanaged; or, **to have it removed sooner**, forget the record and bind the old entry to a label the project does not have (`rollout state unbind <record>`, then `rollout state bind localizationEntries.<a label the project does not have> <old>`): the next plan removes that at once, as it removes any entry no label stands for. **A `~refused` record waits for more (round 27): the table must list the new entry, and the new entry must hold what the project sets**, that is, the plan for the label that state binds to it has no change and no skip (a skipped label has not been judged: a skip is not "holds what the project sets"; the failure the create's answer listed is what the new entry may still lack, and a run whose update is refused again plans that change again, so the old entry, which may be the only copy of what was refused, is kept for as long as that goes on). The plan holds it with `(remove)` until then, says so (`it also waits until the entry <label> binds holds what the project sets: until the table lists it and the plan for <label> has no change and no skip`), and the same ways out apply: a person forgets the record with `rollout state unbind <record>` to stop it waiting. With no label of the project bound to the new entry nothing says it holds what the project sets, and the record waits until it is forgotten. **The record is judged through its label as state binds it now (round 28).** The label is the one the record was made for when the project has it and state binds it (otherwise the label state binds to the entry the replacement made, as before), and the entry to judge is the one that label binds now: a later replacement of the label may have made another entry and removed the one the record names, and the record then waits for the entry the label binds, not for one that is gone. The record is removed only when that entry is listed and the label's plan has no change and no skip. A label that names the old entry again (the project's values make the old entry's ID, which the plan reports as a skip of the label, or state binds the label to the old entry) is not judged: the record is held, and the hold says to bind the label to the old entry again (`rollout state bind <label> <old> --force`) and to forget the record (`rollout state unbind <record>`), since removing it would remove the entry the project names. The label's own skip for the old entry's ID says that the record is held, and no longer that the plan removes it. A `~old` record, kept because the list did not show the new entry, waits for the table only. **The first way out names the label that gets the old entry back** (round 27): the label of the project that state binds to the new entry, which is the label the replacement was made for unless it was renamed since (`rollout state bind <that label> <old> --force` and `rollout state unbind <record>`); when no label of the project is bound to the new entry, the label the record was made for if the project still has it, and otherwise the message says to put the label back in `rollout.yml` first, since a label the project does not have is removed by the next plan, with the entry bound to it. A record written before it carried its entry (`play~old`) is read by its label: it waits for the entry that label is bound to while the project has the label and state binds it, and **is held, saying so, when the label is gone**, because nothing says which entry replaced it; the same two ways out apply. A record is no label of the project: import leaves the entry it names out of `rollout.yml` and says so, and `rollout state show` lists it. The advice of a plan that finds the new entry on Roblox already (`Roblox has the entry ... already and no label stands for it`) is the same two commands in order, `rollout state bind <address> <new> --force` and then `rollout state bind <record> <old>` (the record named there carries the new entry), whose old entry the next apply removes.
- **A create that differs from a listed entry, or from another create, only in case is held.** The plan's look-up compares an ID exactly. If Roblox matches the parts of an identifier without case, a create of `play` beside a listed `Play` would be written into that entry, which nobody asked to change, and nothing in its document says which it is (not run). For a kind with `id: pieces`, a create, and the create a replacement makes, whose ID matches a listed ID when compared without case (and is not the same ID, which "A create whose ID the plan looks up" already holds) is held with a `(create)` skip that names the listed entry: ``Roblox lists the localizationEntry <listed>, which differs from <new> only in case. It is not known whether Roblox compares the parts of an identifier without case, and if it does the create would be written into <listed>, which nobody asked to change: nothing is created for <address>. It is held until it is known how Roblox compares keys. ...``. A replacement whose old entry is that listed entry (a key changed only in case) is held whole, and its old entry stays. **Two creates of one plan are compared with each other too** (round 26): two labels of the project that are both new, with keys `Play` and `play`, make IDs that differ only in case, and under the same doubt the second create would be written into the entry the first made. Both are held, each with a skip that names the other label and the ID it would make (``<other> would make the localizationEntry <other ID>, which differs from <ID> only in case ... nothing is created for <address>, and <other> is held for the same reason``). The hold goes when a live run shows how Roblox compares keys; the kind marks `key` in doubt for it.
- **What a person types.** `rollout state bind` takes the ID as it is written above, and `rollout state show` and `rollout outputs` give it so. A person who binds an entry by hand writes `%2F` for a `/` and `%25` for a `%` in a part. `bind` refuses an ID with another number of pieces than the kind's (``the ID `T/menu/play//Play` has 5 pieces, and the ID of a localizationEntry has 4: ...``) and writes a table that is typed in capitals in small letters, as a `uuid` is kept.

### A list made for each value

Status: **Proposed**, written 2026-12-03 (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

Roblox lists a localization table's entries one table at a time (`GET .../tables/{tableId}/entries`), has no call that reads which tables an experience uses, and none that reads one entry. The list needs a value that nothing rollout reads supplies, so the project supplies it: the table an entry is in is a property of the entry. A list may say `scope`, and it is made once for each value the project gives that property:

```yaml
list:
  op: GET localizationtables/v1/localization-table/tables/{tableId}/entries
  params: { gameId: $experience.id, entryFormat: Legacy }
  scope: { param: tableId, property: table }
  items: /data
  id: [/table, /identifier/key, /identifier/context, /identifier/source]
  page: { param: cursor, next: /nextPageCursor }
```

- **The values.** The text the project sets for `property` in each item of the section (not empty), then the scope of each ID that state binds under the section: the piece of the ID at the place the list keeps the value (`/table` is the first piece of `[/table, ...]`), taken apart as "An ID made of pieces" says. Each value once, in that order, and a value of a `uuid` property in one form (lower case), the project's as well as state's and an imported ID's (`scope_values` puts them all in that form, so `import`, `check --project` and the plan list one table and agree on an ID), so a table written in capitals in the project and in small letters in state, or the other way round, is one table to list (see the `uuid` type under "Types"). So the tables read are the project's and the ones state's entries are in: an entry taken out of the project, whose table nothing else names, is still found and removed.
- **The calls.** One call for each value (none for none: the list is then a complete list of nothing), with the value as the request parameter `param` and the rest of `params` as for any list. The pages of each call are followed with the cursor it gave (`page`), from its own first page, and a cursor of one call is never mixed up with another's, which the pager's rules for a list that comes round need. What the calls list is one list, in the order of the values and, within one, of the pages. It is complete only when every call's was (a page with no list of items proves nothing: "A list in groups").
- **What each item keeps.** The value, as a member of the item named like the property (`/table`): a field of the item, as a kept member of a list in groups is, so `id`, `where`, `except`, a property's `read: item:/table` and the label's `from: item:` can all read it. An item is in the call that listed it, so its ID has the value as a piece, and the same entry in two tables is two IDs.
- **When a call fails.** Whoever needs one table's items alone (the read that confirms a write, a removal's check, a replacement's) fails with the value named (``could not list localizationEntry: table `3f2c0a52-...`: HTTP 403: ...``): that table is the only one it needs. A plan judges each table on its own, so one table that cannot be read, a table deleted in Creator Hub or one the key lost access to, does not stop the others: an item whose table was listed is planned as usual; an item whose table could not be listed is skipped, with the table and why (``could not tell whether localizationEntries.kept exists: table `9a8b...` could not be listed: HTTP 400: Table does not exist.``), and a create for an ID in that table is held the same way; and a removal of an entry of that table is held, not sent, with the command that forgets it if the table is gone for good (``... so localizationEntries.old (9a8b.../Old//Old) is not removed. If the table is gone for good, forget the entry with rollout state unbind localizationEntries.old.``). `import` still fails the whole kind when one table cannot be read, and says which.
- **Who gives the values.** `plan` gives the project's items and state's bindings, and `apply` the plan's resources (each with the value the project set and the ID it carries, so that the apply lists the tables the plan did, and the read that confirms a write lists them again). `import` gives the project's sections and state, and for a project that names none it says `<section>: none named (Roblox lists these a table at a time; name a table in rollout.yml)` and reads nothing, where listing nothing would be taken for a whole list. `rollout check` gives the project and its state with `--project`, and without it reports the kind unavailable. A read that was not given its values fails (``this list is made for each `table` the project names, and this read was not given them``): a list of no values is never made by leaving them out.
- **One environment never changes another's table, and no environment owns one by its place in the file** (round 26 replaced the rule that the first to name a table owns it). A table is a property of each entry, so a shared section that names one names it for every environment, and an environment would list the same table with its own `gameId`, bind its entries, and, once given a table of its own as an override, replace each entry and delete it from the other's table. Each environment needs a table of its own. The tables the other environments name (any other, before or after this one in `environments`) are given to `plan`, `apply` and `import` (`PlanInput.other_tables`, `ApplyInput.other_tables`, `ImportInput.other_tables`, made by `tables_of_other_environments` from each environment's sections as it resolves them, after its overrides, tables in lower case), each with the environments that name it, this one included when it does (`the environments staging and production`). So when two environments' projects resolve one table, the table's entries are held in every one of them: the order of `environments` decides nothing, and `staging` above `production` holds both. An entry whose table, or whose bound ID's table, is one of them is held whatever the action (an update, a replacement, a removal, a create, an entry no change was planned for): nothing is sent for it, and it says `<address> is in the table <table>, a table that is named by <the environments>: an entry managed here would be bound to, changed or deleted from a table another environment manages, so the entries of a table more than one environment names are held in every one of them, and nothing is done with this one. Each environment needs a table of its own: give this environment one as an override, ...` with the override to write and `rollout state unbind <address>` for an entry state already binds. A table only another environment names is listed for this one too (with that environment alone), so that an entry this environment's state still binds in it, from an import made before it had a table of its own, is never changed or deleted from there; this environment's own table is never in the list, so its own entries are not held. `import` lists no such table and binds none of its entries, and says so once for each table. The read of such a table by a plan is still made. The rule reads the project's configuration, not another environment's state, which a run of one environment cannot read; it holds an environment that shares a table by design, and the way out is the override. `rollout check` is not given it. **Under fragment variables another environment's table is not worked out from this run's fragments (round 27).** A fragment is found by an include whose path may name an environment variable, and the variables are this run's: another environment's own run finds other files. Working every environment's tables out from the one resolution made every environment appear to name this run's tables when a localization include's path named a variable (`l10n/${SET}/*.localizationEntry.yml`), so every entry was held everywhere and nothing was sent. So `tables_of_other_environments_from` (given the resolved project, with its origins) works another environment's table out only from what does not depend on a variable: that environment's overrides, a label written in `rollout.yml`, and a fragment whose path names no variable. An entry that comes from a fragment found by a path that names a variable, and whose `table` that environment's overrides do not set, is left out of the other environment's tables and listed in `OtherTables.unknown`; the plan, apply and import say so in a project note (`the tables of other environments are not worked out for <addresses>: ...`, `OtherTables::note`). This environment's own tables are worked out from everything, as before. The price: a table that two environments name only through such fragments is not held in either, until each gives its table as an override (which does not depend on a variable, and is worked out). **While `OtherTables.unknown` is not empty, nothing is bound or deleted in a table another environment might name (round 28).** A table every environment reads through `${PACK:-main}` is held in none of them by the rule above, so staging could bind production's entries and later delete them. The plan, apply and import are given the unknown addresses (`PlanInput.unknown_tables`, `ApplyInput.unknown_tables`, `ImportInput.unknown_tables`); while there are any in a section of a kind whose entries are in tables, a removal and a replacement (whose deletion would be sent) in that section are held with `(table)` and the note's reason, and import lists no table and binds no entry of the section. Creates and updates in this environment's own table go on. The way out is the one the note gives: each environment's table as an override. `tables_of_other_environments`, which takes a project as it stands, treats every label as written.
- **Loading refuses.** `scope` in a kind without `id: pieces` (`list.scope`; `of-parent: true` needs `parent` instead), with `groups` (`list.scope`), with `param` among the list's `params` (`list.params.<param>`); a `property` that is not a property of the kind, is not text (a `string` or a `uuid`), does not `read: item:/<property>`, or whose `/<property>` is not a piece of `id` (`list.scope.property`); a property name that is not letters, digits, `_` and `-`, starting with a letter; and any key but `param` and `property`.
- **The contract.** `param` is a parameter of the list's operation (`unknown-parameter` at `list.scope.param`), the kept member is a text field of the item that the response does not already have (`bad-list` at `list.scope.property`), and every pointer into an item is checked in an item that has it, as for a kept member.

### A list made for each item of the parent

Status: **Proposed**, written 2026-12-04 (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

Some lists are of one item's children (an asset's versions) and need the parent's ID, which nothing lists. `scope` may say `of-parent: true`: `{ param: assetId, property: asset, of-parent: true }`. The list is then made once for each ID state binds under the section of the kind's `parent` (records skipped), with the ID in `param`, and each item keeps it as the member `property`. The values are the parent's IDs as they are, not taken apart.

- **Only with `observed`.** The values are the parent's IDs, and a kind that is written is listed for its own: `of-parent` is for a kind that is only observed, and the two work only together.
- **Loading refuses.** `of-parent` without `parent` (`list.scope`); `of-parent` without `observed` (`list.scope.of-parent`); `of-parent` with a parent that is a singleton, which state binds at one address with nothing under it (`list.scope.of-parent`, said when the set of built-in definitions is loaded, since only the set knows the parent). It drops the need for `id: pieces`, and the property rules of "A list made for each value" still apply to `property`.
- **One function makes the values.** `plan`, `import` and `rollout check` take them from `observed_values`, which skips a record of a half-done replacement and any section that only starts like the parent's. With no project, or no parent bound, `check` says so and asks nothing.

### A list that pages by offset

Status: **Proposed**, written 2026-12-04 and changed the same day, after a live probe, to need a total (see [11-decisions.md](11-decisions.md)). The `experiment` kind (§22) uses it, and it is tested on its own with a made-up definition too. Roblox's other list that takes a `Skip` (a config repository's revisions) does not page by it, and reads one page ("A list that is one page"); whether the experiments list's `skip` pages is not known yet (a probe needs two experiments), so a read that cannot reach the total is reported as not whole and nothing is taken as absent from it. It is for a list whose response gives the number of rows it has in all (experiments give `/total`).

Some lists give no next cursor: the call takes a page size and a number of rows to skip, and the response says how many rows there are. `page` may say so, in place of `param` and `next`:

```yaml
list:
  op: GET apis/example/v1/things
  params: { universeId: $experience.id, MaxPageSize: 50 }
  items: /things
  id: /thingId
  page: { offset: Skip, size: MaxPageSize, total: /total }
```

- **The keys.** `offset` is the request parameter that carries the number of rows to skip. `size` names a request parameter of the list that `params` gives a literal whole number of one or more (`MaxPageSize: 50`): the size asked for, which rollout must know to tell a short page from a full one. `total` is the pointer in each page's response to the number of rows the list has in all: **it is required**, since without it nothing says where the list ends. The three forms of `page` are not mixed (`param`/`next` with `offset`/`size`/`total` is refused), and `last` and any other key are unknown.
- **The calls.** The first call carries the size and no offset. Each next call carries the size and the offset, which is the number of rows the pages before it gave, counted as they were answered (a page that gave more than was asked for moves the offset by what it gave). Every call is a GET with the same other parameters, so the pages are the same request each time but for the offset.
- **When it is whole.** Only when the rows read reach the total the response gives. The rows are counted as they were listed, a row seen twice counted once. The read stops there, with no call for the page after it, so a list whose last page is exactly full costs no extra call.
- **When it is not whole.** The read stops, and the list is not whole, at: a page that is empty or short (fewer rows than were asked for) before the total is reached (a server that caps its pages below the size asked for gives these); a page that brings no row not listed before (a server that ignores the offset gives its first page again); a total that changes between pages; a total that is missing, null, or not a whole number of zero or more; a page with no list field (a gap, as for a list by cursor). Each is a read that is not complete: nothing is taken as absent from it, so for a kind that is written no removal is "already gone" or "confirmed" because of it, and the plan holds a create the project names and the list does not show, and a bound item it does not show, as "could not tell whether <address> exists" (the same hold as for a gap, `Listing.partial`), so apply sends no create for it. For an observed kind the count says "at least N" and gives the reason (`Shortfall::Unproven`, with the pages and the totals in the words). None of these fails the list: the rows read are still the rows read. A page that fails, as ever, fails the list (`could not be listed`), never a count.
- **A list that changes between pages.** The pages are read one call at a time, with no snapshot. A row added at the front moves every later row down, so the next page begins with a row the last page ended with; a row seen twice (same ID, and the same values at `where` and `except`) is listed once, as first read, and the offset still counts the rows given, so none is skipped. The total then rises by one, and the list is not whole (a total that changes). A row taken out of what has been read moves later rows up, and the page after it skips the first of them.
- **With `observed.pages`.** The bound is on pages, as for a cursor. A read that has read `pages` pages without reaching the total stops there and says it is not whole (`Shortfall::PageLimit`, "at least N").
- **Not with `groups`.** An offset counts rows, and a list in groups has rows in more than one place, so `page: { offset, size, total }` with `groups` is refused (`list.page`).
- **Loading refuses.** `offset`, `size` or `total` missing (an offset without a total is refused: `list.page.total`); a `total` that is not a pointer to a member (`list.page.total`); the forms mixed; `offset` the same as `size`; a `size` that is not a parameter of `params` with a whole number of one or more as its literal (`list.page.size`, or `list.params.<size>` for a value that is not one); an `offset` that is also in `params` (`list.params.<offset>`); an offset's parameter that is the scope's; `groups` (`list.page`).
- **The contract** checks that `offset` and `size` are parameters of the list's operation (`unknown-parameter` at `list.page.offset` and `list.page.size`), as `page.param` is, and that `total` is in the response (`unknown-pointer` at `list.page.total`).
- **The model.** `ListDef.offset` is `Some(OffsetPage { param, size_param, size, total })`; `page` and `one_page` are `None`: one form is set, never two. The reader (`read_pages`) does the paging, so `plan`, `import`, `apply`'s confirming reads and `rollout check` all page the same way.

### A list that is one page

Status: **Proposed**, written 2026-12-04 for a config repository's revisions, after a live probe (see [11-decisions.md](11-decisions.md)).

Some lists have a way to ask for a number of rows and no way to ask for the next ones that works: Roblox's list of a config repository's revisions takes `MaxPageSize` and a `Skip` that does not page (the probe of 2026-12-04: it takes the newest `MaxPageSize` rows and skips within them, so a second page is always empty). `page` may say that the list is one call:

```yaml
list:
  op: GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/revisions
  params: { universeId: $experience.id, MaxPageSize: 100 }
  items: /revisions
  id: [/repository, /revisionId]
  page: { size: MaxPageSize }
```

- **The calls.** One call, with the size and nothing else to page by. A list with no `SortOrder` is asked for none: an order that orders only the page would say nothing of which rows the page holds.
- **When it is whole.** When the page has fewer rows than the size asked for. A page with as many rows as were asked for, or more, may be followed by rows this call cannot reach: the read is not complete (nothing is taken as absent from it: for a kind that is written, the plan holds a create the project names and the list does not show, and a bound item it does not show, as "could not tell whether <address> exists: the list is read as one page of N and this page was full ...", and apply sends no create for it; the confirming reads of apply and `rollout import` take the read as not complete in the same way), and for an observed kind the count says "at least N" with the reason (`Shortfall::PageFull`: `the list is read as one page of 100 and this page was full (100 rows), so there may be more that one call cannot reach`). A page with no list field is a gap, never a whole "none".
- **Not with `groups`.** Loading refuses it (`list.page`). `size` is checked as for an offset: a parameter of `params` with a whole number of one or more as its literal (`list.page.size`, `list.params.<size>`). The contract checks it is a parameter of the operation.
- **The model.** `ListDef.one_page` is `Some(OnePage { size_param, size })`; `page` and `offset` are `None`.

### A kind that is only observed

Status: **Proposed**, written 2026-12-04 (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

`observed: { sort: /createTime, show: 5, pages: 3, newest-first: true }` makes a kind a report of what Roblox lists. `sort` is a pointer into an item to a time (newest first; an item whose time cannot be read comes last), `show` how many items the plan and import show (the rest are counted), and `pages` the most pages of the list read for each value of its scope (default 5, `DEFAULT_OBSERVED_PAGES`: at most five calls for each item of the parent, whatever the size of a page). `newest-first` (a boolean, default false) says Roblox lists the newest items first, so that the first rows a read gets are the newest there are: it is set only for a list whose order was seen, and only `configRevision` has it (the probe of 2026-12-04, `docs/09-verification.md`; `assetVersion` does not, since the order of asset versions is not documented and was not probed). The pages are those of the list's `page`: by cursor, by offset with a total ("A list that pages by offset"), or one page ("A list that is one page").

- **Loading refuses.** A kind with `observed` and no `list`; whose list operation is not a GET (`list.op`: a report is read by every plan and import, so a call that changes something would be sent each time; the loader reads the method from the first word of the operation, after built-in and project patches are applied, and the contract checks the spec's own method, `bad-observed` at `list.op`); with `create`, `update`, `remove`, `order`, `context`, `id: label` or `singleton`; with a property that is not `read-only: true` or has a `write`; a `sort` that does not start with `/` (`observed`); a scope that is not `of-parent: true` (`list.scope`: a value the project names would be a way to ask for a write); a `pages` that is not a whole number of one or more (`observed.pages`); a `newest-first` that is not true or false (`observed.newest-first`).
- **The contract** checks `observed.sort` against the response (`unknown-pointer` at `observed.sort`) and reports the rest as `bad-observed`.
- **The plan** reads the list (one for each value of the scope), shows the newest `show` items of each place and their count, makes no resource and no removal for the kind, and refuses a `rollout.yml` section for it that is not empty. `apply` does not read it. A place whose list fails is reported with its reason and the others are read.
- **A read is bounded and says when it is not whole.** The list is read for at most `pages` pages for each value (one asset), the same bound for the plan and import. When more remain, a row has no usable ID (`list.id` cannot be read), or a page had no list of items at all (a missing or null field is a gap and proves nothing, never a whole "none": `repository InExperienceConfig: none read (the response had no `/revisions` list, so what it holds could not be read in full)`), the count is "at least" what was read (`asset 123: at least 150 in all (only the first 3 pages were read, so there may be more than these), the newest 5 of those read shown`; `repository InExperienceConfig: at least 100 in all (the list is read as one page of 100 and this page was full (100 rows), so there may be more that one call cannot reach), the newest 5 of those read shown`) and the items shown are the newest of those read: the report sorts them by `observed.sort` itself, whatever order Roblox lists them in. `Observation.incomplete` holds the reason (`"incomplete"` in the JSON form). A page that fails fails that value's list (`could not be listed`), and is never a count. A count is whole only when every page was read to its end and every row counted.
- **Import** binds the items shown, as `<section>.<label>` (the label state already has for the ID, else the label rule, numbered when taken), and writes no section. **State keeps only what is shown**: whenever the read of a value was whole, every other binding of the kind for it is unbound (`ImportResult.unbound`, applied by `apply_to_state`), and when every value was whole, so is every binding of the kind that no listed value claims (an asset the project dropped, a version Roblox stopped listing). A read that was not whole changes nothing for its value: nothing is bound or unbound, and import says so among its skips. **The exception is a kind with `observed.newest-first`:** a read that is not whole only because a page was full (`Shortfall::PageFull`) or the page bound was reached (`Shortfall::PageLimit`) still holds the newest items there are, so the `show` items the plan shows are bound and the others unbound, as for a whole read (`Observation.newest_known`; the count still says "at least N", and import says so among its skips). A read that failed, had a row with no ID, had a page with no list field, or is an offset read not proven against its total is not known, and changes nothing. So `rollout outputs`, which lists what the last import bound, is what plan shows for a whole read and for a read known to hold the newest, and can be older than what plan shows when a read was neither whole nor known. While some value was not read in full, a binding is unbound only if a whole read listed it, since an ID does not say which value it belongs to; the rest go at the next import that reads every value in full. With no parent bound, nothing of the kind is kept. The README and reference say the kind is reported and never written, and its example is a comment.

## Parameter values

| Form | Meaning |
|---|---|
| a plain value | Sent as is. |
| `$id` | This resource's Roblox ID. |
| `$experience.id` | The universe ID of the environment. |
| `$parent.id` | The parent resource's Roblox ID. |
| `$value` | In a file property's `import` entry: the identity value the property read. In an update target with `body: none`: the value of the one property written to it. See "A value in a parameter". |
| `$context.<name>` | A context value. See "Context values". |
| `$id.<n>` | In the `params` and `fixed` of an update target and `remove`, for a kind with `id: pieces`: the n-th piece of the item's ID, counted from 0, as it was before it was escaped. See "An ID made of pieces". |
| `$property.<name>` | In the `params` of `create`, an update target and `remove`, and in the `fixed` of an update target: the value of one of the kind's properties. See "A property's value in a parameter". |
| `$read.<source>:/pointer` | In a write target: a value read from one of the item's own sources just before the write. See "A fresh value in a write". |
| `$response:/pointer` | In a `then` call: a value from the response of the call it follows. See "A follow-up call". |
| `$idempotency` | In a create's `fixed`: a UUID the engine makes from the request. See "A key bound to the request". |

## Properties

Each property has a `type` and usually a `read`.

`read` is `source:pointer`, where the pointer is RFC 6901. It may also be a list of alternatives, tried in order; the first that yields a value wins. Use a list when a field has two known names.

A property name may contain dots. `socialLinks.discord.title` appears in `rollout.yml` as nested maps.

| Key | Applies to | Meaning |
|---|---|---|
| `type` | all | One of the types below. |
| `read` | all | Where the live value comes from. Omit for a property that cannot be read. |
| `default` | all | The value that means the same as "not set on Roblox". A live value that is absent reads as this. |
| `omitted-when-unset` | all with a `read` | `true` when Roblox leaves the field out of the response while it is not set, as Cloud v2 does for a social link or a private server price. Without it, a field missing from the response is unknown, not unset. It may instead be a JSON pointer naming the one field Roblox leaves out, such as `/scoringConfiguration/signalWeights/Age` for a weight read at `.../signalWeights/Age/weight`: the pointer must be the start of every pointer the property reads (or equal to it). The property is then not set only when that field's parent is there, as an object, and the field is missing from it or null. Anything else that reaches nothing, such as the parent missing or the field there without the rest of the pointer, is still unknown, with a warning. Use the pointer form where the response lists only what is set, so that a renamed field is still noticed. |
| `read-only` | all | `true` for a value rollout reports and never changes, or one sentence that says where the value is set instead (`read-only: "A signal's weight is set under its scoring configuration, in customSignalWeights, by the signal's name."`). A sentence makes the property read-only as `true` does, and an empty one is an error at the key. A project that sets the property is refused before anything is read, with `rollout cannot write this property: it is read-only (Roblox only reports it, or is known to refuse a write to it); remove it from rollout.yml` and then the sentence; the reference page shows it among the property's notes. Import leaves the value out of `rollout.yml`. It may still be written to a `whole` update target, which carries the value Roblox has: see "A read-only value a whole call carries". |
| `undocumented` | all | `true` when the spec's response schema omits the field but the live API returns it. Skips the contract check for this pointer. |
| `verified` | all | `documented`, `probed` or `verified`. Defaults to `documented`. See [09-verification.md](09-verification.md). |
| `caution` | all with a `write`, or that the create names in a parameter | One sentence, from Roblox's document, saying what else changing this property does: `Roblox's document says changing the price cancels all private server subscriptions.` Shown in the plan under a change that would write the property (`caution: ...`), and in the reference page. It changes nothing rollout does. |
| `sent-with` | all with a `write`, or that the create names in a parameter | A list of other properties that Roblox wants in the same call: whenever this property is written to a target, each of them that writes to that target is sent too, with the value the project sets, or the live value when the project does not set it. A `sealed` property may be listed, and then comes only from the project (see "Sealed values"). If one of them can be neither read nor found in the project, the change is skipped with the reason; a live value that is null counts as not found. When a listed property could not be read, whether or not the project sets it, the change that needs it is skipped in the plan: `<property> must be sent with it, and its live value could not be read`. A listed `file` is taken only from a path the project sets, never from what Roblox reports, which is an identity and not content. It is one-way: listing B on A does not send A when B changes. Use it where Roblox's document says one field is required when another is set. |
| `doubt` | all with a `write`, or that the create names in a parameter | One sentence saying why this property's write may be refused, when Roblox's document or a live check gives a reason to think so and no live write has settled it. It changes nothing rollout does. It is shown wherever the property is: in the plan, under a change that would write it (`in doubt: ...`); in the README's table, where the status reads `in doubt`; and in the reference page. It is taken out when a live write settles the matter, one way or the other. |
| `write` | all | Where the value is written. See "Writes". |
| `unset` | scalar types with a `read` and a `write` | The name of an update target with `body: none`: the call that takes the value away, when the project sets the property to `null` and Roblox has a value. See "Taking a value away with another call". |
| `recreate` | any written to `create`, or named in a parameter of it | `true` when Roblox cannot change this property of an existing item. A change to it replaces the item: the new one is created, then the old one is removed. See "Replacing an item". |
| `money` | all with a `write`, or that the create names in a parameter | `true` when a change to this property commits money (a budget, an automatic reload of credit, when a campaign starts and how long it runs, an ad added to it), whichever way the change goes, or, on an `enum`, a list of its value names (`money: [active]`) when only a change **to** one of them does: a campaign's `status` spends when it is set to `active` and saves money when it is set to `paused`. The names must be values of the property: loading the definition says which is not, with the values it may name, once any patch file is applied. A change is judged by what it would send: it commits money when its wire value is the wire value of a value the list names, whatever name the project gave it. The call that carries it is skipped unless `--allow-spending` is given, and the plan says so under the change. A property marked `money` that the project sets and whose live value cannot be read fails the resource. See "A guard on spending". |
| `add-only` | `json` with a `write` | `true` when the value is a list that Roblox can only add to. It is compared as "the live list contains every element the project lists", and a write sends only the elements the live list lacks. It cannot have a `default`. See "A list that can only be added to". |
| `unset-is` | `json` | A list of the values Roblox gives for a member of the value that the project leaves out (`unset-is: ["", null]`): a member the project leaves out and Roblox gives with one of them is no change. See "Empty values Roblox adds". |
| `assigned` | `json` | A list of paths within each item of a `json` list, naming members Roblox assigns and the project never writes (`assigned: [variantMeta/variantId]`): when the project leaves one out, whatever value Roblox has for it is no change. See "Members Roblox assigns". |
| `names-in` | `json` | `source:/pointer`: the list is a list of names, and a name that names no member of the object at this pointer in the same read (`source` is one the property reads) is left out of what is read. See "A name with nothing behind it". |
| `members-need` | `json` with a `write` | `{ at, text, with }`: a project map with a member that has nothing at the pointer `at` is not sent, nor the properties in `with`; the plan and apply skip them with `text`. See "A rule with nothing in it". |
| `check` | `string`, `integer` and `number` with a `write` | A rule the value must meet, judged for a value rollout would send (a create, or a value that differs from Roblox's, never one equal to what Roblox has), so that a value Roblox is known to refuse is stopped before anything is sent: `check: { first, only, min-length, max-length, min, max, text }`. See "A rule a value must meet". |
| `merge` | `json` with a write | `true` when the value is a map that Roblox merges an update into: it sets the entries the update names and keeps every other entry, as a scoring configuration's custom signal weights are (seen live on 2026-12-02). The project's map is compared as "the live map has every entry the project sets, at that value", and a write sends the entries that differ. It may have a `default`, which is a map, and not `add-only` or `text-elements`. See "A map that Roblox merges into". |
| `as-list` | `json` with `merge` | `{ key, value, delete }`: Roblox keeps the map as a list of objects, one for each entry, and the project writes it as a map. `key` and `value` are pointers inside one object to the entry's key and its text, and `delete` (optional) is the pointer to the flag that takes an entry away when it is `true`: a `null` in the project's map is then an entry taken away. A localization entry's translations are one, with the locale as the key. See "A map kept as a list". |
| `text-elements` | `json` | `true` when the value is a list of text, such as asset IDs, which Roblox types as text and YAML reads as numbers when they are written without quotes. A whole number in the project's list is turned into its decimal text when the project is loaded, anything else that is not text is refused with its location, and the text is what is compared with what Roblox returns (read the same way) and what is sent. See "A list of text". |
| `scheduled` | all with a `read`, except `file` | `source:pointer`: where Roblox reports the value this property is queued to take, when it applies a change later. A live value that differs from the project's, while the value here equals it, is no change. The source is one the property reads from. See "A change Roblox applies later". |
| `moves-on` | all with a `read` | The order the values move in on Roblox, a list of steps, each a value or a list of values that are the same step (`[draft, scheduled, running, [completed, cancelled]]`). A project value that Roblox has already moved past asks for nothing, and the plan says so as information. See "A value the item has moved past". |
| `when-left-out` | an `input-for` that is `optional` | One sentence: what the plan says of the call going without this value (`stopped with no winner: no variant is rolled out`). See "A value for the call another property chooses". |
| `held-when-changed` | an `input-for` with a `read` | One sentence: a value for the call that differs from what Roblox has, while the property that chooses the call already reads what the project asks for, is held with this reason. See "A value that is held once its call is made". |
| `scheduled-at` | with `scheduled` | `source:pointer`: where Roblox reports when the queued value takes effect, read as text, from a source the property reads from. |

### Types

| Type | Value in `rollout.yml` | Extra keys |
|---|---|---|
| `string` | text | |
| `integer` | whole number | |
| `number` | number | |
| `boolean` | `true` or `false` | |
| `enum` | one of the names | `values`: a list of `{ name, wire, number }`. `name` is the spelling in `rollout.yml`. A value may also say `read-only: true`, for one that Roblox sets and refuses when written (an event's `moderated` visibility); it is read and shown as any other, import leaves it out of `rollout.yml` and says so ("What `import` writes"), and a project that sets it is an error, with its location, before anything is read. `wire` is the API's spelling and defaults to `name`. Two values of one enum do not share a wire value, compared without regard to case, as a read compares them: a definition that gives two values the same wire value fails to load, patch files applied, at the second value's `wire` and with both names (`` `active` and `running` share the wire value `ACTIVE` ``). `number` is optional, for endpoints that use numbers. |
| `flags` | a sorted list of names | `members`: name to `source:pointer` of a boolean. The value lists the members that are true. If any member is unknown, the property is unknown. |
| `file` | a path relative to the project | `extension`, and `import`: download sources tried in order. See "Files". |
| `json` | any value: a list, a map, or the two nested | None. See "Whole values". |
| `time` | an RFC 3339 date and time, such as `2026-12-20T18:00:00Z` | None. Written as the project wrote it, and compared with the live value as instants: Roblox returns `+00:00` where the project wrote `Z`, and the two are the same. Offsets and fractions of a second are taken into account. A project value that is not RFC 3339 is an error at its location before anything is read. A live value that is not one is unknown, with a warning. |
| `uuid` | a UUID, such as `3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10` | None. Kept in one form, lower case, wherever it comes from: a project value in capitals is read in small letters, so are the live value and the one in an ID that state holds, and a value that is not a UUID (8-4-4-4-12 hexadecimal digits) is an error at its location before anything is read (`expected a UUID, like 3f2c0a52-...; found "my table"`). It is a type of its own, and not the localization entry's alone, because Roblox's document types any such identifier as a UUID (`format: uuid`) and a spelling in capitals is one the person writing it sees no difference in: text would make a table written two ways two tables, listed twice, with every entry in it given two IDs and two labels. A `list.scope` property may be a `uuid` or a `string`. |
| `sealed` | `{ env: NAME }`: the environment variable that holds the value | `seal`: a value expression giving the public key, base64, such as `$context.publicKey`. The value is encrypted to that key with LibSodium's sealed box and sent as base64. It has a `write` and no `read`, is never compared, never imported and never printed. It is sent on create, when named by `--rewrite`, and with a property that lists it in `sent-with`. See "Sealed values". |

### Whole values

Some fields are a list of objects, or a map, that Roblox reads and writes as one piece: an event's categories, an alert's filters. A `json` property carries such a field whole.

```yaml
properties:
  categories:
    type: json
    read: main:/categories
    write: [create:/categories, main:/categories]
    default: []
```

```yaml
# rollout.yml
events:
  launch:
    categories:
      - { category: contentUpdate, rank: 1 }
      - { category: newFeature, rank: 2 }
```

- The value in `rollout.yml` is whatever the field holds, written as YAML. rollout does not look inside it: it does not know the names or types of what is in there, and the spelling is the API's own.
- Two values are equal when they hold the same thing: maps with the same keys and equal values whatever the order of the keys, lists with equal elements in the same order, numbers by value (`1` equals `1.0`), and text, booleans and null exactly.
- It is read whole from its pointer and written whole to its pointer. A change to one element sends the entire value. A `json` property can be written only into a `json` body.
- A null, or a missing field on a property marked `omitted-when-unset`, is "not set", and reads as the `default` when there is one. An empty list or map is a value, not "not set".
- **`each`** reads the field in another shape from the one it is written in. Roblox reads a scoring configuration's custom signals as a map of objects, each holding a `weight`, and writes them as a map of numbers. A `json` property with `each: /weight` reads the map, takes what the pointer finds in every value (every element, if it reads a list), and has that map as its value: `{"skill": {"name": "skill", "weight": 8}}` reads as `{"skill": 8}`. A value where the pointer reaches nothing, or null, and a read that is neither a map nor a list, make the property unknown, with a warning that names the key. An empty map reads as an empty map. `each` is allowed on `json` only, and takes a plain pointer (no selection step). The contract checks it against the response schema where the spec describes the elements of a list; the spec does not describe a map's values, so there it is not checked.
- Use it for a field Roblox treats as one value. Do not use it to avoid defining properties: a property with a type is checked, described and compared field by field, and this is not.
- A list that Roblox only grows is not a whole value to replace: mark it `add-only` (next). A map that Roblox merges an update into is not either: mark it `merge` ("A map that Roblox merges into").

### A list that can only be added to

Status: **Proposed**, written 2026-12-01 (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

Roblox appends to a campaign's creatives. An update names the assets to add, ignores any that are already attached, and nothing removes one. A `json` property whose value is a list that Roblox can only grow says `add-only: true`.

```yaml
properties:
  creativeAssetIds:
    type: json
    add-only: true
    read: campaign:/creativeAssetIds
    write: [create:/creativeAssetIds, main:/creativeAssetIds]
```

- **Compared as "contains".** There is no change when the live list contains every element the project lists, whatever else it holds and in whatever order. Elements are equal as whole values are. Otherwise the property changes by the elements the live list lacks, each once, in the order the project lists them.
- **A write sends only those.** An update sends the elements the live list lacks and nothing it has. A create sends the whole list. The plan shows the change from the live list to the elements that would be added, with the note `adds these to the list on Roblox; it cannot remove an element`.
- **What the project leaves out is said once.** Elements that Roblox has and the project does not list are no change, since nothing could remove them. The plan says so once for the property, as a note under the resource: `<n> on Roblox not in the project; Roblox cannot remove them`. In `--json` it is in the resource's `notes`, as `{ "name", "text" }`. A resource with nothing else to say is still printed for a note. Taking an element out of the project removes nothing.
- **Confirmation.** After the write, the read must show that the live list contains every element that was sent. Otherwise the property is `unconfirmed`.
- **What it needs.** The project gives a list (anything else is an error at its location, before anything is read). A live value that cannot be read, or is not a list, is unknown, and the property is skipped. A list Roblox leaves out reads as empty when the property says `omitted-when-unset`, and is unknown otherwise, so an `add-only` property has no `default`. The property has a `write`, and its read and its write are lists where the spec says (`bad-read`, `bad-write`).

### A map that Roblox merges into

Status: **Proposed**, written 2026-12-02 after the fifteenth reading (see [11-decisions.md](11-decisions.md)). What Roblox does with the value it is given was seen live on 2026-12-02 ([09-verification.md](09-verification.md)); rollout's own write of only the entries that differ has not been run.

Roblox sets the entries of a scoring configuration's `customSignalWeights` that an update names, and keeps the others: a map that left a signal out did not change that signal's weight, and the write was taken. The map was compared and sent as one value, so a map that left out a signal Roblox has was a change on every run, written and reported `unconfirmed` every time, and `rollout plan --detailed-exitcode` exited 2 for ever. A `json` property whose value is such a map says `merge: true`.

```yaml
properties:
  customSignalWeights:
    type: json
    merge: true
    read: scoring:/scoringConfiguration/customSignals
    each: /weight
    default: {}
    write: main:/customSignalWeights
```

- **Compared as "has every entry".** There is no change when the live map has every entry the project sets, at that value (numbers by value, as whole values are compared), whatever else it holds. Otherwise the property changes by the entries that differ, the ones the live map lacks or has at another value, in the order the project lists them.
- **A write sends those.** An update sends the entries that differ and no others, and a create sends the whole map. The plan shows the change from what the live map has for those entries (an empty map when it has none, nothing when it has no map) to the entries that would be set, with the note `sets these entries on Roblox; it keeps every other entry and cannot take one away`. The live record shows Roblox takes a map that names only some of the entries it has: `{}` was taken and left a weight at 1, and `{"skill": 1}` set it and left the built-in weights as they were. So rollout sends the entries that differ, not the live map with them put in: what the project does not set is not sent, and an entry Roblox changed since the plan is not overwritten with the value the plan read.
- **A call that carries it anyway.** A `whole` update that has to carry the property (another property changes, and Roblox refuses the call without it: a scoring configuration's update is refused without `customSignalWeights`) sends what it always sent: the project's map, whole, when the project sets it; else the live map; else the `default`.
- **What the project leaves out is said once.** Entries that Roblox has and the project does not set are no change, since an update would not take them away. The plan says so once for the property, as a note under the resource: `<n> on Roblox not in the project; Roblox keeps them`. In `--json` it is in the resource's `notes`, as `{ "name", "text" }`. A resource with nothing else to say is still printed for a note, and is no change. Taking an entry out of the project removes nothing from Roblox.
- **Confirmation.** After the write, the read must show that the live map has every entry that was sent, at that value. Otherwise the property is `unconfirmed`, as it is for any write.
- **What it needs.** The project gives a map (anything else is an error at its location, before anything is read: `expected a map, which Roblox merges an update into; found ["skill"]`). A live value that cannot be read, or is not a map, is unknown, and the property is skipped; a map Roblox leaves out, or gives as null, reads as empty. The property has a `write`, and is not `add-only` or `text-elements` (each is for a list). Its `default`, if it has one, is a map (`a map that Roblox merges into has a map for its default`); a scoring configuration's has one, `{}`, so that its update carries the map Roblox refuses it without. Import writes the live map as it is, and leaves out a map that is empty.
- **An entry Roblox cannot set.** An entry for a signal Roblox does not list is a change on every run: the live map never has it. Whether Roblox refuses it or ignores it was not tried, and the plan's `doubt` says so.
- **The contract.** What the property reads and what it writes is a map where the spec types the field (`bad-read` at `properties.<p>.read`, `bad-write` at `properties.<p>.write`); a property read with `each` may read a list, which `each` turns into a map. A field the spec gives no type is not checked.
- **A map Roblox keeps as a list.** The same, with `as-list` ([below](#a-map-kept-as-a-list)): Roblox reads and takes the entries as a list of objects, an entry set to `null` is taken away, and the contract expects a list on the wire.

### A map kept as a list

Status: **Proposed**, written 2026-12-03 (see [11-decisions.md](11-decisions.md)). Run live on 2026-12-03: a translation was made, changed and taken away through rollout (the deletion with the text Roblox has beside the flag; sent with the flag alone it was refused). The second live run found that an update that took a translation away did not write the entry's example sent with it, so the deletions go in a call of their own (round 26, below).

Roblox lists an entry's translations as a list of objects, `[{ "locale": "es", "translationText": "Jugar", "translator": { ... }, "updatedTime": "..." }]`, and takes changes as a list of the same kind, each object naming a locale and either its text or `delete: true`. A project writes them as a map from locale to text. A `json` property that is merged into (`merge: true`) says `as-list`, how the list and the map correspond:

```yaml
translations:
  type: json
  merge: true
  as-list: { key: /locale, value: /translationText, delete: /delete, delete-in: deletions }
  read: item:/translations
  omitted-when-unset: true
  default: {}
  write: [create:/entries/0/translations, main:/entries/0/translations, deletions:/entries/0/translations]
```

```yaml
# rollout.yml
localizationEntries:
  play:
    translations:
      es: Jugar       # set
      fr: null        # taken away, when Roblox has it
      # a locale left out stays as Roblox has it
```

- **Read.** The list is read as the map of its keys and texts, in the order of the list: the key is the text at `key` (not empty) and the text is the one at `value`. An object with no text (missing or null) is a translation that is not there. A list Roblox leaves out or gives as null reads as the map of no entries (the property says `omitted-when-unset`, and a `default`). A value that is not a list, an element that is not an object, a key that is empty or not text, a text that is not text, and a key listed twice make the property unknown, with a warning that names the pointer (`/translations/1/locale`, `one entry for each key`, `` `es` is listed twice ``): nothing is guessed.
- **What the project writes.** A map from text to text, or to `null` when the property has `delete`. A key that is empty, and a value that is neither, is refused with its key before anything is read (`` `es`: expected text, or null to take the entry away; found 5 ``). Without `delete` a `null` is refused too (`` `es`: expected text; found null ``): nothing could take the entry away.
- **Compared as a merge** ("A map that Roblox merges into"): it is the same when the live map has every entry the project sets at that text, whatever else it holds. A locale the project leaves out is left as Roblox has it (a translation made in Creator Hub, or by the automatic translation), and the plan says once how many entries Roblox holds that the project does not set. With `delete`, an entry the project sets to `null` says it is to be gone: no change when the live map has none, and otherwise a change to `null`. The plan's note for the change says so (`sets these entries on Roblox and takes away the ones set to null; it keeps every other entry`).
- **Written.** An update sends the entries that differ, as the list, in the order the project lists them: an entry with a text as an object with the key and the text at the pointers the property gives, and an entry set to `null` as an object with the key, **the text Roblox has for that key**, and the flag set to `true`. The text is the live value the plan read for the key (the `from` of the change), so a deletion of a key Roblox does not have is no change, as before, and one sent never lacks the text. Seen live on 2026-12-03: a deletion sent with the flag alone (`{"locale":"es","delete":true}`) was answered `HTTP 500: An unknown error occurred` and the translation stayed, and `{"locale":"es","translationText":"Buenas","delete":true}` took it away. This is a rule of `as-list` itself, not a key of it: every `as-list` that has a `delete` pointer also has a `value` pointer, the flag is an object's field beside its text, and no other `as-list` exists to say otherwise; a key could be added when Roblox is found to refuse the text somewhere (a deletion whose text Roblox does not have sends the flag alone). A create sends the entries that have a text and leaves out those set to `null`, since a new item has nothing to take away; the list it sends is empty when none has. A replacement's create is a create. An entry the project does not name is not sent, so Roblox keeps it. **Where the entries set to `null` go** is `as-list`'s `delete-in`, below: with it they are not in the list the call above sends.
- **Confirmed.** After the write the live map must have every entry that was sent, at that text, and none that was taken away.
- **Import** writes the live map as it is, every locale Roblox lists, and leaves out an empty one.
- **Loading refuses** `as-list` on a property that is not `json`, without `merge: true`, with `each`, with a `key` or a `value` missing, with a pointer that is empty, with one that names a field another names or one inside it, and with a key it does not know; and a `delete-in` that has no `delete` flag beside it, names `create` or a target that is not an update target, names a target the property is not written to, or leaves the property with no other update target for the entries that set a text (`properties.<p>.as-list.delete-in`).
- **The contract.** What the property reads and writes is a list where the spec types it (`bad-read` and `bad-write`: ``a property that is merged into is a map kept as a list by Roblox, and `/x` is object in the response of `op` ``). The `key` and `value` pointers are fields of an element of the list the property reads and of the list it writes (`unknown-pointer` and `unknown-write-pointer`, at `properties.<p>.as-list.key` and `.value`), and the `delete` pointer is a field of an element of the list it writes (`unknown-write-pointer` at `properties.<p>.as-list.delete`), each said once however many places read or write the property.

### Taking entries away in a call of their own

Status: **Proposed**, written 2026-12-03 for round 26 (see [11-decisions.md](11-decisions.md)). Seen live on 2026-12-03 (the second run of localization entries): an update that set `es: null` and a new `example` in one call took the translation away and did not write the example (reported `unconfirmed: example - written, but the live value did not change`); the next run, with the example alone, wrote it. Roblox's document does not say what a call that deletes does to the rest of what it carries, so the safe reading is that it may drop it. Whether a deletion sent on its own, after the call that carries the example, writes both has not run.

A property whose `as-list` has a `delete` flag may say which update target takes the entries away:

```yaml
update:
  main:                      # the changes: the example, and the translations that set a text
    op: PATCH .../tables/{tableId}
    ...
  deletions:                 # after it: the translations taken away, and nothing else
    op: PATCH .../tables/{tableId}
    ...
properties:
  translations:
    as-list: { key: /locale, value: /translationText, delete: /delete, delete-in: deletions }
    write: [create:/entries/0/translations, main:/entries/0/translations, deletions:/entries/0/translations]
```

- **What each call carries.** The call of the target `delete-in` names carries only the entries set to `null` (with the text Roblox has beside the flag, as "A map kept as a list" says); every other update target the property is written to carries only the entries that set a text; a `create` carries the entries that set a text and none that is taken away, as it always did. A call that would carry none of this property's entries is not made for it: a call that only takes translations away is the one `deletions` call, and one that sets a translation and changes nothing else needs no deletions call. Without `delete-in` one call carries both, in the order of the map, as before.
- **Why generally.** The need is a property of Roblox's call, not of translations: a call that deletes may not write what it carries beside the deletion, so any kind whose table-like call takes entries away with a flag can put them in a call of their own. Doing it in the kind's own definition (a second target of the same operation) and in the property's `as-list` keeps the rule where the plan, the credential checks, the contract and the confirming read already look, and needs no case for one kind in the engine: the order is the order of the targets under `update`, as it is for every call.
- **Order.** The call goes where its target stands under `update`, so after `main` when written after it. A call that fails ends the resource's calls, as ever (a deletion is not sent when the call before it was refused), and each call's answer is read as for any call ("A failure inside a success"). The confirming read after the calls shows the translations as a whole, as before.
- **The contract.** Every write of the property, the one to the `delete-in` target included, is checked as a write of a map kept as a list (`bad-write`, `unknown-write-pointer`).

### Empty values Roblox adds

Status: **Proposed**, written 2026-12-04 after the live run of draft experiments (see [11-decisions.md](11-decisions.md)).

Roblox reads some values back with members the project did not write. A draft experiment's variants came back with `variantId: ""` and `description: ""` on every variant and `entryValue: null` on the control, so every plan showed the variants as a change and every apply sent a whole update. A `json` property says which values Roblox gives for a member it was not given:

```yaml
inGameConfigVariants:
  type: json
  unset-is: ["", null]
```

- **The comparison.** Before the project's value is compared with the one read, each member of a map that Roblox gives, that the project's map at the same place lacks, and whose value is one of the listed values, is left out of what was read. The members both have are looked into, and so are the elements of a list as long as the project's, each beside the one at its place. Any other difference is a change: a member the project sets is compared as it is (the project's `""` equals Roblox's `""`), a member Roblox gives with another value is a change, and a list of another length is a change.
- **A write is not changed.** A whole update still sends the project's value, as written; the plan's `from` is what Roblox gave, as read. One exception, for a `json` map whose `unset-is` lists `null` and a call that sends the whole map (a `whole` update target, or the create): a top-level member the project names `null` is left out of what is sent, since a call that sends the whole map takes a member away by lacking it, and a literal `null` is the removal of a partial call (round 47; seen live on 2026-12-04, 17:59:58: `rolloutProbe` was removed by an overwrite that lacked it). A call that is not whole (the `PATCH`) names it `null` as before.
- **The values** are text, numbers, `true`, `false` or `null`. `unset-is` is allowed on a `json` property that has a `read` and is compared whole: not `merge` and not `add-only`. Loading refuses the others, with the location (`properties.<p>.unset-is`), and the contract says the same of a definition built another way (`bad-read`).
- **Where it is set.** `inGameConfigVariants`, which the live run read back that way, and `matchmakingVariants`, because the spec says the `variantId` of the `variantMeta` both kinds of variant share is "empty or null for draft variants" (not seen live: no matchmaking experiment was made). Not `targetingRule`: nothing was seen of how Roblox pads a token, and its tokens hold one member each.

### Members Roblox assigns

Status: **Proposed**, written 2026-12-04 after the thirty-fourth reading (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

Roblox gives some members of an item itself, and the project never writes them. A variant gets its `variantMeta.variantId` when the experiment starts running (the spec: "Only assigned once the experiment starts running"). An experiment rollout made as a draft and a person then started reads back with an ID on every variant that the project does not hold, so the plan saw an edit, held it, and the hold stopped the example deploy job on every run although the project asked nothing of the running experiment. A `json` property that is a list of items says which members Roblox assigns:

```yaml
inGameConfigVariants:
  type: json
  unset-is: ["", null]
  assigned: [variantMeta/variantId]
```

- **The comparison.** Before the project's value is compared with the one read, in a list as long as the project's, each element read loses the member at each listed path that the project's element at the same place lacks, whatever its value (`"9001"`, a number, anything). So a member the project leaves out is no change, however it is set on Roblox. A member the project sets is compared as any other is, and any other difference is a change: another weight or label, a list of another length. It is applied before `unset-is`, and either may be given without the other.
- **A started experiment** that rollout made, and the project leaves as it is, is then no change and no note: the plan has nothing to hold. One the project edits is still a held write, and a note, as for any experiment that is not a draft ("A write that waits for the item's state").
- **A write is not changed.** An update sends the project's value as written, and the plan's `from` is what Roblox gave, as read.
- **The paths** are names joined by `/`, none of them empty, within each element of the list. `assigned` is allowed on a `json` property that has a `read` and is compared whole: not `merge` and not `add-only`. Loading refuses the others, with the location (`properties.<p>.assigned`), and the contract says the same of a definition built another way (`bad-read`).
- **Where it is set.** `inGameConfigVariants` and `matchmakingVariants`, both for `variantMeta/variantId`.

### A read whose version goes backwards

Status: **Proposed**, written 2026-12-04 after the fortieth reading (round 50; see [11-decisions.md](11-decisions.md)).

One read of a config answered `200` with `entries: {}` and `conditionalRules: null` (seen live on 2026-12-04 at 21:13:44, once, not reproduced). A whole overwrite sends what it carries, so an answer like that can take every rule or every entry away. Roblox numbers each published config, so a read that is older than one already seen, or that says nothing of its version, is not to be trusted. A source says where its version is:

```yaml
read:
  published:
    op: GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}
    params: { universeId: $experience.id, repository: $id }
    version-at: /metadata/configVersion
```

- **The rule.** Every read of an item through the source is judged by the highest version the run has seen for that item and source (`VersionLog`, kept per kind in the `ContextCache` and in the `ContextRead` that every read of the kind is given). A read whose version is lower than that one, or is missing (or not a whole number) **after the run has seen one for the item and source**, is **unreadable**: it is recorded as a failed source, so every property it gives is unknown, and a warning says what was found (`the response has no version at ..., and a read earlier in this run showed version 30, so it cannot be told from an old one`, or `the response is version 29 ... and a read earlier in this run showed version 30: it is an old answer`). The same version is fine; a higher one raises what is held. A read that is refused does not lower it. **A read with no version is read as it is until the run has seen one** (round 51; since round 52 an *empty* read with no version is confirmed like any empty read, "A read that answers empty", so the start of a run no longer trusts one): `version-at` was seen live only on `InExperienceConfig` (`metadata.configVersion`), and the five other repositories Roblox allows answered 404 on the sandbox, so whether their reads carry it is not known, and refusing every read without it would have made every such repository unreadable. Once one read of the item and source shows a version (the plan's, which apply starts from, or any later one), a read that shows none is unreadable. The log keeps nothing for a read with none.
- **Where it is judged.** In `read_sources_status`, so the plan's read, apply's own plan, the read that carries a value just before a call, the guard's read and the read that confirms a write are all judged. The plan keeps the versions it saw (`Plan::versions`, not part of the JSON output), and apply starts its log from them, so a read just before a write that is lower than the plan's is unreadable too. A read made with a `ContextRead::default()` (the draft check of `blocked-by`, the experiment list) starts a log of its own, which has seen nothing, so nothing is caught there.
- **What it does to the item.** The plan skips every property the read gives (`the live value could not be read`), and apply holds what carries them. It never sends a value from such a read.
- **Allowed** on a source under `read` only (loading refuses a value that is not a pointer, or an empty one, with `read.<source>.version-at`). The contract checks the pointer against the response schema (`unknown-pointer`) and that the field is typed as a whole number (`bad-read`).
- **Where it is set.** The `published` source of `config`: `/metadata/configVersion`. The draft source has none: a draft has a hash, not a version.

### A read that answers empty

Status: **Proposed**, written 2026-12-05 after the forty-second reading (round 52; see [11-decisions.md](11-decisions.md)). Nothing here has run against Roblox.

Rounds 50 and 51 defended the values a whole call *carries*, from the reads made just before it. The forty-second reading found that the defence stood on the plan's read: a plan read with no members switched off the empty-read holds of the judgement and the guard, a read with no version at the start of a run was trusted, and one empty answer at the read that asks whether a change is already there dropped a planned change and ended the run with exit 0. So a read that answers empty is confirmed whichever read it is, and a source says so as data:

```yaml
read:
  published:
    op: GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}
    params: { universeId: $experience.id, repository: $id }
    version-at: /metadata/configVersion
    confirm-empty: { at: [/entries, /conditionalRules/rules], after: 10 }
```

- **The rule.** A response of the source is *empty* when the value at **every** pointer of `at` is absent, `null`, an empty map or an empty list, with a version or without one. Such a response is not used: after `after` seconds (through the client's clock) the source is called once more, and the later response replaces it. This is in `read_sources_status`, so it is made for **every** read of the kind through the source: the plan's, apply's own plan, the judgement's, the guard's, the "already as the project asks" read, each carried read, the create's own read and the read that confirms a write. A later read that cannot be read (a failed or rate-limited call, a body that is not JSON) makes the read unreadable, and so does a later read whose version went backwards or is missing after one was seen ("A read whose version goes backwards"; the first read's version counts as seen). The first read's warnings are dropped with it.
- **What is not delayed.** A response with a value at any pointer (one entry, one rule, a rule with no tokens), a 404, any other failure, and a read of another source (the draft's has no `confirm-empty`). A config that has entries but no rules reads at once.
- **A config really emptied on Roblox** reads empty at both reads and is read as empty: the plan shows the project's entries as a change and apply sends them. It costs the wait for every read of such a config (10 seconds each).
- **Round 51's confirmation stays.** A carried value that reads empty while the config has members at another pointer (a config with entries and no rules) is not an empty response, so it is confirmed by `Applier::carry_fresh`'s own wait as before ("A carried value that reads empty").
- **Allowed** on a source under `read` only. Loading refuses what is not `{ at, after }`, an empty `at`, a pointer that is not one, and an `after` that is not a whole number of seconds from 1 to 60 (`read.<source>.confirm-empty`). The contract checks every pointer against the response schema (`unknown-pointer` at `read.<source>.confirm-empty.at`). The model is `SourceDef::confirm_empty`, a `ConfirmEmpty`.
- **Where it is set.** The `published` source of `config`: `{ at: [/entries, /conditionalRules/rules], after: 10 }`.
- **The "already as the project asks" read** (round 53). A read just before a whole call that finds the project's values already there (something else published them, as a completion that rolled out the winner does) does not take the change as done when it finds **no members** in a property the plan read **with** members: the project's `entries: {}` or `rules: {}` was read as already true from two empty answers in a row (the answer and its confirmation), and the run ended with exit 0 and the change never made. The item is held instead, with the empty-read message (`held: <property> read empty just before the call to <address> ... where the plan read <n> members; nothing was sent for it; if it was emptied on Roblox, run again and the next plan, which reads it empty too, lets it go.`), the run fails (`N held`, exit 1), and a config really emptied on Roblox between the plan and the apply is planned as no change by the next run. A read with members, and a property the plan read empty, are as before.
- **An experiment answer is confirmed too** (round 53). The experiment kind has the same two keys. `list.confirm-empty: { at: [/experiments], after: 10 }`: when the survey of a config write reads the experiment list, rollout's state holds at least one experiment, and the list yields **no experiment**, the list is read once more 10 seconds later and the later list is used (a later list that cannot be read makes the survey fail as any unreadable list does: a held write while the state holds an experiment, "A winner that cannot be judged"). `read.main.confirm-empty: { at: [<in-game variants>, <matchmaking variants>], after: 10 }` on the experiment's own read: a read with **no variants** of either kind is read once more 10 seconds later, whichever read it is, and the later read is used. Before round 53 a list that answered `experiments: []` or a read with no variants, at the judgement's survey and the guard's, gave "no winner", and the project's value went over a kept winner. **What the wait costs.** A project with no experiment in the state does not wait for an empty list (there is no winner to protect), so it pays nothing for the list; every survey of a project whose state holds experiments that Roblox lists pays nothing either, since the list has members. A project that holds an experiment Roblox no longer lists (a discarded one) waits 10 seconds at each survey (the plan's, each update's judgement and each write's guard). An experiment read with no variants costs 10 seconds each time it is read (the survey reads an experiment only when it runs or is finished and held by state; the experiment kind's own plan and apply read a draft that has no variants yet 10 seconds late too).
- **Not covered.** A wrong answer is still needed to be wrong twice, ten seconds apart, to be believed. In numbers: to take a carried value away in a repository with no experiment in the state, the plan's read and its confirmation (the plan then reads no members), the two carried reads and the read after the wait must each be empty and confirmed empty: **eight** empty answers in a row, over at least 40 seconds of waiting. To drop a change the plan offered as "already as the project asks", the plan's read must show members and the "already" read and its confirmation must both be empty: that is now **held**, with no number (round 53). To free a kept winner's key with an empty experiment answer, the judgement's survey and the guard's must each answer empty twice (the answer and its confirmation): **four** wrong answers of a kind never seen (an experiment list with no experiment, or an experiment read with no variant); the plan's survey only shows the plan. To roll back a kept winner, the judgement's read and the guard's must each show the winner's key with another value, which is not an empty answer, and which no hold of this kind catches: **two** wrong answers of a kind never seen (an answer with no entries, or without the key, is held, "A winner a completion rolled out"). An answer wrong in some other way (a stale one with an older version is caught only when the run has seen a newer version) is not covered.

### A name with nothing behind it

Status: **Proposed**, written 2026-12-04 after round 48's live run (round 49; see [11-decisions.md](11-decisions.md)).

Roblox drops a rule `{ tokens: [] }` and keeps its name in `rulesOrder` (seen live on 2026-12-04, "After round 48" in `09-verification.md`): the published order then names a rule that is not there, and neither an overwrite with `rules: {}` and `rulesOrder: []` nor one with no `conditionalRules` takes that name away (the second's publish is refused as `EmptyDraft`: Roblox's own publish does not count the name as a change). A project that says no rules differed from Roblox for good, and while an experiment ran the rules change was a held write on every plan. A `json` list of names says what they must name:

```yaml
conditionalRules.rulesOrder:
  type: json
  read: published:/conditionalRules/rulesOrder
  names-in: published:/conditionalRules/rules
```

- **The comparison.** What is read for the property is the list less each text element that is not a member of the object at `names-in` in the same response (`source:/pointer`; a pointer that reaches nothing or `null` is an object with no members), in the list's order. So the plan, apply's read before a call and the read that confirms a write all see the order Roblox's own publish sees. A real name with a rule behind it, a different order and an element that is not text are compared as any other.
- **Both sides (round 50).** The project's list is filtered the same way before it is compared (`keep_named_desired`): a name that is no member of the project's own rules is left out, where the project's rules are the value it sets for the property whose `read` is the `names-in` pointer (`conditionalRules.rules`), or, when the project leaves that property out, what Roblox has of it in the same read (`null` there, or in the project, is no rules). A project order that names a rule it lacks (as `rollout import` writes one for a config whose order Roblox left dangling) is then the same as Roblox's, so the plan is clean and no write is held for it; round 49 filtered only Roblox's, and such a project never converged. A change that is offered shows the project's list less those names. When a side cannot be told (the project's rules are not a map, or Roblox's cannot be read) the list is kept as it was.
- **Not readable.** When the object cannot be read (its source failed, or what is at the pointer is not an object), the list is kept as Roblox gave it: the object's own property warns for itself, and one damaged field makes only its own property unknown (requirement 1). The list's own read failing makes it unknown as always.
- **Allowed** on a `json` property that has a `read`, not `merge` and not `add-only`, with a source the property reads (loading refuses the others, with `properties.<p>.names-in`). The contract checks the pointer against the response schema (`unknown-pointer`) and says the rest of a definition built another way (`bad-read`).
- **Where it is set.** `conditionalRules.rulesOrder` of `config`. The model is `PropertyDef::names_in`, `keep_named` and `keep_named_desired` in `observe.rs`.

### A rule with nothing in it

Status: **Proposed**, written 2026-12-04 after round 48's live run (round 49; see [11-decisions.md](11-decisions.md)).

The spec calls `{ "tokens": [] }` "an explicit empty rule"; live, Roblox drops it and keeps its name in the order ("A name with nothing behind it"). The plan therefore does not send one:

```yaml
conditionalRules.rules:
  type: json
  members-need:
    at: /tokens
    text: "Roblox drops a rule with no tokens and keeps its name in the order; give it tokens or take it out (...)"
    with: [conditionalRules.rulesOrder]
```

- **The rule.** A project value that is a map with a member that has nothing at `at` (missing, `null`, or empty: text, a list, a mapping) is not sent. The property and each property in `with` that the project sets leave the project's values for the item: each is a **skip** (`configs.X.conditionalRules.rules is not sent: rolloutRule has nothing at /tokens. <text>`), in the plan and in apply, not a held write, so a job that stops on held writes is not stopped by it. Nothing else of the item is held: a call that carries them anyway (the overwrite of an entries change) takes them as Roblox has them, from the read just before the call, never the project's.
- **The model.** `rollout_resources::hollow_members` finds the members; `plan::without_hollow` takes the properties out of the values the plan goes on with (for an update and a create alike), so the plan and apply send the same. A skip of a property that is not among the project's values is not an unread value (`companions::unread_names`): it does not hold back the changes that carry it.
- **Allowed** on a `json` property with a `write`. Loading refuses the others and a `with` that is not a list of names (`properties.<p>.members-need`); the contract checks each name in `with` is another property of the kind (`bad-write`).
- **Not verified live:** emptying real rules. Only the empty rule was tried. Whether `rules: {}` and `rulesOrder: []` clear rules that have tokens is not known, and `docs/guide/project-file.md` says so. The disagreement with the spec is recorded in `overlays/conditional-rule-empty-is-dropped.yml`.

### A rule a value must meet

Status: **Proposed**, written 2026-12-04 after the live run of draft experiments (see [11-decisions.md](11-decisions.md)).

Roblox refused a draft experiment's name and duration with a message that states a rule the spec does not. The plan can know the rule, and say so before anything is sent. A `string`, `integer` or `number` property with a `write` says it:

```yaml
name:
  type: string
  check:
    first: [letters]
    only: [letters, digits, "_", "."]
    max-length: 100
    text: "Roblox's message, 2026-12-04: a name \"must start with a letter, ...\"."
```

| Key | For | Meaning |
|---|---|---|
| `first` | text | The first character is one of these: `letters`, `digits`, or one character written out. |
| `only` | text | Every character is one of these. |
| `min-length`, `max-length` | text | The number of characters. |
| `min`, `max` | numbers | The value, both ends allowed. |
| `text` | all | Required. Why: Roblox's own message, or the spec's words, with the date. It ends the plan's message. |

- **When it is judged.** For a value rollout would send, once the plan knows what that is: every value of a create or a replacement, and the value of each change of an update, after it is normalized. A value equal to what Roblox has is no change and nothing sends it, so it is not judged (a project that holds the name Roblox gave a running experiment, which the rule refuses, plans no change for it and is not stopped), and nor is a write that is held, which is not sent. A value that breaks the rule stops the plan with the location, what is wrong, and the rule (`experiments.greeting.name: name has ' ' at position 9, and may hold only letters, digits, `_`, `.`. The rule: ...`). Nothing is sent, and every other resource is left unplanned, as for any value the project cannot be read as. A `null` is no value and is never refused. **Import** writes the value Roblox has, as Roblox has it, even when the rule refuses it, and says so in a note for the label and the property that names the rule (`experiments.oldTest` `name`: `Roblox holds a value that rollout's rule for this property refuses, and it is written to rollout.yml as Roblox has it ...: <the message and the rule>`): the value stays in the project until a person changes it, and the change is then judged.
- **Letters and digits** are those of any script (`char::is_alphabetic` and `is_numeric`), so a rule never refuses a value Roblox might accept; the live record saw only ASCII.
- **Not invented.** A rule is written only from a message Roblox gave or from what the spec says, and `text` says which. The experiment's name and duration cite the live record; its exposure (0 to 100) cites the spec.
- **Loading refuses** a `check` that is not a mapping, has an unknown key, has no `text`, states nothing, has a part that does not fit the property's type (`max-length` on a number, `min` on a string), has a `min` above its `max` (or a `min-length` above its `max-length`), names a class other than `letters`, `digits` or one character, or is on a property with no write (`properties.<p>.check`). The contract says the same of a definition built another way (`bad-write` at `properties.<p>.check`).

### A list of text

Status: **Proposed**, written 2026-12-02 (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

Roblox types a campaign's creatives as decimal text: `["111"]`, in what it returns and in what an update takes. YAML reads an unquoted `111` as a number, so a project that wrote `creativeAssetIds: [111]` never equalled what Roblox returned: every plan offered to add it, an apply sent a number where the spec says text, and nothing confirmed it. A `json` property whose value is a list of text says `text-elements: true`.

```yaml
properties:
  creativeAssetIds:
    type: json
    add-only: true
    text-elements: true
    read: campaign:/creativeAssetIds
    write: [create:/creativeAssetIds, money:/creativeAssetIds]
```

- **When the project is loaded.** A whole number in the list becomes its decimal text, so `[111]` is `["111"]`, and `[111, "222"]` is `["111", "222"]`. Text stays as it is. Anything else is refused with the property's location and the place of the element: `adCampaigns.summer.creativeAssetIds: element 1: expected text or a whole number, which is sent as its digits; found 1.5`. A value that is not a list is refused too (`expected a list of text; found "111"`). This is `normalize_desired`, so `plan`, `apply` and `import` all do it, before anything is read. A `default` is turned into text in the same way, when the definition is loaded.
- **When Roblox answers.** The list Roblox returns is read the same way: an element that is a whole number is its decimal text, so that the two sides are compared as text. An element that is neither text nor a whole number makes the property unknown, with a warning that names the element (`/creativeAssetIds/1`). A value that is not a list is left as it is, for the comparison to say.
- **The text is what is compared and sent.** Two lists are equal as lists are (`add-only` compares them as "contains"). The body of a create or an update carries the text.
- **Import** writes the list in its text form, and leaves out a value that is not a list or holds something that is not text, as it does for any value the project could not set (see "What `import` writes").
- **It is only for a list.** `text-elements` is a key of a `json` property, and of nothing else (`` `text-elements` is only allowed on a `json` property `` when the definition is loaded). The contract checks it against the spec: what the property reads and what it writes is a list where the spec types it, and where the spec types the elements, they are text or an enum of text (`bad-read` at `properties.<p>.read`, `bad-write` at `properties.<p>.write`). A field the spec gives no element type for is not checked.

### Sealed values

Status: **Proposed**, written 2026-12-01 (decisions 18 to 22 in [11-decisions.md](11-decisions.md)). Roblox accepted a secret created, changed and rewritten this way on 2026-12-01 ([09-verification.md](09-verification.md)); retrieving the value inside a game has not been checked.

Roblox takes a secret's value only encrypted with the experience's public key, and never returns it. A `sealed` property carries such a value.

```yaml
# resources/secret.yml
context:
  publicKey: key:/secret
  keyId: key:/key_id
properties:
  value:
    type: sealed
    seal: $context.publicKey
    write: [create:/secret, value:/secret]
```

```yaml
# rollout.yml
secrets:
  DISCORD_WEBHOOK:
    value: { env: DISCORD_WEBHOOK_URL }
    domain: discord.com
```

- **The value is never in `rollout.yml`.** The project names an environment variable, as `{ env: NAME }` (letters, digits and underscores, not starting with a digit). A literal is an error at its location, before anything is read: `a secret's value is not written in rollout.yml; name an environment variable: value: { env: NAME }`. The error does not repeat what was written. The binary loads `.env` from the project folder at startup, so a local `.env` works as it does for credentials.
- **`seal` is a `$context.<name>` expression** for the public key, base64 of 32 bytes. The key and its ID are context values like any other ("Context values"), but they are read when the call that needs them is built, at apply time, once for the run, and not when the plan is made: a plan does not read them. A key that is not 32 bytes of base64 fails the call: `the public key Roblox returned is not a 32-byte key`.
- **It is sent on create, when asked, and with a change that needs it.** rollout cannot read a value back (read grade `none`, [05-resources.md](05-resources.md)), so it cannot tell whether the variable differs from what Roblox holds. A `sealed` property of an item that exists is never compared and never a change. `rollout plan` and `rollout apply` take `--rewrite <address>.<property>`, repeatable, such as `--rewrite secrets.DISCORD_WEBHOOK.value`: send that value again. Naming an address or property the project does not have, a property that is not `sealed`, or an item that does not exist on Roblox yet is a usage error (exit 64) that says which. No fingerprint of the value is kept anywhere, state included.
- **The plan** shows `value: (sealed, from $NAME)` for a create, and `value: (sealed, from $NAME; sent again because of --rewrite)` for a rewrite. `plan --json` carries `{ "env": "NAME" }` as the value and never the value. When the variable is not set, or is empty, the create or the rewrite is a skip, `the environment variable NAME is not set`, and nothing is sent for it. A secret cannot be created without its value, so the whole create is skipped; and a `sealed` property that writes to `create` and that the project does not set also skips the create: `a secret cannot be created without it: set secrets.X.value`.
- **Apply** reads the variable only when the call is built, seals it with the key and key ID read for that call, encodes it in base64 and puts it in the body. If the variable is no longer set by then, the call is skipped. If Roblox refuses the call, it fails with Roblox's message and `; if Roblox refused the public key, run rollout plan again`. After a create or a rewrite the value is reported under `wrote:` and is never `unconfirmed`: there is nothing to read.
- **It is a companion only where it is listed.** A `sealed` property takes none from a `mask` or a `whole` target, is nobody's companion through them, and is never compared. It is in a call when it is created or rewritten, and when another property lists it in `sent-with` and that property changes: Roblox refuses a change of a secret's domain without the value (seen live on 2026-12-01: `Secret content required`), so `domain` says `sent-with: [value]`. The value is then read from its variable when the call is built and sealed, exactly as for a create, and is never taken from Roblox. If the project does not set it, the change is skipped: `value must be sent with it: set secrets.X.value`; if its variable is not set or is empty: `value must be sent with it, and the environment variable NAME is not set`, before the public key is read. The plan lists it under `sent with it:` as `value: (sealed, from $NAME)`. Put the key ID in the `fixed` of the target the property writes to; a rewrite alone then sends the value and the key ID, and no other property.
- **The plaintext goes nowhere else.** It is held in a type whose `Debug` prints `<sealed>`, overwritten when it is dropped, and never in the plan, state, `--json` output, an error, a warning or a debug text.
- **Import** never writes a `sealed` property. For a kind that has one, it adds one line to its notes: `secrets: values cannot be read; add value: { env: NAME } to create or rewrite one`. **`rollout check`** ignores the property.

### What a read produces

Reading a property gives one of three results, as in `rollout-lenient`:

- **Known**: a value in the same form `rollout.yml` uses. Enums are translated to their `name`.
- **Absent**: nothing set. The field is in the response and is null, or it is missing and the property says `omitted-when-unset`. If the property has a `default`, the result is known with that value.
- **Unknown**: something was there and could not be used, the source failed, or the response has no such field. A warning says why.

A missing field is not taken to mean "not set", because a field Roblox renamed looks exactly the same. If it were read as unset, the plan would offer to write the property on every run and could never confirm it. So it is unknown: the property is skipped, with a warning that names the field, until a patch points the read at the new field or marks it `omitted-when-unset`. A value from any read alternative wins without warnings; otherwise an unusable value or a non-null parent with the wrong shape makes the property unknown regardless of `omitted-when-unset` or `default`, with a warning naming the offending pointer and the expected and found types, while a missing field makes it unknown only when no alternative was null and the property does not say `omitted-when-unset`. A null anywhere on the way counts as a null: if `priceInformation` is null, the price under it is not set. `omitted-when-unset` can also name the one field that is left out, as a pointer (see "Properties"). A missing field is then not set only when the field's parent is there as an object; if the parent is missing, or the field is there and what follows it is not, the property is unknown. A `whole` update never takes a missing field for an absent one on its own: what it cannot read skips the change, with the warning, and what is absent (per the rules above) is left out or sent as its `default`. A project can mark a property itself, without a release: `rollout patch new <name> --property <kind>.<property> --omitted-when-unset`.

### What `import` writes

Status: **Proposed**, written 2026-12-02 (see [11-decisions.md](11-decisions.md)). Import turns what a read produced into `rollout.yml`. A property that is read-only, absent, or equal to the definition's `default` is not written. Beyond that it follows two rules, each of which keeps a later command from refusing the project or from planning a change that spends.

- **A value the project could not set is left out.** Every value import is about to write goes through the check the project's own values go through (`normalize_desired`): an enum value marked `read-only`, a list of a kind that can only be added to that is not a list, and any other value that check refuses. One that fails is not written, and import says so for each, in its list of what it skipped: `<address>.<property>: <value> is set by Roblox and cannot be written; left out of rollout.yml` (for an enum value; for another, what the check says in place of `<value> is set by Roblox and cannot be written`). Without this, a campaign Roblox lists as `cancelled`, or made in Ads Manager with an objective the API does not create, was written into the project, every later command refused the project, and the quick way out, taking the campaign out of `rollout.yml`, cancels it. The binding is made all the same, since the item is on Roblox and rollout manages it.
- **A value Roblox has queued is written, not the one it has now.** For a property with `scheduled`, when Roblox reports another value queued, the project gets the queued one, and import notes it in a list of its own, after the skips: `<address>.<property>: Roblox has <live> now and <queued> queued (from <time>); rollout.yml gets the queued value`. The time is what `scheduled-at` reads, and the words in parentheses are left out when it reads nothing. Without this, import wrote the budget that a queued cut was about to replace, and after midnight the plan offered to raise it back, which is spending. A queued value equal to the live one, and a property with nothing queued, are written as they are with nothing said.

## Grades

The grade is derived, not declared:

| Property | Grade |
|---|---|
| type `file` | identity |
| type `flags` | full. A flags property has `members` and no `read` of its own. |
| no `read` | none |
| anything else | full |

## Files

A `file` property's `read` gives an identity: an asset ID or a version number. It is never compared with file contents.

**A file record whose identity was not read (round 31).** State keeps for a file the hash of the local file and the identity Roblox gave. `rollout state bind` records a file without one when it carries the file a started create sent, and when it is asked to record the project's files (`--file-is-current`): it reads nothing from Roblox, so the record has the identity `unread` (`UNREAD_FILE_IDENTITY`). A plan takes an `unread` file as the item's own, whatever Roblox shows, and says so in a note named `(file identity)` under the resource (`<property>: the file is recorded as the item's own, but its identity was never read from Roblox ...`); the plan makes no change for it. **The first apply that reads the item records the identity**: for each resource the apply does not replace (an update or no change), whose state has a file record with the identity `unread` and the hash of the file the plan read, and for which the plan read a live identity, the identity replaces `unread` and state is saved, so the next plan compares as it does for any file. This is so for every kind with a file (passes, products, badges, assets, thumbnails, and the like), not only thumbnails, and an apply whose plan has no change does it too (`Plan::records_identities` is true; the engine's `apply_plan_with` goes on, taking the lock and saving state, and the command asks nothing since nothing on Roblox changes). A file whose identity the plan could not read stays `unread` until a plan reads one; a change made on Roblox before the first apply that read the item is not seen, since nothing says what the item held before. `unread` does not turn comparison off for good.

**Adopting an item with the project's files (round 31).** `rollout state bind <address> <ID> --file-is-current` records, for the label `<address>` of the project (it must be in `rollout.yml` for the environment, and its kind must have a file property), each file property the project sets to a path with the hash of that file now and the identity `unread`, whether the bind is a new one, a `--force` one or one for a label already bound to that ID (which only replaces its file records; the other binds refuse a bound label). It refuses, saving nothing, a label the project does not have, a kind with no file property, a label that names no file, and a file that cannot be read, and it says what it recorded. It exists because rollout cannot tell which item holds which file when Roblox re-encodes the image (Import, above), and must not guess: the person names the item, and the file is recorded as that item's image whatever the item holds. The engine's `bind_binding_with_files` and `rebind_binding_with_files` do the recording.

**Import does not record a download over a file record of the project's own (round 32; Proposed, `docs/11`).** When state binds a label and holds a file record for a property, and the project names that property's file at a path other than the one import would download to (`assets/<section>/<label>/<property>.<ext>`), import leaves the record alone, for every kind with files: it makes no download for it, writes none and records none, and its output has a line for the property that says so (round 33: `state already holds a file record for this property (the hash of the file that was uploaded or imported for it and the identity Roblox gave, not a path), and the project names <path>, which that record may not be for, so the record is left as it is ...`; state keeps a hash, not a path, so the line does not say the record is for the project's file). The record is for the project's file, Roblox serves another one (it re-encodes an uploaded image, so a thumbnail's never equals the project's file), and a download recorded over it made the next plan upload the file again and delete the old item (seen live, X4). With `--overwrite-files` the download is written to import's own path, as the flag says, and is still recorded as nothing (the line says so). The guard that was there stays: a file at import's own path with a record in state is kept, with `a file already exists at <path>`; and a label with no file record, or a project that names no path, is imported as before.

`import` lists download sources, best first:

| Key | Meaning |
|---|---|
| `op`, `params`, `anonymous` | The call to make. |
| `location` | Pointer to a URL in the response. rollout then downloads that URL with no credentials. |
| `body` | `true` when the response itself is the file. Use this or `location`. |
| `lossy` | `true` when the download is a re-rendered copy, such as a thumbnail. |

An entry may instead name a URL that a source already returned, with no further call:

```yaml
import:
  - url: item:/mediaAssetUrl
    lossy: true
```

`url` is written as a property's `read` is: `item` or a source under `read`, then a pointer, which may use a selection step. rollout downloads what it reads there, with no credential. An entry has `op` or `url`, not both. When the URL is not there, or the download fails, the next entry is tried.

`extension` is the file extension import uses when the download does not say.

## Labels

Import needs a name for each existing item.

```yaml
label:
  fixed:
    - { when: main:/root, equals: true, use: start }
  from: main:/displayName
```

- `fixed` rules are tried first. The first whose pointer reads as `equals` gives the label.
- Otherwise the text at `from` is turned into a label: lower camel case, letters and digits only, starting with a letter. A value that is not text, or an empty result, becomes the kind's name.
- **A label from several fields.** `from` may be a list of pointers: `from: [item:/repository, item:/version]`. The texts of all of them are joined in order (a whole number is taken as its digits) and made a label as above: version 3 of `InExperienceConfig` is `inExperienceConfig3`. A field that cannot be read (missing, null, a list, a fraction) leaves no label to make, and the kind's name is used. An empty list is refused (`label.from`), and so is any entry that is not `source:/pointer` (`label.from[<n>]`); the contract checks every field against the response (`label.from[<n>]`, `unknown-pointer`) and that none is a json property's. A config's revisions use it: Roblox gives a revision's ID as text made only of digits, which leaves no letter to make a label of, and a label that was only a number by position moved to another revision when one was let go.
- If a label is already taken, a number is appended: `vip`, `vip2`.
- **`~` is reserved.** A label of the project cannot hold `~`: the record of a replacement left half done is kept in state under a label with `~old` after it ("An ID made of pieces"), and a label of the project with one could be taken for such a record. A label that holds it is refused where the project is loaded (a section, an override, a fragment's name or a section file's key) and again by the plan, with its location: ``localizationEntries."play~old": a label cannot hold `~` ...``. **The refusal says how to rename it (round 27)**: a label that held `~` before round 26 is bound in state, and renaming it only in the file would make the next plan remove the item and create another, so the message gives ``rollout state mv <section>.<label> <section>.<renamed> --env <name>`` with the rename filled in (`~` made `-`, as in ``rollout state mv passes.vip~gold passes.vip-gold --env <name>``), to be run for each environment after the label is renamed in the file.

## Contract rules

A test checks every definition against the pinned spec. These are errors:

- an `op` that the spec does not have;
- a parameter name the operation does not list, on any `params`;
- a `read`, `items`, `id`, `page.next` or `location` pointer that is not in the operation's 2xx response schema, unless the property is `undocumented`;
- a `read` that names a source the definition does not have;
- `$value` outside a file `import`, or `$parent.id` with no `parent`;
- an enum with duplicate names or wire values, compared ignoring case, or duplicate numbers (loading refuses two values that share a wire value, so only a definition built another way can break that part of this rule here);
- a `page.param` the list operation does not accept;
- a `flags` member whose pointer is not a boolean in the schema.

Array indices in a pointer match any element of the array in the schema.

A second check, run nightly against the sandbox, calls every read and confirms the fields are really there. It is what moves a property's `verified` level.

## Writes

Status: **Proposed**, written 2026-12-01 for milestone M5. Nothing here has been run against Roblox yet.

Writes mirror reads. A read names a source and a pointer into its response; a write names a target and a pointer into its request body.

```yaml
create:
  op: POST badges/v1/universes/{universeId}/badges
  params: { universeId: $experience.id }
  body: multipart
  id: /id                       # where the new resource's ID is in the response
  costs-robux: true

update:
  main:
    op: PATCH badges/v1/badges/{badgeId}
    params: { badgeId: $id }
    body: json
  icon:
    op: POST publish/v1/badges/{badgeId}/icon
    params: { badgeId: $id }
    body: multipart

remove:
  set: { enabled: false }       # Roblox cannot delete a badge, so removal disables it

properties:
  name:
    read: main:/name
    write: [create:/name, main:/name]
  enabled:
    read: main:/enabled
    write: [create:/isActive, main:/enabled]
  icon:
    type: file
    read: main:/iconImageId
    write: [create:/files, icon:/Files]
```

### Targets

`create` is one target, named `create`. `update` holds one or more named targets. A target is one call.

| Key | Meaning |
|---|---|
| `op`, `params` | As for a source. Writes are never `anonymous`. |
| `body` | How the request body is built: `json`, `multipart`, `raw` or `none`. |
| `mask` | For `json` bodies only, on `create` or an update target. The name of a query parameter that lists the fields being written, comma-separated. Cloud v2 updates need this (`updateMask`). |
| `id` | `create` only. Pointer to the new resource's ID in the response. Or `$property.<name>` expressions, one written alone or a list: the new item's ID is the project's values of those properties, joined by `/`, when the response does not say it. See "A create the list shows under another ID". |
| `identity` | Optional. Pointer in the response to the new identity of the file this target uploaded, such as a version number. |
| `costs-robux` | `true` when the call can spend Robux. It is skipped unless `--allow-purchases` is given. |
| `spends-money` | `create` only. `true` when the create commits real money (an ad campaign's budget, paid by a card, an invoice or ad credit), whatever it carries. It is skipped unless `--allow-spending` is given, a flag of its own. See "A guard on spending". |
| `whole` | Update targets only. `true` when the call replaces everything it can write, as overwriting a config's draft does: a field left out is cleared. Every property written to the target is then sent on every call to it: the project's value, else the live value, else the `default`, else left out when the item has none. **The live value is the one the plan read, except for a kind with a guard** (`only-when` or `gone-when`, "A write that waits for the item's state"): apply reads the item again just before the call, for the guard, and takes the live values it carries for what the project leaves out from that read, so a field changed on Roblox between the plan and the call (while `rollout apply` waits at its prompt) is sent as it is now. That holds for every field the call carries and the project leaves out, whether or not the plan saw it set: a description or a targeting rule a colleague set in the Creator Hub after the plan is in the call as the read shows it, and not cleared by the full replacement. A field the fresh read cannot give (it is there and mistyped, or its source failed) is not guessed: the update is held, as an unread value is. A kind with `blocked-by` takes every field a whole call carries beside another change and the project leaves out, from two reads of its own just before the call (round 48, generalised in round 49, confirmed in round 50: `Applier::carry_fresh`; the plan's note names the blocked property, the others show as `(from Roblox)` under `sent with it`), for **every repository of the kind**, not only those `blocked-by` names, so a config managed for its rules only sends the `entries` Roblox has then, never the plan's, a config managed for its entries only sends the rules and their order Roblox has then (a rule added after the plan's read is kept), and a completion in the same apply that published into them is in what is sent. **A carried value is sent only when the two reads agree and it is not empty where the plan read members** (round 50): one wrong answer must not take every rule or every entry away (see "The guard before every config write"); and every write of such a kind passes the guard. A kind with neither a guard nor `blocked-by` makes no such read and sends the plan's values; that is a known limit of `whole` for such a kind. (Round 50 left five other kinds as they are: `customSignal`, `dashboard`, `playerAttribute`, `scoringConfiguration` and `serverAttribute` have a `whole` update, no guard and no `blocked-by`, so a value their whole call carries and the project leaves out is the plan's read, as before. The `experiment` kind's whole update takes its carried values from its guard's read.) Not allowed with `mask`. |
| `after-all` | Update targets only. Text: one sentence saying what making the call before the others would do (`resuming first would spend on the old values`). Its presence says that the call goes after every other call the resource makes in the run, wherever the target is written under `update`, and is made only if each of them was made: a call that was refused, held or not sent holds it back, and the report says which change was not made, with the sentence. See "A call that goes last". |
| `after-changes` | Update targets only. Text: one sentence saying what making the call before the item's other changes would do (`starting first would run the experiment on the values it had before the project's edits`). Its presence says that the call goes after every other call the resource makes in the run, as `after-all` does, and is made only if every other change of the item in the run was made: a change that was held, refused, skipped as unreadable or failed holds it, the item fails, and the plan holds it too. Not with `after-all` or `even-if-unsaved`. See "A move that waits for the item's other changes". |
| `even-if-unsaved` | Update targets only. `true` when the call is still sent to a new item whose ID the run could not save, before the run stops. Roblox cannot create a campaign paused, so its pause is an update straight after the create, and a run that stopped between the two left the campaign running, with the entry that holds its address keeping every later run from pausing it. Only a call that commits no money, and that does not go after every other call (`after-all`), is one. See "A call that is sent when the ID of a new item could not be saved". |
| `fixed` | Optional. Body fields sent on every call to this target, as pointer to value. A value is a constant, or `$id`, `$experience.id` or `$parent.id` as in `params`, and on an update target and `remove` also `$id.<n>`, a piece of an ID made of pieces ("An ID made of pieces"). An ID is sent as text; written as `{ value: $experience.id, type: integer }` it is sent as a JSON number, for a field the spec types as an integer. On an update target a value may also be `$property.<name>`, the value the item has ("A property's value in a parameter"). On `create` a value may also be `$idempotency`, a key made from the request ("A key bound to the request"). |
| `confirmed-by` | `remove` calls only. A pointer with one `$id` segment, to the flag in the answer that says whether this item was removed. See "A removal whose answer says whether it was made". |
| `replace-after-listed` | `create` only, and only for a kind with a `list`, a `remove` call and an ID Roblox gives. `true` when a replacement made by this create removes the old item only once the list shows the new one. See "A replacement that waits for the list". |
| `approved-when` | `create` only, with `replace-after-listed`. `{ at: <pointer>, is: <value>, refused: <value> }`: the replacement removes the old item only once the list's row of the new item has `is` at `at`; `refused` says the item was refused, and the old item is kept with that said. See "A replacement that waits for the list". |
| `starts-as` | `create` only. A mapping from a property of the kind to the value a new item reads as for it (`{ state: draft }`): a project's value that is the one listed asks for nothing, and the guard of each call the project's values make after the create is judged against these values. See "What a new item reads as". |
| `warn-when` | `remove` calls only. `{ at: <pointer>, is: <value>, text: <sentence> }`: the plan and the apply say `text` under the removal of an item whose list row has `is` at `at`. See "A removal that warns". |
| `not-found-is-not-gone` | `remove` calls only. Text: one sentence, from Roblox's document, saying what a 404 answer means for this kind and that the item was not removed. Its presence says that a 404 to the removal does not mean the item is gone: apply then fails the removal, with that sentence, and keeps the item in state. Without it a 404 is taken as the item already gone. The same holds for a guard's read: a read that answers 404 is not "gone" for such a kind (see "An item that is gone"). It is not allowed on `create`, on an update target or in a `then` call (`` `not-found-is-not-gone` is only allowed on `remove` ``, when the definition is loaded). See "Remove". |

Body kinds:

| Kind | The body is |
|---|---|
| `json` | A JSON object. Each property is set at its pointer. |
| `multipart` | A form. A pointer names a form field. A `file` property becomes a file part; every other property a text part. A field the spec types as a list of binary parts (`files`) is filled by one part: see "A form field that takes several files". |
| `raw` | The bytes of the one `file` property written to this target. The content type comes from the file's extension. The property's write pointer is not used; write it as `target:/`. |
| `none` | Empty. The call itself is the write. |

### A property's `write`

`write` is `target:/pointer`, or a list of them. Each entry says: when that target runs, put this property's value there.

- A property with no `write` is never written.
- An `enum` is sent as its `wire` value.
- A `flags` property has no `write` of its own. Each member carries one: `members: { desktop: { read: cloud:/desktopEnabled, write: cloud:/desktopEnabled } }`. A member may still be written as a plain `source:pointer` string when it is read-only.
- A property whose value selects the call, such as activating an experience, uses `write-when`: a map from value to the call it chooses. An entry is written in one of two forms.
  - **A target's name**: `write-when: { true: activate, false: deactivate }`. The target must have `body: none`: the call itself is the write.
  - **`target:/pointer`**: `write-when: { paused: status:/status, active: resume:/status }`. The target has a `json` body, and the property's value goes at the pointer, in its wire form as `write` puts it, but only when the value is the entry's: a property whose value chooses between two calls of one operation (a campaign's pause and its resume, which differ in when they are made) writes the same field of each. The value goes into no other call. The target has no `mask`, is not `whole` and the pointer names a plain field (not `/`, not a position in a list): what shares a field with it is written together by `write`, which does not depend on the value, and an entry cannot say that. Loading refuses an entry that breaks any of this, with its location (`properties.<p>.write-when.<value>`), and so does the contract check for a definition built another way.

  A key is matched against the desired value by its text, because YAML does not keep the difference between `true` and `"true"` in a map key. A value that no entry names is written by no call: the plan skips it with `rollout cannot write <property>`. A property has `write` or `write-when`, never both. The calls run in the order of the targets, and a target marked `after-all` goes after the others ("A call that goes last").
- For a `multipart` target the pointer is a single segment: the form field's name.
- **A value in a parameter.** Some updates take the new value in the query or the path, with no body: setting an experience's source language is `PATCH .../source-language/games/{gameId}?languageCode=fr`. Give the target `body: none` and use `$value` in its `params`; the one property that writes to it says `write: target:/`. The value is sent in its wire form, as text.
- **A value as the body.** Some updates take the new value as the whole body: turning on automatic translation for a language is a PATCH whose body is `true`. Give the target `body: json`; the one property that writes to it says `write: target:/`, and its value is sent in its wire form, as JSON. Such a target has no `fixed`, no `mask` and no `whole`, and no other property writes to it; `create` may be one too. A null has no wire form here: it is an error when the call is built.
- **Every call carries its companions.** Whatever puts a property into a call (a change, a mask, a `whole` target, `sent-with`, a property a create could not carry, a value that removes an item by `set`), the properties that must be written with it are added too, and theirs, until nothing more is added. For the calls that follow a create, what the create carried counts among the values to send: an overwrite after a create carries everything, not the leftover alone. The plan prints `sent with it:` under a change that takes others along, then each property it sends with its value and where the value comes from, one to a line: no suffix for a value the project sets, `(from Roblox)` for one Roblox returned, `(default)` for the definition's default (also when Roblox returned nothing for a property and the definition's `default` stands in for it: the origin is carried from the read to the plan, so a config whose `conditionalRules` reads back null shows its two carried values as `(default)`), a carried value is never cut, and a change whose own value is cut at 80 characters says `… (cut; rollout plan --json has all of it)` on its line, and, for a sealed value, `(sealed, from $NAME)`; a property's `doubt` follows its line as `in doubt: ...`. `plan --json` gives each change a `sentWith` list of `{ "name", "value", "from" }`, `from` being `project`, `roblox`, `default` or `environment` (for a sealed value, `value` is the variable's name), with the property's `doubt` when it has one. `Plan::to_json()` in the engine has `sentWith`; the binary adds only the `doubt`. Apply's report is unchanged.
- **Properties written together.** On a `multipart` target the mask lists the document's own paths, so two properties are written together only when they share the form field and the first segment inside its document: an asset's name and its description are separate. A mask names top-level fields, so on a target with a `mask`, properties whose pointers share a first segment are one field to Roblox: a social link's title and its address both sit under `/twitchSocialLink`. Whenever one of them changes, apply sends all of them, taking the unchanged ones from the project. If the project does not set a companion, or its live value could not be read, the change is skipped with a reason, because sending one alone could clear the other. Whether Roblox would in fact clear it is not yet tested; this is the safe reading. On a target marked `whole`, every property written to it is sent on every call, but the project need not set them: a property the project sets is sent with its value, one it does not set with its live value as the plan read it, or with its `default` when Roblox has none and the definition gives one, and is left out when there is no value at all (the item does not have it, and leaving it out keeps it so). Only a property whose live value could not be read skips the change (a file is never taken from Roblox). The plan lists the properties sent with live values under `sent with it`.
- Field names are matched as the spec spells them. The badge icon upload's field is `Files`, with a capital.

### A property's value in a parameter

Status: **Proposed**, written 2026-12-02 (see [11-decisions.md](11-decisions.md)). The `params` form passed a live round trip on the sandbox the same day (thumbnails in other languages). The `fixed` form of an update target was added after the live check of a custom signal (2026-12-02): rollout's own update with the configuration's ID in its body has not been run against Roblox, only the same body sent by hand, which was accepted.

Some calls name an item by a value it has, and not by its ID: a thumbnail's language is in the path of the call that uploads it, the call that changes its alt text and the call that deletes it. `$property.<name>`, in the `params` of `create`, an update target and `remove`, takes the value of the kind's property `<name>` there. In the `fixed` of an update target it takes the same value into a field of the body ("In the `fixed` of an update target" below).

```yaml
create:
  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/image
  params: { gameId: $experience.id, languageCode: $property.language }
  body: multipart
update:
  alt:
    op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/alt-text
    params: { gameId: $experience.id, languageCode: $property.language }
    body: json
    fixed: { /thumbnailId: { value: $id, type: integer } }
remove:
  op: DELETE gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/{imageId}
  params: { gameId: $experience.id, languageCode: $property.language, imageId: $id }
  body: none
properties:
  language:
    type: string
    read: item:/language
    recreate: true
```

- **One expression for every call, and the value is the item's.** In a create it is the value the project sets: a replacement's create takes the project's new value. In a call on an existing item (an update target, `remove`) it is the value the item has on Roblox, read afresh for the call, from the kind's list and sources as a read is; so the removal of the old item of a replacement names the old item's language, whatever the project says now. For an item the run has just created, it is the project's value, which the item was created with, and no read is made: the calls that follow the create in the run, and the calls a definition marks `even-if-unsaved`, which are sent to a new item when the save of its ID failed ("A call that is sent when the ID of a new item could not be saved"), take it so. Roblox's list may not show a new item yet, or show it somewhere else. That read needs the context the kind's list uses, which the run reads once before the call.
- **As text.** A string, a uuid, a time, a number or a boolean is its text, an enum the way the API spells it. A null is no value, and a `json`, `file`, `flags` or `sealed` property has none a parameter can take. The name after `$property.` is the property's, and may hold dots as it does in the project.
- **In the `fixed` of an update target.** A field of the call's body may take the value too: `fixed: { /scoringConfigurationId: $property.scoringConfiguration }`. A custom signal's update must carry the ID of the configuration the signal is in, which is also in its path (seen live on 2026-12-02: an update with no such field in its body was refused, `Value cannot be null`, and the same body with it was accepted). It means what it means in the same target's `params`: the value the item has on Roblox, read afresh for the call (the project's value, with no read, for an item the run has just created), as text, or as a JSON number when it is written `{ value: $property.<name>, type: integer }`. The property is held to the same rules (it is read, and no update target writes it), so a signal's configuration in the body is the item's and never the project's, and a signal cannot move. A property is named once in a call whether its path, its body or both take it, and a call that names it only in its body still reads the item for it.
- **Only where it is allowed.** `$property.<name>` is refused when the definition is loaded in the `fixed` of `create` (a create is given the value the project sets, and `write` carries it) and of `remove`, in a follow-up call, a `wait`, an `order`, a list, a source and an import: `` `$property.<name>` is only allowed in the `params` of `create`, an update target and `remove`, and in the `fixed` of an update target `` (at the location of the expression).
- **The create carries the property.** A property the create names this way is written by the create, though no field of its body holds it. The plan lists it among the create's changes, and apply reports it as written and reads it back to confirm it; it is not left to an update call afterwards. `recreate: true` is allowed for it, as for a property written to `create`. It counts as a write for `doubt`, `caution`, `money` and `sent-with`, and the README and the reference page show it as written at creation, and set at creation only. A property marked `money` that a create takes in a parameter holds the create, and the replacement that makes the new item by it, without `--allow-spending`, as one written to its body does ("A guard on spending"): the plan said the create spent, and apply sent it, when only the properties of the body were looked at.
- **The project must set it for a create.** A create without it, and a replacement (which makes a new item) without it, is a skip, under the property: `a localizedThumbnail cannot be created without it: Roblox's call takes it in a parameter; set localizedThumbnails.hero.language`. Apply checks it again. For an existing item the project need not set it: the item has it.
- **A value that cannot be had fails the call that needs it.** For a call on an existing item, a list that cannot be read, or an item without the field, means the call is not made and the resource fails with the reason: `` `$property.language` is not available: HTTP 500: ... (parameter `languageCode`) ``. A removal is an exception when the kind's list was read in full and no row of it is the item, a row left out included: it is gone, as a 404 says, and is forgotten from state with a warning (not for a kind whose removal says `not-found-is-not-gone`). A list that was not read in full, or that holds the item in a group the kind leaves out, says nothing of it, and the removal fails.
- **The contract.** The property exists (`unknown-property`). It is text a parameter takes, and in a create it is one the project can set: not read-only, and with no `default` for the create to stand on; in a call on an existing item it has a `read`, and no update target writes it, so that a call could not tell the value the item has from the one the project asks for (`bad-expression` at `<call>.params.<name>`, and at `<update target>.fixed.<pointer>` for the body of an update target). `recreate` needs the property written to `create` or named in a parameter of it (`bad-write` at `properties.<p>.recreate`). A definition built another way (not loaded from text) that puts the expression in the `fixed` of `create`, of `remove`, of a follow-up call or of an `order` has a `bad-expression` at that field.

### Taking a value away with another call

Status: **Proposed**, written 2026-12-02 (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

Roblox sets a place's scoring configuration with a POST that names the configuration, and takes it away with a DELETE that names only the place. Sending the POST a null would be a guess: the spec marks the configuration's ID nullable and does not say what null does. A property that is taken away by a call of its own says which with `unset`:

```yaml
update:
  assign:
    op: POST apis/matchmaking-api/v1/matchmaking/scoring-configuration/place
    body: json
    fixed: { /placeId: { value: $id, type: integer } }
  unassign:
    op: DELETE apis/matchmaking-api/v1/matchmaking/scoring-configuration/place/{placeId}
    params: { placeId: $id }
    body: none
properties:
  scoringConfiguration:
    type: string
    read: assignments:/placeScoringConfigurations/$id/id
    write: assign:/scoringConfigurationId
    unset: unassign
```

- **What the project writes.** `scoringConfiguration: null` says the place has none. A value is written by `write`, as ever. A null is never sent by the call that sets the value: it is taken away.
- **What the plan does.** A null equals a value Roblox does not have (no change), and a change from a value to null is made by the call `unset` names: the call itself, with `body: none` and the item's own parameters (`$id`). It is one of the resource's calls, and goes where its target stands under `update`, as a call chosen by `write-when` does. The plan, the credential checks, the scope the doctor lists and the apply see that call for a null and the call of `write` for a value, and never both for one change.
- **It takes nothing along.** The call that takes a value away carries nothing, so the property brings no companion to the calls of its own change: what it lists under `sent-with`, and what shares a target with it, is written only by the changes of those properties. The plan lists nothing sent with it and reads no companion for it, so a companion that cannot be read does not hold the change back; apply sends the one call, and no call to a target a companion writes to. (Without this, a place that listed its description under `sent-with` had the place's own update and the assign call sent with the call that took its configuration away, with a value that was not being changed.)
- **What it is not.** It is not `write-when`, which chooses a call from a list of values and writes the value at a field: this property's value is any text, and only its absence chooses the call. A create has nothing to take away, and carries a null for a property it writes as it always did.
- **Money.** A property marked `money: true` is carried by the call that takes its value away as well as by the call that sets it, so either is held without `--allow-spending`. One marked with a list of values is judged by the value the call sends, which for a null is none of them.
- **The rules.** `unset` is for a property of a kind that can be null (a string, a number, a boolean, a time or an enum: not a `json`, `file`, `flags` or `sealed` property) that has a `read`, so that the value Roblox has is known, and a `write`, the call that sets what the other takes away, and is not `read-only`. The target is an update target, not `create`, with `body: none`, and no property writes fields to it (the rule for any target with no body). Loading refuses each, at `properties.<p>.unset`; the contract check says the same of a definition built another way (`unknown-target`, `bad-write`, `bad-read`).
- **Confirmation.** After the call the item is read again and the property must read as not set. A field Roblox leaves out while a value is not set needs `omitted-when-unset` for that to be read; without it the read after the call is unknown, and the report says the property is `unconfirmed`, with the reason.

### A read-only value a whole call carries

Status: **Proposed**, written 2026-12-02 (see [11-decisions.md](11-decisions.md)). **No built-in definition uses it.** Nothing here has been run against Roblox.

Some calls that replace an item whole refuse a request without a field that no project should set. A scoring configuration's update cannot leave out its custom signal weights (seen live on 2026-12-01: `CustomSignalWeights cannot be null`), and rollout first built this feature for them, on the reading that a weight is the signal's own and one value is managed by one kind. The live check of 2026-12-02 showed the other reading: a signal's own calls ignore the weight, and the configuration's update sets it. So `customSignalWeights` is an ordinary property of the configuration again, a project sets it there, and `customSignal.weight` is read-only with no write at all. No built-in definition carries a read-only value in a call now. The feature stays, with its own tests (`carried_tests.rs`), for a value some call of Roblox needs that a project should not set. This is the shape of a definition that uses it, as the tests have it, and not a built-in one:

```yaml
update:
  main:
    op: PATCH apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}
    params: { scoringConfigurationId: $id }
    body: json
    whole: true
properties:
  customSignalWeights:
    type: json
    read: scoring:/scoringConfiguration/customSignals
    each: /weight
    default: {}
    read-only: true
    write: main:/customSignalWeights
```

- **A read-only property may be written to a `whole` update target, and to no other write.** It is a value Roblox wants in the call and rollout does not manage. A write to `create` or to a target that is not `whole`, a `write-when` entry and a flag member's write are refused (a write at `properties.<p>.write` with the target named; `bad-write` from the contract check for a definition built another way, for a write).
- **The call carries the value Roblox has.** The project cannot set it (`rollout cannot write this property: it is read-only ...`, before anything is read), so a call that carries it takes the value the plan read, or the property's `default` when Roblox has none, and leaves it out when there is none: the rule for every property of a `whole` target that the project does not set. A value that could not be read skips the change, with the reason, so that nothing is sent that might clear what rollout could not see. (For a kind with a guard the value is the one read just before the call, as the `whole` key says; a value that read as known in the plan and cannot be read then skips the change in the same way, and one the read no longer shows is left out, or takes its `default`.) The plan lists it under `sent with it:`, as `(from Roblox)`.
- **Everything else about a read-only property holds.** It is reported, never imported, and the README and the reference page show it as not writable, with a note that every change carries it.

### What `apply` does with them

- **Create.** Build the `create` body from every desired property that writes to `create`, call it, and read the new ID at `id`. Any desired property that only writes to an update target is then written by that target. A key for `$idempotency` is made just before the call ("A key bound to the request"), and a call that spends money is made only with `--allow-spending` ("A guard on spending").
- **Update.** Group the changed properties by target and make one call per target. The calls run in the order the targets are written under `update`, whether a property chose its target with `write` or `write-when`, so the author of a definition controls the order by where each target is written; except that a target marked `after-all` goes after every other call of the resource, in the order they are written, and is made only if each of the calls before it was ("A call that goes last"). A call that fails ends the resource's calls: the ones after it are not sent, and each that goes after all the others is reported as held, with the change that was not made. A call that is not made because a guard or a missing credential holds it is skipped, with the reason, and the ones after it go on, those that go after all the others excepted. A call that goes after all the others is also held while a change that was made before it is not in effect: the item is read afresh before it, and a change Roblox queued for later, or one that is not there or cannot be read back, holds it ("A call that goes last"). A change that must go out whatever becomes of the others is therefore written to a target that stands first ("A guard on spending"), and one that must not go out unless the others did to a target marked `after-all`. With `mask`, list only the fields being written.
- **The lock's lease.** The lease is counted from the moment the lock is asked for, on the monotonic clock and on the wall clock, and it has ended when either says so. Before every write, the state save included, the run must hold a lease that has not ended; if it has, or a renewal fails, nothing more is sent. A lease that has ended is not renewed: someone else may hold the lock by then. A renewal that begins while the lease holds is held to it: its requests, and the save of state's, carry the lease's end as their limit on both clocks, and a data store sends none of them, and retries none, at or after it. A renewal that returns after the lease it renews has ended, on either clock, is a lost lock: nothing more is sent or saved, a create in flight keeps its pending entry, and the run releases the record it renewed (it is its own) and says `the lease ended while the lock was being renewed; another run may have planned in the gap. Nothing was sent. Run rollout plan.` A lock counts as expired for a takeover only once 60 seconds have passed since its expiry (the grace); see "Concurrent runs" in `docs/06`.
- **A save before the first write.** An apply that will send any write saves state once before it sends the first, with the serial raised (in the same save as the pending creates, when there are any), so that another job's plan made from the earlier version is refused however far this apply gets. An apply that sends no write saves nothing. If that save fails in a way that leaves its outcome not known (a 503, retries that met the rate limit after an attempt that may have been carried out, or an answer that cannot be read), nothing more is saved or sent: the retry of a save would meet the version the run's own first attempt made, and be blamed on someone else. The resource says that whether the state was saved is not known and what to check (`rollout state show`: the serial the save carried, or later, means it was made), the resources after it are stopped as for a lost lock, and the lock is released ("A save whose outcome is not known" in `docs/06`).
- **Creates that were started.** Before the first create of an apply, state records every address the plan will create, as a pending create, and is saved. The save that records an item's ID takes its entry out. So does a create that was skipped, that Roblox refused outright (a 4xx), or whose operation Roblox finished with a failure (round 37: a create with `wait` whose operation says `failed` made nothing, so the next plan offers the create again, and the message says so: `Roblox said the create failed, so nothing was made: <address> is not kept as a create that was started, and the next plan offers it again.`). An entry is left only when the run died or the outcome is unknown: a transport error, a timeout, a 5xx, no answer, an operation that never finishes, a finished operation with no ID, or a failure reported after the call was accepted. (The live run of draft experiments on 2026-12-04 left the entry after every refused create, which an unattended job could not recover from.) A later plan does not create an address that has one: it is a skip that says to adopt the item with `rollout state bind <address> <id>` if it exists, or to clear the entry with `rollout state unbind <address>` if it does not. Every entry counts, whatever the project now says of its address. One that no resource holds back (its label taken out or renamed, a replacement that was started and is not being replaced now, or an address the plan makes no create for) is listed by the plan under a heading of its own, and as `unsettledCreates` in `--json`. While any entry is unsettled, `rollout apply` exits 1 and `rollout plan --detailed-exitcode` exits 2. While an entry whose label is no longer in the project is unsettled, no create and no replacement is made in its section, since that create, or the new item of that replacement, may be the very item the entry stands for under its old label (the old item of a replacement that is held is not removed); an update or a removal there goes on. The plan's advice for such an entry is, in this order: if Roblox has the item and `rollout.yml` names it under another label now, `rollout state bind <section>.<that label> <id>` and then `rollout state unbind <address>` (the bind first, because a run between the two commands meets the entry, whose section still waits, and finds the other label bound); if Roblox has it and the project should not, `rollout state bind <address> <id>`, and the next apply removes it as it removes anything taken out of `rollout.yml`; if Roblox does not have it, `rollout state unbind <address>`. A replacement that was started leaves the address bound to the old item: `rollout state bind <address> <id> --force` adopts the new one, and the old one stays on Roblox, unmanaged; `rollout state bind <address> <old id>` keeps the old one and clears the entry. **What the entry carries (round 30):** it also keeps the SHA-256 of each file the create sends (`files`, from the plan's read of the file) and, for a replacement of a kind with `replace-after-listed`, the ID of the item being replaced (`replaces`), both in `pendingCreates.<address>`. `rollout state bind` of the new item (an ID other than the one the address had) records each file as the new item's file, with the identity `unread` (bind reads nothing from Roblox, so there is no asset to record: a plan takes a file whose record says `unread` as the item's own and compares nothing live), so the next plan does not upload the file a second time; and, with `--force` for a replacement that has `replaces`, it records the old item as `<address>~old=<new ID>`, so the next plan removes it once the new one is approved ("A replacement that waits for the list") and it is not left on Roblox unmanaged. Binding the old ID again carries nothing. An entry an older run wrote has neither, and is settled as before. `rollout state show` lists both under the entry. If the label of such a replacement has left the project, the plan removes the old item, as it removes anything taken out of `rollout.yml`, and the address is not bound after that run, so the advice above is for after it. `rollout import` settles none of these: while a section has an entry whose new item it could not tell from any other item, it binds no new item in that section, under any label, keeps the entry, adds no label for an item and says so once for the section (round 33: that is an entry whose address is bound to nothing, an entry with `replaces` (a replacement that was started, though its address is bound to the old item), and, for a kind whose items have no ID made from the project, any entry at all, bound or not; only a kind that names its items by the project, `id: label`, or whose create makes the ID from the project's values and is not a replacement, is not held by a bound entry); `rollout state bind` refuses an ID that another address of the same section is bound to unless given `--force`, so that two labels do not come to stand for the item an entry's create made. `docs/06-state.md` has the details. Without this, a run cut off between a create and the save of its ID would create the item again, and a pass cannot be deleted. Kinds named by the project need no entry: their existence is read from Roblox. A create that Roblox answers with an ID that another address of the same section is bound to is not bound a second time (a create whose ID is made of the project's values is looked up when the plan is made, and not planned for an ID another label holds: "A create whose ID the plan looks up"; this check is the one under it). Roblox gives back the campaign an earlier create made, when the same create is sent again within a day (its key, "A key bound to the request"), and two labels for one item make taking either out of `rollout.yml` remove the item the other still wants, which is why `rollout state bind` refuses it too. The resource fails, nothing is bound, the entry stays (a plan holds the address until a person settles it), and the message names the other address and says that the item is already managed under it: `Roblox answered the create of <address> with the ID <id>, which <other> is bound to already: the item is already managed under <other>, so nothing was bound to <address>. ...`, and what to do next: if `<address>` is a copy of `<other>`, take it out of `rollout.yml` and clear the record with `rollout state unbind <address>`; if it is the label the item should have, take `<address>` out of `rollout.yml` first, clear the record, run `rollout state mv <other> <address>`, and rename `<other>` to `<address>` in `rollout.yml`. The label comes out of the file before the record is cleared, so that no apply between the two creates it again. An ID that only an address of another section is bound to is not in the way. A create whose answer comes back after the lease had ended is not trusted: nothing is bound and nothing is counted as created, and the entry stays. If the answer carries the new item's ID at the create's `id` pointer (after its `wait`, if it has one), the message says so, so that whoever adopts the item need not find it: `... Roblox answered with the ID <id>; if the item is there, adopt it with rollout state bind <address> <id>.` For a replacement, whose address is bound to the old item, the command carries `--force`, and the message says that the old item then stays on Roblox, unmanaged, and that `rollout state bind <address> <old id>` keeps it and clears the entry.
- **Files are sent as planned.** The plan records the hash of every local file it plans to upload. Apply hashes the file again as it reads it for the call; if it differs, the call is not made: `<path> changed after the plan was made; run rollout plan again`.
- **Before anything is sent.** Apply takes the lock, and a plan that saw the lock expired takes over only that same record: if it is no longer there as the plan saw it (renewed, released, or another run's), nothing is sent and the run fails with `the state lock changed after this plan was made (it was <owner>'s, expired at <time>). Nothing was sent. Run again.` Apply then reads the stored state again. If it is no longer the version the plan was made from, someone else has applied since: nothing is sent, and the run fails saying so. Without this, two runs planned from the same state would each create the same item. If state cannot be saved after an item was created, the error names each such item with its ID and says how to adopt it with `rollout state bind`, and the run first sends the calls of the new item that the definition marks `even-if-unsaved` ("A call that is sent when the ID of a new item could not be saved"): a campaign the project wants paused is paused, though its ID is saved nowhere, and the message says that it was.
- **A property that can only be set at creation.** A changed property of an existing item that no update target writes, and that is not `recreate`, is a skip in the plan, not a change: `<property> can only be set when the item is created`. So is a changed property that nothing writes at all: `rollout cannot write <property>`. And so is a change to a property that must be written together with another, when the project does not set the other and it cannot be read: the reason names the missing one, and every change that depends on it is skipped with it.
- **Confirm.** After writing, read the resource again and compare. A property that still differs is reported as unconfirmed. When what Roblox now has differs from what it had before the write, it kept the value in its own form (a link without its `www.`), and the report says so: `Roblox stored <value>, not what was written; put that in rollout.yml to settle it`. Otherwise: "written, but the live value did not change". Two kinds of property are confirmed by something other than equal values: an add-only list, when the live list contains every element that was sent, and a value Roblox applies later, when the value it has queued is the one written, which the report says ("A list that can only be added to", "A change Roblox applies later").
- **Unsetting everything under a field.** On a target with a `mask`, when every property written under one top-level field of the body is being unset, the field itself is sent as null, and the mask names it. Roblox refuses an object whose parts are all null (seen live for a social link). When only some are unset, the object is sent as before.
- **Files.** After an upload, the identity read back is stored in state beside the local file's hash. Some identities move when anything about the item changes: an asset gets a new revision for a change to its name alone. So after any call to a target that has `identity`, the file written to that target has its stored identity brought up to date from the response, also when the file was not part of the call, provided the local file is still the one that was uploaded and the plan read the file's identity and found it equal to the stored one: without that, nothing shows that the stored identity still stood for the file. Otherwise the next plan would take the new revision for a changed file and upload the same bytes again. When such a response carries no identity, the stored one is left alone and the result says so. After an upload, the new file is recorded with an identity only on evidence that the identity is the new file's: the call returned one, or the read that follows gives one that differs from what the plan read on Roblox before the upload. What state had stored is not the comparison: Roblox may have moved since. So the plan reads the live identity of every file it may upload, unless every call that uploads it returns the new identity. A read that still gives the earlier identity, or a plan that could not read one, leaves the property `unconfirmed` and the record as it was.
- **Remove.** A `remove` call may carry a `caution`, one sentence from Roblox's document on what removing does beyond the obvious (`Roblox's document says this is permanent and cannot be undone.`); the plan prints it under the removal, and `warn-when` adds a note for an item whose list row has a value ("A removal that warns"). `remove: none` means the resource is only dropped from state. `remove: { set: {...} }` writes those property values first, through the update targets, and the values it sets are what their companions are taken from; the item is dropped from state only when the read that follows shows them set, or shows that Roblox's list no longer has the item (some kinds drop an emptied row; the list must have been read successfully), and otherwise it stays, so the next plan offers the removal again. Each property named there must be one an update target writes. `remove: { op: ..., params: ..., body: ..., fixed: ... }` is a target like `create`, for a resource Roblox can delete or archive: apply calls it, and drops the resource from state when the call succeeds. Its body is `none` or `json`, no property writes to it, and it takes `fixed` but not `mask`, `id` or `identity`. `remove` joins `create` and `item` as a reserved name. **A 404 answer** to the call is taken as the item already gone (for a kind whose answer says, for the ID, whether it was removed (`confirmed-by`), and that has a list, the list decides, as it does for `false`: the item is gone only if the complete list does not show it, and otherwise the removal fails and the label stays bound, round 30): it is dropped from state, with a warning that says it was (in case the operation's address was what was wrong). A kind that Roblox never deletes says otherwise with `not-found-is-not-gone: "<sentence>"` on its `remove`: Roblox's document gives a campaign 404 when it "does not exist or the caller can't manage it", and a retried cancel succeeds, so a 404 to a cancel cannot mean the campaign is gone, and may mean it is still spending. A removal that says so and is answered 404 fails: the resource's outcome is `failed`, so `rollout apply` exits 1; its message is what Roblox answered, the sentence, and that the resource is still bound, so the next run asks again, with `rollout state unbind <address>` for an item that is really not there; and the item stays in state. The old item of a replacement that is answered 404 fails the replacement the same way, with the message without the advice about the binding, since its address stands for the new item. Every kind that does not say so keeps what a 404 has always meant. **An answer that says per ID whether it was removed** (`confirmed-by`) is read before the item is dropped from state ("A removal whose answer says whether it was made").

### The order apply works in

Status: **Proposed**, written 2026-12-02 after the live run of round 18, where removals made in the order of the kinds met Roblox's own dependencies (see [11-decisions.md](11-decisions.md)). The order below has not been run against Roblox.

A plan lists its resources in the order `apply` works through them, and `apply` goes through them in that order, so the text, the `--json` form and apply's report all say the same.

- **Creates, updates and replacements first.** In the order of the kinds and, within a kind, of the labels in the project. The order of the kinds is the order the definitions are listed in, which is the order of the sections of [the reference](guide/reference.md): a kind that others need comes before them, as a scoring configuration comes before the custom signals that sit in it. A kind's order of items ("Order"), where it has one, is written after the kind's last resource.
- **Removals last, children first.** Every removal comes after every create, update and replacement of the run, in the reverse of the order creates run in: the last kind first and, within a kind, the item planned last first. A removal is a create turned round. Roblox refuses to delete what something still uses (a player attribute that a custom signal uses: `HTTP 412: Component still referenced`, seen live on 2026-12-02), and deletes a scoring configuration's signals with it, so a removal that came before the removal of what depends on it was refused, or found its item gone and forgot it with a warning, and the clean-up took a second apply. Taking a scoring configuration out with its custom signals, or a player attribute out with the signals that use it, is one apply: the signals' deletes, then the configuration's, then the attribute's.
- **A replacement keeps its place.** It makes the new item, records its ID and then removes the old one, as it did ("Replacing an item"): it is not a removal, and no removal waits for it.
- **An update comes before every removal.** A custom signal that stops using a player attribute, and the removal of that attribute, are one apply: the signal's update, then the attribute's delete.
- **A create that waits** (an earlier run started it and never recorded it: "Creates that were started") holds its place in the plan as a skip. The run goes on with everything else, the removals last, and still ends in failure for the entry.
- **What it is not.** It is the order of the kinds, not a search for what depends on what: a kind that needs a kind after it in the list is made, and unmade, in the wrong order.

### Order

In some kinds the order of the items is itself a setting: an experience's thumbnails are shown in order. (This is not the order of the run: see "The order apply works in".) Such a kind says how the order is written:

```yaml
order:
  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/order
  params: { gameId: $experience.id, languageCode: $context.language }
  body: json
  ids: /thumbnailIds
  type: integer
```

| Key | Meaning |
|---|---|
| `op`, `params`, `fixed` | As for any target. The body is always `json`. |
| `ids` | Pointer in the body to the array of item IDs, in order. |
| `type` | `integer` to send each ID as a number; otherwise each is sent as text. |

- The order in the project is the order in which the labels are written under the kind's section in `rollout.yml`. The live order is the order in which `list` returns the items. Import writes the labels in live order.
- The plan compares the two over the items the project manages. When they differ, or when an item of the kind is being created, replaced or removed, the plan has one more entry, for the section itself: `~ thumbnails (order)`, with the old and the new sequence of labels.
- Apply writes the order once, after every create, update, replacement and removal of the kind (the removals come after every other change of the run, so it is written after the kind's last removal when it has one: "The order apply works in"), and only when the plan recorded an order change: every managed item's ID in project order, then the IDs of any live items the project does not manage, in their live order, so the list sent is complete. An item is left out only when a removal call took it off Roblox; one that removal merely switched off is still there and is still listed. It then lists the kind again to confirm.
- When the list cannot be read, the order is unknown: no change is planned, and the plan shows the order as skipped with the reason. An order that cannot be written, because an item has no ID yet, is skipped with the reason.
- A kind with `order` must have a `list`.
- **One call, one sequence.** `order` is one call for the whole kind. A kind whose items sit in groups that Roblox orders one group at a time, as an experience's thumbnails are (`.../language-codes/{languageCode}/images/order`), cannot use it: it would need one call for each group, with the IDs of that group's items, written after the group's creates and removals, an entry in the plan for each group and a confirmation for each. `localizedThumbnail` has no `order` for that reason.
- For a kind named by the project, the labels are the IDs in the comparison and in the call, whether or not state records the items. An item is named in the call only on evidence that it exists: the plan found it in the list, or this run created it. If one of the items has neither, the order is skipped with the reason.

### Replacing an item

Roblox has no call that changes a thumbnail's image: a new image is a new thumbnail with a new ID. A property marked `recreate: true` says so.

- A change to such a property makes the plan's action for the resource **replace**, shown as `-/+ thumbnails.hero (replace)`, with the property's old and new value. Other changes to the same resource are folded into the new item, and a property only an update target writes is written to the new item before the old one is removed.
- Apply creates the new item from every value the project sets for it, records its ID under the label in state at once, and only then removes the old item, by whatever `remove` says. If the creation fails, the old item is untouched. If a call that completes the new item is skipped or fails (a property only an update target writes), the old item is kept too: the label stands for the new item, the resource is reported as failed, and the message names both IDs and what was not written. The same holds when the old item is removed by setting values and the read that follows does not show them set. If the removal fails, the resource is reported as failed, the label already stands for the new item, and the message gives the old item's ID so it can be removed by hand.
- **A create whose answer listed a failure keeps the old item too** (round 26). For a kind whose create is `judged-by-read` ("A failure inside a success"), the answer may list a failure and the item still be made with only some of what was sent. The replacement judges the create before anything is removed: when the answer listed a failure, the old item is kept, whatever the read shows, and the resource fails with a message that says the old item was kept and why, with the list the answer gave. For an entry in a table the old entry is recorded as a half-done replacement (see "An ID made of pieces").
- **A failed or blocked write after the new item is made keeps the old item as a record too (round 33).** For a kind with `replace-after-listed`, a replacement whose new item was made and recorded, and whose later write failed or was not made (`work.failed`, `work.blocked`), or whose create's answer listed a failure for a kind without a table, keeps the old item as `<label>~old=<new ID>` with the label's file records, as the other paths do, and the error says so and how to settle it. An answer with the old item's own ID, and an old item another label of the section is bound to, are recorded for nothing. Before, the old item was kept and no state recorded it, so nothing removed it and nothing said it was left.
- **A replacement that waits for the list keeps the old item as a record too**: for a kind with `replace-after-listed` the old item is recorded as `<label>~old=<new ID>` until the list shows the new item approved ("A replacement that waits for the list"), and removed by a later plan.
- A `create` may say `replace-after-listed: true`, and the old item is then removed only once the kind's list shows the new one, and with `approved-when` once it is approved ("A replacement that waits for the list").
- A purchase guard on `create` applies to a replacement as it does to a creation, and so does the guard on spending ("A guard on spending"). A kind whose create commits money should not mark `recreate` at all: the replacement is a second item that spends again.
- `recreate: true` needs a `create`, and the property must be written to it, or named in one of its parameters ("A property's value in a parameter").

### A call that goes last

Status: **Proposed**, written 2026-12-02 after the twelfth reading and widened after the thirteenth (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

A campaign's status was written by the first call of its update, so that a pause goes out whatever becomes of the other calls. A resume went there too, before the calls that limit what the campaign spends: its budget, its automatic reload of credit, its schedule. Roblox applies a decrease of a running campaign's budget at the next midnight, so a campaign resumed together with a budget cut ran on the old budget until then; and when Roblox refused the cut, or a shorter schedule on a campaign that had started, the resume stood, and the campaign spent on the old values, run after run. The value of the status now chooses between two calls, and the resume goes last.

```yaml
update:
  status:                        # a pause: written first, so sent first, and alone
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
  budget: { ... }                # and the other calls of the campaign
  resume:                        # a resume: sent after every other call
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
    after-all: resuming first would spend on the old values

properties:
  status:
    type: enum
    money: [active]
    write-when:
      paused: status:/status
      active: resume:/status
```

- **Where it goes.** A target marked `after-all` is called after every target that is not, wherever it is written under `update`. The targets that are not marked go in the order they are written, as they always did, so that a pause, written first, goes first; the ones that are marked go after them, in the order they are written.
- **When it is made.** Only if every call before it in the run was made. A call that was refused or failed (and a call that could not be built, or whose follow-up did not complete), one held for want of a flag (`--allow-spending`, `--allow-purchases`) or a credential, and a change skipped before the calls began because a property that must be sent with it could not be found, each holds it back. So does a property marked `money` that the project sets and whose live value could not be read ("A guard on spending"): it is not a change, and nothing is sent for it, but a budget cut that could not be judged may be one that was not made, and a resume beside it would run on the old budget. A call that waits is then skipped under each property it carries, with `the change to <the properties> was not made, and <the target's sentence>`, or `the changes to a and b were not made, and ...` for more than one: `status: the change to budget.amountMicros was not made, and resuming first would spend on the old values`. A property that could not be judged is named in a clause of its own, `<the properties> could not be judged` (`a, b and c could not be judged` for more than one), after the clause for the changes that were not made when there are both: `status: budget.amountMicros could not be judged, and resuming first would spend on the old values`. Its own guard comes first when nothing before it was left unmade or unjudged: a resume alone without the flag is `this spends money; pass --allow-spending`, as it always was.
- **What the changes must be.** In effect, whether this run made them or an earlier one did. For a change this run made: before a call that goes last, when this run wrote a property that has `scheduled` (Roblox may apply a change to it later: a budget cut on a running campaign is applied at the next midnight, and its document does not say what it does for a paused one), the item is read afresh, and the call is made only if each of those changes reads back as the value that was written. A change that reads back as the old value with the written one queued holds the call, and says until when: `status: the change to budget.amountMicros is queued until 2026-12-03T08:00:00Z, and resuming first would spend on the old values; a later run makes this call` (`is queued for later` when Roblox gives no time). So does one that reads back as something else with nothing queued (`the change to budget.amountMicros is not in effect (Roblox has "5000000", not "3000000")`), and one that cannot be read back, whether the read failed or the field is not there (`the change to budget.amountMicros could not be read back (HTTP 500: ...)`), each with the same ending. The read is made only when the run wrote such a property: a resume alone, or beside a rename, reads nothing before it. It is one read for the call, of the sources those properties are read from; the confirming read after the resource's calls is as ever. For a change an earlier run made, or a person: the plan already knows. A property that has `scheduled` whose live value differs from the project's while the value Roblox has queued is the project's is no change ("A change Roblox applies later"), and the plan says `scheduled: takes effect at <time>`; the call that goes last is held for it all the same, with the same reason and no read of its own, since the plan read the item (`status: the change to budget.amountMicros is queued until 2026-12-03T08:00:00Z, and resuming first would spend on the old values; a later run makes this call`, or `is queued for later` when the plan gave no time). So a run that finds only the resume to make, with a cut queued from the run before, holds it: the campaign would run on the old budget until the cut takes effect. A run made once the change is in effect finds the resume alone to make, with nothing queued, and makes it. A call that is held for want of the flag says so first, as it always did, and neither check is made for it.
- **A call that fails.** It ends the resource's calls, as ever. The resource fails with the call's refusal as its error, and the report lists the held call under `skipped`, with the reason above. Nothing is sent after the failure.
- **A lease that ends.** The run holds a lease on the state lock, and sends no write once it has ended. A lease that ends between two calls of a resource ends the calls: the call that goes last is sent only if the lease still holds when its turn comes, as any call is.
- **What it does not do.** It does not look at what the other changes are: a rename that Roblox refuses holds the resume back as a refused budget cut does, because the run cannot tell which change a call must wait for. It is about the calls one run makes for one resource, and holds nothing for what a person changes elsewhere. For the same reason, any property marked `money` that could not be judged holds the resume back, whichever it is.
- **The plan.** It lists changes, not calls, and says the same with or without the flag. `rollout apply` reports what was held.

### A call that is sent when the ID of a new item could not be saved

Status: **Proposed**, written 2026-12-02 after the thirteenth reading (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

Roblox cannot create a campaign paused, so a campaign the project wants paused is made running, in review, and paused by an update straight after the create. The run saves the new ID between the two. When that save failed (a 503 from the data store, a refusal, a save whose outcome is not known), the run stopped before the pause, and the entry that holds the address kept every later run from creating the campaign again and from pausing it: it went from review to serving. A call that must not wait for the save says so.

```yaml
update:
  status:
    op: PATCH apis/ads-management/v1/campaigns/{id}
    params: { id: $id }
    body: json
    even-if-unsaved: true
```

- **When it is sent.** The run created the item and has its ID, and the save of that ID failed, and the run still holds the lock. The run sends the item's calls that carry `even-if-unsaved`, to the new item, and then stops with the error it stopped with. Each call is made as any call of a run is: a lost lock, a lease that has ended, a renewal that came back late, a missing credential or flag and Roblox's refusal each send nothing, and say so. A save that meets a renewal that lands after the lease it renews has ended is a lost lock, and no call is sent: the run releases the record it renewed and stops, and the pending entry stays.
- **What is sent.** Only the properties the create could not carry whose values choose a marked call (or are written to one), and nothing else: for the built-in campaign, a `status` of `paused`. A `status` of `active` chooses the resume, which is not marked, so nothing is sent; neither is the name, the schedule, the budget or anything else. A call that commits money is not sent without the ID saved, whatever the flag: it is held with `this spends money, so it waits for the save`. Loading does not refuse a definition that marks one (a patch file may name `paused` in `money`, and means it); the contract check says it is not one to mark.
- **What the run says.** The error it stops with, which names each item that was created and not saved and how to adopt it, ends with what became of the marked calls: `Before it stopped, apply sent what the definition says cannot wait for the save of adCampaigns.summer (ID 555): status paused.` when they were sent; `Apply did not send what the definition says cannot wait for the save of <address> (ID <id>): status paused (<reason>).` when one was held (the flag, a credential); `Apply could not send ... of <address> (ID <id>): <error>.` when one failed or could not be made (Roblox's refusal, a lost lock). A kind with no such call, and a value that chooses none, say what they said.
- **What it does not do.** It saves nothing and binds nothing. The pending entry stays, the plan holds the address, and the person settles it (`rollout state bind <address> <id>`, which the message gives): the call only keeps the new item from running, or from being left as Roblox made it, in the meantime.
- **The rules.** The key is for an update target (loading refuses it on `create` and on `remove`, with `` `even-if-unsaved` is only allowed on an update target ``), and not for one that goes after every other call: such a call is made only once each of the others was, and one that is sent when the rest could not be is not that (loading refuses the two together). It does not move a call: the target stays where it is written, so that the pause stays first.

### A guard on spending

Status: **Proposed**, written 2026-12-01 and widened on 2026-12-02 after the eleventh reading (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

An ad campaign spends real money: a credit card, an invoice or ad credit, not Robux. A definition says where, and `rollout apply` does nothing that spends unless it is given `--allow-spending`.

```yaml
create:
  op: POST apis/ads-management/v1/campaigns
  body: json
  id: /id
  spends-money: true

properties:
  budget.amountMicros:
    type: string
    read: campaign:/budget/amountMicros
    money: true
    write: [create:/budget/amountMicros, money:/budget/amountMicros]
```

- **Two keys.** `spends-money: true` is a key of `create` and of no other target: the create commits money whatever it carries. `money: true` is a key of a property that has a `write`: a change to it commits money, and so does a create that carries it. A create is guarded when either says so, and a property marked `money` that the create carries only in a parameter (`$property.<name>` in its `params`) is carried by it as much as one in its body: the call commits money whichever way the value reaches it, a replacement's create included.
- **A change to some values only.** `money` may instead be a list of value names, on an `enum` and on no other kind of property: `money: [active]` means that a change **to** `active` commits money, and a change to any other value does not. It is for a value that spends when it is set and saves when it is set the other way, such as a campaign's `status` (`active` runs or resumes the campaign, `paused` stops it). The names must be values of the property, and the list names at least one. **Loading the definition checks the names**, once any patch file has been merged into it: a name that is not a value of the property, or any name on a property that is not an `enum`, fails the load at `properties.<p>.money`, and says which values it may name (``` `ACTIVE` is not a value of `status`; its values are active, paused, cancelled ```, with, for the API's spelling of a value, a pointer to the name to write instead). Without that check a patch file that wrote `money: [ACTIVE]`, or that restated an enum's values under other names, loaded, and the guard on a resume held nothing without a word: the contract check, which `plan` and `apply` do not run, was the only place that said so. The contract check still says it (`bad-write` at `properties.<p>.money`) of a definition built another way. Everything below holds for such a change as it holds for one to a property marked `true`. A create that sets such a value is guarded by the create's own `spends-money`, and the update that writes the value after the create goes through with the same flag.
- **A change is judged by what it sends.** A change to a property whose `money` is a list commits money when the wire value it would send is the wire value of a value the list names (compared without regard to case, as a read compares wire values), and not when the name the project gave it is on the list. Two values of one enum may share a wire value in a definition that was built another way, and a patch file once made that happen by a slip (a second name for `ACTIVE`, or the wire value `ACTIVE` given to `paused`): the project's `status: running` then resumed a campaign without the flag, and the plan showed no spending. **Loading refuses an enum with two values that share a wire value** (patch files applied), at the second value's `wire`, with both names, so a definition that loads cannot do it; and the guard compares wire values all the same, so that one that was built another way (the contract check says so of it, `duplicate-enum-value`) holds what it sends. A list on a property with no values to name cannot be judged, and a guard that cannot judge holds the change.
- **Apply skips the call.** A call that is marked, or carries a `money` property, is not made unless the run was given `--allow-spending`. Its resource is skipped, with the reason `this spends money; pass --allow-spending` (for a create, under `(create)`; for an update, under each property of the call). Nothing is sent for it, and a create that was skipped is not recorded as started. It is a skip like any other, so apply's exit code is the one other skips have.
- **A flag of its own.** `--allow-spending` is not `--allow-purchases`, which is for a call marked `costs-robux` (Robux), and neither stands for the other. A call marked both needs both, and a run with neither says Robux first.
- **A call is held as a whole.** A call carries every property written to its target, so a change that costs nothing and one that does, written to one target, are held back together. A definition that wants the free change to go through writes the two to two targets of the same operation.
- **A change that saves money is not held up by one that does not.** A pause is a call of its own, written first under `update`: the calls of a resource run in the order their targets are written, a call that is held (for want of the flag, or of a credential) is skipped and the ones after it go on, and a call that fails ends the resource's calls, so only the ones *after* it are not sent. A pause written to the first target is sent whatever becomes of the others. The built-in campaign writes a pause to a target of its own, `status`, first.
- **A pause goes out even when a new campaign's ID could not be saved.** A campaign is made running, and paused by the update after the create; the pause is marked `even-if-unsaved`, so that a run that could not save the new ID still sends it before it stops ("A call that is sent when the ID of a new item could not be saved"). A resume is not, and nothing that commits money is.
- **A change that spends is not made before what limits it.** A resume is a call of its own too, and goes last: its target is marked `after-all`, so it is called after every other call of the campaign, and only if each of them was made ("A call that goes last"). Sent first, a resume reaches a running campaign with a budget cut that Roblox then applies at midnight, and if Roblox refuses the cut, or a shorter schedule on a campaign that has started, the resume stands and the campaign spends on the old values, on every run. The value of the status chooses between the two calls (`write-when`), and the resume is still held by `money: [active]`, as before: a resume with nothing before it is held for the flag alone, and a resume beside a change that was refused or held, or beside a property that commits money and could not be judged, is held with that named.
- **What the built-in campaign marks.** The create (`spends-money`). The budget, the automatic reload of credit, the start and the length of the schedule and the creatives, each `money: true`: a change to any of them makes the campaign spend more or sooner (a start moved earlier, a run made longer or endless, an ad added), and rollout holds it whichever way it goes, as it holds a budget, without judging. A resume, `money: [active]`. They are written by the `status`, `budget`, `main`, `money` and `resume` calls, in that order, `resume` last wherever it stands (a pause by `status`; the budget and the automatic reload by `budget`; the schedule and the creatives by `money`; a resume by `resume`), and the only changes that need no flag are the name and the video setting, which go through `main`, a pause, and a removal, which cancels.
- **A change that cannot be judged fails the run.** Rollout writes only what it can read ("The read-before-write rule", [05-resources.md](05-resources.md)): a property whose live value is unknown is not written, and is skipped with a warning. For a property marked `money` (either form) that the project sets, that is not enough: the campaign cannot be read (the request failed), or its answer lacks the field, so a pause the project asks for was skipped, and the run passed while the campaign the project says is paused kept spending. Such a property is reported by the plan under the resource's `unjudged` (in `--json`; the text says `! <property> commits money and could not be judged` in one line, naming every property of the resource that is, as `a, b and c commit money`), and `rollout apply` fails the resource with the reason (`a change that commits money could not be judged, and nothing was sent for it: status (<reason>)`, properties that were unread for one reason named together), whether or not the plan had a change to make, so that the run exits 1. Nothing is sent for it. The rest of the resource's changes are made as before, except a call that goes after every other ("A call that goes last"): a resume beside a budget whose live value could not be read would run on the old budget, so it is held, with the property named (`status: budget.amountMicros could not be judged, and resuming first would spend on the old values`), and the resource fails at the end. A pause is sent as ever. Every other kind of skip, and a property that is not marked `money`, keeps the exit code it had, and so does a replacement, which writes every value the project sets to the new item whatever the old one held.
- **A replacement is a create.** It is guarded as one.
- **The plan says what it would commit.** For a create or a replacement, one line under the resource for each `money` property the project sets, and for an update one for each `money` property that changes, as `spends money: <property> <value>`; for a property whose `money` is a list of values, only when the value is one of them. A create that is marked and carries no `money` property says `spends money: creating this commits money`. The plan then ends with one line, `<n> resource(s) would commit money; rollout apply skips it/them unless --allow-spending is given.` In `--json`, such a resource has `"spendsMoney": true`. A plan does not take the flag, so it says the same with or without it. A resource that would only be removed, or has nothing to change, commits nothing. `rollout doctor` and `rollout check` do not look at any of this.

### Waiting for an operation

Some writes are not finished when the call returns. Uploading an asset returns an operation; the asset's ID exists only once the operation is done. A target says how to wait:

```yaml
create:
  op: POST apis/assets/v1/assets
  body: multipart
  wait:
    op: GET apis/assets/v1/operations/{operationId}
    operation: /operationId
    param: operationId
    done: /done
    failed: /error/message
  id: /response/assetId
```

| Key | Meaning |
|---|---|
| `op` | The operation that reports progress. It must be a GET. |
| `operation` | Pointer, in the write's own response, to the ID of the operation to wait for. One segment may be `$only`: the one member of an object, whatever its key (below). |
| `param` | The parameter of `op` that takes that ID. Other parameters are given in `params`, as for any call. |
| `done` | Pointer that reads `true` when the operation has finished. Use this or `finished-in`. |
| `finished-in` | Pointer to a map, in the poll's response, of the operations that have finished, keyed by ID. The operation is done when the map has a member with its ID (below). Use this or `done`. |
| `failed` | Optional. Pointer to the reason, present when the operation finished by failing. With `finished-in`, below the operation's member. |
| `unknown-when` | Optional, with `failed`. `{ at: <pointer>, is: <text or a list of texts> }`: a failure whose value at `at` (in the poll's response, below the member with `finished-in`) is one of `is` leaves the outcome of the call open: Roblox said it failed and the call may have taken effect all the same. See "An operation whose failure leaves the outcome open". |

- With `wait`, the target's `id` and `identity` pointers are read from the final progress response, not from the write's own.
- If the write's own response already reads as done, no progress call is made.
- rollout asks after 1 second, then 2, 4, 8, and every 15 from then on, for at most 5 minutes. If the operation has not finished by then, the resource is reported as failed, with the operation's ID in the message, and nothing is recorded in state for it: the item may yet appear on Roblox, and `rollout state bind` can adopt it.
- A failed operation is a failed write, with the reason Roblox gave. For a `create` it is also a create that made nothing: the pending create is cleared and the next plan offers it again ("Creates that were started"). A wait that gives up, or a poll that cannot be read, leaves the entry. Except a failure the wait's `unknown-when` names: that one leaves the outcome open, and a create keeps its entry ("An operation whose failure leaves the outcome open").
- `wait` is allowed on `create`, on update targets and on `remove` ("A removal that waits for its operation"). Its `params` are resolved when the write is prepared, so on `create` they cannot use `$id`: the item has none yet.

#### An operation whose failure leaves the outcome open

Status: **Proposed**, written 2026-12-04 after the live run of the experiment lifecycle and the thirty-fifth reading (see [11-decisions.md](11-decisions.md)).

An operation can finish with an error and have done what was asked. On 2026-12-04 a start of an experiment finished with `EXPERIMENT_API_ERROR_TYPE_SYSTEM_ERROR` ("An internal system error occurred. Please try again later.") and the experiment was running within a minute. Roblox's own type says to try again, not that nothing was made. A `wait` names such failures:

```yaml
wait:
  op: GET .../operations/{operationId}
  ...
  failed: /operation/error
  unknown-when: { at: /operation/error/errorType, is: [EXPERIMENT_API_ERROR_TYPE_SYSTEM_ERROR] }
```

- **What it says.** When the operation finished with a failure (`failed` reports one) and the value at `at` in the same response, as text, is one of `is`, the outcome of the call is **not known**. Any other failure is a failure that made nothing, as before. `at` is a pointer into the response of the poll (below the operation's member with `finished-in`) and is checked against the spec as `failed` is; `is` is a text or a list of texts. Loading refuses an `unknown-when` without `failed` (`<target>.wait.unknown-when`), an `at` that is not a pointer to a field, an empty or missing `is`, a value that is not text, and any other key.
- **A create** keeps its entry, as for an operation that never finishes: the address stays recorded as a create that was started, the next plan holds it and does not offer the create again, and the error says so and what a person does (`rollout state bind <address> <id>` if the item is on Roblox, `rollout state unbind <address>` if it is not). The experiment that a system error may have made is not made a second time.
- **Any other call** (an update, a move, a discard) is reported with Roblox's message, and that its outcome is not known: `... finished with an error (...). Roblox's error type ... says nothing of whether the call was carried out, so its outcome is not known: it may have taken effect; the next plan reads what happened.` The resource ends in the outcome `failed`, which is how the run's exit is not a success: the report says it is of unknown outcome and not that it failed, and nothing after it in the resource is sent.
- **The next plan reads what happened.** An update or a move that took effect is no change the next time, and one that did not is offered again: a start that said a system error and ran is not started twice, because the guard of a start is a draft.
- **The contract** reports `bad-wait` at `<target>.wait.unknown-when.at` for a pointer that is not in the poll's response, and at `<target>.wait.unknown-when` for one without `failed`, for a definition built another way. `experiment` sets it on every wait, with the live record above.

#### An operation that is a member of a map

Status: **Proposed**, written 2026-12-03 for homepage thumbnail uploads (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

Roblox's upload of homepage thumbnails answers with a map from each file's name to the operation that processes it (`{"fileToOperationIdDict": {"hero.png": "op-1"}}`), and its poll answers with a map of the operations that `finished`, each with the thumbnail it made, and no flag: an operation is done when it is in the map (`{"uploadStatus": 2, "uploadThumbnailStatusDict": {"op-1": {"homepageThumbnailId": "...", "assetId": 123, "moderationStatus": "Reviewing"}}}`). Two extensions say that:

```yaml
create:
  op: POST apis/thumbnail-personalization-api/v1/universes/{universeId}/thumbnails/uploads
  body: multipart
  wait:
    op: GET apis/thumbnail-personalization-api/v1/universes/{universeId}/thumbnails/uploads/status
    params: { universeId: $experience.id }
    operation: /fileToOperationIdDict/$only
    param: operationIds
    finished-in: /uploadThumbnailStatusDict
  id: /homepageThumbnailId
```

- **`$only`** is a pointer segment in `operation` (and nowhere else: loading refuses it in any other pointer, with its location, since there it would name a member called `$only`). It stands for the one member of the object before it, whatever its key, and the rest of the pointer is read below that member. rollout sends one file in each upload, so the answer's map has one member, and its key (the name rollout gave the part, which Roblox may change) does not matter. A map with more members, or none, is a failed wait that says so (`the response named 2 operations at /fileToOperationIdDict where one was expected, and rollout sent one file: it cannot tell which is the file's`); a member that is null, empty, or neither text nor a whole number, and a map that is not there, are `the response named no operation at ...`; a value that is not a map is `... is not a map of operations`. A pointer has one `$only` at most. The call has already been sent when any of this is found, so the create stays recorded as started, as for any wait that fails (below).
- **`finished-in`** says the poll's response has a map, at the pointer, of the operations that have finished, keyed by ID. The operation is done when the map has a member with its ID that is not null; until then (the map is missing, empty, or has other operations' members) the wait goes on, with the waits of any other operation. `done` and `finished-in` are each other's alternative: a wait with both, or with neither, is refused (`create.wait.done` for neither, `create.wait.finished-in` for both). A map that is there and is neither an object nor null is warned of (the pointer, `object`, and what was found) on each poll, and counts as no member.
- **What the finished operation is.** The response the target's `id`, `identity` and `failed` pointers (and the wait's own `failed`) are read from is the operation's member, so `id: /homepageThumbnailId` is the `homepageThumbnailId` of the member for this operation, and a poll that lists other operations beside it changes nothing. The aggregate field beside the map (`uploadStatus`, a number whose meanings the document does not give: 1 and 2) is never read.
- **A finished operation that gave no ID.** The member is there and has no usable ID at `id`: the create is failed with `... the create call succeeded, but its response has no usable ID at `/homepageThumbnailId`, so the new resource could not be recorded (the finished operation said {...})`, where the member is given as compact JSON cut to 200 characters. Roblox's document has no failed state for an upload, and `homepageThumbnailId` is nullable there, so this is how rollout reads one that failed. Nothing is bound and the create stays recorded as started: the upload may have made an asset, and a person settles it.
- **An operation that never finishes** is the existing case: after five minutes the resource fails with the operation's ID, nothing is bound, and the create stays recorded. For a map of operations the new item's ID is only in the poll's answer, so the message cannot give it: look the operation up with `rollout api` (`GET .../thumbnails/uploads/status?operationIds=<id>`), or list the thumbnails, and adopt the one that is not bound with `rollout state bind`.
- **The contract.** `finished-in` is in the response of `op` and is a map where the spec types it (`bad-wait` at `<target>.wait.finished-in`: `/x is string in the response of op: finished-in names a map, whose members are the finished operations`). The target's `id`, `identity` and `failed` pointers and the wait's `failed` are checked in the schema of the map's members (`additionalProperties`), not at the top of the response (`unknown-pointer` at `create.id`, `bad-wait` at `create.wait.failed`). The `$only` pointer is checked in the upload's response as a member of the map it names (`bad-wait` at `create.wait.operation`).

#### A removal that waits for its operation

Status: **Proposed**, written 2026-12-04 for discarding an experiment (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

Roblox answers the discard of an experiment with an operation, as it does a create and an update, and the experiment is only discarded once the operation is done. `wait` is therefore allowed on a `remove` call, with the same keys, the same polling and the same contract checks:

```yaml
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
```

- **The item is forgotten once the operation is done.** The removal is a made call only when the poll says done and reports no failure; only then does state drop the label. The poll starts after 1 second, then 2, 4, 8 and every 15, for at most 5 minutes, as for a create. If the answer to the removal already reads as done, no poll is made.
- **A failed operation, and one that never finishes,** fail the resource, with Roblox's reason (`operation <id> failed: <reason>`) or the operation's ID (`operation <id> had not finished after 5 minutes. The item may still be on Roblox: its label stays bound, and the next run asks again`), and state keeps the label bound. The next run reads the experiment, which is what "asks again" means, and what it finds decides what follows ("An item that is gone"): a discard that finished after the wait leaves the record with the state `deleted`, which `gone-when` reads as the experiment being gone, so a removal of it is planned and forgets the label with no call (round 38; before it the removal was held for ever, and the claim here was not true); a discard still in flight reads with an operational status that is not ready, so the removal is held, as a note, until it is.
- **`failed` may name an object.** The reason is that value as text (an object as JSON), and its being there at all says the operation failed; `/operation/error` is the whole error, so an operation whose error carries a type and a code and no message is still a failure.
- **Where it is not allowed.** `then` is still refused on `remove`, and so is `wait` together with `confirmed-by` (`remove.wait`: the answer `confirmed-by` reads is the removal's own, and a wait replaces it with the finished operation). `remove: { set: ... }` and `remove: none` have no call to wait for.
- **The contract** checks the wait of a removal as any wait (`bad-wait` at `remove.wait.op`, `.param`, `.operation`, `.done` and `.failed`); the poll's operation is among the operations the definition names, so a poll the spec lacks is refused.

### A form field that takes several files

Status: **Proposed**, written 2026-12-03 for homepage thumbnail uploads (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

Roblox's upload of homepage thumbnails takes `files`, a form field the spec types as an array of binary parts, and answers with a map from each file's name to the operation that processes it. A `file` property may write to such a field (`write: create:/files`), and rollout sends one file in each call, as one part named `files`, with the file's own name and a content type from its extension, as for any file part.

- **Why one file, not several.** A kind's item is one thumbnail with one image, so a call makes one item and its answer has one operation to wait for. Sending several files in one call would need a property that is a list of files, a map from each file to the label it belongs to, a poll for several operations, and a plan for the one that fails among them; the call's rate limit (50 a minute) and the number of thumbnails an experience has (a handful) make that not worth it. If it is wanted, it is a format extension of its own.
- **The contract.** A `file` property is written to a form field the spec types as binary, or as a list of binary parts; a property that is not a file cannot be written to either (`bad-write` at `properties.<p>.write`: `/files is a file part, and only a file property can fill one`). The check for a list of binary parts is the same as the one for a part, and was only written for a part before.

### A removal whose answer says whether it was made

Status: **Proposed**, written 2026-12-03 for homepage thumbnail removal (see [11-decisions.md](11-decisions.md)). The removal of a thumbnail answered `true` ran on the sandbox on 2026-12-03; an answer of `false`, and one with no flag, have not been run against Roblox.

Roblox's delete of homepage thumbnails takes a list of IDs and answers with a map from each ID to whether it was deleted (`{"0f8f...": true}`), so a call can be answered 200 and delete nothing for an ID. A `remove` call says where to look:

```yaml
remove:
  op: DELETE apis/thumbnail-personalization-api/v1/universes/{universeId}/thumbnails
  params: { universeId: $experience.id, homepageThumbnailIds: $id }
  body: none
  confirmed-by: /$id
```

- **What it is.** A pointer with one `$id` segment, the member of an object that the item's ID names ("Reading a member of a map"), read in the answer to the call. A The key is for a `remove` call (loading refuses it on `create`, an update target and a follow-up call, with its location), and its pointer has exactly one `$id` segment (`remove.confirmed-by`).
- **`true`** is a removed item: it is dropped from state, as for any removal that succeeded.
- **`false`** is a removal Roblox did not make. rollout then reads the kind's list, once. If the list is read in full and does not show the item, it was gone before the call, as a 404 would say: the item is forgotten with a warning (`Roblox answered false for it, and Roblox's list no longer has it: it was already gone`). Otherwise the resource fails (`<op>: Roblox answered that it did not remove <id> (`false` for it in the answer), and its list still shows it, so state keeps the label bound: the next run asks again, and rollout state unbind forgets it without touching Roblox`), and state keeps the label. For the old item of a replacement the message is the replacement's (`the new item (ID ...) is recorded, but the old item ... could not be removed: ...`).
- **No flag for the item** (the answer has no body, it is not a map, it has no member with the ID, or the member is not a boolean) says neither that the item was removed nor that it was not, and is warned of (the pointer with the ID in place of `$id`, `boolean` and what was found: `no answer body` for an empty answer). It is read as `false` is: the list is read, once, and the item is forgotten only when the list, read in full, does not show it (`Roblox gave no flag for it, and Roblox's list no longer has it: it was already gone`); otherwise the resource fails (`<op>: Roblox gave no flag for <id> (the answer does not say whether it removed it), and its list still shows it`), and state keeps the label bound.
- **The contract.** The pointer is in the response schema of the call, as a member of a map (`unknown-pointer` at `remove.confirmed-by`), and what it names is boolean where the spec says (`flag-not-boolean`). Roblox types the answer as a map of booleans.

### A replacement that waits for the list

Status: **Proposed**, written 2026-12-03 for homepage thumbnail uploads, and changed on 2026-12-03 after the twenty-fifth reading and on 2026-12-04 after the twenty-sixth and the twenty-seventh (see [11-decisions.md](11-decisions.md)). The upload, a replacement that was approved at once and a removal ran on the sandbox on 2026-12-03; a replacement that is still in review or refused has not been run against Roblox.

A replacement makes the new item, records it under the label, and removes the old one ("Replacing an item"). For an item whose ID comes from Roblox's answer, nothing says that the new item is one the experience has when the old one goes: a thumbnail Roblox has made and not listed may be one it is still checking, and one it rejected is still listed, and then the old one is the only thumbnail the experience can show. A `create` may say `replace-after-listed: true`, and with it `approved-when`:

```yaml
create:
  op: POST apis/thumbnail-personalization-api/v1/universes/{universeId}/thumbnails/uploads
  ...
  replace-after-listed: true
  approved-when: { at: /moderationStatus, is: Approved, refused: Rejected }
```

- **What it does.** After the new item is created and recorded, the apply reads the kind's list, every page, once, and removes the old item only when the list shows the new item's ID and, with `approved-when`, the row of the new item has the value `is` at the pointer `at` (the pointer is read in the list's row, as `list.id` is). Without `approved-when` a listed item is enough.
- **When it does not remove the old item.** A list that cannot be read, or not in full, a new ID that is not listed, a row whose status is not `is` (still in review), a row whose status is `refused` (rejected), and a removal of the old item that fails each keep the old item. The label stays bound to the new item, and the old item is recorded in state under an address of its own, `<label>~old=<new ID>` (the record an entry made of pieces has, "An ID made of pieces", made for any kind with this key: it ends in the new item's ID, a label cannot hold `~`, and `rollout state show` lists it). The result says so: a row still in review is a note, with the resource's outcome `replaced` (`the replacement is not finished: the new item (ID <new>) is recorded and <address> is bound to it, and the old item (ID <old>) was kept and not removed, because Roblox's list shows the new item as <status>, and it is not approved yet. The old item is recorded as <address>~old=<new>: the next plan removes it once the list shows <new> approved ...`), and a list that does not show the new item, or a refused item, fails the resource with the same sentence and its own reason (a refused item adds that the image is to be changed).
- **A new ID equal to the old one is nothing to replace (round 30).** When the answer to the create has the ID the label was bound to, no new item was made: the label stays bound, the new file is recorded with it, and the result says so in a note (`Roblox answered the upload with the ID <address> was bound to ...`). Nothing is recorded as `~old` and nothing is removed. The same holds when another address of the section (a label, not a record) is bound to the old item: it is not the old item of this label alone, so it is neither recorded nor removed, and a note says so. The plan's check of a record is the same (below).
- **A removal of the old item that fails keeps it too (round 30).** When the removal is answered `false`, with no flag, or with an error, and the list still shows the old item, the old item is recorded as `<label>~old=<new ID>`, as for a review in progress, the resource fails, and the message says so and how to keep the item instead; a later plan removes it (the new item is approved by then, or the record waits for it).
- **A record is judged through its label, held while the label is in the project, and removed when it is out of it (round 30; changed in round 31).** A record is judged through the label of the project that stands for the new item: the label it was made for while the project has it and state binds it, otherwise the label of the project that state binds to the new item (the label was moved with `rollout state mv`; the record waits for that label's item as before). **With the label in the project and state binding it to nothing, the record is held (round 31):** nothing says which item the experience shows for the label, the apply that follows uploads the project's image for it (which Roblox reviews and may refuse), and removing the old item in that apply, or when the upload is refused, would leave the experience with no thumbnail Roblox has approved for the label (the guide's promise: "never left with only a thumbnail Roblox rejected or has not reviewed"). The record is then judged through the label once it is bound again. It is a note of the plan (below). Only with the label out of the project (taken out of the file while the replacement waited) is nothing left to wait for, and the old item is removed like any item the project no longer has; the plan says so under the removal, with `rollout state unbind <record>` as the way to keep the item. A label in the project, bound to nothing, with a create started and not settled holds the record until it is settled, as before.
- **A record that waits for a person is a note of the plan (round 31).** A record held because a label is bound to nothing, or because a label is bound to the old item, does not end by itself. Its resource has a note `(held record)`, and `Plan::held_record_notes` gives each as `<address>: <text>`; `rollout plan` and `rollout apply` print them as `note:` lines under the heading and `rollout plan --json` has them in `notes` (the key is present only when there are notes), so the deploy job of the guide, which stops on `notes`, stops. A record that only waits for the review (`not approved yet`, `does not show`) is not one: a later plan removes it with nobody's help, and a note would stop every apply during a review that takes days. **Round 33:** a record held because the item the label is bound to is `Rejected`, or because the list no longer shows that item, ends only by a person's command (change the image, or settle the record), so it is a `(held record)` note too, with the others. A record that waits for the review (`not approved yet`) and one the plan could not read the list for stay without a note.
- **A replacement that keeps the old item keeps its file record (round 31).** When an apply keeps the old item as `<label>~old=<new ID>` (a review in progress, a list that does not show the new item, a refused item, a removal that failed), the file records the label had for the old item are recorded on the record too (the same hash and identity). They are what `rollout state bind <label> <old ID> --force` puts back.
- **Binding the label back to the old item settles the record, for a kind whose replacement waits for the list (round 31; for that kind alone, round 32).** `rollout state bind <label> <old ID> --force` (the plan and the apply give it as the way to keep the old item) finds a record `<label>~old[n]=<new ID>` bound to that ID, puts its file records on the label, removes the record, and, when the label was bound to the item the record names, records that item as `<label>~dropped[n]=<new ID>` (`State::dropped_address`); a record with that suffix is no leftover, so the next plan removes the item like any item the project does not have, and says so under the removal (`... the item that replaced the thumbnail of <label> until <label> was bound back to the old item ...`). `rollout state unbind <the dropped record>` keeps the item on Roblox, unmanaged. A label that is bound to nothing is bound to the old item the same way, with no item to record. If the project's `image` still names the file of the new item, the next plan replaces the old item again, as the project says. Nothing in this uploads or deletes anything the person did not ask for: the new item is the one the person gave up. The command settles records only for a section whose kind says `replace-after-listed` (the CLI reads the definitions, `BindKind::settles_records` in `rollout-state`); a localization entry's record is left as it is, no `~dropped` record is made, and the localization plan's advice (bind the label to the old entry again with `--force`, then forget the record with `rollout state unbind <record>`) works as written: the record is still there to forget, and `state bind` says that the record holds the entry too and that the plan holds it while the label is bound to it.
- **The advice for a held record, checked (round 31).** The plan's text for a record held because a label is bound to the old item says, for each way out: forget the record (`rollout state unbind <record>`; the label keeps its file record, and `rollout state bind <label> <old ID> --file-is-current` after it records the project's file as the old item's if the plan still wants to upload one); go on with the replacement (`rollout state bind <label> <new ID> --force --file-is-current`, which records the project's file as the new item's, so the next plan uploads nothing and the record removes the old item once the new one is approved); the advice to bind the old item to another label is for a record that waits for approval, where the record has been forgotten first (with the record still bound to the old item the bind is refused). The text for a record held through a label bound to nothing says: forget the record, or bind the label to the old item (`rollout state bind <label> <old ID>`, which settles the record). Each is a test of the engine (`round31_tests.rs`), with the plan that follows it.
- **A record whose item a label is bound to is held (round 30).** While any label of the project's section is bound to the old item (the label was bound back to it with `rollout state bind <label> <old id> --force`, or another label stands for it), the record is held and never removed, as a localization record is held when its label names the old entry again; the plan names the label and the ways out (`rollout state unbind <record>` keeps the item on the label).
- **A record of any kind is held while a label is bound to its ID (round 32).** `~old` (a kind that does not wait for the list: the localization hold above), `~refused` and `~dropped` records are all held, never removed, while any label of the project's section is bound to the ID the record holds: removing the record would remove the item the project names (the twenty-eighth reading, `e_`: a label bound again to the item a `~dropped` record held had the record removed, and the item with it). The plan names the label and the ways out (`rollout state unbind <record>` keeps the item on the label; `rollout state bind <label> <id> --force` to another item, after which the record is judged again) and gives the resource a `(held record)` note. The hold of a `~old` record of a kind that waits for the list says more of its own, as before. **And a bind settles a `~dropped` record whose ID it binds (round 32):** `rollout state bind <label> <ID>` (with or without `--force`) forgets every `~dropped` record of the section that holds `<ID>`, and says `<record> is forgotten: <label> is bound to <ID>, so nothing removes it.` (`Rebound::settled_dropped`); the bind is then not refused for sharing the ID with the record. The message for a bind that would share an ID with another record (`~old`, `~refused`) no longer says that taking either out of `rollout.yml` removes the item the other wants: a record is not in the file, and the message says that the plan holds it and gives `rollout state unbind <record>`.
- **A record made by `state bind --force` from a started replacement keeps the label's file records (round 32).** When the bind settles a started replacement and records the old item as `<label>~old=<new ID>`, the file records the label had for the old item are copied onto the record before the bind clears them (the hash and identity, as `keep_old_item` does in an apply), so binding the label back to the old item puts them back and nothing is uploaded again. The guide's words for the path ("the label gets the old item back with the file record it had") are true of it.
- **Import skips every record (round 32).** One test says whether an address is a record: what follows the section's dot holds `~` (`rollout_state::is_record_address`, `leftover::is_record` in the engine), so `~old`, `~refused`, `~dropped` and any suffix a later version adds are all records. Import gives an item that state binds only under a record no label: it skips it, with a reason (a `~old` record keeps its own text; any other says that the item is recorded as <address> and the next plan decides what becomes of it), writes nothing into `rollout.yml` and binds nothing for it. A label of the section that is bound to the same ID is preferred to a record when import looks for the label an item has.
- **The removal note of a `~dropped` record names the kind's word (round 32).** `the item that replaced the old one of <label> until <label> was bound back to the old item` for a kind that waits for the list, `entry` for one that makes entries of a table; it does not say `thumbnail`.
- **What a later plan does.** The record is a removal that is held until the list shows the item its label is bound to (the new item, or the newer one if the label was replaced again since) with the approved status, and then it is a removal like any other, taken in the next apply, which unbinds the record. Until then the plan shows the record as skipped under `(remove)`, with the status the list shows (`not approved yet`, `refused`, `does not show`) and the ways out: `rollout state unbind <record>` keeps the old item on Roblox, unmanaged, and binding the old item to a label the project does not have removes it at once. Nothing is uploaded again meanwhile: the new item's file was recorded from the upload's own answer (`identity`), whether or not the list shows it.
- **What the old item is.** It need not be listed for the replacement to go on: the removal is made, and an item the list lacks is gone, as for any removal.
- **The rules.** `replace-after-listed` is for `create`, of a kind that has a `list`, a `remove` call and an ID that Roblox gives (not `id: label`, and not `remove: none`, which has nothing to remove the old item with later). `approved-when` needs `replace-after-listed`, and its `at` is a field of the list's row (the contract check says each of these of a definition built another way: `bad-write` at `create.replace-after-listed` and `create.approved-when`, `unknown-pointer` at `create.approved-when.at`; loading refuses them on any other target). A kind with `id: pieces` and a `scope` already waits for the table, with a record of its own, and its rule stands.

### A removal that warns

A `remove` call may say `warn-when: { at: <pointer>, is: <value>, text: <sentence> }`. When the row of the item in the kind's list has the value `is` at the pointer `at`, the plan prints `text` as a note under the removal and the apply puts it in the resource's notes. It holds nothing: it is for a removal the document does not say Roblox refuses, and whose effect on another resource it does not say (`homepageThumbnail` says that a thumbnail the active personalization configuration shows is being removed). A replacement removes the old item too, so the plan puts the warning under a replacement whose old item has the value, as a note named `(replace)` (`the old item <ID> is removed by this replacement: <text>`), and the apply puts it in the replacement's notes (round 30). The pointer is read in the list's row (the contract checks it, `unknown-pointer` at `remove.warn-when.at`), and loading refuses the key on `create` and on an update target.

### A write that waits for the item's state

Status: **Proposed**, written 2026-12-04 for draft experiments (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

An experiment can be changed or discarded only while it is a draft that is not being started or scheduled. Nothing the project says should ever write one that is scheduled, running, completed or cancelled, or a draft whose start is in flight, and what decides it is a value read from Roblox, not a value the project writes (`write-when` is chosen by the value being written; `money` guards what a change commits). A kind says so with a top-level `only-when`: one condition as a mapping, or a list of conditions that must **all** be met (round 38):

```yaml
only-when:
  - property: state
    is: draft
    text: "Roblox's document describes an experiment as a draft until it is started or scheduled, and rollout writes only drafts."
  - property: operationalStatus
    is: ready
    unset-passes: true
    text: "A start or a schedule that is still in flight is not interrupted by a write."
```

A mapping is one condition, as it always was. `experiment` says two: `state` is `draft`, and `operationalStatus` (read-only, the spec's `OperationalStatus`: ready, creating, updating, starting, stopping, scheduling, deleting, rampingUp, syncing, rollingOut) is `ready` or not set. The document gives a draft whose start or schedule is in flight the state `draft` and a status of `starting` or `scheduling` until the operation is done (the spec: "Current operational status of an in-flight async operation (if any)"), so a guard on the state alone would write to it. Not seen live: what a draft at rest reports for the status has not been read, so a status that is not there passes, and `operationalStatus` is `omitted-when-unset` so that a missing field is unset and not unknown.

| Key | Meaning |
|---|---|
| `property` | A property of the kind with a `read` from a source (not from `item`, the list's row, since the guard is read again before the call). Its value is read from Roblox. It is usually `read-only`. |
| `is` | The value the property must read for a call to be made, in the form the project uses (an enum value's name), or a list of values, any one of which passes (the hold says them all: `only while it is ready or updating`). Each goes through the check the project's own values go through, so a value the property cannot have is refused when the definition is loaded. |
| `unset-passes` | Optional, `true` or `false` (default `false`). Whether a value that is not set on Roblox (missing or null) meets the condition. Without it an unset value holds the call (`held: <property> is not set on Roblox, ...`). A value that cannot be read (the read failed, or it is not one of the enum's values) never passes, whatever this says. |
| `text` | One sentence saying why, shown after the reason in every hold. |

- **What it guards.** Every call on an item that already exists: each update target, a `remove` call and `remove: { set: ... }`. A `create` is never guarded, since there is nothing to read; a created item is a draft by the document, and the guard is not applied to it in the run that made it.
- **The plan.** Every property a condition names is read for each bound item whatever the project sets. An item that fails a condition (the first one it fails is the one the hold says), or whose property cannot be read (the read failed, or the field is missing, null, or not one of the enum's values, unless `unset-passes` lets a missing or null one by), is held: every change of the item becomes a skip with the reason (`held: state is running, and rollout writes only while it is draft: <text>`; `held: operationalStatus is starting, and rollout writes only while it is ready: <text>`; `held: state could not be read, so rollout cannot tell whether it is draft, and it writes nothing it cannot judge: <text>`; `held: state is not set on Roblox, ...`), the action is `none`, **and the hold is a note of the plan named `(held write)`** (round 38): the project asks for a change that is not sent, so a person has to look. When the project asks for no change, a note named after the property says the same, so that the plan reports an item it leaves alone, and it is not one a job stops on (a running experiment that the project leaves as it is would otherwise stop every deploy). A removal of such an item is a resource of no action with a skip named `(remove)` and the same `(held write)` note, and state keeps the label bound.
- **Holds are notes.** A `(held write)` note is in the text of `rollout plan` under its resource, and in `rollout plan --json` as an entry of the top-level `notes`, `<address>: <reason>`, as a held record of a replacement is; the example deploy job in `docs/guide/continuous-deployment.md` stops when `notes` is there, so an unattended job does not go on past a write that was held. `--detailed-exitcode` means what it did: a held write is no change, so it is not counted (the exit code is 0 when nothing else changes). A job that must stop on a hold reads `notes`, as that guide shows.
- **The apply.** The guard's properties are read again, afresh, immediately before the update calls and before the removal, so an item that changed between the plan and the call is held, with the reason, and nothing is sent (the outcome is `skipped`, with a skip for each change). A read that cannot be made at that point holds the call too. That read is also the one an update's `whole` call takes the values it carries for what the project leaves out from ("`whole`" in the table of an update target's keys).
- **The report.** A held resource is not a failure: the run goes on, and the next run holds it again until the item meets every condition. Taking a held experiment out of the project leaves it bound and held, and rollout state unbind forgets it without touching Roblox. The exception (round 41) is an item that `forget-when` says is finished: a completed or a cancelled experiment taken out of the project is only forgotten ("An item that is finished").
- **Loading refuses.** A `property` that the kind lacks, that has no `read`, that reads from `item`, or is a file or a sealed value (`only-when.property`); an `is` that is missing, `null`, an empty list, or not a value of the property (`only-when.is`); an `unset-passes` that is not `true` or `false` (`only-when.unset-passes`); a `text` that is missing or empty (`only-when.text`); an empty list of conditions (`only-when`); a kind with no `update` and no `remove` (`only-when`); a kind with a `recreate` property, since the old item of a replacement is removed without a read of its state (`properties.<p>.recreate`); another key (`only-when.<key>`). For a list the location names the condition: `only-when[1].property`.
- **The contract** reports the same for a definition built another way (`bad-guard` at `only-when.property` or `only-when[<i>].property`, `gone-when.property`, `only-when` and `properties.<p>.recreate`); the property's own read is checked against the spec as any property's is.
- **The model.** `Definition::only_when` is a `Vec<WriteGuard>` (empty for a kind with no guard) of `WriteGuard { property, is: Vec<Value>, unset_passes, text }`, and `WriteGuard::hold_reason(&Observed)` gives the reason (or `None`) for one condition; the plan and the apply both judge an item with the same function (`judge_guard`), so that they say the same.

#### A guard of one call

Status: **Proposed**, written 2026-12-04 for starting, scheduling and completing an experiment (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

The kind's `only-when` holds every call on an item that exists. A move of an experiment's lifecycle is the one write allowed when the item is *not* a draft, and each move is allowed from its own state, so an **update target** may carry an `only-when` of its own, in the same forms as the kind's (a mapping, or a list whose conditions must all be met):

```yaml
update:
  start:
    op: POST apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/experiments/{experimentId}:start
    params: { universeId: $experience.id, experimentId: $id }
    body: none
    wait: { ... }
    only-when:
      - { property: state, is: draft, text: "..." }
      - { property: operationalStatus, is: ready, unset-passes: true, text: "..." }
```

- **A target with a guard is judged by it alone.** A target with none takes the kind's. A change whose call has a guard is not held by the kind's guard, so a start from a draft is allowed even though the kind says "only drafts" for every other write.
- **The plan** judges each call a change would make by that call's guard (the first condition it fails is the one the hold says), and holds the change with the reason: a skip, and a `(held write)` note. The properties the guards name are read whatever the project sets.
- **The apply** reads the properties of each such call's guard again, afresh, immediately before that call, **one read for each guarded call, made after the calls before it in the run were made and waited for** (round 40): a start that follows an edit reads its guard after the edit's operation is done, and so sees what the edit did (an update still in flight holds it), and a call after a start reads the state the start left. A move is judged against the state at that moment: an item that was started, or whose operation is still in flight, between the plan and the call is held, with the reason, nothing is sent, and the properties the call carries are skipped with it. A freshly created item is read after the create, so a start in the same apply sees the draft that was just made.
- **A guard words its hold as its call** (round 41). A condition's `text` that says `{found}` is the whole hold, with the value read put where it says so: `text: "rollout starts an experiment only from a draft, and this one is {found}: Roblox's document says ..."` holds a completed experiment with `held: rollout starts an experiment only from a draft, and this one is completed: Roblox's document says ...`. A value that is not set reads as `not set on Roblox`, and one that cannot be read as `unreadable` (that hold keeps its lead-in, `held: state could not be read, so rollout cannot tell whether it is draft, and it writes nothing it cannot judge:`). A text with no `{found}` keeps the old words (`held: state is completed, and rollout writes only while it is draft: <text>`), as the kind's own guard does. `{found}` is the one brace a text may hold: loading refuses another (`only-when[<i>].text`), and the contract reports `bad-guard` at the same place.
- **Loading refuses** an `only-when` on `create` or `remove` (`create.only-when`, `remove.only-when`: they are held by the kind's, or have nothing to read), an empty list (`update.<target>.only-when`), and a property or value that the kind's own guard would refuse (`update.<target>.only-when[<i>].property`, `.is`). A kind with a guard on any target may not have a `recreate` property. A guard's `is` may name a value that only Roblox sets (`cancelled`).
- **The contract** reports `bad-guard` at `update.<target>.only-when[<i>].property`, for a property with no read, and at `properties.<p>.recreate`.

#### A value that no call writes

A `write-when` entry may be `{ hold: <sentence> }` in place of the name of a call: the value is one that no call can write, and a project that sets it is **held**, with that sentence, and nothing is sent (a skip and a `(held write)` note). A `write-when` must still name a call for at least one value, or loading refuses it (`properties.<p>.write-when`). `experiment` uses it for `state: draft` (nothing returns a started experiment to a draft) and `deleted` (the project takes the experiment out instead). Since round 41 a `draft` that the project says of an experiment Roblox has moved past is information, not this hold (`moves-on`, "A value the item has moved past"): the hold stays for a value the order does not rank.

#### A value for the call another property chooses

`write-when` chooses a call from a property's value, and some calls need more than the choice: `:schedule` needs the time, `:complete` may carry a variant. A property says it is such a value with `input-for: <property that chooses>`:

```yaml
scheduledStartTime:
  type: time
  input-for: state
  read: main:/experiment/scheduledTime
  write: schedule:/scheduledStartTime
completeWith:
  type: string
  input-for: state
  optional: true
  write: complete:/variantId
  translate: { from: [inGameConfigVariants, matchmakingVariants], label: /variantMeta/label, take: /variantMeta/variantId }
```

- **It is no change of its own.** It is never compared or written alone: a time with no `state: scheduled` asks for nothing, and a label with no `state: completed` asks for nothing. When the chosen call is made, the project's value goes into the call's body at the field `write` names (`call_inputs` says which properties a value of the choosing property carries).
- **`optional: true`** lets the call go without it (a completion with no `completeWith` is sent with an empty body). Without it, the call is held when the project has not set the value: `held: <input> is needed by the call that setting <property> to <value> makes: set it in the project too`.
- **`when-left-out`** (round 41), with `optional: true`: the sentence the plan prints under the change when the project leaves the value out (`completeWith not set: stopped with no winner: no variant is rolled out`), and `without` in the change's JSON (`{ "name", "says" }`). A call that goes without the value says what that means, in the definition's words, not in the caution of a value that is not sent.
- **`held-when-changed`**: see "A value that is held once its call is made".
- **`translate`** says the project's value is a label that Roblox's read shows beside a value the call needs. `from` is the property (or properties) that hold the list, as the item reads now (read again just before the call), `label` the pointer of the label in an element, `take` the pointer of the value. A label that is not among them holds the call (`` `x` is not one of the labels Roblox's read of the item shows (a, b) ``), and so does an entry that has no value at `take` (`the entry of <from> labelled `x` has no value at <take> yet, and the call needs it`). **A label that more than one entry holds holds the call too** (round 40), whether the entries are in one list or in several of those `from` names: `` `x` is the label of more than one entry (in inGameConfigVariants), so rollout cannot tell which the call is for: give each entry a label of its own ``, a skip and a `(held write)` note; the first is not taken. A value for a call that has no `read` has nothing to confirm after the call; the call's own answer is its evidence. **`translate.called`** (round 41) is what the value is: the plan shows the label with the value it was turned into, `completeWith: other (variant 9002)`, in the text and as `label` of the `sentWith` entry in the JSON. **`translate.publishes`** is what the call does with the entry the label names: see "A call that publishes an entry".
- **Loading refuses** an `input-for` that names no property, or one with no `write-when` (`properties.<p>.input-for`); a value with no `write`, a `write` to a call that the owner does not choose (`properties.<p>.write`), or one that is also `read-only`, `money`, `flags`, a `default`, `recreate`, `sent-with`, `unset` or has a `write-when` of its own; `optional` or `translate` with no `input-for` (`properties.<p>.optional`); a `translate` on a property that is not a string, or whose `from` is not a `json` property of the kind (`properties.<p>.translate.from`).
- **The contract** reports `bad-input` for the same on a definition built another way, and a `write-when` entry that names a call with a JSON body is now allowed when a value for the call writes to that call (it was refused before: a body had nothing to say it).
- **Plan and apply** share `together()`: a change of the choosing property is grouped with the inputs its value carries (`sent_with`), the label is translated from the live read, and a refusal is a skip and a `(held write)` note in both.
- **The plan prints what is sent with a change as it prints the change** (round 41): each value sent with it has its `in doubt:` and its `caution:` line, in the text and as `doubt` and `caution` of the `sentWith` entry in the JSON. `completeWith`'s caution (`rolls out the selected variant`) is printed only for a completion that has a winner, and the caution of `state` no longer says a variant is rolled out, which a completion with no winner does not do.

#### A value that is held once its call is made

Status: **Proposed**, written 2026-12-04 after the thirty-fifth reading (round 41; see [11-decisions.md](11-decisions.md)).

A value for a call (`input-for`) is no change of its own, so a new start time for an experiment that is already scheduled asked for nothing: nothing carried it, and the plan said nothing. `held-when-changed: <sentence>` on such a property says the project's value is held when it differs from Roblox's once the call has been made:

```yaml
scheduledStartTime:
  type: time
  input-for: state
  read: main:/experiment/scheduledTime
  write: schedule:/scheduledStartTime
  held-when-changed: "rollout does not move a scheduled experiment's start: ..."
```

- **When it is compared.** Only while the property that chooses the call (`state`) already reads on Roblox the value the project asks for (`state: scheduled`, and Roblox says `scheduled`), and the project's value for it chooses a call that carries this value. Then what Roblox has is read, and compared by the property's own comparison (a `time` is compared as a time, so `14:00+02:00` and `12:00Z` agree), and a value that differs is **held**: a skip named for the property (`held: scheduledStartTime is "2027-01-15T12:00:00Z" on Roblox and the project says "2027-02-01T12:00:00Z": <sentence>`) and a `(held write)` note, nothing sent. A value that cannot be read is a skip with the reason and no note, since nothing would be sent anyway.
- **When it is not.** While Roblox has not reached the state (the value goes with the call that moves it there, as before) and once it has moved past it (the plan says so, "A value the item has moved past"): the value is not compared.
- **Loading refuses** `held-when-changed` without `input-for` (`properties.<p>.held-when-changed`), an empty sentence, and a property with no `read`. **The contract** reports `bad-input` for the same.

#### A value the item has moved past

Status: **Proposed**, written 2026-12-04 after the thirty-fifth reading (round 41; see [11-decisions.md](11-decisions.md)).

An experiment moves on by itself: a scheduled one starts, a running one ends. A project that still says `state: scheduled` asks for something that has already happened, and a plan that held the write stopped every deploy for it. A property says the order its values move in on Roblox with `moves-on`:

```yaml
state:
  default: draft
  moves-on: [draft, scheduled, running, [completed, cancelled]]
```

- **A step** is a value, or a list of values that are the same step. A value that Roblox reads in a **later** step than the project's asks for nothing: no change, no skip, no `(held write)` note, and a note named for the property that says it (`state: Roblox has moved on to running; the project's `scheduled` asks for nothing`). The note is information: it is in the text of `rollout plan` and in the resource's `notes` of `--json`, and **not** in the top-level `notes` a job stops on.
- **A value that is not later** is a held write as it was: the project's `completed` against Roblox's `cancelled` (the same step), `running` against `scheduled` (Roblox is behind), and any value the order does not list.
- **Import** leaves out a value that is the property's `default`, and `state` says `default: draft`, so a draft's `state` is not written to `rollout.yml` (round 41; before it, import wrote `state: draft`, and a draft started in the Creator Hub then held every deploy). A project that names an experiment with no `state` leaves it as it is.
- **Loading refuses** `moves-on` with fewer than two steps, an empty step, a value the property cannot have (a value only Roblox sets, `cancelled`, is allowed), a value twice, and a property with no `read` (`properties.<p>.moves-on[<i>]`). **The contract** reports `bad-guard` at `properties.<p>.moves-on` for the same.

#### An item that is finished

Status: **Proposed**, written 2026-12-04 after the live run of the experiment lifecycle (round 41; see [11-decisions.md](11-decisions.md)).

A completed or a cancelled experiment cannot be discarded and nothing in the project can change it, and Roblox keeps it. The kind's `only-when` held its removal, and the note stopped every deploy until `rollout state unbind` (seen live on 2026-12-04). A kind says that an item that reads so is only forgotten with a top-level `forget-when`:

```yaml
forget-when:
  property: state
  is: [completed, cancelled]
  text: "A completed or cancelled experiment is over: Roblox keeps its record, and nothing in the project can change it any more."
```

- **A removal of such an item sends nothing** and is no hold. The plan says so under it, as a `(forget)` note and not a `(held write)` one (and prints no `caution:`, the `remove` call's caution being about a discard, and nothing is discarded): `Roblox keeps exp-1 (state is completed): applying this only forgets experiments.greeting, and rollout stops managing it; nothing is sent to Roblox for it, and exp-1 stays there. <text>`. Apply makes no call, forgets the label from state, and gives no warning (nothing went wrong; a removal of an item that is gone says it was already gone). The item's line in apply's report says `forgotten`, not `removed` (`Outcome::Forgotten`; `"forgotten"` as its `outcome` in `--json`), and the summary counts it with the removals and says how many were only forgotten: `1 removed (1 only forgotten)` (round 42). The item's line in apply's report says `forgotten`, not `removed` (`Outcome::Forgotten`; `outcome: "forgotten"` in `--json`), and the summary counts it with the removals and says how many were only forgotten: `1 removed (1 only forgotten)` (round 42).
- **A scheduled or a running experiment** taken out of the project is still held, with a note, by `only-when`: it is not over.
- **Only a removal is told so.** An experiment the project still names is not forgotten: a `completed` experiment with `state: completed` is no change.
- **A `gone-when` or a 404 comes first**: an item that is not on Roblox is forgotten with the words for that.
- **Loading refuses** a condition as `only-when`'s are (`forget-when.property`, `.is`, `.text`), `unset-passes` (`forget-when.unset-passes`), and a kind with no `remove` call (`forget-when`); a kind with `forget-when` may not have a `recreate` property. **The contract** reports `bad-guard` at the same places. The model is `Definition::forget_when`, an `Option<WriteGuard>`.

#### A write that is refused while another item runs

Status: **Proposed**, written 2026-12-04 after the live run of the experiment lifecycle (round 43; see [11-decisions.md](11-decisions.md)). What Roblox refuses was seen live on 2026-12-04; rollout's own partial update has not been run.

While an in-game config experiment ran, Roblox refused `PUT .../draft:overwrite` of `InExperienceConfig` (`HTTP 400: Configuration is used by active experiment <id>.`) even when the only change was a key the experiment does not use, because the overwrite carries every key. A `PATCH .../draft` of only such a key, then the publish, were accepted; a `PATCH` of the experiment's own key was refused with the same message. A kind says so in data, with a top-level `blocked-by`:

```yaml
blocked-by:
  kind: experiment                     # the kind whose items block
  repositories: [InExperienceConfig]   # the IDs of this kind's items it applies to
  running: { at: /state, is: EXPERIMENT_STATE_RUNNING }   # a row of that kind's list is a blocker when the value at `at` is one of `is`
  uses: { from: [inGameConfigVariants], key: /configEntry/key }   # properties of that kind with the elements, and the key each uses
  property: entries                    # the map property of this kind whose keys they use
  call: { whole: overwrite, partial: patch }   # update targets: the one a blocked item is not written by, and the one called instead
  draft:                               # what the partial call merges into
    source: draft
    absent-on: [404]                   # statuses of the draft's read that mean there is no draft: nothing pending
    omit-when-absent: [/draftHash]     # fields of the partial call left out then (there is no hash to quote)
    against: published                 # the source the draft is compared with
    compare:                           # nothing is pending when the draft is the whole published config: each pair equal (absent, null, {}, [] are the same)
      - { draft: /entries, published: /entries, each: /value, property: entries }
      - { draft: /conditionalRules/rules, published: /conditionalRules/rules }
      - { draft: /conditionalRules/rulesOrder, published: /conditionalRules/rulesOrder }
    text: "..."
  confirm-empty-after: 10             # seconds a whole call waits before it reads again to confirm a carried value with no members (see "A carried value that reads empty")
  freed-by: { property: state, is: completed }   # a plan's change of that kind's item to one of these ends the block
  kept:                                # optional: what keeps a winner a completion rolled out (see "A winner a completion rolled out")
    completed: { at: /state, is: EXPERIMENT_STATE_COMPLETED }   # a row of that kind's list that is finished
    baseline: /variantMeta/isBaseline   # in a variant: the flag that says it is the baseline (a baseline publishes nothing)
    value: /configEntry/entryValue     # in a variant: the value it publishes at its key (`uses.key`)
    text: "..."
  text: "Roblox's message ..."
  doubt: "Not seen live: ..."
```

- **Which experiments block.** The ones Roblox lists as running at the moment (`running`, on a row of the other kind's list), **whether or not the project manages them**, that have a variant whose config entry names a key (`uses`). A matchmaking experiment names no key and blocks nothing here. Whether a scheduled experiment blocks the overwrite, and whether a matchmaking one does, were not seen: the `doubt` says so, and only running ones are counted. If the list or a running experiment's variants cannot be read, a warning says so and the update is made as before, whole, which Roblox then refuses with its own message, **unless rollout's state holds an experiment of the blocking kind**: then a winner it rolled out cannot be ruled out, and the change to the entries is a held write ("A winner that cannot be judged").
- **The call.** With none blocking, the `whole` call is made, as ever. With one blocking, the `partial` call is made in its place: the properties written to it (here `entries`) are sent as only the entries that differ from what Roblox has, an entry the project no longer has as `null` (the spec: "A key not included will not be changed. To indicate deletion, set key to null."), and nothing else. A property that is not written to the partial call (the rules) is **held**, with the reason and the `doubt`: the spec says an omitted or empty `conditionalRules` leaves the rules alone, and whether a non-empty one is accepted while an experiment runs was not tried.
- **A held key.** A changed entry whose key a blocking experiment uses is held (a skip and a `(held write)` note): `held: entries.rolloutTest is used by running experiment exp-1 (RunningTest), and Roblox refuses a change to it until the experiment ends. <text>`. The other entries of the same change go.
- **A partial update publishes only what the project asked for** (round 44; round 45 corrected what a draft holds). Seen live on 2026-12-04: with nothing pending `GET .../draft` answers **404** with a problem document (`"title": "Not Found"`, `"detail": "No draft exists for repository InExperienceConfig in universe <id>. A draft is created by updating or overwriting the draft, or by restoring a revision, and is removed when it is published or deleted."`), the normal state after a publish, and `DELETE .../draft` is accepted (200, `{}`) after which the draft reads 404. A draft made by an **overwrite** holds the whole config: every key as `{"value": ..., "description": ""}`, the rules and `draftHash`. A draft made by a **`PATCH`** holds only the entries patched, `{"entries": {"k": {"value": ..., "description": ""}}, "conditionalRules": null, "draftHash": ...}`, a removal as `{"value": null, "description": ""}`; publishing it merges it into the published config. **Before the call, nothing is pending only when the draft reads 404 (`draft.absent-on`), or is the whole published config:** every published entry is in the draft with its published value, no other entry is, and the rules are equal or null (each pair of `draft.compare`: the pointer in the draft, the one in the published read, `each` for the wrapper of a map's members; the same value, or both nothing, is equal). A 404 means the call goes and the fields of `draft.omit-when-absent` (the quoted `draftHash`, optional in the spec) are taken out of it; the whole published config means the call carries the draft's hash from that same read (`$read.draft:/draftHash`), so a draft changed in between is refused. **Any other draft holds the update with a note** (`held: the draft of InExperienceConfig exists and is not the whole published config (it differs at /entries), so it may hold changes that are not published ...`), **including a `PATCH`'s draft whose entries all equal their published values**: from the draft alone, an overwrite that dropped an entry cannot be told from a `PATCH` that left it alone, and publishing either would do different things. Any other failure of the draft's read, or of the `draft.against` read of the published config made with it, holds the call too (`held: the draft of InExperienceConfig could not be read or compared ...`). The plan judges it, and apply again.
- **The publish publishes only what rollout sent.** With no hash to refuse the `PATCH` when there was no draft, a draft someone starts between the read and the call is merged into. So after the partial call and before its `then`, apply reads the draft again and checks it is exactly what rollout's call makes of the draft before it. **With no draft before** (a 404): the entries rollout sent, each with rollout's value and each entry it took away with a `null` value, nothing else, and the rules null or nothing (the `PATCH`'s own draft; the pair marked `property` is compared with the `sets`, the other pairs with nothing). **With the whole published config before:** that config as it was read, with rollout's values set and each entry rollout took away `null` or absent, and the rules as published. Anything else (a draft that differs, does not exist, or cannot be read) stops the item before the publish: `the draft of InExperienceConfig now holds changes that are not rollout's as well as rollout's (at /entries) ... Nothing was published, and the draft is as it is. To go on, look at the draft in the Creator Hub: publish it there if it is right, or reset it, then run rollout again.` The call was made, so the draft holds rollout's changes too; nothing resets it, as it may hold someone's edits. The `then` call publishes with the hash the partial call answered. The shapes the check relies on (the `{"value": ...}` wrapper, as `each`; the `null` of a removal, the spec's) are the `draft.compare` data and the partial call's body; no new key is needed, and the contract checks the pointers against the draft's response as before.

- **A draft that holds exactly rollout's change is not someone else's** (round 46). Before the `PATCH`, a draft that exists is held unless it is the whole published config, as above, **or** its entries are exactly the ones rollout is about to send (`sets`: each with rollout's value, a removal `null`, no more and no fewer) and its rules are `null` or absent, **in the shape a `PATCH` leaves, not `{}` and `[]`** (round 47: the draft an overwrite makes has `{}` and `[]`, so a draft in the overwrite's shape is never taken as rollout's own, whatever its entries hold). That is rollout's own change, perhaps left by an earlier run whose publish failed: publishing it is publishing nothing of anyone else's. The plan says so in a note (`a draft holding exactly this change is pending on InExperienceConfig, perhaps left by an earlier run whose publish failed; it is published with the update, so nothing of anyone else's goes with it`), the `PATCH` quotes the draft's hash from the same read, the check after it expects the same draft as for no draft before (only the entries sent, no rules), and the publish goes. A draft with one more entry, one value different, one entry fewer or any rules still holds. The comparisons of the draft are of **values only** (`each: /value`): a pending edit of an entry's description, which the `{"value": ..., "description": ...}` wrapper carries, is published with rollout's change. The model is `Draft::own`.
- **An entry the project names as `null` is the same as one that is absent** (round 46), in the plan: it asks for the entry to be gone, and a removed entry is not offered again every run (the partial update's `null` deletes it, and the next read no longer has it). The config's `entries` says `unset-is: [null]`, which compares a project member that is `null` with a live map that lacks it (or holds it as `null`) as the same; an entry the project names `null` that Roblox has is a change that takes it away.
- **A whole call leaves a `null` entry out** (round 47). The overwrite (and the create) sends the whole map, and an entry that map lacks is taken away: so an entry the project names `null` is left out of what the whole call sends, never sent as a literal `null`. The partial call keeps `null` as the spec's removal (`PATCH`: "To indicate deletion, set key to null."). The rule is data: a property whose `unset-is` lists `null` has its top-level `null` members left out of a body sent to a `whole` target or to the create (`body_value` in `rollout-resources`'s `plan.rs`), and the map a whole call sends with a held key (`Shaped::whole`) is built the same way, so the plan and the apply show and send the same map.

- **Judged twice.** The plan judges it from a read of the list, and says `updated in part, not overwritten, while exp-1 (RunningTest) is running: sets a and takes away b; ...` as a note, with the change showing only the entries sent. Apply judges it again just before the call, from a fresh read of the list, of the published entries and of the draft, and builds the call it finds: with nothing blocking any more, the whole call with the project's entries, unless the published config already holds the project's values (a completion in the same run published them): then nothing is sent, the item is `unchanged`, and the note says `already as the project asks`.
- **A completion goes first.** A resource of the other kind whose plan has a change of `freed-by`'s property to one of its values (a completion) goes before the first update of this kind in the plan, and its experiment is not counted as blocking: a config whose only collision was an experiment completed in the same run is planned and written whole. Every other kind keeps the order of the kinds, so a start (a draft with `state: running`) stays after the config update.
- **Loading refuses** a missing key or an unknown one (`blocked-by.<key>`), a `property` that is not a `json` property that reads (`blocked-by.property`), a `call` naming a target that is not an update target, the same target twice, or a partial target that is `whole` or that the property is not written to (`blocked-by.call`, `.call.partial`), and a `draft.source` or `draft.against` that is not under `read` (`blocked-by.draft.source`, `.against`), an `absent-on` that is empty or holds a number that is not an HTTP error status, a pointer that is not one, and a `compare` `property` that is not a property of the kind (`blocked-by.draft`). **The contract** reports the same as `bad-blocked-by` for a definition built another way, `unknown-pointer` at `blocked-by.draft.compare` for a pointer that is not in the response of the draft's or the published read, and `bad-blocked-by` for an `omit-when-absent` field that the partial call does not send. Whether the other kind and its properties exist is a matter of the project's kinds (a test checks the built-in ones). **The contract also checks what `blocked-by` says of the other kind** (`validate_blocked_by`, which sees both definitions): the state values (`running.is`, `kept.completed.is`) are among the values the spec gives the field in a row of the other kind's list, the paths `running.at` and `kept.completed.at` lead to a field of such a row, and `uses.key`, `kept.baseline` and `kept.value` lead to a field of an element of what the property in `uses.from` reads (the schema is walked as deep as the path goes: the flattened fields of a response stop short of a variant's members). The model is `Definition::blocked_by`, an `Option<BlockedBy>`, and `update_targets_in(definition, changed, partial)` gives the calls for either way.
- **Not built.** Taking the rules in part, the same for other kinds of block, and a scheduled experiment's block.

#### A winner a completion rolled out

Status: **Proposed**, written 2026-12-04 after the thirty-sixth reading (round 46; see [11-decisions.md](11-decisions.md)).

A completion with a winner publishes the winner's value at the variant's key in `InExperienceConfig` (seen live on 2026-12-04; see "A call that publishes an entry"). The spec's read of an experiment names no winner, so rollout cannot ask Roblox which variant won; what it can see is that a finished experiment has a variant that sets a key, and that the published config holds that variant's value at the key. A project whose `configs` hold another value for that key puts the old value back with its next deploy, for every player, whether the project says `state: running`, `state: completed` or no longer names the experiment. The kind that blocks says what keeps a winner, in data, under `blocked-by.kept` (the yaml is in the section above):

- **The condition.** Rollout's state holds an experiment (the project names it, or the same plan forgets it: every entry of the blocking kind's section in the state), Roblox lists it in a state of `kept.completed` (`/state` is `EXPERIMENT_STATE_COMPLETED`), one of its variants that is not the baseline (`kept.baseline`) has a value at `kept.value` and a key at `uses.key`, the published config holds that value at that key, and the project's configs would change the key (another value, or no entry for it). The check is made from the same read of the list and of the experiment's variants that finds the experiments that run, once for each update of the blocked kind, by the plan and again by apply.
- **A held write.** That change is held: a skip and a `(held write)` note naming the experiment, the key and the value it rolled out, in plan and in apply, so the example deploy job stops: `held: entries.rolloutTest is "2" on Roblox because the completion of experiment exp-1 (Greeting) rolled out its winner, and the project has "1" for it: applying it would roll the winner back for every player. To keep the winner, set rolloutTest to "2" in the project; to change rolloutTest, first take the experiment out of the project once the config agrees with the winner, then change rolloutTest. <kept.text>`. The other entries of the same change go. With no experiment running, they go as the whole call with the held key as Roblox has it (not as a partial update, which is for a running experiment, and needs no draft check); with one running, as the partial update with the held key left out.
- **The forget is held the same way.** The experiment's removal (a forget, "An item that is finished") is held while the project's configs would undo its winner: a skip (`(remove)`) and a `(held write)` note, the removal is not made, and the experiment stays in the state: `held: experiment exp-1 (Greeting) is completed and rolled out rolloutTest = "2", which the config on Roblox holds, and the project's configs have "1" for rolloutTest: forgetting the experiment would leave that rollback to go through. To keep the winner, set rolloutTest to "2" in the project's configs, and the experiment is forgotten in the same run; to change rolloutTest, do that first, then change it.` Tidying up the experiment cannot carry the rollback through.
- **How to go on.** To keep the winner, set the key to the winner's value in the project's configs: nothing is held, and an experiment the project no longer names is forgotten. To change the key afterwards, take the experiment out of the project once the config agrees with the winner (it is forgotten, and rollout no longer holds anything for it), then change the key.
- **A key the read lacks is unjudged** (round 52). When rollout's state holds a finished experiment whose winner candidate is at a key (a non-baseline variant with a value), and a read used to judge the kept winner (the plan's, the judgement's or the guard's) does not have that key at all (absent or `null`), while the project sets a value for it, the key is not judged as free: it is **held**, with a message that names the key and the experiment (`held: entries.rolloutTest is not in the config Roblox answered with, though the completion of experiment exp-1 (Greeting) published its winner there, and the project has "1" for it: Roblox requires a key to be published before an experiment uses it, so its absence is not evidence that the winner was undone, ... To end this hold, leave rolloutTest out of the project's entries (with the experiment in the project, or taken out of it too, as you like): a project that leaves the key out no longer asks for it, and the call goes without it; or run again when Roblox answers with the key. <kept.text>`). Roblox requires a key to be published before an experiment uses it, so the key's absence says the read is wrong or the key was taken away, not that the winner was undone. **The way out is to leave the key out of the project** (round 53; the message of rounds 52's reading said to take the experiment out of the project first, and with the experiment out and the key still set the plan still has the `(held write)` note, because the state still holds the experiment during that plan, so a job that stops on notes never reached the apply that would have forgotten it). With the key left out, with the experiment in the project or out of it, the plan has no note. The forget of the experiment is not held for this key. The plan holds it (`Shaped::unseen`, `blocked::unseen_key_reason`, a `(held write)` note), the judgement before the call holds the same reason, and the guard's own read holds the write (`blocked::unseen_winner_keys`) when the body sets a key its read lacks; plan and apply say the same words. A project that does not set the key, or sets it `null`, has nothing held by this. Before round 52, three empty answers (the plan's, the judgement's and the guard's) put the project's `"1"` over the winner's `"2"`, published, exit 0.
- **A missing winner key is confirmed by a later read before it holds** (round 54, `Applier::guard_write`). The hold below protected nothing where Roblox really lacks the key (a person deleted it) and ended no run for a project that sets no `entries` (it has nothing to leave the key out of): `rollout apply` exited 1 on every run. When the guard's lost-key rule finds a kept winner's key missing from its fresh read, it waits `blocked-by.confirm-empty-after` seconds (10) and reads the map once more. **Missing at both reads, and the project sets no value for it** (it sets no `entries`, or leaves the key out): the key is gone on Roblox, and the call goes: it takes nothing away. A project that sets a value for the key is held whole at once, without the second read, as in rounds 52 and 53. **The later read shows the key** (or cannot be read): the whole call is **held**, not reshaped from the later read (`blocked::lost_key_reason` says the answers do not agree, `run again`), a hold that fails the run (`N held`). **The later read differs in anything else** (round 55, `Applier::guard_write`, `blocked::changed_in_wait_reason`): the body was shaped from the read before the wait, so a change a person made on Roblox during those ten seconds (an entry added or changed, other rules, a newer `configVersion`) is not in it, and the overwrite would take it away, published, exit 0. When the later read differs from the earlier one in any property read from the same source as the entries (`entries`, `conditionalRules.rules`, `conditionalRules.rulesOrder`, `configVersion`: found from the definition's read bindings, not named in code), the call is **held** (`held: the config <id> changed on Roblox during the wait; run again. ...`, `N held`, nothing sent), and the next run, whose reads agree, sends the call with the new entry kept (`round55_tests::r55_f2_*`). The plan's own missing-key hold for a key the project sets with another value (round 52) is unchanged. Not covered: **four** wrong answers of a kind never seen (an answer without the key and otherwise whole) take a winner's key away where the plan and the judgement read it: the two carried reads, the guard's read and its confirmation (a project that sets no `entries`; six confirmed empty answers did before round 54, and the guard's read and its confirmation alone do not, because the carried reads must agree too).
- **A whole call never takes a kept winner's key away unless the project asks it to** (round 53, confirmed by a later read since round 54). A whole call shaped by a read that lacks the key a finished experiment's winner was published at leaves the key out of its body (the key is not judged as free, so the call carries it as Roblox has it: not there). That is harmless when Roblox really lacks the key and harmful when the read was wrong (six confirmed empty answers, the plan's, the judgement's and the guard's, each twice, made the guard see no key and send the body without it: published, the winner's key gone). So the guard holds a **whole** call whose fresh read lacks a kept winner's key, whose body has no value for it, while the project does not leave the key out: `held: entries.rolloutTest is not in the config Roblox answered with just before the write, though the completion of experiment exp-1 published its winner there, and the whole call would leave it out and take it away: a whole call does not take a kept winner's key away unless the project asks for it by leaving the key out of its entries, and the project does not. Nothing was sent. ...` (`blocked::lost_winner_keys`, `blocked::lost_key_reason`; the project's map is kept in `Applier::asked_entries`). The project asks for the key to go by setting `entries` without it (or with it `null`); a project that does not set `entries` at all (a config managed for its rules) asks nothing, so a whole call it makes with a read that lacks the key is held. The rest of the whole call is held with it (before round 53 the other entries went without the key: that was the case the six answers made harmful). A partial call that does not name the key leaves it as it is, as ever.
- **A finished experiment is forgotten once its configs are judged** (round 54, `blocked::judge_forgets`). The judgement above covers only the configs whose plan is an update, so a config with no update (its read failed, was doubted, or a 404 was believed) left the forget of a finished experiment ungated: one wrong answer let it go, and the next run, every answer right, found no experiment in the state and published the project's value over the winner. Now the forget of an experiment the state holds as finished (the `(forget)` removal) is held unless **every config of the project that `blocked-by` applies to was read and judged in this run, whatever its action is**. The configs whose update the judgement above already judged are left to it; every other config (no change, a hold, a doubt, a believed 404) is read afresh, with the reads of the kind (the 404's revision list, the confirmation of an empty read), and judged. **Judged** (round 55) means the config does not undo a winner the experiment could have rolled out: a possible winner (a non-baseline variant with a value) counts only where the **live config holds its value at its key** (the test `Shaped` makes for an update), and it is undone only if the project would put another value there or take the key away; a project that sets no `entries` carries them whole, as Roblox has them, and never undoes a winner; a config that holds no variant's value has nothing to keep. **Held** (a skip and a `(held write)` note naming the experiment and the config, `held: experiment exp-1 is not forgotten, because configs.InExperienceConfig was not read and judged in this run (<why>), so rollout cannot tell whether the project's configs would undo the winner the experiment rolled out ...; run again when Roblox answers.`): a config that could not be read (5xx, 429), was doubted (a 404 its revision list contradicts or that could not be checked), or was believed absent (a completed experiment's key had to be published, so a believed 404 contradicts the state); a config that holds a possible winner's value at the key while the project puts another value there or leaves the key out (the message says which value the config holds); and an experiment whose outcome cannot be told. An experiment that rolled out no winner needs no config judged. The same check is made again at apply, just before the forget, for every config whose judgement before its own write did not survey the experiments in this run (`Applier::forget_unjudged`); a forget it holds is `held` in the report (exit 1, `N held`: the plan offered the forget), the experiment stays in the state. A project with no config of such a kind makes no extra read. **Round 55** (the forty-fifth reading): the judgement counted every non-baseline variant with a value as the winner and never looked at the live config, so a baseline winner (the config keeps `"1"`), the losing treatment of two, and an earlier experiment on a key a later one rolled out held the forget for ever with a message that said the config holds a value it did not, and doing what the message said published a value no completion rolled out, or rolled a later winner back; a project that sets no `entries` (its whole call carries them as Roblox has them) was held for ever too, and the message's advice (set the key in the project) made it manage `entries` whole, so the next plan offered to take every other entry away. Now a possible winner counts only where the live config holds it (the same test an update's `Shaped` uses), and a project that sets no `entries` never undoes one: the forget goes. The config guard's own rules for that project's writes are as before. Tests: `round55_tests::r55_f1_*` and `r55_f3_*`. **Not covered (round 55, in numbers):** the forget now goes on the strength of the config's own read, which must show the winner's value for the forget to be held: **one** wrong answer of a kind never seen (an answer whole except that it lacks the winner's key, or holds another value there) at the read that judges the forget lets it go while the project asks for another value, and the next run, every answer right, no longer finds the experiment in the state to protect its winner (the guard's own read of the write still holds the change in that run); the forget's re-survey at apply costs, for each finished experiment forgotten, one more list read, one read of each experiment the survey reads, and one read of each config not judged (its revision list too when it answers 404), with a 10-second wait at each empty answer.
- **No winner holds nothing.** A completion with no winner publishes nothing, so the published config does not hold a variant's value at the key (unless a person set it), and nothing is held. An experiment that rollout's state does not hold is not judged, and a change that agrees with the winner is not a change.
- **Unreadable.** If the list cannot be read, or the variants of a finished experiment cannot, the winner cannot be told: see "A winner that cannot be judged".
- **A held key is never sent with the project's value, by any call** (round 47). When `entries` is held in part (a kept winner, or a running experiment's key) and anything of the item goes as a whole call, the `entries` the call sends is the project's map with each held key as Roblox has it (`Shaped::whole`), whether the entries changed or not: a change to the rules beside a kept key goes in the whole call with those entries, as an update that is made (the plan shows it, with the entries the call carries in `sentWith`, from `roblox`; apply writes it and does not also report it skipped). The rule is general where companions are taken (`together`): a companion property that is held in part is taken from `Known::safe`, the value a whole call sends for it, never from the project's value; a companion that is held whole, or whose safe value is not known (it could not be read), stops the call, and the item is held with nothing sent. A change that sends only part of the map (the `PATCH`) takes no companion.
- **The whole call's note is told only when it is true.** `sent whole, with the winner's value kept for the key held below` is the note of a change to the entries only when a key is held; a whole call with nothing held has no note, and the plan keeps showing what that call carries (`sentWith`).
- **Loading refuses** a `kept` that lacks `completed` (with `at` and `is`), `baseline`, `value` or `text`, an unknown key, a pointer that is not one or names no field, a `completed.is` that is empty or not text, and a sentence that is empty (`blocked-by.kept...`). **The contract** checks the paths and the states against the spec, as above (`bad-blocked-by`). The model is `BlockedBy::kept`, an `Option<KeptWinner>`; the engine keeps each winner as a `Kept` and the config's `shape` holds the keys.
- **Not seen live:** the winner the spec's read gives (it names none: the condition is the one above), a completion that publishes to a repository other than `InExperienceConfig`, and a completion whose variant has no value.

#### A winner that cannot be judged

Status: **Proposed**, written 2026-12-04 after the thirty-seventh reading (round 47; see [11-decisions.md](11-decisions.md)).

A winner is judged from the list of experiments and from each finished experiment's variants. When either cannot be read, nothing says whether a completion rolled out a winner, and a change to `entries` that Roblox would accept could put the old value back. **Rollout fails closed** when its state holds experiments of the blocking kind (`held_ids`: the entries of the other kind's section; nothing is judged for a kind that keeps no winner):

- **The list cannot be read** (or a running experiment's variants cannot), or **the variants of a finished experiment the state holds cannot be read**: a change the project would make to `entries` is a held write, with the whole change and everything that goes in the whole call beside it (the rules): a skip and a `(held write)` note, in plan and in apply, and nothing is sent: `held: entries is not changed, because rollout could not tell whether experiment exp-1 rolled out a winner: <why>; nothing is sent; run again when Roblox answers. <kept.text>`. A project that does not change the entries has nothing held. In apply the entries are read afresh and compared with the project's: a change, or entries that cannot be read, holds them.
- **The forget of the experiment is held the same way**: `held: experiment exp-1 is not forgotten, because rollout could not tell whether it rolled out a winner: <why>; nothing is sent; run again when Roblox answers. <kept.text>`. Apply's report says it skipped; the experiment stays in the state.
- **A project whose state holds no experiment of the kind is unchanged**: a failed list read stays a warning (`the update is planned as if none were running, and Roblox refuses it if one is`), since Roblox's own refusal backs up a running experiment and no winner is being kept.
- **How to go on.** Run again when Roblox answers. Nothing was sent, so nothing needs undoing.
- **A list that is not whole fails closed** (round 48). The survey reads the list with its shortfalls (`list_items_noted`: a page without its list, a page that did not page, a part that failed). An experiment rollout's state holds that a list not proven whole does not show, or whose row gives no state, is unjudged (`the experiment list was not read in full (...), so it does not show experiment exp-1`; `the state of experiment exp-1 could not be read from the list`). Running experiments a partial list does show still block.
- **An unjudged experiment hides nothing else** (round 48). The entries and what goes in the whole call with them are held when the project changes them. When nothing of the entries changes, the plan goes on to the partial judgement of the rest (`plan_in_part`), as apply does, so a rules change that a running experiment blocks is held in the plan with its note, as without the unjudged experiment.
- **Only a forget is held for an unjudged winner** (round 48). The removal of an experiment that is a discard (a draft never ran, so it rolled out nothing) is not held; the removal that is a forget (the plan's `(forget)` note) is, in plan and in apply. A variants shape that stays unreadable (`Unjudged::stays`) names the way out in the note: take the experiment out of the project and run `rollout state unbind <address>` (the experiment's address in rollout's state), a deliberate act that drops the protection of its winner.
- **The model.** `Survey::unjudged` and `cannot_tell`, `blocked::hold_unjudged` (plan), `Applier::hold_unjudged_now` (apply), `unjudged_reason` and `unjudged_forget_reason`, `way_out`.

#### The guard before every config write

Status: **Proposed**, written 2026-12-04 after the thirty-eighth reading (round 48; see [11-decisions.md](11-decisions.md)). Three readings in a row found a new path by which a config write still sent the project's or a stale value over a key a running experiment uses or a winner holds. Patching each path did not converge, so every write of a kind with `blocked-by` passes one last check, whatever the code before it did. **The invariant: no config write sends a protected key with any value but Roblox's.**

- **Which writes.** Every call of a kind with `blocked-by` whose body carries the blocked property (`blocked-by.property`, here `entries`) at the pointer one of the property's `write` entries gives for the call's target: the overwrite, the partial `PATCH`, the create, and any later call that carries it. The check is `Applier::guard_write`, called in `update_calls` and in `create_item` just before the call is sent, after every other judgement (the kind's guard, the draft read, the waits, the sealed values). The `then` publish carries no entries (the draft hash, the strategy and a message), so it is not one of them; the draft check after a `PATCH` is the guard of what the publish publishes.
- **What it does.** It reads the map afresh (one read, just before the call: a create counts a 404 as an empty map; any other failure holds the item with nothing sent), surveys the experiments again, and takes the **protected keys**: each key a running experiment uses; each key that holds the value a kept winner rolled out (judged against this read); and each key that a completion made earlier in this apply published (`Applier::published`, filled from `translate.publishes` once the completion call was made: `plan::publications` is the one function the plan's note and the apply use). **A call of unknown outcome is recorded too** (round 49): a call that carries a `translate.publishes` input and was sent with an outcome that is not known (an `unknown-when` error, a timeout, a 5xx answer, a wait that gave up: `Fate::Unknown` or `Fate::Open`, `Applier::record_possible`) may have published, so it is recorded as a made one is, and the config is held for the run until the read shows the winner's value; a call Roblox says failed for certain (`Fate::Failed`, `Fate::Refused`) records nothing. **A publication with no value protects nothing** (a baseline winner "defers to the one published"): `blocked::protections` leaves it out, so the project's change to its key, which the plan approved, goes. When a winner or a list cannot be judged, every key is protected, so the body must equal what Roblox has; but a body that breaks a key **only** for that reason is **held** (`held: ...; run again when Roblox answers.`, a skip, as the judgement before the call holds it) and not failed, since Roblox did not answer; a body that breaks a key protected for a known reason (a running experiment, a kept winner, a publication) is checked first and still fails.
- **The rule.** For every protected key the value the body sends must equal the fresh read's. A whole call that lacks the key, or sends `null`, takes it away, and a key Roblox lacks may be absent or `null`; a partial call that does not name the key leaves it as it is. For a key a completion of this run published, the fresh read must already show the winner's value, else the item is **held for this run** (`held: the completion of experiments.greeting is not yet seen on Roblox: rolloutTest is "1" there and the winner's value is "2"; nothing was sent for InExperienceConfig; run again.`), a skip, not a failure. A body that breaks the rule is not sent, and the item fails: `the write to InExperienceConfig would have sent rolloutTest (the completion of experiments.greeting in this run published it) as "1" where Roblox has "2"; nothing was sent. ...`.
- **It is a backstop.** The paths before it shape the body right, so in a normal run it finds nothing. Its judgement is a pure function (`blocked::guard_entries`) with its own tests, and a test-only seam (`apply::seam`, compiled only for tests) hands a call a wrong body just before it, to show that the call is not sent.
- **The carried properties come from the same kind of read, twice.** When a whole call carries a property beside the change and the project leaves it out (`entries` for a config managed for its rules only, the rules and their order for one managed for its entries only: every property that shares the `whole` target), the value sent comes from reads made just before the call (`Applier::carry_fresh`; round 50: for **every** repository of the kind, not only those `blocked-by` names), never the plan's. Two reads are made, one after the other, for all the carried properties together, and the value must be the same in both (`null` and absent are the same answer): if they differ, nothing is sent and the item is held, `held: Roblox's answers for <property> differ between two reads just before the call to <address>; nothing was sent for it; run again.` An empty carried value (an empty map or list) where the plan's read of the same property had members is held too, `held: <property> read empty just before the call to <address> where the plan read <n> members; nothing was sent for it; if it was emptied on Roblox, run again and the next plan, which reads it empty too, lets it go.` (the next plan reads empty as well, so the run after it sends the empty value as Roblox has it). A carried value that reads `null` or is absent where the property has no `default` is unreadable, never sent as absent (`entries` has the default `{}` since round 51: it reads `null` as the empty map, so it is confirmed like any empty value, "A carried value that reads empty"), and one that cannot be read holds the call as an unread value does. Both are skips of the whole call, so nothing is sent for the item: the live answer of 21:13:44 (`entries: {}`, `conditionalRules: null`) had been sent, and published, as every rule taken away. A read whose version goes backwards is unreadable the same way ("A read whose version goes backwards"). The guard's own read of the map is a third read, and it is held to the empty rule too: when it answers an empty map, `null` or nothing where the plan read members of the blocked property, nothing is sent and the item is held, `held: entries read empty just before the call to <address> (the guard's read) where the plan read <n> members; ...; run again` (an empty read must not drop the protection of a kept winner's key). The judgement just before the call (`judge_blocked_now`) does the same for its own reads of the property (`the judgement's read` on the partial path; `read empty just before the update` on the kept-winner path). `Applier::planned_members` holds what the plan read. The plan says so for the blocked property (`entries is not set by the project, so the call carries it as Roblox has it just before the call ...`, and the completion in the same plan that publishes into it, if any), and the `sentWith` of that change shows each such property from `roblox` (the plan's own read, which the call replaces). With a completion in the same plan, the call goes after it, and is held for this run until the read shows the winner's value.
- **Round 52.** The guard's read of a create that shows the config holds the create (`held: Roblox has <address> now ...`, "An item that is never gone"), and the guard holds a write whose body sets a key a kept winner was published at that its read lacks ("A winner a completion rolled out"). Its own read of the map is confirmed when it answers empty, as every read of the config is ("A read that answers empty").
- **Round 53.** A whole call whose fresh read lacks a kept winner's key, and whose body has no value for it, is held unless the project leaves the key out ("A winner a completion rolled out"); a create's read, a guard read or an "already as the project asks" read that finds no member where the plan read some is held; and the experiment survey's empty answers are confirmed ("A read that answers empty"). A create's read that answers 404 is believed only when the revision list agrees ("An item that is never gone"), so the guard of a create whose 404 is contradicted is held as unreadable.
- **Not covered.** A kind with `blocked-by` makes no write that carries its property by another route than a call whose target the property's `write` names; the two `send` sites that make such a call are the two guarded. Other sends (the `then` publish, the reset, a removal, an order) carry no entries. In numbers: for a kept winner to be rolled back the guard's read must show the winner's key with another value, which is not an empty answer (**two** wrong answers of a kind never seen, one at the judgement's read and one at the guard's); with the key missing it is held, whatever the body (round 53); for a kept winner to be missed, the judgement's survey and the guard's must each answer empty twice (**four** wrong answers of a kind never seen).

#### A carried value that reads empty

Status: **Proposed**, written 2026-12-04 after the forty-first reading (round 51; see [11-decisions.md](11-decisions.md)). Round 50 sent a carried value when two reads just before the call agreed and it was not empty where the plan read members. In a repository other than `InExperienceConfig`, three empty answers in a row from apply's own plan read had no baseline (the plan read no members) and the two carried reads were back to back, so the overwrite sent `rules: {}` or `entries: {}` and published it: every rule or entry taken away. One empty answer was seen live (2026-12-04, 21:13:44) and it is not known how long such an answer can last, so an empty carried value is confirmed by a read made later.

```yaml
blocked-by:
  property: entries
  confirm-empty-after: 10     # seconds
```

- **The rule.** When a whole call carries a value with no members (an empty map or list, or one that reads `null` or absent and takes its `default`, which is the same), whatever the plan read, `Applier::carry_fresh` waits `confirm-empty-after` seconds through the client's clock, reads the property again, and carries what that read shows: the empty value, or one with members (the earlier empty answers were wrong, and what Roblox has now is carried). If that read cannot be read (a failed or rate-limited call, a version that went backwards, a mistyped field, or a value that is `null` for a property with no default) nothing is sent and the item is held: `held: <property> read empty just before the call to <address> and was not confirmed <n> seconds later; nothing was sent for it; run again.` The wait is made once for all the empty values of the call. A value with members is not delayed. A hold the carried read already made (two reads that differ, or an empty value where the plan read members) is not waited for: nothing is sent either way.
- **Where it is set.** `blocked-by.confirm-empty-after`, a whole number of seconds from 1 to 60, required with `blocked-by` (loading refuses another value, with `blocked-by.confirm-empty-after`). The built-in `config` sets 10. The model is `BlockedBy::confirm_empty_after`.
- **A config's `entries` read as `null`** (round 51). `entries` has `default: {}`, as `conditionalRules.rules` has, so a read of `null` or no entries is the empty map: the plan and apply agree, a project's `entries: {}` is no change against it, and a config managed for its rules only carries `{}` for it, after the confirmation above. Whether Roblox ever reads `entries` as `null` was not seen live (one answer on 2026-12-04 had `entries: {}`). Round 50's rule that a carried `null` or absent value with no default is unreadable stands for every other property.
- **Round 52.** A read of the config with nothing at both the entries and the rules is now read again after the same wait whichever read it is ("A read that answers empty"), so the carried reads of an empty config wait inside the read, and this section's own wait is for the carried property that is empty while the config has members at the other.
- **Not covered.** A later read can be wrong the same way as the earlier ones; the wait lowers the chance and does not remove it. A config that really is empty is written as empty after the wait. In numbers: to take a carried value away where the plan read none, the plan's read and its confirmation, the two carried reads and the read after the wait must all answer empty, each confirmed empty by its own later read: eight answers in a row.

#### A change held at apply fails the run

Status: **Proposed**, written 2026-12-04 after the forty-first reading (round 51; see [11-decisions.md](11-decisions.md)). The holds round 50 added are found at apply, not at the plan: two reads that differ, an empty read, an unreadable carried value, a missing or lower version, a read that fails or is rate limited just before the call, the guard's holds. Each skipped the change and `rollout apply --yes` exited 0, so an unattended deploy job ended green with the config not written, and the example job, which checks the earlier plan's notes, waited silently.

- **The rule.** For a kind with `blocked-by`, a change the plan offered (`ResourcePlan::changes`) that apply does not write because of a hold apply found itself counts as **held**: `ResourceResult::held` lists it (each entry is also in `skipped`), `ApplyReport::succeeded` is false, the summary line gains `, N held` (only when N is not 0), its last line is `N change(s) the plan offered were held when apply read Roblox again, and nothing was sent for them: see above. The run fails; run rollout apply again.`, and `rollout apply` exits 1. With `--json`, `apply.succeeded` is false and each resource has `held`. A create that the guard holds counts as `(create)`.
- **What is a hold.** A skip made through `apply::hold`, which records the property and the reason in `Work::holds`: the carried read's holds (differ, unconfirmed, empty where the plan read members), a carried value that cannot be read (`its live value could not be read` for a change the plan offered), the judgement's holds (a key a running experiment uses, a kept winner, a map that cannot be judged, a read that is empty where the plan read members, a finished experiment that cannot be judged), the draft check's hold, and the guard's holds. A hold is told from another skip by how it was made, not by its message.
- **An experiment write counts too** (round 54). A kind with a read just before the call (`guard_read`: the experiment kind's `only-when` and `gone-when`) has the change the plan offered counted as held when apply skips it because that read answered "gone" (404 or a deleted state), held it, or could not be read (a 5xx, a 429): `Roblox no longer has it (...)` or `Roblox's read of it just before the call could not be read (...), so rollout cannot tell what Roblox has; nothing was sent; run again`. A completion (`state`) and an update are held, with `N held` and exit 1, as a config's change is. A call that has a guard of its own (a completion, a start) is judged by a read of its own as before. **Round 55** counts the three paths round 54 left out (the text above said they were counted, and this passage said they were not): (a) a **removal** whose read just before it answers a hold (the discard of a draft, or the forget of a finished experiment: a 5xx, a 429, or a state that is not at rest) is held and counted as `(remove)`; (b) a call with a **guard of its own** (a completion, a start, after a create or not) whose read just before the call is a hold or could not be read is held and counted under the property the call changes (`state`; an input such as `completeWith` is not counted), so a 5xx, a 429 or a 404 there fails the run, `N held`; (c) a **forget held by the judgement before a config write** (`Applier::kept_forgets`) is held and counted as `(remove)`. In each case the plan offered the change, unless the plan showed that very hold. **Not covered (round 55, in numbers):** a discard whose read answers a 404 forgets the draft (Roblox no longer has it, as before: **one** wrong 404 at apply leaves the draft on Roblox, forgotten here); two wrong 404s, apply's read and the next plan's, leave a completion unmade, with a plan note that Roblox no longer has the experiment (exit 0, nothing sent), until a later plan reads it right.
- **What is not counted.** A hold the plan already showed keeps its present exit code: a hold whose reason is among the plan's skips or its `(held write)` notes is not counted. A skip that is not a hold (a call that needs a credential or a flag) is as before. A kind without `blocked-by` is as before, except for the guard read's holds above (round 54).
- **The model.** `apply::hold`, `apply::record_held` and `Work::holds`; `ApplyReport::succeeded` and `to_json`; `print_summary` in the CLI.

#### A plan's hold that changed by apply

Status: **Proposed**, written 2026-12-04 after the thirty-sixth reading (round 46).

The plan the person approved held part of a config item: a key a running experiment uses, a pending draft that is not rollout's, or a winner a completion rolled out. Apply judges the item again just before its call, and what holds then can differ from what held at the plan: the experiment ended, a draft appeared or went, a completion published the winner. **Apply never sends what the approved plan held.** When the plan held any part of an item of a kind with `blocked-by`, and apply's own judgement (the holds it finds now, those it made through `apply::hold`, compared as texts with the plan's, which are the `(held write)` notes: neither is told by what its message says, round 51) is not the same set, nothing is sent for the item, and it fails with `changed on Roblox since the plan (no longer held: <what>; now held: <what>); run plan again. The plan held part of this item, so nothing was sent for it: what is held now is not what was approved.` A plan that held nothing of the item is judged as before (apply may hold what the plan did not, and sends what is free). A draft that appears between apply's read and its call counts as a hold that apply finds. **A map the judgement cannot judge, or reads empty where the plan read members, is held whole** (round 51): nothing of it is sent, so no key the plan held can go, and the item is held (`held: entries read empty just before the call to <address> (the judgement's read) where the plan read <n> members; ...`), not failed with `no longer held` (`Work::whole_held`). The model is `Work::planned_held` and `now_held`; `blocked::changed_since_plan` makes the message.

#### A publish with nothing to publish

Status: **Proposed**, written 2026-12-04 after round 43's live run (round 44).

Roblox refuses to publish a draft that equals the published config. Seen live on 2026-12-04 (15:43): after a completion had published the winner's value, rollout's overwrite to that same value was accepted and its publish was refused, `HTTP 400 {"validationErrors":[{"key":"","code":"EmptyDraft","message":"The draft contains no changes from the current published configuration and cannot be published."}]}`, and a draft equal to the published config was left behind. A follow-up call says what that refusal means, in data:

```yaml
then:
  op: POST .../publish
  ...
  nothing-to-publish:
    status: 400
    code: EmptyDraft
    text: "Roblox refused the publish as an empty draft ..."
    reset:
      op: DELETE .../draft
      params: { universeId: $experience.id, repository: $id }
      body: json                        # optional; `none` (the default) sends no body
      fixed:
        /draftHash: $response:/draftHash   # the hash in the answer of the call that made the draft
```

- **A refusal with that status and a `"code": "<code>"` member in its body** is not a failure of the follow-up: the call before it was made, and the published config already is what it wrote. The item is a success (`updated`), its report has a `(publish)` note with `text`, and the draft that is left is reset with `reset`. **The reset quotes the draft's hash** (round 46): its body is the `fixed` fields, whose `$response` is the answer of the call that made the draft (the overwrite's or the `PATCH`'s, after its `wait`), the hash the publish quoted; the spec's `DeleteDraftRequest` says "If draftHash is provided, this call will fail if the hash doesn't match", so a draft someone made since is not deleted. A reset that fails (refused for the hash, or any other reason, or with no hash in the answer so that none is sent) is a warning, not a failure: the draft is left and the item's outcome is unchanged. Any other refusal of the follow-up fails the item as before (`... succeeded, but its follow-up ... did not ... The change may be half done.`). The body is searched for the `code` member, not parsed: it arrives in the error text as Roblox sent it, possibly cut short. Only `update.overwrite` and `update.patch` of `config` have it.
- **Nothing is sent when nothing differs.** Apply reads the item again just before the call (see "A write that is refused while another item runs"): when the published values already are what the project asks, no call is made, the item is `unchanged` and not skipped, and a note says `already as the project asks`. Round 43's order puts a completion before the config update in the same plan, and the completion publishes the winner's value itself.
- **Loading refuses** a `nothing-to-publish` with a `status` that is not an HTTP error status, an empty `code` or `text`, or a `reset` without an `op`, with a `body` that is not `json` or `none`, or with a `fixed` that is not a mapping of pointers to values (`...then.nothing-to-publish.<key>`). **The contract** reports `unknown-operation` at `...nothing-to-publish.reset.op` for a reset call the spec does not have, checks its parameters, and checks the body as for any follow-up call: a `$response` pointer is in the response of the call that made the draft, a body pointer is in the spec's request body of the reset (`unknown-write-pointer`), `fixed` goes with `body: json` (`bad-then`), and a reset quotes nothing from a read. `ThenDef::nothing_to_publish` is the model; `ThenCall::refused_with_nothing_to_publish` and `ThenCall::reset_call(response)` (a `Result`: the hash must be in the response) are what apply asks.
- **Seen live:** `DELETE .../draft` with no body was accepted (200, `{}`), on 2026-12-04. **Not tried live:** the reset with `{"draftHash": ...}` in the body.

#### A call that publishes an entry

Status: **Proposed**, written 2026-12-04 after the live run of the experiment lifecycle (round 41; see [11-decisions.md](11-decisions.md)).

Completing an experiment with a winner did more than stop it: Roblox **published a config revision of its own** (version 5, message `RBLX_PUBLISHED_FROM_EXPERIMENT_VARIANT:{...}`) setting the winner's config key to the winner's value, and the next plan offered the project's old value back, which the next deploy would have done for every player. The spec does not say which repository: the live run published to `InExperienceConfig`, the one the experiment's key had to be published in first ("Publish the config before experimenting on it"). A `translate` says so in data:

```yaml
translate:
  from: [inGameConfigVariants, matchmakingVariants]
  label: /variantMeta/label
  take: /variantMeta/variantId
  called: variant
  publishes:
    key: /configEntry/key
    value: /configEntry/entryValue
    into: { kind: config, label: InExperienceConfig, property: entries }
    text: "Roblox published a config revision of its own when a completion rolled out a winner ..."
```

- **What the plan says.** For a change whose call is sent with a value that has `publishes`, the plan finds the entry the label names among the lists Roblox's read shows and says what the call publishes: `completing with `friendly` (variant 9002) publishes welcome = "Hi there!" to InExperienceConfig`. A variant with no key at `key` (a matchmaking one) publishes nothing and says nothing; a baseline with no value says it defers to the published one.
- **The project manages the repository.** `into` names the kind, the label the project gives the item and the map property. When the project's item of that label sets that property (`configs.InExperienceConfig.entries`) and its entry for the key is **not** the value published (a different value, or none), the change is **held**: a skip and a `(held write)` note, nothing sent: `held: completing with `friendly` (variant 9002) publishes welcome = "Hi there!" to InExperienceConfig, and the project's configs.InExperienceConfig.entries has "Hello" for it (or `no entry`), so the next deploy puts that back and rolls the winner back for every player: put "Hi there!" at configs.InExperienceConfig.entries.welcome in the same change. <text>`. When the entry already holds the value (compared by value), the completion goes, the plan says `the project's configs.InExperienceConfig.entries already hold it`, and the config change in the same run is an ordinary update.
- **The project does not manage it** (no item of that label, or one that does not set the property): not held. The plan names the key and the value, and says the project does not manage the repository, so nothing there puts another value back.
- **No winner** publishes nothing, and the plan says nothing of the config.
- **Where it is judged.** By the plan, once the experiment's other changes are judged; the apply carries out the plan it makes just before it, and does not look at the project's configs again.
- **Loading refuses** a `publishes` that lacks `key`, `value`, `into` (`kind`, `label`, `property`) or `text`, a pointer that does not name a field, and an empty name or sentence (`properties.<p>.translate.publishes`). **The contract** reports `bad-input` for a pointer that names no field. Whether the repository and the property exist is a matter of the project's kinds and is not checked.

#### What a new item reads as

Status: **Proposed**, written 2026-12-04 after the thirty-fifth reading (see [11-decisions.md](11-decisions.md)).

A create carries the values the create call writes, and the calls that follow it carry the rest: a `state` of `running` starts the experiment just made, and the start time and the variant are values for those calls. The plan of a create judges those values as the plan of an update judges them of an item that reads as the create makes it, which the `create` says with `starts-as`:

```yaml
create:
  op: POST .../experiments
  ...
  starts-as: { state: draft }
```

- **A value for a call is never written by itself** (round 40, on a create as on an update). A property that is `input-for` another is no change of the create: it goes into the call its owner's value chooses, translated as on an update, and into nothing else. A new experiment with a start time and no `state` is a draft, and nothing is sent for the time; with `state: completed` and a time, the completion is held and nothing else goes.
- **A value the new item already has asks for nothing.** `state: draft` for a new experiment is no change, no skip and no note.
- **A value that no call writes is held** (`state: deleted`): a skip with the definition's sentence and a `(held write)` note, and the create goes.
- **A call whose guard the new item does not meet is held.** The guards of the update targets are judged against the `starts-as` values; a property the mapping leaves out reads as not set, which passes a condition with `unset-passes`. A completion (`state: completed`) needs a running experiment, and a new one is a draft: `held: state is draft, and rollout writes only while it is running: ...`, a skip and a note, and the create goes.
- **A call that lacks a value the project leaves out is held**, as on an update: `state: scheduled` with no `scheduledStartTime` is a skip (`` `scheduledStartTime` is needed by the call that setting `state` to scheduled makes: set it in the project too ``) and a `(held write)` note.
- **Plan and apply agree.** What the plan leaves out of the create's changes is not in the apply's create or in its calls; what stays in (`state: running`, or `scheduled` with its time) is the call the apply makes after the create, judged by the guard read just before it ("A guard of one call").
- **Loading refuses** a `starts-as` on any target but `create` (`<target>.starts-as`), one that is not a mapping or is empty (`create.starts-as`), a property the kind lacks or that has no `read`, or is a file or a sealed value, and a value the property cannot have (`create.starts-as.<property>`). **The contract** reports the same as `bad-starts-as` at `create.starts-as.<property>`, and `bad-write` at `<target>.starts-as` for another target, for a definition built another way. The model is `TargetDef::starts_as`, a `Vec<(String, Value)>` (empty for a target that says none).

#### A move that waits for the item's other changes

Status: **Proposed**, written 2026-12-04 after the thirty-fifth reading (see [11-decisions.md](11-decisions.md)).

A start, a schedule or a completion acts on players, and the project asked for it together with edits the experiment must have before it goes. A move whose edit is not made would run the experiment on the old values, and the run would say it succeeded. An update target says so with `after-changes`:

```yaml
update:
  start:
    op: POST .../experiments/{experimentId}:start
    body: none
    after-changes: starting first would run the experiment on the values it had before the project's edits
```

- **Where it goes.** After every target that is not marked `after-all` or `after-changes`, in the order the marked ones are written, wherever it is written.
- **When it is made.** Only if every other change of the item in the run was made. What holds it is wider than for `after-all`: a change a call refused or failed (the item's calls end there, as for any call), a change held before the calls began (the kind's guard held it, the item was gone, or a guard read could not tell), a change the plan skipped (a field the call must carry could not be read, a value could not be compared, a property no call writes), and a property marked `money` that could not be judged. The guard of the move's own is judged first, and holds it for its own reason.
- **The plan** holds it too: a change of a call that is marked, beside any other change of the item that is skipped or held, is not planned. It becomes a skip (`held: the change to name was not made, and starting first would run the experiment on the values it had before the project's edits`, `the changes to a and b were not made, and ...` for more than one) and a `(held write)` note, and the action is `none` when nothing else is left. A running experiment edited beside `state: completed` has its edit held by the kind's guard (only drafts are written), and so the completion is held as well, until the project leaves the edit out.
- **The apply** holds it for the same reasons, with the same words, and **the item fails** for it: the move is skipped under the property that chose it, the error says `state was not sent: the change to name was not made, and ...`, the outcome is `failed` and the run's exit is not a success, so the example deploy job stops. (A change that is held before the calls begin is no failure of its own: the move is the one that was asked for and was not made.) A move held by its own guard (the experiment is not a draft any more, an operation is in flight) is a skip, not a failure, as it always was.
- **It is not `after-all`.** `after-all` holds a call, and the resource goes on as a skip, for the money's sake; the two are not used together (loading refuses it at `<target>.after-changes`), nor is `after-changes` with `even-if-unsaved`, nor on `create` or `remove`; the contract reports `bad-write` at `<target>.after-changes` for a definition built another way. The model is `TargetDef::after_changes`, an `Option<String>`.
- **What it does not do.** It does not look at what the other changes are, as `after-all` does not. It is about the changes of one item in one run.

#### An item that is gone

Status: **Proposed**, written 2026-12-04 after the thirty-third reading (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

A discarded experiment keeps its record: the list leaves it out, and the item read reports the state `deleted`. A kind says that a read value means the item is no longer on Roblox with a top-level `gone-when`:

```yaml
gone-when:
  property: state
  is: deleted
```

`property` and `is` are checked as the guard's are (a property read from a source, a value it can have; `gone-when.property`, `gone-when.is`; `bad-guard` from the contract). A read that answers **404** for a source of a property the guard reads says the same, for any kind that has an `only-when` or a `gone-when` and whose removal does not say `not-found-is-not-gone`. For a kind whose removal says it, a 404 is not "gone", in the plan and in the apply: a campaign's 404 means it "does not exist or the caller can't manage it", and it may still be spending, so the guard cannot judge the item and does not hold it, and the call itself (a cancel, then its own 404) says what its answer means, as it does for the kind without a guard. An item read as gone is treated as an item Roblox no longer has is for any kind:

- **A removal only forgets the label.** The plan says so under the removal (a note named `(remove)`: `Roblox no longer has <id> (...): applying this only forgets <address>, and nothing is sent to Roblox for it`), and the apply makes no call: it drops the label from state, with a warning that says the item was already gone (in case the read was wrong), as for an item whose DELETE answers 404. So a removal whose read says 404 is forgotten in one apply, and a discard that finished after the wait ran out is forgotten by the next run, which reads the record with the state `deleted`; it is not held for ever.
- **A label the project still names** is said to be gone, as a bound item that Roblox's list no longer shows is for the kinds that read from a list: each value the project sets is skipped with `Roblox no longer has <id> (<why>)`, nothing is sent, and the resource has a `(held write)` note that says what to do: take the label out of the project (the next plan then forgets it), or forget the binding with `rollout state unbind <address>`, after which the next plan creates the item again from the project's values. It is a note because the project asks for an item that cannot be written to and a person has to choose. It does not repeat for ever without a way out; it is not a silent hold. (The plan does not make the item again by itself: a bound label that Roblox lost may have been discarded on purpose, and making it again is a choice.)
- **An update** the project asks for is not sent: the apply's read says gone, and the resource is skipped with the same words.
- **Warnings** the read would give are dropped, as for an item the list does not show: nothing went wrong.

#### An item that is never gone

Status: **Proposed**, written 2026-12-05 after the forty-third reading (round 53; see [11-decisions.md](11-decisions.md)). It replaces round 52's `never-gone: true`, which is **removed** from the format. Nothing here has run against Roblox; the read it stands on was made once, by the director, read only (below).

A config cannot be unpublished (`remove: none`: "No repository delete exists"), so a repository that has been published is never gone, and a 404 for one that has is wrong, or Roblox could not tell. Planned as an item that is not there, such a 404 was a create: apply sent the create's overwrite with only what the project manages and published it, so every rule, or every entry, the project leaves out was taken away, with exit 0 (the forty-second reading). Round 52 stopped that by holding every 404 of a bound config for ever (`never-gone`), and the forty-third reading found the price: a create binds the config and saves state after its overwrite and before its publish, so a publish that failed (one 5xx, a run of 429s, a cancelled job) left a bound config with nothing published, every later plan read a true 404 and held it as "published by rollout", and the example deploy job stopped for good with `rollout apply` exiting 0. So the 404 is no longer judged by whether the state binds the item. It is believed **only when a second call agrees**, and a source says so as data:

```yaml
read:
  published:
    op: GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}
    params: { universeId: $experience.id, repository: $id }
    absent-only-if:
      op: GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/revisions
      params: { universeId: $experience.id, repository: $id, MaxPageSize: 1, startTime: "2000-01-01T00:00:00Z" }
      items: /revisions
```

- **The rule.** In `read_sources_status`, so for **every** read of the kind (the plan's, apply's own plan, the create's own read just before the call, the judgement's, the guard's, each carried read, the read that confirms a write), a read of the source that answers 404 calls `absent-only-if.op` with its `params` (one revision is asked for) and reads the list at `items`:

  | The revision list | What rollout does |
  |---|---|
  | answers 404, or answers 200 with no revision (no `revisions`, `null` or `[]`) | The 404 is **believed**: the item is not there. The plan offers a create, **bound or not**, and a bound config keeps its binding. |
  | answers 200 with at least one revision | The 404 is **wrong**: the read is unreadable, and the item is held. |
  | cannot be read (a 5xx, a 429 after the retries, a body that is not JSON, anything else) or has something other than a list at `items` | The item is held: rollout cannot tell. |

  The revision list is called only when the read answers 404, once for each such read. A read of the config that answers is not followed by it.
- **At the plan.** A read whose 404 is not believed is unreadable and gets no status 404, so nothing says the item is gone: nothing is offered (no create, no change), each value the project sets is skipped, and the plan has a `(held write)` note: `Roblox answered 404 for <address>, but its revision list shows a published revision; run again` (or `Roblox answered 404 for <address>, and its revision list could not be read (<why>), so rollout cannot tell whether <address> exists; run again`), followed by `Nothing is offered for it: a create would publish the project's values over whatever Roblox has. If this stays so, look at <address> in the Creator Hub`. It is held like any other unreadable item, so an unattended job stops; a later plan whose read answers goes on. The plan holds it, with exit 0 at apply, as it holds any hold it showed.
- **At apply.** A create of such a kind is sent only when a read made just before the call (`Applier::unconfirmed_absence`, for **every** repository, just before the guard) answers 404 **and its revision list agrees again**. A read that shows the item holds the create: `held: Roblox has <address> now, though the plan read 404 for it; nothing was sent for it, as a create would publish the project's values over what is there; run rollout plan again.` A 404 the revision list contradicts, or could not check, holds it with the same words as the plan (`held: Roblox answered 404 for <address>, but its revision list shows a published revision; run again. Nothing was sent for it.`). A read that cannot be read holds it as well (`held: <address> could not be read just before its create (...), so rollout cannot tell whether Roblox has it; nothing was sent for it; run again.`). These are holds the plan offered (the plan's own answers agreed) and apply found, so the run fails (`N held`, exit 1; "A change held at apply fails the run"). In `InExperienceConfig` the guard's own read, made after it, holds a create whose read shows the config too, and a guard read whose 404 is contradicted is unreadable, which holds it.
- **A create whose publish failed is made again** (round 53). Its repository has no revision, so the list answers 404 or lists none: the next plan reads a believed 404 for the bound config and offers the create, as in 0.6.0. The overwrite is made again over the draft the failed run left, and the publish goes.
- **What was seen live** (2026-12-05, 02:05, read only, by the director): `GET .../repositories/{repository}/revisions?MaxPageSize=1` answered 200 `{"revisions": [ ... ]}` with one revision for `InExperienceConfig`, which is published, and 404 `ResourceNotFound` for `DataStoresConfig` and `LeaderboardsConfig`, which have never been published. This is the operation `config-revision` lists with. Whether an unpublished repository can ever answer 200 with an empty list was not seen, and is read as no revision (but see round 54, below).
- **Round 54: the list asks for all of time.** The spec calls `startTime` and `endTime` "optional filters" and states no default window, so `absent-only-if.params` carries `startTime: "2000-01-01T00:00:00Z"` (data in `resources/config.yml`). Seen live 2026-12-05, 03:48, read only: the list of `InExperienceConfig` with no window gave all 40 revisions, back to the first publish on 2026-12-01; with that `startTime` it gave the same answer (200).
- **Round 54: the confirmation re-read's 404 is checked too.** A read that answers empty is read once more after the wait (`confirm-empty`, "A read that answers empty"); if that later read answers 404 it goes through `absent-only-if` like any other 404 of the source, so an empty 200 followed by a 404 is no longer believed without the revision list (before, it was, and the plan offered a create for a published config).
- **Round 54: a repository with only a draft lists no revisions.** Seen live 2026-12-05, 03:50 (a sandbox write, nothing published): an overwrite of the never-published `DataStoresConfig` with an unknown key was refused, HTTP 400 `UnrecognizedEntryKey` (`Entry key 'rolloutProbe' is not recognized in the 'DataStores' namespace. Allowed keys: user_data_templates.`), and **the refused overwrite still left a draft** (`{"draftHash": ..., "entries": {}, "conditionalRules": null}`). With only that draft the published read answered 404 and the revision list answered 200 `{"revisions": []}`, so the 404 is believed, and a create whose publish failed is made again. `DELETE .../draft` with the draft's own hash answered 200 and the draft then read 404. `DataStoresConfig` allows one entry key only, `user_data_templates`, in its `DataStores` namespace.
- **Round 54: a draft a refused overwrite leaves.** Such an empty draft blocks a later `PATCH` while an experiment runs (the draft hold: the draft exists and is not the whole published config) until someone deletes it. Rollout does not delete it. The hold's message names the way out: delete the draft in the Creator Hub, or, once no experiment runs, let the next overwrite replace it.
- **Allowed** under `read.<source>` only, in a kind with a `create`, a read that is not `optional`, and not a singleton (loading refuses a value that is not `{ op, params, items }`, an `items` that is not a pointer or is empty or selects an item, and the key where those do not hold, with `read.<source>.absent-only-if`). The contract checks that `op` is an operation of the spec (`unknown-operation`), that each parameter is one it has (`unknown-parameter`) and that `items` is a field of its response (`unknown-pointer`), at `read.<source>.absent-only-if.op`, `.params.<name>` and `.items`. The model is `SourceDef::absent_only_if`, an `AbsentOnlyIf`; the reader records a doubted 404 in `Sources::absence_doubt` (`AbsenceDoubt::Shown` or `Unreadable`).
- **Where it is set.** The `published` source of the built-in `config`.
- **Other kinds it could apply to** (left as they are): kinds with `remove: none` (`asset`, `homepage-personalization`, `plugin`), and kinds whose removal only sets a value, so the item stays (`badge`, `pass`, `product`, `creator-store-product`, `translation`). Each would need a second call that says whether the item was ever made, and its own live check.
- **Not covered.** A config the state does not bind, which exists, whose read answers 404 wrongly **and** whose revision list answers wrongly (a 404, or no revision) at the plan and again at the create's own read: **four** wrong answers, two of each kind, the second kind never seen, are needed to overwrite it (**six** in `InExperienceConfig`, whose guard reads again, 404 and its revision list). A config for which no wrong answer is needed is the one whose publish failed: it has nothing published, the 404 is the truth and the create is the right thing. A config a person published in the Creator Hub has a revision as any other. The confirmation re-read of an empty answer is judged the same way (round 54), so an empty answer followed by a 404 costs one more wrong answer than a 404 alone: the least is still four. **Not covered (round 54):** a person publishes a never-published repository between apply's plan and the create's own read, and then two wrong answers at the create's own read (a 404 and a revision list that answers 404 or lists none) send the create over what they published.

### A change Roblox applies later

Status: **Proposed**, written 2026-12-01 (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

Roblox applies a decrease of a running campaign's budget at the next midnight in the account's time zone. Until then a read shows the old amount, and the new one in other fields. `scheduled` says where the queued value is read, and `scheduled-at` where the time it takes effect is.

```yaml
properties:
  budget.amountMicros:
    type: string
    read: campaign:/budget/amountMicros
    scheduled: campaign:/budget/scheduledAmountMicros
    scheduled-at: campaign:/budget/scheduledEffectiveTime
    write: main:/budget/amountMicros
```

- **In the plan.** When the live value differs from the project's but the value at `scheduled` equals it (compared as the property compares), there is no change. The plan notes `scheduled: takes effect at <time>`, with the text at `scheduled-at` as the time; when the property has no `scheduled-at`, or the time cannot be read, it says `scheduled: takes effect later`. A queued value that is not the project's is a change, as before. A `scheduled` field that is missing or null means nothing is queued, which is no warning; one that cannot be read as the property's type is a warning, and is no queued value. The note is printed under the resource (`note: <property>: <text>`) and is in the resource's `notes` in `--json`. A resource with only a note is no change.
- **After a write.** If the read after it still differs from what was written, but the value at `scheduled` is what was written, the write is confirmed: the property is not `unconfirmed`, and the report says it is scheduled, as a note on the resource (`note: <property> - scheduled: takes effect at <time>`; in `--json`, `notes`).
- **In an import.** When Roblox has a value queued, import writes that one and not the live value, and says so: otherwise the project would hold the value that is about to be replaced, and the plan after the change took effect would offer to put it back ("What `import` writes").
- **The keys.** `scheduled` and `scheduled-at` are written as `read` is, `source:pointer`, and read from a source the property itself reads from, so one read has them. `scheduled` needs a `read`, and is not allowed on a `file`. `scheduled-at` needs `scheduled`. The contract checks both pointers against the response of their source (`unknown-pointer`). `rollout check` does not look for them: Roblox leaves them out while nothing is queued.
- **Before a call that goes last.** A change this run wrote to such a property is read again before the call that goes after every other call of the resource, and a value the plan found queued (the project's own, which an earlier run or a person left: the note above) is known from the plan's read already: either, being queued and not yet the live one, holds that call, with the time it takes effect ("A call that goes last").
- **What it does not do.** A live value that equals the project's, while another value is queued, is no change either: nothing here cancels a queued change.

### A JSON document in a form field

Some forms carry their settings as one field holding a JSON document, beside the file: an asset upload has a `request` field and a `fileContent` field. In a `multipart` target, a write pointer with more than one segment means this: the first segment names the form field, and the rest is a pointer inside the JSON document sent as that field.

```yaml
properties:
  name:
    type: string
    read: main:/displayName
    write: [create:/request/displayName, main:/request/displayName]
```

- Every property and `fixed` entry whose pointer begins with the same segment goes into the same document. The document is sent as one text field.
- A pointer with one segment is a plain form field, as before. One form field cannot be both.
- A multipart target may now have a `mask`. It lists what was written inside the documents, each as the path after the form field's name, with dots between segments: `/request/displayName` contributes `displayName`. `fixed` entries are not in it. When the mask names nothing, as when only a file changes, the parameter is left out.
- A `json` property may be written into such a document.

### Kinds rollout cannot list

Some resources cannot be enumerated for an experience: an asset belongs to its creator, and Roblox offers no dependable list of them. Such a kind has no `list`.

- rollout manages only the items of that kind recorded in its state: the ones it created, and the ones adopted with `rollout state bind <address> <id>`.
- `rollout import` cannot discover them and says so for the kind. It still reads the ones already in state.
- `label` is not needed, since nothing is found that needs a name. `rollout state unbind <address>` forgets an item without touching Roblox.
- No property of such a kind may read from `item`.

### Items named by the project

Some items have no ID that Roblox hands out. A config repository is known by its name, a supported language by its code: the developer, or Roblox's own fixed list, names them. Such a kind says so:

```yaml
kind: config
section: configs
parent: experience
id: label
```

- A label is never empty or only white space, for any kind: that is an error when the project is read.
- An item's Roblox ID is its label, exactly as written under the section in `rollout.yml`. `$id` is that text, in `create` too. What state holds for the item is never used as its ID: state only says that rollout manages it. `rollout state bind` accepts nothing but the label as the ID, and `rollout state mv` refuses such an item, since moving a binding renames nothing on Roblox.
- Nothing has to be recorded for rollout to find the item: the plan reads every item the project names, by its label. Whether it exists is what Roblox says. With a `list`, the list decides, after its filters: an item that is not in it does not exist, whether or not state records it, and a list that cannot be read, or that was not complete (a page without its list field, a group without its list of items: "A list in groups"), leaves the question open, with a skip that says so (`could not tell whether languages.es exists: ...`). Without a `list`, the first source under `read` that is not `optional` decides: when it answers 404 the item does not exist, and any other failure leaves it an existing item whose properties could not be read. With a `create` the plan creates a missing item; without one the item is skipped, with the reason that it does not exist on Roblox and rollout cannot create it.
- State records the item once a call for it has succeeded: a create, or the first update of one that was already there. An update that fails or is skipped records nothing, so rollout never comes to own, and later remove, an item it did not manage to change. A create with nothing to carry counts as made only when one of the update calls that stand in for it succeeded. State is what makes removing the item from the project a removal, and where its file bindings live.
- With a `list`, import names each item by its ID, as it is, and needs no `label` rule. Without a `list`, import reads what the project or state already names, each by its label: one that exists is written into the project and recorded in state; one whose identifying read answers 404 is left as the project has it, with a skip saying it is not on Roblox yet.
- A create with nothing to carry is not made. When every element of the lists in the create's body is left out (see "Lists in a body") and no property is written to it, there is nothing to send; the item is addressed by its label all the same, and the properties the project sets are written through the update targets, as after any create. A translation is made this way when the project sets its description and not its name. It does not apply to a create that has a `wait` or a `then`. When the project sets nothing an update target writes either, there is nothing to do, and the plan skips the item saying which properties to set.
- `create` needs no `id` pointer: the new item's ID is its label. When the kind has a `list` and the create wrote nothing that can be read back, the list is read again to confirm it: an item that is not there is still reported as created, with `unconfirmed: Roblox's list does not have it yet`.

### A follow-up call

Some writes take two calls: a config change is written to a draft, and the draft is then published, quoting the hash the first call returned. A target may name one call to make straight after it:

```yaml
update:
  main:
    op: PUT apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/draft:overwrite
    params: { universeId: $experience.id, repository: $id }
    body: json
    then:
      op: POST apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/publish
      params: { universeId: $experience.id, repository: $id }
      body: json
      fixed:
        /draftHash: $response:/draftHash
        /deploymentStrategy: Immediate
```

| Key | Meaning |
|---|---|
| `op`, `params` | As for any target. |
| `body` | `json` or `none`. No property writes into it. |
| `fixed` | Its body, as for any target. |

- `$response:/pointer`, in the follow-up's `params` or `fixed`, is the value at that pointer in the response of the call it follows (after its `wait`, if it has one). `type: integer` applies as elsewhere.
- The follow-up is made only when the first call succeeds. If the follow-up fails, or a `$response` value is not there, the resource is reported as failed, and the message says that the first call was made and the follow-up was not completed: the change may be half done.
- The target's `id` and `identity` are still read from the first call's response.
- `then` is allowed on `create` and on update targets, one level deep.

### A fresh value in a write

Some writes must quote something the item says about itself at that moment, so that two writers cannot overwrite each other: an entity tag, a draft hash. `$read.<source>:/pointer`, in a target's `params` or `fixed`, is the value at that pointer in the named source of the item, read just before the call is made, not the copy the plan read earlier.

- The source is one of the kind's own, and is called once more for the write.
- If it cannot be read, or the field is not there, the call is not made and the resource is reported as failed, with the reason.
- It is allowed on update targets, on `remove` and in a `then` call; not on `create` or its follow-up, where there is no item yet. It cannot read from `item`: the list's copy cannot be read again.

### A key bound to the request

Status: **Proposed**, written 2026-12-01 (see [11-decisions.md](11-decisions.md)). Nothing here has been run against Roblox.

Roblox deduplicates the creation of a campaign by a key the caller makes up. Within 24 hours the same key gives back the campaign made the first time, and a body that differs under that key is ignored: the answer is 200, and the changes are not applied. A create with no key makes a second campaign when it is sent again. `$idempotency` gives a create a key that follows the request.

```yaml
create:
  op: POST apis/ads-management/v1/campaigns
  body: json
  id: /id
  fixed:
    /targetUniverseId: $experience.id
    /idempotencyKey: $idempotency
```

- **Where it is allowed.** In the `fixed` of `create`, which has `body: json`, for a field the spec types as text (the UUID Roblox asks for). Not in a parameter, in an update's or a removal's `fixed`, in a follow-up call or in `order`: loading refuses it with `` `$idempotency` is only allowed in a create's `fixed` `` where it can, and the contract check reports the rest (`bad-expression`).
- **What it is.** A UUID of version 8, made with SHA-256 from the experience's ID, the resource's address and the rest of the body the create sends: that body as compact JSON, with the members of every map in the order of their names (a list keeps its order), and each text preceded by its length. The field the key fills is left out of what is hashed.
- **The same request has the same key.** A create sent again (by a retry, or by a rerun after the answer was lost and a person cleared the started create with `rollout state unbind`) carries the same key, and is one item at Roblox's end for 24 hours. A body that changed by so much as the amount of a budget has another key, and is another item, which is what Roblox's rule asks.
- **How the call is built.** The plan's body has the field, empty, so that a field Roblox requires counts as present. Apply fills it just before the request is sent. The plan does not show the key, and the key is nothing secret.

### Lists in a body

Some bodies are lists, or hold one: adding a supported language sends a list of changes, and a translated name is one element of a `data` list. In a `write` or `fixed` pointer on a `json` body, or inside a JSON document in a form, a segment that is a whole number is a position in a list, counted from 0.

```yaml
update:
  name:
    op: PATCH gameinternationalization/v1/name-description/games/{gameId}
    params: { gameId: $experience.id }
    body: json
    fixed:
      /data/0/languageCode: $id
      /data/0/updateType: Name
properties:
  name:
    type: string
    read: item:/name
    write: name:/data/0/name
```

- `/data/0/name` puts `name` in the first element of the list `data`, creating the list and the element as needed. Positions below the highest one written, and not written themselves, are an error when the call is built: a body never has a hole in a list.
- When every pointer of a body begins with a number, the body itself is a list. A body that has a position and a name at the same place is an error, reported when the definition is loaded where it can be seen there.
- **An element that properties write into is a change, and a change with no value is not sent.** Such an element is part of the body only when this call writes at least one of those properties. Otherwise it is left out together with its `fixed` entries, and the elements after it move up. Where a body has two elements, each written by one property, a change to the second property alone sends one element: the second, with its `fixed` entries, in the first position. An element that only `fixed` entries write into is always sent. If every element of a list is left out, the list is sent empty. The rule is decided from the positions as written in the definition, before any element moves, and so is a hole: a position nothing in the definition writes is an error whether or not the elements around it are sent. An element that both a property and a `fixed` entry write into counts as written by a property.
- A position is a segment of digits with no sign and no leading zero. At most 10,000 positions are allowed in one list.
- A mask is unaffected: it still names the first segment, and a body that is a list has none.
- Read pointers already accept a position; this is the same meaning on the write side.

### A failure inside a success

Some calls answer 200 and report what went wrong in the body: a batch of translations returns the ones that failed. A target may say where to look:

```yaml
update:
  name:
    op: PATCH gameinternationalization/v1/name-description/games/{gameId}
    body: json
    failed: /failedOperations
```

- After a successful response, if the value at `failed` is anything but missing, null, `false`, an empty string, an empty list or an empty map, the write failed. The value, as compact JSON cut to 200 characters, is the reason.
- With `wait`, `failed` on the target is read from the final progress response, after `wait.failed`.
- It is allowed on `create`, on update targets, on a `remove` call, on `order`, and on a `then` call.
- **Where the kind's read can say what was made, the read decides** (round 25, **Proposed**). A `create` or update target says `judged-by-read: true` beside `failed` (refused without `failed`, and on a `remove` call); a target that does not say it keeps the rule above, because for a kind such as `languages` a listed failure does mean nothing was made, and its follow-up calls must not go out. Seen live on 2026-12-03: a create of a localization entry with a translation Roblox refused was answered 200 with the entry listed in `failedEntriesAndTranslations` (`errorCode 0`, `LocalizationTargetNotSupported`), and the entry was made, with no translations. The list says something failed, not that nothing was made. So a call that carries `failed` is not taken as failed, and the read that confirms it decides, when the kind can read back what the call carries:
  - *an update target* marked so, whose properties all have a read (a call that sets a property with no read, a file or a sealed value is failed as before): the call counts as made, the confirming read runs, each property it shows written is confirmed, and each it does not show is reported in `unconfirmed` as `not written; <call> answered successfully but reported a failure: <the list as compact JSON, cut to 200 characters>`, so Roblox's error code and message are in it. The resource fails while any property is not shown written, with the same sentence; when every property is shown written the list is only a note (`(answer)`). A removal, an order and a `then` call are failed as before.
  - *a create* marked so, whose ID the project's values give (`new_id`) and whose kind has a list: the table's list is read after the answer; **an entry it shows is bound** and then confirmed as an update is (so the resource is failed, and bound, while a property is not written), and **only an entry the list does not show is a failed create**, with nothing bound and the create kept as started, as it always was. A create whose ID comes from the answer is failed as before, since a failure's answer may not carry it.
  The price is one more listing for a create whose answer lists a failure.
- **A replacement keeps the old item when its create's answer listed a failure** (round 26). The entry is bound as above, but the old entry is not removed, whatever the read shows: see "Replacing an item".

### What Roblox requires

Roblox's document marks some request fields as required. A definition does not repeat that: it is read from the spec, with the project's patches applied, and used in three places.

- **When a definition is checked.** A required field that nothing in a target can ever write, no property and no `fixed` entry, is a problem (`missing-required`, at the target). Such a call could never be right.
- **When a create is planned.** If the body the create would send lacks a required field, the plan shows the resource as skipped, with one line for each missing field, and nothing is sent. When a property writes exactly that field, the reason names it: `Roblox requires name: set passes.vip.name`. Otherwise it is `Roblox requires condition, which the project does not set`. What is missing inside a `json` value the project did set is left to the next check.
- **When any call is about to be sent.** The body as built is checked at every object in it: the body itself, the elements of a list, a JSON document in a form, and the value of a `json` property. A call that lacks a required field is not sent, and the resource fails with the reason: `not sent: Roblox requires filter/1/values`. This is the net under the other two: it also catches an element of a `json` value that the project wrote incompletely.

The rules behind all three:

- A field is there when the body has it, whatever its value.
- The top level of what a `mask` describes is exempt: a masked update names the fields it changes, and Roblox's document marks fields as required there that only matter when the item is created.
- A form's required fields are checked as a body's are.
- An operation with no request schema is not checked.
- When the document is wrong about a field, a patch that takes it out of `required` lifts the check.

### More contract rules

- every write target's `op` and `params` exist in the spec;
- every `write` names a target the definition has, and its pointer is in that operation's request schema, unless the property is `undocumented`;
- `id` and `identity` pointers are in the response schema;
- a `raw` target is written by exactly one property, and it is a `file`;
- `mask` names a parameter the operation accepts;
- a `read-only` property has no `write`, except one to a `whole` update target ("A read-only value a whole call carries");
- a `file` property is not written into a `json` body, and a property that is not a file is not written to a form field the spec types as binary;
- a `json` property is written only into a `json` body, and is not a `flags` member, a label source or a `write-when` selector; its `each` pointer is in the elements of the list it reads, where the spec describes them (`unknown-pointer` at `properties.<p>.each`);
- an `omitted-when-unset` pointer is the start of every pointer the property reads (`bad-read` at `properties.<p>.omitted-when-unset`);
- an `order` target's `op`, `params` and `fixed` exist in the spec as for any target, its `ids` pointer is an array in the request schema, and its `type` agrees with what the schema says the array holds; a kind with `order` has a `list`;
- every pointer in `list.where` and `list.except` is a field of an item in the list's response schema, and a `$context` value there names a context value of the kind;
- a property marked `recreate` is written to `create`, and its kind has one;
- a `wait`'s `op` is a GET that exists, its `param` is one of its parameters, and its `done` and `failed` pointers are in its response schema; with `wait`, the target's `id` and `identity` are checked against that response;
- in a `multipart` target no form field is written both as a plain field and as a document;
- a kind with a `section` and no `list` is valid; it has no read from `item` and no `order`;
- `id` is `label`, `pieces` or absent; a kind with `id: label` is not a singleton, and its `create`, if it has one, has no `id` pointer; what `id: pieces`, a `scope` and `$id.<n>` need is under "An ID made of pieces" and "A list made for each value";
- a `then` call's `op`, `params` and `fixed` exist in the spec as for any target; its `body` is `json` or `none`; every `$response` pointer is in the response schema of the call it follows; `$response` appears nowhere else;
- every `$read` names a source of the kind and a pointer in its response schema, and appears only where it is allowed;
- a position in a write pointer applies to a field the request schema types as a list, and what follows it is checked against the list's elements;
- a target's `failed` pointer is in its response schema;
- every field the request schema requires can be written by the target, by a property, a `write-when` entry that names a field or a `fixed` entry, apart from the top level of what a `mask` describes;
- nothing but `write-when` writes to a `body: none` target, apart from the one property of a target that takes `$value`;
- a `write-when` entry that is a target's name selects an update target with `body: none` (`bad-write` at `properties.<p>.write-when[<i>]` for a target with a body, and for `create`; `unknown-target` for one the definition lacks); one that is `target:/pointer` writes into an update target with `body: json`, no `mask`, not `whole`, at a plain field of the request schema (`bad-write` for the first four, `unknown-write-pointer` for a field the request does not have, at the same place); loading checks the first four of them too, with the entry's location, so only a definition built another way can break them here;
- `after-all` is allowed on an update target and nowhere else: on `create` and on `remove` it is an error when the definition is loaded (and `bad-write` at `<target>.after-all` from the contract check, for a definition built another way), and its text is not empty;
- `even-if-unsaved` is allowed on an update target and nowhere else: on `create` and on `remove` it is an error when the definition is loaded (and `bad-write` at `<target>.even-if-unsaved` from the contract check, for a definition built another way); it is not allowed together with `after-all` (an error when loading, `bad-write` from the contract check), and a call it marks carries nothing that commits money (`bad-write` at `update.<target>.even-if-unsaved` when a property marked `money` is written to it, or when it is chosen by a `write-when` value that `money` names; loading accepts such a definition, since a patch file may name `paused` in `money`, and apply does not send the call without the ID saved);
- a `remove` target's `op`, `params` and `fixed` pointers exist in the spec, as for any target;
- a `fixed` value written with `type: integer` goes to a field the request schema types as an integer, and a plain ID goes to one it types as a string;
- `$idempotency` appears only in the `fixed` of `create` (`bad-expression` anywhere else it can be written), the create has `body: json` (`bad-expression`), and the field it fills is one the request schema types as text (`bad-write`);
- an `add-only` property reads and writes a field the spec types as a list (`bad-read` at `properties.<p>.read`, `bad-write` at `properties.<p>.write`);
- a `merge` property reads and writes a field the spec types as a map (`bad-read` at `properties.<p>.read`, `bad-write` at `properties.<p>.write`);
- a create that makes the new item's ID of properties (`id: [$property.<name>, ...]`) names properties the kind has, that the project can set and the create sends, and, with a `list`, the properties that read the pieces of the list's `id`, in number and in order (`unknown-property`, `bad-expression` and `bad-id` at `create.id[<i>]`, or `create.id`); loading checks the last part too, so only a definition built another way can break it here;
- a `money` that is a list names values of an `enum` property: each name is a value of the property, and the property is an `enum` (`bad-write` at `properties.<p>.money`); loading a definition checks the same, so only a definition built another way can break this rule here;
- a `text-elements` property reads and writes a list where the spec types the field, and its elements are text (or an enum of text) where the spec types them (`bad-read` at `properties.<p>.read`, `bad-write` at `properties.<p>.write`); a field the spec gives no element type for is not checked. Loading checks that the key is on a `json` property;
- `not-found-is-not-gone` is allowed on a `remove` target that is a call, and nowhere else: on `create` and on an update target it is an error when the definition is loaded (and `bad-write` at `<target>.not-found-is-not-gone` from the contract check, for a definition built another way), a `then` call has no such key, and a `remove` that sets values or does nothing has no call for it;
- the pointers of `scheduled` and `scheduled-at` are in the response schema of their source (`unknown-pointer` at `properties.<p>.scheduled` and `.scheduled-at`);
- a definition with no `read` has a `list`, and every read in it names `item`;
- a `sealed` property has a `write` and no `read` (`bad-read` at `properties.<p>.read`, `bad-write` at `properties.<p>.write`), is written only into fields of `json` bodies (`bad-write`), and names a context value of the kind in `seal` (`unknown-context` at `properties.<p>.seal`). It needs `seal` (at `properties.<p>.seal`), and cannot be `read-only`, have a `default`, be `recreate` or `omitted-when-unset`, or have `sent-with` of its own (another property may list it): each is an error when the definition is loaded, at its own key;
- every `context` entry reads from a source that exists and is not `item`, whose `params` use neither `$context` nor, in a kind with a `list`, `$id`; every `$context.<name>` names an entry;
- a selection step applies to an array in the response schema whose elements have that member;
- a list in groups has its `groups`, its `items` inside a group and every `keep` pointer inside a group in the response schema (`unknown-pointer` at `list.groups`, `list.items`, `list.keep.<name>`), a kept name is no field of the item already (`bad-list` at `list.keep.<name>`), and every pointer into an item, a kept member included, is checked in an item that has the kept names as fields;
- every `$property.<name>` names a property of the kind (`unknown-property`); a call that takes it in its `params` is `create`, an update target or `remove`, and one that takes it in its `fixed` is an update target (`bad-expression` at `<call>.fixed.<pointer>` for any other). The call is the target itself, named exactly: the `params` of an update target's `then` and `wait` are not the target's (`update.<target>.then.params.<name>` and `update.<target>.wait.params.<name>` are `bad-expression`, as are `create.then` and `create.wait`), though loading refuses them first, so only a definition built another way gets here with one; and the property is a plain value: in a create, not read-only and with no `default`; in a call on an existing item, in its path or its body, read, and written by no update target (`bad-expression` at `<call>.params.<name>` or `<update target>.fixed.<pointer>`); a `recreate` property is written to `create` or named in a parameter of it (`bad-write` at `properties.<p>.recreate`);
- a `json` target that a property writes with the pointer `/` is written by that property alone, has no `fixed`, `mask` or `whole`, and its request schema is a single value of the property's type, not an object;
- `$id` in a selection step appears only where it is allowed, and not in a singleton;
- a `$id` segment names a member of an object: the field before it is typed as an object in the response schema, and what follows is checked in the schema of the object's members (`unknown-pointer`); it appears only in a property's read, a `flags` member's read, `scheduled`, `scheduled-at` and the pointer of `omitted-when-unset`, once in a pointer, and not in a singleton (loading refuses the rest, at the pointer's location);
- a list with `$key` in `id` (alone, or as a piece of an `id` written as a list) has an object at `items` where the spec types it, and a list without it does not (`bad-list` at `list.id` and `list.items`), every pointer piece of `id` is checked in the item (`unknown-pointer` at `list.id[<i>]`), a kept key hides no field of the item (`bad-list` at `list.keep.<name>`), and every pointer into its items is checked in the schema of the object's members (`unknown-pointer`);
- `unset` names an update target with `body: none` (`unknown-target`, or `bad-write` for `create`, a target with a body, a property that is `read-only`, one of a kind that cannot be null, or one with no `write`; `bad-read` for one with no `read`, at `properties.<p>.unset`); loading checks the same, so only a definition built another way can break these here;
- a `read-only` property is written only to a `whole` update target (`bad-write` at `properties.<p>.write`, or the entry of a list of writes); loading checks the same, and refuses a `write-when` entry and a flag member's write too;
- a target whose `params` use `$value` has `body: none` and is written by exactly one property, with the pointer `/`; no `write-when` selects it. `$value` in the `params` of `create`, of `remove`, or of a target that sends a body is an unknown expression.
- a list with a `scope` has its `param` among the parameters of the list's operation (`unknown-parameter` at `list.scope.param`), a kept member that the item does not already have (`bad-list` at `list.scope.property`), and a property that is text, reads `item:/<property>` and is a piece of the list's `id` (`bad-list` at `list.scope.property`); loading checks the same of the property and the piece, patch files applied, so only a definition built another way can break them here;
- `id: pieces` has a `list` whose `id` has two or more pieces and, if the kind has a `create`, a create whose `id` is made of properties (`bad-id` at `list.id` and `create.id`), and a `$id.<n>` appears only in a call on an existing item of such a kind, at a position the ID has (`bad-expression` at `<call>.params.<name>` or `<call>.fixed.<pointer>`), and its type is checked in a `fixed` as `$id` is (`bad-write`);
- an `as-list` property reads and writes a list where the spec types the field, and its `key` and `value` pointers are fields of an element of the list it reads and of the list it writes, and its `delete` pointer of an element of the list it writes (`bad-read`, `bad-write`, `unknown-pointer` and `unknown-write-pointer`, at `properties.<p>.as-list.<key>`); loading checks that the property is `json`, has `merge: true` and no `each`, and that the three pointers are three fields of an object.
- a `wait` ends by `done` or `finished-in`, and with `finished-in` the target's `id`, `identity` and `failed` and the wait's `failed` are fields of a member of the map it names (`bad-wait` at `<target>.wait.finished-in`, `unknown-pointer` at `<target>.id`); `$only` is a segment of `wait.operation`, and a member of a map of the upload's response (`bad-wait` at `<target>.wait.operation`); loading refuses it in any other pointer;
- `confirmed-by` is a pointer with one `$id` segment in the answer of a `remove` call, to a boolean (`unknown-pointer` and `flag-not-boolean` at `remove.confirmed-by`); loading refuses it elsewhere;
- `replace-after-listed` is on `create` of a kind with a `list`, a `remove` call and an ID that is not its label (`bad-write` at `create.replace-after-listed`; loading refuses it on any other target); `approved-when` is with it, and its pointer, like that of `warn-when` on `remove`, is a field of the list's row (`bad-write` at `create.approved-when`, `unknown-pointer` at `create.approved-when.at` and `remove.warn-when.at`);
- a `file` property may fill a form field the spec types as a list of binary parts, and a property that is not a file may not (`bad-write` at `properties.<p>.write`);
- `after-changes` is on an update target, and not with `after-all` or `even-if-unsaved` (`bad-write` at `<target>.after-changes`); `starts-as` is on `create` and names properties the kind reads, with values they can have (`bad-starts-as` at `create.starts-as.<property>`, `bad-write` at `<target>.starts-as`); an `unknown-when` has `failed`, and its `at` is in the poll's response (`bad-wait` at `<target>.wait.unknown-when` and `.at`);
- a condition's sentence uses no brace but `{found}` (`bad-guard` at `only-when[<i>].text`, `update.<target>.only-when[<i>].text`); `moves-on` lists two steps at least, each value once and each a value of its property, on a property with a `read` (`bad-guard` at `properties.<p>.moves-on`); `forget-when` names a property the kind reads, a value it can have, and a text, in a kind with a `remove` call and no `recreate` property (`bad-guard` at `forget-when.property`, `.is`, `.text`, `forget-when`); `held-when-changed` and `when-left-out` belong to a value for a call that has a `read` and is `optional`, and a `translate.publishes` has pointers that name a field (`bad-input` at `properties.<p>.held-when-changed`, `.when-left-out`, `.translate.publishes.key`, `.value`);
- an `only-when` on an update target names a property of the kind with a `read` (`bad-guard` at `update.<target>.only-when[<i>].property`); a value for a call (`input-for`) belongs to a property that chooses a call, is written to a call it chooses, and a `translate` reads `json` properties of the kind (`bad-input`);
- an `only-when` or a `gone-when` names a property of the kind with a `read` from a source, no file or sealed value, and the kind has a call to hold and no `recreate` property (`bad-guard` at `only-when.property`, `only-when[<i>].property`, `gone-when.property`, `only-when` and `properties.<p>.recreate`); a `remove` call's `wait` is checked as any wait (`bad-wait` at `remove.wait.<key>`).
