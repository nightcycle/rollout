# Verification

This file covers how the README coverage table is produced, how each mark is checked, and how rollout is tested. Everything here is **Proposed** unless marked.

## The coverage table

**Decided:** the root README lists every property rollout attempts to cover, with three marks each for import, read and write. The marks are ✅, 🍪 and ❌. Properties Roblox cannot support but people will ask for are included.

### How a mark is derived

| Column | Rule |
|---|---|
| **Read** | The best operation that returns the property. ✅ if it accepts an API key or needs no credentials, 🍪 if it is cookie-only, ❌ if there is none. |
| **Write** | The same rule, for the best operation that sets it. |
| **Import** | For a value, the same as Read. For a file, whether any download source exists. |

A property with an identity-grade read is marked ✅ for Read and carries the note "ID only".

### Where it comes from

Today the table is written by hand from the document. From milestone M8 it is generated:

- `cargo xtask coverage` reads the resource definitions and the spec, and rewrites the section of the README between two marker comments.
- Rows for things Roblox cannot do live in `resources/unsupported.yml`, each with the reason and the Mantle issue that asked for it, so they survive regeneration.
- CI fails if the README is out of date.

### Verification levels

Every mark has a level, recorded in the resource definition:

| Level | Meaning |
|---|---|
| `documented` | Taken from Roblox's document. Not called. |
| `probed` | An anonymous request returned the expected status. |
| `verified` | A real round trip succeeded in the sandbox experience: write, read back, compare. |

On 2026-11-30 every mark is `documented`, except these reads, which are `probed` and answered without credentials despite a cookie label in the document:

- `GET badges/v1/badges/{id}` and `GET badges/v1/universes/{id}/badges`
- `GET games/v2/games/{id}/media`
- `GET thumbnails/v1/games/icons`, `games/multiget/thumbnails` and `developer-products/icons`

These were confirmed to need credentials: the legacy experience configuration, legacy place configuration, playtesters, Team Create settings, and the experience icon list.

The generated table will show the level, so a reader can tell a tested ✅ from an assumed one.

### Live reads on 2026-12-01

The project owner supplied an API key and a cookie for a sandbox experience. These read-only calls were made with a throwaway script, before the client existed. Only status codes and field names were recorded.

Answered 200 with the API key:

- Cloud v2 experience and place
- data store list, secret list, user restriction list
- game pass list and developer product list (the `/creator` reads)
- experience icon list
- Team Create settings, and the caller's permissions
- place version history
- matchmaking scoring configurations and player attributes
- homepage thumbnails, server restart list, game event list
- asset delivery for the place's asset ID

Answered 200 with the cookie: the authenticated user, the legacy experience configuration, the legacy place configuration, and private server settings.

What this settled:

| Finding | Consequence |
|---|---|
| Asset delivery returns a download location for a place file. | Place import has a source. Whether the bytes match what was published is still untested. |
| The legacy experience configuration read does not return avatar scale limits, avatar asset overrides, the third-party permission flags, or region opt-in. | Those rows stay ❌ for read and import. Mantle's reads of them no longer apply. |
| The Cloud v2 experience omits fields that are unset, such as social links and the private server price. | A missing field must read as absent, not as an error. `rollout-lenient` does this. |
| An empty list can come back as `{}` with no array key at all. | List reads must treat a missing array as empty. |
| The notification string list answers 400 without a `Count` parameter between 1 and 100. | The resource definition must send it. |

Not settled by that script: the localized name, source language, supported languages and thumbnail list with an API key. The script called them on the wrong host, which is the kind of mistake the spec-driven client exists to prevent.

### Live check through the binary on 2026-12-01

This closed M1's live criterion. Every call went through `rollout api call`, so the host, the credential and the parameter placement all came from the spec.

| Check | Result |
|---|---|
| Cloud v2 experience and place, with the API key | 200 |
| An operation listed on two hosts (Team Create settings) | Sent to the API key host, 200 |
| A cookie-only operation (legacy experience configuration) | Sent with the cookie, 200 |
| The same with `--key-only` | Refused before sending, with the reason |
| A public operation | Sent with no credential, 200 |
| A cookie-labelled operation sent with `--anonymous` (badge list) | 200, confirming the label is wrong |
| An experience the key cannot see | Exit 1, with Roblox's message decoded: "The desired Universe was not found." |
| An unknown parameter | Sent as query, with a warning, 200 |
| Localized name, source language, supported languages, thumbnail list, with the API key | 403 "Scope not authorized." |

The last row is a finding about the key, and about Roblox:

- The spec lists the scope `universe.localization:read` for all four. The owner's key does not have it.
- The same four answered 200 with no credential at all in the earlier anonymous probe. So a key without the scope is refused where no key succeeds. If that holds once the scope is added, nothing changes; if these stay readable anonymously, an overlay marking them public would let a key-only project read them without the scope.

### Cookie labels

**Decided:** anything that needs a cookie is clearly marked.

The document over-reports cookie requirements, so a 🍪 taken from the document is only a starting point. A 🍪 becomes `verified` when the sandbox run shows the operation failing with an API key and succeeding with a cookie.

### Live import and plan on 2026-12-01

This closed M4's live criteria. Both commands only read from Roblox.

| Check | Result |
|---|---|
| `rollout import` of the sandbox into an empty folder | 18 experience properties and one place written to `rollout.yml`; state written; exit 0 |
| The root place's label | `start`, from the definition's fixed rule |
| The place file, through asset delivery with the API key | Downloaded: 89,515 bytes beginning `<roblox!`, a binary place file |
| `rollout plan` on the imported project | `Plan: no changes.`, exit 0 with `--detailed-exitcode` |
| `rollout import` a second time | Nothing added; `rollout.yml` identical byte for byte; the file not downloaded again |
| A hand-written project with four deliberate differences | Exactly those four reported; exit 2 |
| Cookie-only settings (genre, avatar settings and others), with the cookie | Read, and one deliberate difference reported |
| The same with `auth: key-only` | Nine properties skipped, each with the reason; no cookie sent |

What this settled:

| Finding | Consequence |
|---|---|
| Asset delivery serves place files to an API key. | Place import works. Whether the bytes equal what was last published is still untested. |
| The legacy configuration returns enumeration names, such as `"MorphToR15"`, where the spec documents integers. | The definitions carry the names. The reader accepts either form. |
| The sandbox has no passes, products or badges. | Their lists were exercised and returned nothing; their property reads have not run live yet. |

### Live read of secrets and notification strings on 2026-12-01

Read-only, with the API key, after the two kinds were registered. Nothing was written to Roblox.

| Check | Result |
|---|---|
| `GET apis/cloud/v2/universes/{universeId}/secrets` on a sandbox with no secrets | 200, `"secrets": []`, and `"nextPageCursor": "n"` |
| The same call with `cursor=n` | The same body again, with the same cursor |
| `GET apis/notifications/v1/developer-configuration/experience-notifications-list` | 200, an empty list |
| `rollout import` of the sandbox with seven kinds | Clean: no skips; `rollout plan` afterwards reports no changes |
| `rollout doctor` on the imported project | Lists `universe.secret:read` and `universe.notification-string:read` among the scopes the key needs |

What this settled:

| Finding | Consequence |
|---|---|
| The secrets list returns a next-page cursor on its last page, and the same cursor when that is followed. | The pager first treated this as a loop and failed. An empty page at a cursor already seen now ends a list; a page with items at one is still an error. Whether the cursor behaves differently when secrets exist is untested. |
| A kind that cannot be listed stopped the whole import. | Import now skips that kind with the reason and carries on, so a key missing one scope still imports everything else. |
| The sandbox has no secrets or notification strings. | Only their lists have run live. Their property reads and every write are untested. |

### Live probe of missing fields on 2026-12-01

Read-only. For every read binding of the experience and the place, a script checked whether the field was in the live response, null, or missing. It printed names and states, never values.

| Check | Result |
|---|---|
| The experience: 44 read bindings over four sources | 16 fields missing, all on Cloud v2: `privateServerPriceRobux`, `group`, and the title and address of each of the seven social links. None of them is set on the sandbox. Every other field present. |
| The place: 7 read bindings over three sources | Every field present. |
| `rollout import`, then `rollout plan`, with the rule that a missing field is unknown | Clean: 18 experience properties, no skips, no warnings; `Plan: no changes.` |

What this settled:

| Finding | Consequence |
|---|---|
| Cloud v2 leaves a field out of the response while it is not set. The legacy endpoints returned every bound field. | Those 16 properties, and `owner.user` by the same reasoning, are marked `omitted-when-unset`. Every other property treats a missing field as unknown. |
| Which fields the pass, product, badge, secret and notification reads leave out is not known: the sandbox has none of them. | They carry no marks, so an unset field that Roblox omits there would be reported as skipped until it is marked. |

### Live read of six more kinds on 2026-12-01

Read-only, with the API key: `rollout import` of the sandbox with thirteen kinds registered. Nothing was written to Roblox.

| Kind | List call | Result |
|---|---|---|
| `event` | `GET apis/virtual-events/v3/universes/{universeId}/game-events` | 200, empty |
| `playerAttribute` | `GET apis/matchmaking-api/v1/matchmaking/player-attributes/{universeId}` | 200, empty |
| `serverAttribute` | `GET apis/matchmaking-api/v1/matchmaking/server-attributes/{universeId}` | 200, empty |
| `scoringConfiguration` | `GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}` | 200, empty |
| `logAttributeRule` | `GET apis/log-attribute-http-service/v1/universe-regexes` | 400 without `status`; 200 and empty with `status=CreatorCreated`, `AutoGenerated` or `CreatorIgnored` |
| `analyticsAlert` | `GET apis/analytics-alert-control-plane/v1/resource/{resourceType}/id/{resourceId}/alerts` | 403: the sandbox "is not enrolled in PerformanceMonitoringV2" |

What this settled:

| Finding | Consequence |
|---|---|
| The log-rule list refuses a call without `status`, which the document lists as optional. It returns one status at a time. | Recorded as `overlays/log-rule-list-status.yml`. The definition lists `CreatorCreated`, the rules a developer wrote, and reports a rule's status without setting it: ignoring a rule would move it out of that list. |
| Analytics alerts need an enrolment the sandbox does not have. | Import skips the kind with Roblox's own message. Nothing about alerts has run live. |
| All six lists returned nothing. | Their property reads and every write are untested. |

### `rollout check` against the sandbox on 2026-12-01

The first run of the command that does this checking by itself. It makes GET requests only.

| Kind | Result |
|---|---|
| `experience` | 24 properties read, 16 unset, 2 unavailable: the source language answered 403 because the key lacks `universe.localization:read`, and the icon cannot be found without it |
| `places` (1 read) | 7 properties read |
| `passes`, `products`, `badges`, `secrets`, `notifications`, `events`, `playerAttributes`, `serverAttributes`, `scoringConfigurations`, `logAttributeRules` | No items: the sandbox has none, so nothing about their properties could be checked |
| `analyticsAlerts` | Could not be listed: 403, the sandbox is not enrolled |

Nothing was missing or unreadable, and the command exited 0. Twelve of thirteen kinds could not be checked for want of something to read. Creating one of each in the sandbox, which needs the owner's go-ahead to write, is what would let this command prove their reads.

### Live read of a config repository on 2026-12-01

Read-only, with the API key.

| Check | Result |
|---|---|
| The published read, the draft read, the full read and the revision list of `InExperienceConfig` on the sandbox, which has never published a config | Each answers 404 |
| `rollout plan` for a project that names that repository | Plans its first publish as a create; nothing was written |

What this settled:

| Finding | Consequence |
|---|---|
| A repository with nothing published does not read as empty: it is not there at all. | The definition has a `create`: the same overwrite and publish as an update. Whether Roblox accepts that for a repository that has never had a draft is untested, as is whether the sandbox needs some enrolment for configs. |

### Live read of the localization lists on 2026-12-01

Read-only, with the cookie, because the API key lacks the `universe.localization:read` scope. Three GET requests; only field names, value kinds and language codes were printed.

| Check | Result |
|---|---|
| The sandbox's supported languages | 200. One entry: the source language, of type `Language` |
| The sandbox's translated names and descriptions | 200. One row, for the source language, with the experience's own name, an empty description, and `updateType` null |
| The sandbox's source language | 200 |

What this settled:

| Finding | Consequence |
|---|---|
| Roblox lists the source language among the supported languages, and gives it a row of "translations" that is the experience's own name and description. | Left as it is, two properties would own the same value, and a renamed experience would be renamed back. The two definitions leave the source language out of their lists (`list.except`). |
| The list of translated names accepts a cookie. The spec lists only an API key and OAuth for it. | To be recorded as a patch file once the definitions crate is free. |
| `updateType` reads as null, though the spec types it as text. | rollout does not read it; it is only sent. |

Not settled: whether a supported language with nothing translated has a row. The sandbox has one language. The `translation` definition has a `create` in case it has none.

A second read the same day, of the two lists of automatic translation settings, again read-only with the cookie: each answered 200 with one row, for the source language, holding the booleans the spec describes (`isAutomaticTranslationEnabled` and `isImageTranslationEnabled` in one, `isUniverseDisplayInfoAutomaticTranslationEnabled` in the other).

A third, of the list of translators, the same way: 200, with an empty list. The sandbox has no translators, so the shape of an entry is known from the spec only.

### Audit of every write against the pinned spec on 2026-12-01

Offline, by Codex, changing nothing: each of the 54 write targets in the sixteen definitions of the time, checked against the request and response schemas of its operation for required fields and parameters, types, encodings, masks, response pointers, credentials and a read that can confirm the write. It is not a live check; it finds what a simulated Roblox cannot.

| Finding | Standing |
|---|---|
| An asset update that changes only the file sent no `request` form field, which the form requires. The spec's prose also says an update's request names the asset. | Fixed: the update always carries `request` with the asset's ID. |
| A create can be planned without a field the document requires: a pass, a product or a notification with no name, an analytics alert with nothing set. A `json` value can leave a required field out of one of its elements. | Being built: "What Roblox requires" in `docs/13`. |
| The legacy experience settings `genre`, `universeAvatarType`, `universeAnimationType`, `universeCollisionType` and `universeJointPositioningType` are sent as names. The document types them as integers, where they are read and where they are written. | A read-only GET the same day returned all five, and `universeScaleType` and `universeBodyType`, as text: the document is wrong about the read, and a patch file records it. The write is untested; rollout sends what the read returns. |
| `templateRootPlace` on the experience's Cloud update and `templatePlace` on the place's are marked required and never sent. | The same schemas call them inputs to creation only. Left as it is: a masked update names what it changes. The first live write of each settles it. |
| An explicit `null` in the project is sent as null, also to fields the document does not mark nullable. | By design a null means "not set on Roblox". Left as it is, and listed as a known problem. |
| A scoring configuration's `template` is written when one is created and cannot be read back. | Known, and said in the definition. |

It found no missing parameter, no wrong encoding, no mask naming a field the schema lacks, no response pointer missing from its schema, and no write to a field marked read-only. Eleven operations have no response schema, so their responses could not be checked. The two localization kinds were added while it ran and were not covered.

### Live read of the dashboard list on 2026-12-01

Read-only, with the API key: one GET of the sandbox's custom dashboards. It answered 200 with a `capabilities` map and nothing else: no `dashboards` field and no `nextPageToken`.

| Finding | Consequence |
|---|---|
| With no dashboards, the list leaves the `dashboards` field out altogether. | rollout already reads a missing list as no items. It suggests that this API leaves out any field at its default, so an unpinned dashboard's `isPinned` or an empty description may read as unknown. Which fields is not known until a dashboard exists; nothing in the definition is marked `omitted-when-unset` yet. |
| The API key has the scope the list needs. | Dashboards can be checked live as soon as writes are allowed. |

### The source language in the per-language icon and thumbnail calls (2026-12-01)

Found by Codex while writing the kind for icons in other languages, from the document alone; then checked by the director against the spec, Mantle's source and the sandbox (read-only).

| Source | What it says |
|---|---|
| The pinned spec | Every per-language write for an icon or a thumbnail lists a refusal for the source language among its errors. The uploads, the thumbnail order and the alt text: `26: You can't update translations for source language`. The two deletes: `23: You can't delete translations for source language`. |
| The pinned spec | It has one other upload: `POST publish/v1/games/{gameId}/thumbnail/image`, which takes no language and accepts only a cookie. It has no other call that orders or deletes a thumbnail, sets alt text, or uploads an experience's icon. |
| Mantle's source (`rbx_api/src/thumbnails/mod.rs`) | Mantle uploaded the icon to `publish.roblox.com/v1/games/{id}/icon` and thumbnails to `publish.roblox.com/v1/games/{id}/thumbnail/image`, ordered them with `develop.roblox.com/v1/universes/{id}/thumbnails/order` and deleted them with `develop.roblox.com/v1/universes/{id}/thumbnails/{thumbnailId}`. Only the thumbnail upload is in the pinned spec. |
| The sandbox, read-only with the cookie | The per-language thumbnail list has an entry for the source language (`en`), with no images. The per-language icon list has a row for it too, with a null `imageId`, an `imageUrl` and a state. So the reads rollout uses do cover the source language. |
| The sandbox, read-only | A GET of a route that only accepts POST answers 404, for the documented thumbnail upload as for the routes Mantle used, so a read cannot tell which of them still exist. |

What follows from it:

| Finding | Consequence |
|---|---|
| rollout writes the experience's icon, and every thumbnail, through the per-language calls **for the source language**, which the document says they refuse. | Those writes are expected to fail at the first live attempt. They are marked as in doubt (the `doubt` key), which the plan, the README table and the reference page show. Nothing harmful is sent: Roblox refuses the call. |
| The reads are sound. | Import, plan and check of the icon and the thumbnails are unaffected. |
| Icons for the other languages go through the same calls, for a language that is not the source. | The `icon` kind is consistent with the document. |
| Thumbnails for the other languages are not built: a thumbnail of one language needs its language beside its ID. | Listed in `docs/14` as needing more of the format. |

What a live write will settle, in this order: whether the per-language upload really refuses the source language; if it does, whether the documented upload without a language is the source language's, and what ID it returns; and then, only with the owner's agreement since they are not in Roblox's document, whether the calls Mantle used to order and delete thumbnails and to upload the icon still work.

### Audit of the document's words against every call on 2026-12-01

Offline, by Codex, changing nothing: for the 106 operations the 24 definitions use, on every transport, the summaries and descriptions of the operation, its parameters, the request fields rollout writes and the response fields it reads, and above all the description of every documented error. The first audit read the schemas; the asset update's missing field and the refusal of the source language were both in the words. It reported 38 places where the words say something the definitions do not respect.

| Finding | Standing |
|---|---|
| A translation's name and description changed together are sent as two elements with the same language code, and the document lists `49: Duplicate language codes are not allowed.` Removal sends both too. | A defect. Being fixed: one element in a call, so two calls. |
| The asset read does not send `readMask`, which the document says is needed for the description and display name. | A defect. Being fixed in the definition. |
| An asset's revision moves on any change, by the document, and rollout uses it as the file's identity: a renamed asset would be uploaded again. | A defect. Being fixed in the engine. |
| Creating an asset needs `displayName`, `description` and `assetType`; an alert's condition needs three members on create; an event needs its title and times. The document says so in words, and its schemas do not. | Being recorded as patch files, so the plan's check of what Roblox requires sees them. |
| An event's `moderated` visibility is set by Roblox and refused when written; rollout offered it as a value to write. | Being fixed: a value of an enum may be read-only. |
| Enabling paid access needs the price in the same call (`15: Price is required when isForSale is true`); rollout sends only what changed. | Being fixed: a property may name others to be sent with it. |
| Changing a private server price cancels every subscription, and unsetting it disables every active private server. Changing the avatar type shuts servers down. Deleting a secret is permanent. Changing the source language turns off automatic translation. | True as built, and unsaid. The plan will print each under the change (`caution`). |
| A label under `icons` or `translations` must be a supported language (`53`). A place open in Team Create answers 409. Trials need the pass on sale. An archived experience cannot be public. | Left to Roblox's own refusal, which the apply reports. |
| Limits a plan could check: a description of 1000 characters, an icon of 5 MB, names that must be unique, counts of at least 1, up to five thumbnails in a homepage personalization, a Creator Store price in USD from a fixed set. | Not built. The document states them in words, not in its schemas; recorded here as candidates. |
| Rules inside the documents rollout carries whole (a dashboard's charts, a config's rules, an alert's webhooks). | Left to Roblox. rollout does not look inside a whole value. |

### Review of the write engine on 2026-12-01

Offline, by Codex, changing nothing: a reading of the whole write engine (how a call is built, the reader, the plan, the apply) for bugs where its rules meet. Each rule had been built and tested alone, by a different agent. It found twelve, each reproduced by a test over a simulated Roblox. Its advice, which the director follows: no live write until they are fixed.

| # | Finding | With a built-in definition? |
|---|---|---|
| 1 | Two applies planned from the same state: the second takes the lock after the first has finished, and creates the item again. Its error does not name the item it made. | Yes |
| 2 | Properties that must be written together are not all added to every call: an overwrite that follows a create carries only what the create could not, clearing the rest; a property added by `sent-with` does not bring its own companions. | Only with a definition that combines the rules |
| 3 | A file listed by `sent-with` and not set in the project: its identity on Roblox is taken for a local path, and a local file of that name would be uploaded. | Only with such a definition |
| 4 | A replacement removes the old item although a call that completes the new one was skipped. | Only with such a definition |
| 5 | An apply that changes the source language addresses the thumbnails after it by the new language, not the one the plan read. | Yes |
| 6 | The plan says the price could not be read and is skipped; apply sends it with paid access all the same. | Yes |
| 7 | An existing language whose first update fails is recorded in state as rollout's, so removing it from the project would delete it. A create with nothing to carry is reported as created when its one call was skipped. | Yes |
| 8 | After a change to an asset's name, its file's stored identity follows the new revision even when the plan could not read the old one, hiding a file changed on Roblox. | Yes |
| 9 | After an upload that returns no identity, a read that still shows the old icon is taken as confirmation of the new one. | Yes |
| 10 | A pass taken off sale whose read-back still says it is on sale is dropped from state, so no later run finishes the removal. | Yes |
| 11 | An ordered kind named by the project is never ordered without state. | No built-in kind is both |
| 12 | A property that can only be set at creation, changed on an existing item, is shown as an update on every plan and never applied. | Yes |

All twelve were fixed in two commits the same morning, each finding first brought into the repository as a failing test.

**The reviewer's check of the fixes.** Its fourteen repros no longer reproduce. Seven of the twelve it judged fixed, and five only partly: 2, 5, 6, 9 and 11. Reading the changed code, it found nine more, each again reproduced:

| # | Finding |
|---|---|
| 1 | The lease on the lock is counted from after the state read, so a read that stalls can be followed by a write under someone else's lock. |
| 2 | A run cut off between a create and the save of its ID creates the item again on the next run. |
| 3 | A file changed between the plan and the apply is published as it now is, not as it was planned. |
| 4 | An upload is confirmed when the read-back differs from what state had stored, even though it equals what Roblox had before the upload. |
| 5 | A file that must be sent with a change is sent although the plan skipped it as unreadable. |
| 6 | One context value that fails discards the others the plan had read. |
| 7 | A removal by setting values cannot see its own values when it looks for companions, and sends half of them. |
| 8 | The order of a kind named by the project includes an item whose create was skipped. |
| 9 | A change that needs an unreadable property the project does not set is offered on every plan and skipped on every apply. |

All nine were fixed in a third commit.

**The third reading.** Of the nine, it judged seven fixed and two partly (1 and 2), and the five that had been partial now fixed. It found five more, each reproduced, and agreed that one gap known to the director is a bug:

| | Finding |
|---|---|
| A | A write can still leave after the lease has run out: a renewal that returns late is judged by the time before it, and a call the engine has handed over can wait on a 429, or retry, for longer than the lease has left. |
| B | An import that finds the old item of a replacement again clears the record that the new one may exist. |
| C | A `pendingCreates` in state that is not a map is kept as an unknown key and written over the real one on the next save. |
| D | An empty label is accepted, and leaves a pending entry that neither `bind` nor `unbind` can name. |
| E | Two runs that read the same expired lock can both take it: the takeover deletes whatever lock is there. Older than this review. |
| | A property that must be written with another under a mask, when the other is neither set nor readable, is offered by every plan and skipped by every apply. |

Its judgement: not yet fit for a first supervised write, because of A, E and B. All six were fixed in a fourth commit.

**The fourth reading.** B, C, D and the known gap it judged fixed; A and E partly. Its two judgements, in its words:

> Yes: the engine is fit for a first supervised live write to the sandbox on your stated terms. The remaining ownership defects require competing runs; the deadline and refused-retry cases require delays that the supervised script stops to investigate; and the `state mv` bypass is outside that script. [...] This is permission to test the documented behavior under supervision, not evidence that Roblox accepts the writes.

and that it is **not ready for unattended use**. The stated terms were: one person, one environment, local state or a data store nobody else is using, one step at a time with the plan read before each apply, and the steps of `docs/15-first-live-writes.md` as the script.

What stands between it and unattended use, each reproduced:

| # | Finding |
|---|---|
| 1 | The local store's lock is not exclusive between processes: its comparison and its rename are two steps under a mutex only one process holds. |
| 2 | A call can still be sent after the lease has ended: the lease's end is turned into a time on another clock too generously, and a wait is not followed by a check. |
| 3 | `rollout state mv` moves a binding and leaves the record of a create in progress behind, so the moved item can be replaced again. |
| 4 | A run's lock owner is its process ID and the second it started, which two CI containers can share. |
| 5 | A call that ran out of time is taken for a lost lock, so the record of a create known not to have been made is never cleared in the stored state. |

All five were fixed in a fifth round (`0896145`).

**The fifth reading** (13:53). Findings 3, 4 and 5 it judged fixed; 1 and 2 partly. Its judgement: with state in a data store and the CI system running one whole plan-and-apply job at a time, no reproduced defect blocks unattended use beyond validating the data store live; for jobs that may overlap, four findings stand in the way:

| # | Finding |
|---|---|
| 1 | A run suspended past its lease can still write: the lease was measured on a monotonic clock, which stops while a machine sleeps. |
| 2 | The local store's recovery of an abandoned guard file can take a live holder's guard away, or let two processes through. |
| 3 | A guard left by a killed process blocks every change, and `rollout state unlock` does not clear it. |
| 4 | An apply that changes only settings saves no state, so another job's older plan stays valid and can be applied over it. |

All four were addressed in round 6 (`fa1163b`). The live validation it asked for was done the same afternoon and is recorded below.

**The sixth reading** (16:04), of `fa1163b`. Findings 2 and 3 it judged fixed; 1 and 4 partly. It found seven more, each reproduced, three of them in what round 6 itself added:

| # | Finding |
|---|---|
| 1 | An update that replaces the whole item can erase a property whose read stopped working: round 6 took a field missing from the response to mean "not set", against the project's own rule, and such an update drops whatever it leaves out. |
| 2 | A plan made while another apply is running, after that apply's first save and before its writes, is still accepted after it finishes. |
| 3 | The lease is checked on two clocks by the engine and on one inside the HTTP sender, so a machine that sleeps during a retry wait can still send. |
| 4 | A removal is confirmed by a list that has been filtered, has lost rows it could not read, or whose field was renamed. None of those proves the item is gone. |
| 5 | A scoring configuration's custom signals are read as a map of objects and written as a map of numbers; the new definition copies one into the other. Harmless while the map is empty, which is all that was seen live. |
| 6 | The plan names the properties sent along with a change, not their values, and `plan --json` leaves them out. |
| 7 | A crash while the local store writes its lock record leaves an empty file that neither a new run nor `state unlock --force` gets past. |

Its judgement, in short: **not yet fit for general unattended use**, even one job at a time, because findings 1 and 4 can affect a single job and 5 and 6 leave whole-item updates wrong or not reviewable; and that for the paths already run live, with the CI system serializing the whole plan-and-apply job, it has no further reproduced blocker, the earlier reservation about live validation being settled. All seven were addressed in round 7 (`b32a5c5`).

**The seventh reading** (17:47), of `b32a5c5`. Of the sixth reading's seven findings it judged four fixed (1, 3, 5 and 7) and three partly (2, 4 and 6); of the two older ones, one fixed and one partly. It removed each fix in turn to see whether its test then failed: all did but one, and one more test did not go through the real planner. What it left, each reproduced:

| # | Finding |
|---|---|
| 1 | `rollout state rollback` and `state push --from` show the difference and keep their copy before they take the lock, so a state another run saves in between is replaced without having been shown or kept. |
| 2 | A plan made during another apply is still accepted in two cases: through the engine's own entry points, where the look at the lock had been added only to the binary; and when the other run's lease expires with a request already sent, which no check before dispatch can recall. |
| 3 | A next-page cursor of the wrong type ends a list early and the list is still called complete, so it can confirm a removal or plan a create for an item on a later page. And the rule added in round 7 for a list whose last page has a cursor ends at the first empty page, which assumes Roblox never returns an empty page in the middle. |
| 4 | `state push --from` accepts a file that is not a valid state. |
| 5 | The plan labels a default the definition supplied as coming from Roblox, cuts long values in its text, and the engine's own JSON has no carried values. |

Its judgement: **still not fit for general unattended use.** With state in a data store and the CI system running one job at a time, which it calls the strongest arrangement, what remains is finding 3 and the labelling in 5 (and 4 if recovery is automated); it found no reproduction left of the clock faults or of a whole-item update erasing what it could not read. With jobs that overlap, findings 1 and 2 as well. Being fixed in round 8, in which each test must be seen to fail before its fix is written.

The cursors of Roblox's list of secrets were then followed by hand, read-only (17:48). With no secrets, every page is empty and carries the same cursor. So a list can be ended without assuming anything about Roblox: at an empty page whose cursor has already been used. Round 8 replaces round 7's rule with that one.

**That rule was wrong for a list with something in it, and the live check caught it** (18:34, with a binary built from round 8, `0b449a4`). With no secrets the plan was clean. With one, the read-back failed again: `the page cursor ... came back twice`. The director had followed the cursors by hand only for the empty list, and had assumed the rest. Followed for seven pages with one secret (18:35), the list goes round: the first page has the secret and a cursor; the page at that cursor is empty and has another; the page at that one is the first page again. So the rule is now: a list ends when a page brings a cursor already seen and lists nothing that was not already listed; a row returned twice is listed once; a cursor already seen that comes with something new is still a loop. Each of the three new tests was run on round 8's code first and seen to fail, the first with the live error.

**The eighth reading** (received by 19:19), of round 8 (`0b449a4`) with the pager of `69e5f8f`. Codex had reached its usage limit, so this reading was by a Claude Opus agent that had not seen the code before and was not told what anyone had concluded. It worked as Codex had: a copy of the commit, each earlier finding's repro adapted and run, and each fix removed in turn to see whether its test then fails (22 such runs).

Of the seventh reading's five findings it judged four fixed (1, 2a, 4 and 5), one partly (3, the lists), and one not fixable by a client and now documented as a limit (2b, a request already sent when a lease ends). Both tests the seventh reading had shown to be too weak it judged adequate now. Every round 8 fix has a test that fails without it, except one: nothing fails when the wall-clock half of the dispatch margin is removed, though the behaviour is right.

What it found, each reproduced:

| # | Finding |
|---|---|
| 1 | A renewal of the lock that lands after the lease has ended is accepted, and the run goes on writing. Another run can read the lock as expired and plan in that gap, and its plan is then carried out stale. Needs two runs that overlap. Nothing holds a lock call to the lease, so a renewal can take minutes. |
| 2 | The director's pager rule of `69e5f8f` ends a list when a cursor comes back with nothing new. If a server ignored the cursor and answered with the first page again, that would end the list after one page and call it whole. The end actually seen live always passes through an empty page; the rule should require one. |
| 3 | Minor: a create that returns after the lease has ended discards the new item's ID, so whoever adopts it must find the ID themselves. |

It also noted: `rollout import` writes state without taking the lock (its write is conditional, so it cannot overwrite a save it did not see, but it can make a running apply's next save fail); a run taking over an expired lock judges the expiry by its own clock, with no grace for a difference between two machines' clocks; and the documents do not say that the lease needs those clocks to agree.

Its judgement, in its words where quoted:

- **State in a data store, one job at a time: fit, on three conditions.** "With the built-in definitions I found no serialized-run path that sends an unasked-for or duplicate write, or leaves state wrong." The conditions: every writer for the environment, `rollout import` and the `state` commands included, shares the CI system's one concurrency group; finding 2 is fixed before a paged list is relied on to show that something is absent; and what is unverified live is remembered (the new pager beyond one page of secrets, and what Roblox answers when a secret that exists is created again).
- **State in a data store, jobs that may overlap: not fit.** Finding 1 and the missing grace are defects in rollout. The rest is the limit of any lease held against a service that offers no fencing: a request already sent can land after another run has planned.
- **Local state:** as the first, on one machine, one job at a time, with a state directory that persists between jobs. A CI runner that starts fresh loses local state, and the next run would create second copies.

This is the first reading to judge the engine fit for unattended use in any arrangement. Its three findings and its notes are in round 9.

**The ninth reading** (received by 21:13), of round 9 (`d12fcec`), by another Claude Opus agent new to the code, working the same way (a copy of the commit, the eighth reading's repros adapted and run, each fix removed in turn; 21 such runs). It judged all five of the eighth reading's points fixed, and every fix covered by a test that fails without it, the wall-clock margin included. Of the lock and lease protocol it said it found no remaining defect within its stated assumptions: clocks that agree to within a minute, and no request that outlasts the transport's 60-second limit.

What it found, each reproduced:

| # | Finding |
|---|---|
| 1 | `rollout import` takes the lock, but writes `rollout.yml` before it learns that state moved. If it overlaps another job's apply, it leaves a label for an item state binds under another; importing again, as the message advises, leaves that label in the file, and the next plan creates a second copy. Needs a writer outside the CI system's one group. |
| 2 | When a renewal of the lock lands late, the run says "Nothing was sent" even about an upload that was sent and is still being carried out. A person who believes it and forgets the started create would upload a second asset. At the save of new IDs, the same case produces one self-contradicting message and loses the per-resource report. |
| 3 | Minor: a create left pending by a lost lock is skipped by every later run, and the job still exits 0, so in CI nobody looks. |

Its judgement: **fit for unattended use with state in a data store and one job at a time**, on conditions: every writer in the one concurrency group; clocks within a minute; until finding 2 is fixed, check Creator Hub before forgetting a pending upload; watch for pending-create skips; and a killed job's lock holds the next job off for up to eleven minutes, so queue jobs rather than cancel them. **Not fit for jobs that overlap**, because of finding 1 and because no client can fence a request Roblox has already been sent. **Local state** only on one machine whose state folder persists. All three findings are in round 10.

**The tenth reading** (received by 22:47), of round 10 (`45663ad`), by a third Claude Opus agent new to the code, narrowed to what round 10 changed. It judged two of the ninth reading's findings fixed and the third partly, ran 18 counterfactuals, and checked the two code paths the implementer had covered by reasoning: they hold. It found nothing that makes the engine send a write wrongly or twice on its own, and four defects, each reproduced, each needing a person's edit, a patch file or an overlapping writer to do harm:

| # | Finding |
|---|---|
| 1 | A create left pending is counted only while its label is in the project. Remove or rename the label and the job exits 0 again; after a rename, the next apply creates the item under its new label, and if the first create had landed, there are two. |
| 2 | A replacement stopped at the save of its new ID names only the new item. Adopting it with `state bind` replaces the old binding without a word, and the old item, not removed, is named nowhere again. Needs a patch file: no built-in kind replaces. |
| 3 | An import stopped because state moved says "Nothing was written" but leaves its downloads on disk, and the re-run it advises skips them, so their properties drop out. Needs an import outside the CI system's one group. |
| 4 | A late renewal met at the save of a resource that had already failed for another reason is reported nowhere, and that resource's state is not saved. |

Its judgement: **fit for unattended use with state in a data store and one job at a time**, on the ninth reading's conditions and one more: settle a started create with `state bind` or `unbind` before renaming or removing its label. Not fit for jobs that overlap; nothing here changes that. All four are in round 11.

**The eleventh reading** (received by 01:37 on 2026-12-02), of round 11 (`7035a59`) and of the ad campaigns (`8ab7e04`), by a fourth Claude Opus agent new to the code, and the first reading of the guard on spending. It judged two of the tenth reading's findings fixed and two partly fixed (findings 8 and 10 below are what remains of them), ran 21 counterfactuals, and found the guard on spending incomplete. Each finding was reproduced:

| # | Finding |
|---|---|
| 1 | A campaign's schedule is not guarded. Without `--allow-spending`, a run can move a campaign's start earlier, or make it run with no end (`durationInDays: 0`), and the plan names no spending. Adding a creative to a campaign that serves nothing can start it the same way. |
| 2 | A cancel answered 404 is taken as done, and the campaign is forgotten. Roblox's document gives 404 for a campaign the caller cannot manage, and a campaign is never deleted, so it may still be spending. |
| 3 | A pause shares its call with the name, the schedule, the creatives and the video setting, so a refusal of any of them refuses the pause too, on every run. |
| 4 | A patch file can switch off the guard on a resume: the names in `money: [...]` are checked by the contract check, which `plan` and `apply` do not run. |
| 5 | Import writes values a project cannot hold (an objective that Roblox reports and the API does not create, a cancelled status), and every later command then refuses the project. Taking the campaign out of `rollout.yml`, the quick way out, cancels it. |
| 6 | Creative IDs written as numbers never settle: Roblox returns text, and the comparison does not equate the two. |
| 7 | Lesser: import writes the budget that a queued cut is about to replace, so after midnight the plan offers to raise it back. |
| 8 | The command the plan prints to settle a create whose label was renamed (`state bind` under the old label) makes the next apply create the item again under the new label, and remove the first. |
| 9 | `rollout import` settles a started create without a word, by binding its address, and that lifts the hold. |
| 10 | Files an import moved into the project stay when the write of `rollout.yml` or of state then fails, and the run after it drops their properties. |
| 11 | Low, patch files only: a replacement in a section that waits is not held. |

Minor: `apply --json` says `"succeeded": true` while the run exits 1 for an unsettled create; the rule for a killed import's folder matches any `.rollout/import-<digits>...` folder; with `--overwrite-files`, a move that fails midway does not put back what it overwrote; and for a replacement that was started and whose label is gone, the run removes the old item and still advises binding to it.

Its judgement on the engine: **still fit for unattended use with state in a data store and one job at a time**, on the earlier conditions, with one changed: when a started create's label was renamed, adopt the item under the new label (`state bind`, then `state mv`), and do not run import while an entry is unsettled. Not fit for jobs that overlap; nothing here changes that. **On ad campaigns: not yet fit to manage from CI.** A job never given `--allow-spending` can make a campaign spend (findings 1 and 4), and a job given it can leave a campaign spending that the project says is paused or gone (findings 2 and 3). Nothing about campaigns has run against Roblox. All of it is in round 12.

**The twelfth reading** (received by 04:52 on 2026-12-02), of rounds 12 and 13 (`39ae58d`, `19cc3ee`) and of the three new kinds (`58b9070`), by a fifth Claude Opus agent new to the code. It ran 23 counterfactuals: every fix in the two rounds has a test that fails without it. It judged nine of the eleventh reading's findings fixed and two partly fixed (findings 3 and 4 below are what remains of them), found no fault of weight in the three new kinds, and found, each reproduced:

| # | Finding |
|---|---|
| 1 | A resume is sent before the calls that limit what a campaign spends (its budget, its automatic reload, its schedule). Resumed together with a budget cut, a campaign runs on the old budget until midnight, by Roblox's document; and if Roblox refuses the cut, or a shorter schedule, the resume stands and the campaign spends on the old values, run after run. |
| 2 | Import can take back a save that was made. A save of state that reaches Roblox but is answered 503 is sent again, and the second attempt meets the version the first one made and is refused as a conflict. Import takes the conflict for a refusal, and puts back `rollout.yml` and its files while state keeps the new bindings; the next plan removes every item the import bound (a pass off sale, a campaign cancelled). |
| 3 | Import still adopts a started create's item under a label of its own when the entry's label is still in the project: it binds the item under the label it makes from the item's name, and nothing warns. `state bind` also lets two addresses be bound to one item. |
| 4 | A patch file that gives `ACTIVE` a second name resumes a campaign without the flag: the guard compares names, not what is sent. |
| 5 | Lesser: a pause whose campaign cannot be read is skipped with a warning, and the job exits 0 while the campaign spends. |

Minor: the advice after a save whose outcome is not known says to import again with `--overwrite-files`, which rewrites every downloaded file; `apply --json` gives `apply: null` at exit 1 when nothing changes and an entry waits; and an import killed between its writes can still leave files that nothing names, or labels with no binding (as before round 13).

Its judgement: **fit for unattended use for `plan` and `apply`**, on the earlier conditions; `rollout import` is not to run unattended until finding 2 is fixed, nor while a started create is unsettled. Not fit for jobs that overlap; nothing here changes that. **On ad campaigns:** a job never given `--allow-spending` can no longer make a campaign spend through the built-in definitions, unless a patch file touches `status` (finding 4); a production job given the flag is not yet fit, because of finding 1. Nothing about campaigns has run against Roblox. Findings 1, 4 and 5 are in round 14, findings 2 and 3 and the minor points in round 15.

**The thirteenth reading** (received by 07:00 on 2026-12-02), of rounds 14 and 15 (`4ae1498`, `8a0a18d`, read at `7d57cfb`), by a sixth Claude Opus agent new to the code. It judged all five of the twelfth reading's findings fixed, and two of its three minor points (an import killed between its writes is left to a person, by decision); every fix in the two rounds has a test that fails without it. Without `--allow-spending`, through the built-in definitions, it found no way to start a campaign or make one spend more or sooner. Nothing it found makes `apply` send a write wrongly or twice on its own. It found, each reproduced:

| # | Finding |
|---|---|
| 1 | A stop between a campaign's create and the pause that follows it (the save of the new ID refused, the lock lost there, a killed job) leaves the new campaign active; the pending entry then holds the address, so no later run pauses it until a person settles it. Each such run exits 1. |
| 2 | Following `state bind`'s refusal of an ID another label holds ("clear the record with `rollout state unbind`") while the waiting label is still in the project lets the next apply create it again; within a day the idempotency key returns the same campaign, and apply binds it beside the other label, which `state bind` would have refused. After a day, or with any change to the body, it is a second campaign. Needs a person's earlier mistaken bind. |
| 3 | The resume does not look at what the budget call answered. If Roblox queues a cut sent while the campaign is paused, the resume still goes, and the campaign runs on the old budget until midnight. Whether Roblox applies a cut at once to a paused campaign is not known: nothing about campaigns has run against Roblox. |
| 4 | Misleading: after a save whose outcome is not known, apply goes on, and the next save, meeting the version this run made, says that someone else saved the state. |
| 5 | Misleading, and costs a wait: a lock renewal or release that was carried out and refused on its retry does not use the new comparison; a renewal reads as a lost lock, and the record left holds the next job off for up to eleven minutes. |
| 6 | Misleading: `apply --json` gives `"apply": null` at exit 1 when nothing changes and a campaign could not be judged (round 15 gave the empty report only for a waiting create). |

Its judgement: **`plan` fit; `apply` fit**, on the earlier conditions (every writer in the one concurrency group, clocks within a minute, jobs queued and not cancelled, started creates settled before labels are renamed, and a job that gates on the exit code, not on `apply.succeeded`); **`import` fit to be run by a person**, not unattended. Not fit for jobs that overlap; nothing here changes that. **On ad campaigns:** a job never given `--allow-spending` is fit, as far as an offline review can show; a production job given the flag is not yet, because nothing about campaigns has run against Roblox, a new campaign needs a start well ahead (finding 1), and a started campaign create must be settled by a person the same day, by binding its own label (finding 2). Findings 1 to 6 are in round 16.

**The fourteenth reading** (received by 08:47 on 2026-12-02), of round 16 (`3414b11`) alone, by a seventh Claude Opus agent new to the code. It judged round 16 sound: three of the thirteenth reading's findings fixed, three partly fixed (what remains is below), every fix covered by a test that fails without it; nothing it found spends money or sends a write wrongly or twice. It found, each reproduced:

| # | Finding |
|---|---|
| A | A lock renewal that was carried out but cannot be confirmed (its retries end on 429s, or the read that would settle it fails) is reported as a lost lock, "another run may be writing", and the run leaves its own renewed record behind, so jobs are refused until it expires, up to about eleven minutes. `docs/06` and a Proposed row say such a run is not told that the lock is lost. |
| B | Misleading: a save of state that was made but whose answer cannot be read (`Corrupt`) is still treated by apply as not made; import already treats it as an outcome not known. |
| C | Misleading: after a late renewal at the save of a new campaign's ID, the error does not say that the pause was not sent. |

And a small inconsistency: the second option in apply's message for a create answered with an ID another label holds clears the record while the label is still in `rollout.yml`, the order the new `state bind` advice warns against.

Its judgement: **`plan` and `apply` fit** to run unattended, on the earlier conditions (every writer in one concurrency group, clocks within a minute, jobs queued and not cancelled, a started create settled before its label is renamed, jobs gating on the exit code); **`import` fit to be run by a person**. **On ad campaigns:** a job never given `--allow-spending` is fit, as far as an offline review can show; a production job given it is not yet, until one sandbox round trip (create, an immediate pause, a cut while paused, a resume) has been run, every new campaign has a start well ahead, and a person settles any started create the same day. Findings A to C and the inconsistency are in round 17.

**The fifteenth reading** (received by 14:42 on 2026-12-02), of everything from `07c9d35` to `cac6645`: thumbnails in other languages, a place's scoring configuration, custom signals, and the definition format extensions they needed. By an eighth Claude Opus agent new to the code. It found no regression in the older kinds, judged thumbnails in other languages and a place's scoring configuration fit as built, and found, each reproduced:

| # | Finding |
|---|---|
| 1 | **A custom signal is matched by its name alone, while Roblox names it by its configuration and its name.** A project's signal in one configuration is matched to a signal of the same name in another configuration the project never names: rollout overwrites that signal with the project's values, records it as managed, and a later removal deletes it. |
| 2 | A property marked `money` that a create takes only in a parameter does not hold the create without `--allow-spending`, though the plan says it spends (needs a patch file). |
| 3 | `customSignalWeights` is compared and sent as one value while Roblox merges into it, so a map that leaves out a signal Roblox has is a change on every run. |
| 4 | A configuration listed without its signals map, or as null, makes every signal in it a create, with no warning: an incomplete list is taken as proof that the signal is not there. |
| 5 | `unset:` with `sent-with` sends the write target as well as the unset call (needs a patch file). |
| 6 | The contract check accepts `$property` in the params of an update target's `then` and `wait` (definitions built in code only; loading refuses them). |

Its judgement: **`plan` and `apply` fit** on the fourteenth reading's conditions, **except for custom signals**: until finding 1 is fixed, do not apply `customSignals` unattended where another scoring configuration has a signal of the same name. `import` fit for a person. All six are in round 18.

Round 18, committed at 16:22 after the gate (3,356 tests), fixed all six, and a seventh, minor one: a `$property` in an `even-if-unsaved` call after a create was read from Roblox's list instead of taken from the project. Each fix has a test that was seen to fail before it, except tests of code the fix added, which could not be built before it. A custom signal is now its configuration and its name together (its ID is the two joined by `/`, and `name` is a property whose change is a replacement); `customSignalWeights` is compared by the entries the project sets (`merge: true`); a list whose response lacks its items no longer makes a named item a create, but a skip that says it could not tell. No reviewer had read round 18 when it was committed. Its custom signals were run live at 16:26 ("Custom signals by configuration and name", below).


**The sixteenth reading** (received by 16:53 on 2026-12-02), of round 18 (`c3323f6`) alone, by a ninth Claude Opus agent new to the code. Five counterfactuals each failed the round's own tests; it found no path by which an update or a removal reaches a signal its binding was not made for, no regression in an older kind, and that each fix closes the scenario it was written for. It found, each reproduced against a simulated Roblox:

| # | Finding |
|---|---|
| 1 | `customSignalWeights` writes only the entries that differ, which is right only if Roblox merges a map that names some of its signals; only an empty map had been seen merged, and a Roblox that replaced the set would have a weight flip on every run, each write reported confirmed. |
| 2 | A custom signal's create is sent for a configuration and name that already exist (a label bound to nothing for a listed signal, two labels with one configuration and name, a rename onto another label's name), though its ID is known before the call; what Roblox does then had not been seen. |
| 3a | Misleading: a bound signal whose configuration is listed without its map of signals reads as gone, with no word that the list was incomplete. |
| 3b | The guide said naming another configuration is always a skip; changed together with `name`, it is part of the replacement. |
| 3c | The check that a create's ID is made of the pieces the list's ID is made of runs only in the contract check, so a project patch can break it and load. |

And an open risk: ad creatives were never listed live, and if Roblox leaves an empty list's field out, an experience's first creative would be skipped on every run.

Its judgement: **still fit**, `plan` and `apply` unattended and `import` by a person, with state in a data store and one job at a time, on the fourteenth reading's conditions, and two about custom signals while findings 1 and 2 stand. **Both were settled live the same hour** ("Custom signals by configuration and name", the probes): Roblox merged `{"a": 5}` into a configuration with signals `a` and `b` and left `b`'s weight as it was, so the write is right; and Roblox refused a create under a name the configuration already had (`HTTP 400: Key already exists in map`) and changed nothing, so a duplicate create fails with the advice to bind, and overwrites nothing. 3b is corrected in the guide. Finding 2's earlier refusal at plan time, 3a and 3c, and the order of removals, are for round 19.

**The seventeenth reading** (received by 02:26 on 2026-12-03), of round 19 (`2cd9504`) and project fragments (`1b42531`), by a tenth Claude Opus agent new to the code. It found no defect in round 19 (within a kind, creates already came before removals, so no older kind changed; no create across kinds needs an earlier kind's removal first; the plan-time look-up reads only the list the kind already reads), and that a project with no `$include` takes the old path unchanged. In fragments it found, each reproduced:

| # | Finding |
|---|---|
| 1 | **A folder a pattern walks that cannot be read is skipped without a word**: a link or junction whose target is gone (a sparse checkout), or a name that is not UTF-8. The pattern finds the rest, so a resource under the skipped folder reads as taken out; `apply` took a pass off sale. |
| 2 | **A folder name is matched by the file system**, without its case on Windows and macOS and with it on Linux, so one path can find a fragment on a person's machine and nothing in CI; with `optional`, CI's apply removes it. Variable names also ignore case on Windows. |
| 3 | Import run with other variables than CI's can write a resource a fragment defines into `rollout.yml` (later plans then fail, "defined in two files") or into a second environment's overrides (where it silently stops following the fragment), and it never prints the optional include's note. |
| 4 | The guide still said one apply removes a language before its localized thumbnails; removals now run the other way. |
| 5 | A key named `$include` inside a property's value (a config's entries) or deep in `overrides` stops the plan; it used to be data. |

And two risks of the design, which the guide does not warn of: renaming a fragment that a glob labels by its name renames the label (a removal and a create), and a section fragment emptied of its labels removes them all.

Its judgement: **for a project in one file, still fit** to run unattended on the earlier conditions; **for a project split into files, not yet**, until findings 1 to 3 are fixed. All five, and the guide's warnings, are in round 20.

Round 20, committed at 03:28 after the gate (3,549 tests), fixed all five, each with a test seen to fail first where the code it tests existed: an entry a walk cannot examine (a broken link, a name that is not text) is an error naming it; every name of a path is matched with its case against its folder's listing, on every system, and a name that differs only in case is no match, with a guess in the error; variables are looked up by their exact name, credentials included; import prints the resolution's notes and warns of each label it adds to a section whose optional include found nothing; `$include` is special only where an include can go. The guide warns of renaming a labelled fragment and of emptying a section fragment. The Unix-only tests (a symlink, a name that is not UTF-8) were not run on Windows; CI runs them.

**The eighteenth reading** (received by 03:54 on 2026-12-03), of round 20 (`9b96274`) alone, by an eleventh Claude Opus agent new to the code. It ran the seventeenth reading's repros against round 20: the dangling link, the folder's case, `$include` inside a config's entries, and import without the variable are closed. It found, each reproduced:

| # | Finding |
|---|---|
| 1 | An optional include that misses only by case (`SEASON=Winter` for the folder `winter`) still lets the plan remove everything it would have found, with only a note, though round 20 knows the near match; so does a value with a stray space or line break. |
| 2 | Import's warning is given only when an optional include found nothing; with the variable set to another value than CI's, import writes a fragment's label into `rollout.yml` or an environment's overrides with no word. |
| 3 | An entry no path could reach (an editor's lock file, a `result` link) stops every command that reads the project, `state unlock --force` included. |
| 4 | On Windows, `.env` is not read for a name the shell holds in another case, since dotenvy's check ignores case and round 20's lookup does not: neither value is read. |

Its judgement: **a project split into files is now fit to run `plan` and `apply` unattended**, on the earlier conditions and three more (the job stops on a plan with a note; import is run with CI's variables and its change read; no dangling links in folders an include passes through); **a project in one file is still fit**. All four are in round 21.

Round 21, committed at 05:02 after the gate (3,584 tests), fixed all four, each with a test seen to fail first or, where the test needed code the fix added, with the old rule put back to see it fail: an optional include that misses a name only by its case, and a variable whose value has white space at an end or a control character, stop the plan (the value is never printed); import warns of each label it adds beside an include whose path names a variable; an entry a walk cannot examine stops it only where its name could be the one looked for, and the `state` commands that name no label do not read the includes; `.env` is read into a map of its own and every variable is looked up by its exact name, the shell first. A setting another library reads from the environment (`HTTPS_PROXY`) now has to be in the shell.

**The nineteenth reading** (received by 05:23 on 2026-12-03), of round 21 (`b7ef08f`) alone, by a twelfth Claude Opus agent new to the code, ran the eighteenth reading's repros (all closed) and the real binary offline on scratch projects, for `.env` and credentials: found where it was before, a shell variable of the exact name winning, a stale name in another case no longer hiding `.env`'s value, no value printed, and every variable read through one function. It found, each reproduced:

| # | Finding |
|---|---|
| 1 | A miss only by case at a level with a pattern (`seasonal/${SEASON}*/...` with `SEASON=Winter`) is still a note under `optional`, and the plan removes what the files hold; round 21 found the near match only at a plain name. |
| 2 | A format character nobody can see (a zero-width space, a byte order mark) in a variable's value passes the new check. |
| 3 | An additional import with another value of a variable writes the fragment's values into that environment's overrides with no warning, which holds the environment to them. |
| 4 | Documents: the worked deploy job does not stop on a plan with a note; the authentication page leaves secrets out of what `.env` is read for; the notes for 0.2.0 overstated round 21's fix. |

Its judgement: **fit to release as 0.2.0** once the notes are narrowed or finding 1 is fixed; a project in one file fit to run unattended on the earlier conditions, and a project split into files on two more: the job stops on a plan with a note, and import is run with CI's values and its change read. All four are in round 22, before the release.

Round 22, committed at 06:21 after the gate (3,609 tests), fixed all four, each code fix with a test seen to fail first: a miss only by case at a level with a pattern is found from the listing already read, so an optional include that misses that way is an error with a guess; a format character (Unicode's category Cf, a table of 170 code points) anywhere in a variable's value is refused as a control character is; an additional import warns of each override it writes for a resource whose file a path naming a variable found; the deploy job stops on a plan that has a note, and the authentication page names secrets among what `.env` is read for. Not read by another reviewer: the nineteenth reading's judgement (fit to release once finding 1 or the notes were put right) is what the release rests on.

While checking `.env`, three of its binary runs started in scratch folders inside the repository with no `.env` of their own, and so found and read the repository's `.env` above them; it never opened the file, nothing was printed, and each run stopped offline before any request. Briefs now say to run the binary only outside the repository, with a `.env` of made-up values.

The director checked the new `.env` reading against the sandbox at 05:02, with a binary built from `b7ef08f`: from a folder inside the repository's `target/`, with no credential in the shell, `rollout plan` found the repository's `.env` two folders up, read the key and the cookie from it, and planned the sandbox with no changes.

**The twentieth reading** (received by 16:05 on 2026-12-03), of localization table entries (`5c1559f`), by a thirteenth Claude Opus agent new to the code (stopped once by a restart of the session, and resumed). It found no change to what an older kind reads, plans or sends, and, for `localizationEntries`, each reproduced but the third:

| # | Finding |
|---|---|
| 1 | Import gives a found entry a label the project already uses (only state's labels count as taken), so the guide's stand-in `seed` can be bound to a real entry and taking it out deletes that entry; an unbound label of the project can be bound to another entry, which the next plan replaces. Custom signals share the second case. |
| 2 | An ID bound by hand with an unescaped `/` has more pieces than the list's, so the removal built from its pieces names another entry, and is sent with nothing read first. |
| 3 | A create sends only the parts of the identifier the project sets, while an update and a removal send all three, empty ones as `""`; no call names the entry's format. If Roblox takes a missing part and `""` apart, updates and removals miss. |
| 4 | A replacement deletes the old entry before it reads back the new one; if Roblox matched keys more loosely than rollout, a key change would write the entry and then delete it. |
| 5 | The guide's stand-in, left in the project, is created as an empty request, reported created, and bound to an ID no entry has. |
| 6 | A table written in two cases is two tables to the list, and import gives each entry two labels. |
| 7 | One table that cannot be read stops every entry of every table, with no word of why for an entry still in the project. |

Its judgement: **the engine is still fit for projects that do not use `localizationEntries`**; the kind is **not yet fit for unattended use** (findings 1, 2 and 5), and **fit for a supervised live run on the sandbox**, with a throwaway table, a hand-written project and bindings rollout made, settling findings 3 and 4 there. All seven are in round 23.

Round 23, committed at 16:29 after the gate (3,752 tests), fixed all seven, each with a test seen to fail first where the code it tests existed: import gives a found item a project label only when that label's values make its ID (custom signals too); an ID with another number of pieces than the list's is refused, by `state bind`, the plan and apply, and a removal of such a kind reads its table first and is sent only for an entry the table lists; a create sends every part of the identifier, `""` for an empty one, and every call and the list say `entryFormat: Legacy`; a replacement removes the old entry only once the table lists the new and the old as two rows; a create with no part of the identifier is a skip; a table is a `uuid`, a new general type kept in lower case; one table that cannot be listed holds only its own entries. Not run live; not read by another reviewer.

**The twenty-first reading** (received by 16:52 on 2026-12-03), of round 23 (`025e16c`) alone, by a fourteenth Claude Opus agent new to the code. It ran the twentieth reading's repros against round 23 (each harmful behaviour gone) and found, each reproduced but the third (which only shows the create is sent):

| # | Finding |
|---|---|
| 1 | **A regression in custom signals:** a second environment's import no longer matches the shared labels (their values make the first environment's ID), so the signal found there gets a new label, the shared label stays unbound, and that environment's apply sends a create to the first environment's configuration. |
| 2 | In a second environment, an entry can be bound to the first environment's table (inherited from the shared section), and once that environment gets its own table, its apply replaces each entry, deleting it from the first environment's table. Present since `5c1559f`. |
| 3 | A create whose key differs only in case from a listed entry is sent; if Roblox matches keys without case, it overwrites that entry. |
| 4 | Import does not put the project's table in lower case, so a table written in capitals is listed apart from state's, and every entry can be bound under two labels. |
| 5 | A replacement left half done (the new entry not yet listed) is never finished, and its advice goes in a circle. |
| 6 | A removal's read lists every page of its table, not "one request" as the decision row says. |

Its judgement: `localizationEntries` **fit for a supervised live run on the sandbox** (one environment, a throwaway table in small letters, a hand-written project); **not yet for unattended use** (findings 3 and 4, and 2 in a project with two environments); **the engine fit for everything else, except** a second environment's import of custom signals at this commit. All six are in round 24.

Round 24, committed at 17:59 after the gate (3,773 tests), fixed all six, each with a test seen to fail first where the code it tests existed: an additional import matches a shared label whose values make the found item's ID once the item's own place (its table, its configuration) is put in, so a second environment's import of custom signals plans no change again; an entry in a table an earlier environment names is held for every action, and import lists no such table; a create whose key differs only in case from a listed entry is held until a live run shows how Roblox compares keys; the project's table is put in lower case wherever it is gathered; a replacement left half done records the old entry as `<address>~old`, which the next plan removes once the table lists the new entry; removals in one table share one listing. Not read by a reviewer; not run live.

**The twenty-second reading** (received by 18:58 on 2026-12-03), of rounds 24 and 25 (`45a188c`, `118544e`), by a fifteenth Claude Opus agent new to the code. The twenty-first reading's seven repros are all closed. It found, each reproduced:

| # | Finding |
|---|---|
| 1 | A replacement whose create Roblox answers with a listed failure (a refused translation) still deletes the old entry, with its translations; before round 25 the old entry stood. |
| 2 | The owner of a table shared by two environments is the first in file order, so with `staging` above `production` (the guide's own layout) staging can bind, and later delete, production's entries, and production is told to move. |
| 3 | An additional import takes a label by substituting the found item's place before a label that matches exactly, crosses two labels of one name in two configurations, and also applies to a re-import of the first environment. |
| 4 | Two creates in one plan whose keys differ only in case are both sent. |
| 5 | A `~old` record whose label was renamed or unbound is removed at once, before the new entry is listed. |
| 6 | A record can take a label the project uses, and a project label ending in `~old` is taken for a record. |
| 7 | Misleading text: `docs/13` still says the live findings are not in the code; finding 1's and 2's messages. |

Its judgement: `localizationEntries` **not fit for unattended use** (finding 1 in one environment; 2 and 3 in several); **the engine fit for every other kind except custom signals in a project with more than one environment** (finding 3); **these commits not to go into a release as they stand**. All, with the second live run's two items, are in round 26.

Round 26, committed at 19:40 after the gate (3,813 tests; 75 verified), fixed all of them, each code fix with a test seen to fail first where the code it tests existed: a replacement whose create listed a failure keeps the old entry; a table that two environments resolve is held in both, whatever their order; an additional import takes an exact match first, substitutes only for a label whose place this environment does not list, and gives a new label when more than one could take an item; two creates that differ only in case are both held; `~` is reserved in labels, and a leftover record carries the new entry's ID and waits for it; an entry's translation deletions go in a call of their own after its other changes (`delete-in`); `translations` is verified. Not run live since; not read by a reviewer.

**The twenty-third reading** (received by 20:00 on 2026-12-03), of round 26 (`8cd53d8`) alone, by a sixteenth Claude Opus agent new to the code. The twenty-first and twenty-second readings' repros are all closed, and it found no regression in older kinds. It found, each reproduced but the fifth:

| # | Finding |
|---|---|
| 1 | When an import cannot decide, or a shared custom signal has no override, a second environment's apply creates the signal in the first environment's scoring configuration and binds its ID: nothing holds a call into a configuration this environment's list does not return. Partly so since 0.2.0. |
| 2 | A record kept because a replacement's create listed a failure is removed on the next run, as soon as the table lists the new entry, though the new entry still lacks what Roblox refused. |
| 3 | After `state mv`, a held record's first way out names the old label, and following it deletes the entry it means to keep. |
| 4 | The `~` refusal does not say to rename with `rollout state mv`. |
| 5 | Other environments' tables are worked out under this run's fragment variables, which can hold every entry in every environment (nothing is sent). |

Its judgement: **`dev` not to be released as it stands** (findings 1 to 3, each small); `localizationEntries` fit for unattended creates, updates and removals in one environment, not for replacements until finding 2 is fixed; the engine fit for everything else **except custom signals in a project with more than one environment** (finding 1). All five are in round 27.

Round 27, committed at 20:31 after the gate (3,834 tests), fixed all five, each code fix with a test seen to fail first where the code it tests existed: a create, update, replacement or removal of a kind in groups (custom signals) whose group this environment's list does not return is held, with the override to give; a record kept because a replacement's create listed a failure (`~refused`) waits until the new entry holds what the project sets; a hold's first way out names the label state binds to the new entry; the `~` refusal gives the `rollout state mv` that renames safely; other environments' tables are worked out only from what no variable chooses, with a note for what cannot be told. Not run live.

**The twenty-fourth reading** (received by 20:50 on 2026-12-03), of round 27 (`49c0e20`) alone, by a seventeenth Claude Opus agent new to the code. All twenty repros of the three readings before it are closed, and it found no regression in a project with one environment and no fragments. It found, each reproduced:

| # | Finding |
|---|---|
| 1 | A `~refused` record is removed whenever any planned resource with the new entry's ID has no change, and a skipped or held label counts, so in some runs (a key changed twice with a translation refused both times, or a key reverted) the old entry is deleted while the label's change is still refused. |
| 2 | A table every environment reads through a fragment a variable chooses (with a default no run sets) is held in none of them, so a second environment can bind and later delete the first's entries; a note is printed on every such run. |
| 3 | The group hold's advice is wrong for a removal and for a label state already binds to another environment's signal: the way out is `rollout state unbind`, which it does not name. |
| 4 | A `~refused` record whose new entry a later replacement removed waits forever (nothing lost). |

Its judgement: **release `dev` as 0.3.0 once finding 1 is fixed, with a test**; custom signals fit for unattended use in one environment and in several (each shared label given its own `scoringConfiguration` as an override, or bound); localization entries fit for creates, updates and removals, and for replacements once finding 1 is fixed; with several environments each `table` set as an override in `rollout.yml` and the job stopping on a plan with a note. All four are in round 28.

Round 28, committed at 21:26 after the gate (3,844 tests), fixed all four, each with a test seen to fail first but one (a direct test of the group hold's advice for a bound update, which a plan cannot reach): a `~refused` record is judged by the label it was made for, as state binds it now, and removed only when that label's entry is listed and its plan has no change and no skip; a label reverted to the old entry is told to take it back; while other environments' tables cannot all be told, a removal or replacement in a section that has tables is held and import binds nothing there; the group hold names `rollout state unbind` for a binding to another environment's item.

**The twenty-fifth reading** (received by 23:26 on 2026-12-03), of homepage-thumbnail uploads (`b541d1e`) alone, by an eighteenth Claude Opus agent new to the code. It found no regression in waits, removals or replacements of other kinds. It found, each reproduced but finding 6:

| # | Finding |
|---|---|
| 1 | The upload is recorded only if the list read after it shows the new thumbnail; otherwise the next plan uploads the same image again and deletes the first, and with a list that lags every apply uploads once more. The poll's member has `assetId` to record it from. |
| 2 | A replacement deletes the old, approved thumbnail as soon as the new one is listed, even when the new one is `Rejected`. |
| 3 | A 0.3.0 project: a label still in the file is no change (not a create, as the decision row says), and a label taken out, which 0.3.0 only forgot, is now a deletion. |
| 4 | Re-import with the image already on disk records no file, so the rebound label plans a replacement (an upload and a deletion). |
| 5 | A removal whose answer has no flag for the thumbnail forgets the label without a word, though `docs/13` says the next plan would notice. |
| 6 | The decision row says a removal of a thumbnail the active configuration shows is warned of; nothing reads it. |

Its judgement: **fit for a supervised live run on the sandbox** (everything harmful shows in the plan first), **not for unattended use** until findings 1, 2 and 5 are fixed; the engine still fit for everything else. All six are in round 29.

Round 29, committed at 00:00 on 2026-12-04 after the gate (3,901 tests), fixed all six, each code fix with a test seen to fail first: the upload is recorded from the poll's `assetId` (`identity`), so no list read decides it; a replacement removes the old thumbnail only once the list shows the new one `Approved` (`approved-when`), and otherwise keeps it as a `~old` record (now general) that a later plan removes once the label's thumbnail is approved, or holds while it is not; a removal answer with no flag, or no body, is warned of and read against the list as `false` is; import that finds a file at its path with no record downloads Roblox's bytes and records the file only if they are the same; a removal of a thumbnail the active configuration shows is warned of at plan and apply (`warn-when`); the decision rows, the contract (`replace-after-listed` refused with `remove: none` or `id: label`) and `image` marked `verified` (the live run above).

**The twenty-sixth reading** (received by 00:16 on 2026-12-04), of both commits (`b541d1e` and round 29, `959091f`), by a nineteenth Claude Opus agent new to the code. Findings 1, 2 and 5 of the reading before it are closed, 4 and 6 only in part; it found no regression in older kinds. It found, each reproduced:

| # | Finding |
|---|---|
| 1 | A replacement answered with the old ID records the old item as `~old` while the label binds it too; the next plan deletes the label's own thumbnail. |
| 2 | The upload is recorded from the poll's `assetId`, which nothing compares with the list's. **Settled by the live run after round 29**: the plan straight after the upload had no changes, so the two are the same. |
| 3 | Re-import names thumbnails by their place in the list; with the order changed, both are planned as replacements. |
| 4 | A renamed label is uploaded again after state is lost and re-imported. |
| 5 | Settling a started upload with `rollout state bind`, as the plan says, leads to a second upload and a deletion (a rebind clears file records); `bind --force` for a replacement leaves the old thumbnail unmanaged. |
| 6 | A replacement deletes a thumbnail the active configuration shows with no warning. |
| 7 | A replacement whose deletion of the old thumbnail fails (`false`, no flag, 5xx) loses track of it. |
| 8 | A `~old` record waits for ever once its label is taken out of the project, and the old thumbnail stays. |
| 9 | No guard for a record whose label is bound to the old thumbnail again. |
| 10 | A 404 to the delete forgets the label without reading the list. |

And five passages of the documents that say more than the code does. Its judgement: **fit for a supervised run on the sandbox; not for unattended use** (findings 1, 2, 7 and 8, and every documented recovery uploads again); the engine still fit for everything else. All but finding 2 are in round 30.

Round 30, committed at 00:45 on 2026-12-04 after the gate (3,927 tests), fixed findings 1 and 3 to 10, each behaviour with a test seen to fail first (regression guards and new output excepted, as its report names): a replacement answered with the old ID binds it and removes nothing, and no `~old` record is made or removed for an item another label binds; re-import matches a found item to the project label whose file has the same bytes before naming it by its place; a started create keeps the hashes of the files it sent and, for a replacement, the old ID, so `rollout state bind` carries the file record over (no second upload) and keeps the old item as a record; `warn-when` covers a replacement's deletion; a replacement whose old deletion fails keeps it as a record; a record whose label is gone is removed, one whose label is bound to the old item again is held; a 404 to the delete is read against the list. `docs/06` names the started create's new keys.

**The twenty-seventh reading** (received by 01:03 on 2026-12-04), of the three commits to round 30 (`212fa23`), by a twentieth Claude Opus agent new to the code, told of the live run's re-encoded image. Findings 1, 3, 6, 7 and 8 of the reading before it are closed, 4 and 5 only through `rollout state bind`, 5 and 10's re-import parts not for an image the person supplied. It found, each reproduced:

| # | Finding |
|---|---|
| 1 | After state is lost, re-import never matches a thumbnail to the project's image (Roblox re-encodes it), so the next apply uploads every thumbnail again; the guide's adoption recipe (import, `state mv`, point `image` at the file) replaces the adopted thumbnail. |
| 2 | A record whose label is in the project but bound to nothing has its old thumbnail deleted in the same apply that uploads the label's new one, even when that upload is refused; a record can wait for ever with a plan that says no changes. |
| 3 | Both ways out the plan gives for a held record (`state bind` back, `state unbind`) upload the image again and delete a thumbnail: a rebind drops the file record. |
| 4 | Older kinds: a `state bind` after a lost create answer now records the file as `unread`, and the plan never compares it again, so a change in Creator Hub goes unseen. |

It also found that rollout 0.3.0 reads state written by this code but loses a started create's `files` and `replaces` when it saves, and takes an `unread` file record for a file changed on Roblox (a second upload for passes, products, badges and assets). Its judgement: **fit for a supervised run on the sandbox; not for unattended use** (findings 1 to 3); the engine still fit for everything else. All four are in round 31; the release notes must say not to run 0.3.0 against state this version wrote.

Round 31, committed at 01:41 on 2026-12-04 after the gate (3,957 tests), fixed all four, each behaviour with a test seen to fail first but the guards and the new command-line output its report names: `rollout state bind … --file-is-current` adopts a thumbnail by recording the project's files as the item's (identity `unread`); import lists each project label with a file it left unbound, with the commands that adopt, and no longer promises a match by bytes for an image the person supplied; a record whose label is in the project but bound to nothing is held, and a record that needs a person is a `(held record)` note; a replacement keeps the label's old file record with its `~old` record, and binding the label back restores it and records the new item as `~dropped`, which the next plan removes; an `unread` identity is noted by the plan and replaced with the live one by the first apply that reads the item, for every kind with files.

**The twenty-eighth reading** (received by 01:59 on 2026-12-04), of the four commits to round 31 (`1619275`), by a twenty-first Claude Opus agent new to the code, told of the live adoption run. Findings 2, 3 and 4 of the reading before it are closed, and 1 is documented with its way out (`--file-is-current`). It found, each reproduced:

| # | Finding |
|---|---|
| 1 | Any `rollout import` overwrites a bound label's file record with one for its own download when the project names the file at another path, so the next plan replaces the thumbnail (an upload, then a deletion), with no note to stop an unattended job. Older than these commits; for a thumbnail it happens every time (the live run's X4). |
| 2 | A `~old` record made by `rollout state bind <label> <new> --force` from a started replacement keeps no file record, so binding the label back uploads the old image again and deletes the thumbnail the person meant to keep. |
| 3 | A `~dropped` record is removed with no check that a label is bound to its ID again, so changing one's mind deletes the label's own thumbnail. |
| 4 | Import writes a `~dropped` record into `rollout.yml` as a label, which every command then refuses. |
| 5 | Localization entries: binding a label back now also records the new entry as `~dropped`, which the next plan deletes, and the hold's advice no longer works as written. |

On 0.3.0: nothing this code writes is refused; a 0.3.0 save drops a started create's `files` and `replaces`; 0.3.0 refuses a project with a thumbnail `image`, and never deletes a thumbnail. Its judgement: **fit for a supervised run on the sandbox; not for unattended use** (findings 1 to 3); the engine fit for everything else but finding 5 and the older import fault. All five are in round 32.

Round 32, committed at 02:26 on 2026-12-04 after the gate (3,977 tests), fixed all five, each with a test seen to fail first but guards and one new interface: import leaves a bound label's file record alone when the project names its file at another path, for every kind with files (with `--overwrite-files` it writes the download and still records nothing); `state bind --force` from a started replacement copies the label's file records onto the `~old` record; a record of any kind is held while a label of the project is bound to its ID, and binding a label to the ID a `~dropped` record holds forgets that record; one test of "is this a record" (`~` in the label) everywhere, and import skips every record; binding back settles records only for kinds whose replacement waits for the list, so localization entries behave as before round 31.

**The twenty-ninth reading** (received by 02:44 on 2026-12-04), of the five commits to round 32 (`e809512`), by a twenty-second Claude Opus agent new to the code. Findings 1 to 4 of the reading before it are closed, and 5 at the command. **It found nothing by which an apply alone deletes the wrong thumbnail or uploads twice.** It found:

| # | Finding |
|---|---|
| 1 | Import during a started replacement binds the new thumbnail under a label of its own (only an unbound started create holds the section); following the advice then deletes both thumbnails, or uploads again. Its warning still says the old one stays unmanaged. Reproduced. |
| 2 | State written by this code is read by 0.3.0 without refusal but misread: an `unread` file record is taken for a file changed on Roblox (an upload, for every kind with files), and a 0.3.0 save drops a started create's `files` and `replaces`. Traced. |
| 3 | A replacement whose new thumbnail is `Rejected`, or no longer listed, keeps its record held for ever with no `(held record)` note, so an unattended job goes green. Reproduced. |
| 4 | `replace-after-listed` keeps the old item with no record on a failed or blocked write, which the built-in kind cannot reach. Traced. |
| 5 | The documents disagree on whether import matches a thumbnail by its bytes (it does, when a project file holds the bytes Roblox serves); import's skip names the project's path for a record of another file. Reproduced. |

Its judgement: **fit for a supervised run on the sandbox** (no import while an upload is unsettled); **not yet for unattended use** (finding 3, and review delays and rejections not seen live); the engine still fit for everything else, not to be run by 0.3.0 against state this version wrote. All five are in round 33, finding 2 by a new state format, which 0.3.0 refuses.

Round 33, committed at 03:13 on 2026-12-04 after the gate (3,991 tests), fixed all five, each code fix with a test seen to fail first but one path its report names (a replacement of a kind with no table whose create's answer listed a failure): a started create holds its section in import when it has `replaces` or its kind's items have no ID made from the project, and its warning names the `~old` record; **state format 2**, which this version reads alongside 1 and always writes, and which 0.3.0 refuses ("state format 2 is newer than supported format 1", for the data store and the local file alike, traced in the tag's code); a record held for a `Rejected` or vanished new item is a `(held record)` note; a replacement of a `replace-after-listed` kind that keeps the old item after a failed or blocked write keeps it as a record; the documents agree with the code on import and bytes. The director judged a sixth reading not worth its cost for this kind: what is left needs lost state, a rejected image or an older rollout, and is named in the release notes.

**The thirtieth reading** (received by 04:39 on 2026-12-04), of asset history (`3ffe949`) alone, by a twenty-third Claude Opus agent new to the code. **Nothing it found sends a write or reaches a removal, replacement or forget path**, and a failed history never fails a plan, an import or `--detailed-exitcode`. It found, each reproduced but the documents:

| # | Finding |
|---|---|
| 1 | Version bindings are a snapshot from the last import: a version Roblox stops listing, or an asset the project drops, stays bound, and `rollout outputs` lists it. |
| 2 | `list.scope.of-parent` and `observed` work only together; loading accepts other combinations (a writable kind with `of-parent`, a singleton parent, `observed` with another scope) that read the wrong values or nothing. No built-in kind is affected. |
| 3 | Every plan reads every page of every bound asset's history to show five: 3 assets with 2,500 versions each made 150 calls, and import bound 7,503 addresses (691 KB of state). |
| 4 | A history with a row that has no `/path` is shown as whole ("3 in all") though one was not read. |
| 5 | A sentence of `docs/14` §8 damaged by the edit. |

Its judgement: **fit for use, unattended included**; the engine still fit for everything else; finding 2 closed before a second kind uses either extension. All five are in round 34.

Round 34, committed at 05:04 on 2026-12-04 after the gate (4,067 tests), fixed all five, each with a test seen to fail first but those its report names: import binds only the versions the plan shows (five for each asset) and unbinds the others of the kind, and those of an asset state no longer binds, when every read was complete; an observed kind reads at most `observed.pages` pages for each parent item (`assetVersion`: three, 150 versions), and a read that stops there, or skips a row, is shown as "at least N" with the reason and changes nothing in state for that asset; loading refuses `of-parent` without `observed`, `observed` with another scope, and `of-parent` under a singleton, and plan, import and `rollout check` take the values from one function; the sentence of `docs/14` repaired. Import's unbinding is confined to the observed kind's own section (the director read it).

**The thirty-first reading** (received by 05:52 on 2026-12-04), of config revision history and offset paging (`2cabedf`), by a twenty-fourth Claude Opus agent new to the code. **Nothing in the shipped definitions sends a write or reaches a removal, replacement or forget path**; apply does not read the kind, and a failing history never changes an exit code. It found, each reproduced but the documents:

| # | Finding |
|---|---|
| 1 | The offset stop rule calls a list whole at any page shorter than the size asked for, so a server that caps the page size silently is a whole list: a wrong count here, and for a written kind that took the form, a removal "already gone" with the item still on Roblox, or a removal "confirmed". |
| 2 | An observed kind's list operation need not be a GET: a project patch that points it at a write sends that write on every plan. |
| 3 | With digit-only revision IDs, labels are the next free number, and a label released by import is later given to a different revision; `rollout outputs` hands it on. |
| 4 | A missing or null `revisions` field is reported as a whole "none", and import then lets go of that config's bindings. |
| 5 | Two stale sentences: `docs/14` order row 9 ("every version bound by import") and the page-limit reason printed for a list that asks for an order. |

Its judgement: **fit for use, unattended included**, its faults in what it reports and what state keeps of its own bindings; the engine still fit for everything else, but the offset form not to be given to a written kind until finding 1 is fixed. The director's probe (below, under the live run) showed finding 1 is worse on this list than a cap: `Skip` does not page at all. All five are in round 35.

Round 35, committed at 06:32 on 2026-12-04 after the gate (4,168 tests), fixed all five and acted on the probe, each with a test seen to fail first but those its report names: a list may be **one page** (`list.page: { size }`), and a page as long as the size asked for is "at least N"; config revisions read one page of 100 and send neither `Skip` nor `SortOrder`; the **offset form needs a `total`** and is whole only when the rows read reach it (an empty or short page before it, a page with nothing new, a total that changes or is damaged: not whole), refused at loading without one; **a patch file** (`overlays/config-revision-skip-does-not-page.yml`) takes `Skip` out of the revision list, so the contract refuses a definition that sends it; an observed kind's list must be a GET, at loading after patches and in the contract; **labels from several fields**, so a revision is `inExperienceConfig3`; a missing or null list field is never a whole "none", and import changes nothing for it (asset history too); the two sentences repaired. The worker also registered the patch in `crates/rollout-overlay/src/lib.rs`'s built-in list, outside its brief and needed. A config with 100 revisions or more is "at least", so import binds none of its revisions.

**The thirty-second reading** (received by 06:52 on 2026-12-04), of rounds 34 and 35 together before 0.5.0, by a twenty-fifth Claude Opus agent new to the code. It found import's unbinding confined to the observed kind's own section, older kinds' labels unchanged, state compatible with 0.4.0 both ways, and no regression; and, each reproduced:

| # | Finding |
|---|---|
| 1 | The plan does not see that a one-page or offset read was not whole (`list_items_noted` keeps neither `complete` nor the shortfalls), so a written kind given either form by a project patch plans a create for an item past the page, and apply sends it. A regression of round 35 for the offset form (before it, such a list failed); no built-in written kind uses either form. |
| 2 | Once a config has 100 revisions or more, or any read is not whole, import unbinds nothing of the kind: state keeps old revisions, and those of a config it no longer binds, while plan shows others; `rollout outputs` lists the old ones. The guide says otherwise. |
| 3 | Every plan reads every observed kind, with no way to skip it: one call per config, up to three per asset, against limits of 100 a minute. |

Its judgement: **0.5.0 can be released, unattended use included, for the definitions it ships**; finding 1 cheap to close and best closed before the tag, and at the latest before a written kind takes either form. Findings 1 and 2 are in round 36; finding 3 is left as a known limit.

Round 36, committed at 07:11 on 2026-12-04 after the gate (4,175 tests), fixed both, each with a test seen to fail first but the controls and the new key's parsing: **the plan treats a list read in part as a gap** (a full single page, an offset list not proven against its total, a page bound), so a create the list does not show is held as "could not tell whether … exists" and apply sends nothing; and a new key, **`observed.newest-first`** (on `configRevision` only, from the probe), lets a read that stopped only at a full page still bind the newest five and count as known, so import lets go of every other revision, those of a config state no longer binds included. Asset history, whose order is not documented, still changes nothing in state at its page bound. The worker also corrected one sentence of `docs/14` §21 that was no longer true.

**The thirty-third reading** (received by 09:17 on 2026-12-04), of draft experiments (`df17b07`), by a twenty-sixth Claude Opus agent new to the code, given the live record. **It found no path that writes to an experiment that is not a draft**: the guard is read in the plan and again in apply before each update and removal. It found, each reproduced but the last:

| # | Finding |
|---|---|
| 1 | The guard reads only `state`, so a draft whose start is in flight (`operationalStatus` STARTING or SCHEDULING, which the spec gives) is still patched or discarded. |
| 2 | A removal whose read answers 404 is planned on every run and held by every apply (the plan lets a 404 through; apply's guard reads it as unknown), so `--detailed-exitcode` says 2 for ever and nothing is forgotten. |
| 3 | A discard that finishes after the run (a wait that timed out, a lost lock) leaves the label bound to a Deleted record for ever: every later removal and edit is held, and nothing tells a CI job; the documented "the next run asks again" is false. |
| 4 | The whole PATCH carries the plan's values for fields the project leaves out, not the fresh ones apply has just read, so a change made in the Creator Hub while apply waits at its prompt is put back. |
| 5 | A held edit or removal is no action: `plan --detailed-exitcode` and `apply` both exit 0, so an unattended run never sees it. |
| 6 | The guide's example breaks three of the live rules, and the exposure doubt says the spec gives no range where it gives 0 to 100. |

Its judgement: the guard does what it promises, and the engine stays fit for every other kind; **the kind is not yet fit for unattended use or release**, by the two live faults and findings 2 and 3; every fix small. Finding 6 went to round 37; findings 1 to 5 are round 38.

Round 37, committed at 09:51 on 2026-12-04 after the gate (4,242 tests), fixed what the live run found, each with a test seen to fail first but those its report names: **a create whose operation Roblox says failed leaves no mark** (every kind that waits on create), so the next plan offers it again; a `json` property may say which empty values Roblox adds (**`unset-is`**), set on the variants, so the read-back is no change; **a rule a value must meet** (`check`: the first character, the characters allowed, a length, a range), checked at plan time with nothing sent, on the name and the duration from Roblox's messages and on the exposure from the spec's 0 to 100; the baseline and config-key rules in words; eight properties marked `verified` from the live round trip; a patch file takes `EXPERIMENT_STATE_DELETED` out of the list's `stateFilters`; the guide's example as it ran live.

Round 38, committed at 10:29 on 2026-12-04 after the gate (4,262 tests), fixed the thirty-third reading's findings 1 to 5, each with a test seen to fail first but those its report names: **`only-when` may hold several conditions**, each with one or more values and whether an unset value passes, and `experiment` now writes only a draft whose new read-only `operationalStatus` is ready or unset; **`gone-when`** says a read value means the item is gone (`state: deleted`), and a gone item, or one whose read answers 404, is forgotten by a removal with no call, while a label the project still names is skipped with a note that says how to make it again; **the whole PATCH carries the values the guard read just before it**, a kind with no such read unchanged and its window a known limit of `whole`; **a held write is a note** (`(held write)`), so the example deploy job stops on it, and an item the project asks nothing of is no such note.

**The thirty-fourth reading** (received by 10:43 on 2026-12-04), of rounds 37 and 38 together before 0.6.0, by a twenty-seventh Claude Opus agent new to the code. It found nothing that writes to, starts or discards an experiment that is not a draft, the cleared create mark never retrying a POST, `unset-is` never hiding a member the project names, and no regression in any other kind; and, each reproduced:

| # | Finding |
|---|---|
| 1 | The whole PATCH refreshes only the fields the plan saw set: a field the project leaves out that was unset at plan time and set in the Creator Hub before the call (a description, a targeting rule) is left out of the full replacement, so it is cleared. |
| 2 | (Needs a project patch.) The 404 rule ignores `not-found-is-not-gone`: an ad campaign given a guard by a patch would be forgotten with no cancel while it may still spend. |
| 3 | `check` is judged on every value, even one rollout will never send: an imported running experiment whose name breaks the rule stops every plan of the project. |
| 4 | A draft rollout made and then started reads back with the `variantId`s Roblox assigns, so its variants differ, the change is held, and the hold is a note that stops every unattended deploy; the guide says the opposite. From the spec's wording, not seen live. |

Its judgement: **not yet releasable as 0.6.0** for findings 4 and 1; with both fixed and tested, and 2 closed, it could ship. All four are in round 39, with the forget warning's empty property name.

Round 39, committed at 11:09 on 2026-12-04 after the gate (4,281 tests), fixed all four and the warning, each with a test seen to fail first but those its report names: **the whole PATCH carries every field the fresh read shows**, set at plan time or not, and holds the update for one it cannot read; a `json` property may name **members Roblox assigns** (`assigned`), set on both variant lists for `variantMeta/variantId`, so a started experiment the project leaves as it is is no change and no note, while one the project edits is still a held write; **a 404 is gone only where the removal does not say `not-found-is-not-gone`**; **`check` judges only a value that will be sent**, and import says when it writes one the rule refuses; the forget warning has no empty property.

### First live writes on 2026-12-01

With the owner's go-ahead, given the same day. Run by the director through the real binary, built from the commit the reviewer judged fit for it (`27dedcf`, with only documents after it), against the sandbox experience alone, one step at a time with a plan read before each apply. State was kept in a data store in the sandbox throughout. The steps are those of `docs/15-first-live-writes.md`. Steps 16 to 18 were run on a binary built from `6e7dcfa`, which reads with the cookie when the key is refused. Step 20 (a translator) was run later the same day, once the owner had named a second account; it is recorded further down. Step 21 (a plugin) has not been run: it needs the ID of a plugin the test account owns.

Two fixes were made in the middle of the run as patch files inside the test project, with `rollout patch check` showing each as active: the project's own patching, used for what it is for.

| Step | What was run | Result |
|---|---|---|
| 1 | `rollout state push`, then `state show` and a plan from a project with `state: datastore` | **Passed.** The first write rollout ever made. State was created in the data store, read back, and a plan made from it showed no changes. `state unbind` and `state bind` later saved through the lock and the conditional write, and the serial rose with each save. |
| 2 | The `vr` device flag taken off the experience and put back | **Passed.** The Cloud v2 update and its field mask work; each apply was confirmed by its read-back and a plan with no changes. |
| 3 | A Twitch link added with a title and an address; then only the title changed; then the link unset | **Partly.** Adding and changing work. Two things did not: see below. |
| 4 | The genre changed and changed back; then an avatar setting | **Passed.** The cookie-only legacy update works, with its CSRF handshake. Roblox accepts the names: the document, which types these as numbers, is wrong for the write as for the read. |
| 5 | A place's maximum players (API key) and whether it may be copied (cookie) | **Passed for both routes.** The maximum went through the Cloud v2 place update; the reserved slots went through the legacy place update when it was put back. Allowing copies was refused by Roblox for the test account: `You are ineligible to unlock this place for copying`, which is a rule about the account. |
| 6 | The place file published unchanged, with `--publish` | **Passed.** Without the flag the file was skipped with `needs --publish`. With it, the place went from version 4 to 5, the version returned was the one read back, and it was recorded as the file's identity. |
| 7 | A game pass created with a name, a description, a price and an icon; its price and icon changed; then removed from the project | **Passed.** The create with its form and file, the update, and the removal, which took it off sale and dropped it from state. The pass is left on the sandbox, off sale. |
| 8 | A developer product, the same | **Passed.** Created, repriced, taken off sale on removal. A later `rollout import` found the pass and the product again and its plan was clean. |
| 9 | A badge, with `--allow-purchases` and an expected cost of 0 | **Passed.** Without the flag the create was skipped with `creating this can cost Robux; pass --allow-purchases`. With it the badge was created at no cost, its description and icon were changed (the second icon goes through its own call), and removal disabled it. A disabled badge is not in Roblox's list, so import does not find it again. |
| 10 | A notification string: created, changed, removed | **Passed.** Removal archives it, and the list no longer has it. |
| 11 | An event: created, changed, removed | **Passed**, with the finding about times below. |
| 12 | A matchmaking player attribute and a scoring configuration: created, changed, removed | **Partly.** Both creates and both removals work. Both updates were refused: see below. |
| 13 | An image uploaded as an asset with an expected price of 0, renamed, archived, restored, archived | **Passed, after a fix.** The upload and the wait for Roblox's operation worked, and the asset exists. Reading it back did not: see below. With that put right, the rename, the archive and the restore each worked. The asset is left archived. |
| 14 | A config: one entry published to the in-experience repository, changed, removed | **Passed, after a fix.** The first publish to a repository that had never had one works, as the same two calls as any other. The draft is overwritten and then published with the hash the overwrite returned. |
| 15 | `rollout check --project`, with one of each kind now present | **Passed.** Places, passes, products, assets and configs each read with no field missing. |
| 16 | The experience's icon uploaded through the per-language call, for the source language | **Refused, as the document says.** `HTTP 400: You can't update translations for source language`. The pinned spec has no other upload for the source language's icon, so rollout has no documented way to set it. |
| 17 | A thumbnail for the source language: uploaded, given alt text, ordered, deleted, through the per-language calls | **Each refused, as the document says**: the upload, the alt text and the order with `You can't update translations for source language`, the delete with `You can't delete translations for source language`. The document's other upload, `POST publish/v1/games/{gameId}/thumbnail/image`, tried through a patch file in the test project, **was accepted**: see below. One thumbnail is left on the sandbox, which rollout cannot remove. |
| 18 | Spanish added as a supported language; the experience's name and description translated into it; the name changed; the translation removed from the project; the language removed | **Passed, with one defect.** The language was added and removed, the translation was written as a list of two entries in separate calls, and changing the name alone kept the description. Removing the translation blanked both on Roblox, but rollout reported it as updated and kept it in state: see below. |
| 19 | A custom dashboard with a minimal document | **Not verified.** Roblox refused the director's hand-written document: `Dashboard validation failed`. The call, its refusal and the clearing of the pending create all behaved. A real document, made in Creator Hub and imported, is needed to go further. |

What the live API contradicted or added:

| Finding | Consequence |
|---|---|
| Roblox rewrites a social link's address: `https://www.twitch.tv/roblox` was stored as `https://twitch.tv/roblox`. | The write is reported as unconfirmed with "the live value did not change", which is not what happened, and the plan offers the same change on every run until the project is written the way Roblox stores it. To fix: say what Roblox stored. |
| A social link cannot be unset by writing nulls for its title and address: `HTTP 400: twitchSocialLink uri must be between 1 and 256 characters`. | rollout cannot yet remove a social link. The sandbox still has the test link. To fix: unset the whole link, not its two parts. |
| Changing a place's maximum players changed its reserved slots on Roblox. | The next plan saw it and put it back. Worth a `caution`. |
| The genre and the avatar settings are written as names. | Five of the nine doubts are settled, in rollout's favour. |
| `rollout state history`, against the data store, lists one revision and shows its serial as 0, after several saves. | The history of state kept in Roblox is not read correctly yet. To investigate with read-only calls. |
| Roblox returns an event's times as `2026-12-20T18:00:00+00:00` where the project wrote `...Z`. | The same instant, compared as text: reported as unconfirmed and offered again on every plan, until the project uses Roblox's form. To fix: compare times as times. |
| A matchmaking update that names only what changed is refused: the scoring configuration's with `Name cannot be null or whitespace`, the player attribute's with a 500. | These updates are not partial. To fix: mark their targets as replacing everything they write, so every property is sent each time. |
| With `readMask` on the read of an asset, Roblox returns only the fields the mask names; without it, every field. The document's summary reads the other way, and the director had added the mask from that summary the same morning. | Fixed live with a patch file inside the test project, then in the built-in definition. A change taken from the document's words alone was wrong, and only a live call showed it. |
| A published config with no conditional rules returns `conditionalRules` as null. | An empty set of rules and an empty order must mean the same as none. Fixed live with a patch file in the test project; to be made the built-in behaviour. |
| The first publish to a config repository that answers 404 is accepted. | Settles the doubt recorded on 2026-12-01. |
| A badge can be created free while the daily quota lasts, with an expected cost of 0. | The purchase guard and the fixed cost behave as intended. |
| The upload that takes no language accepts a thumbnail for the source language. The document gives it no request body; the form field `request.files`, the name Mantle sent, was accepted. Its response's `targetId` is **not** the ID the thumbnail then has in the per-language list (`mediaAssetId`). | rollout cannot tell which listed thumbnail it just uploaded from the response alone: it would have to compare the list before and after. Until that is built, and with no documented way to order, describe or delete a source-language thumbnail, the `thumbnail` kind can read and import but not write. Its doubts stand, now as facts. |
| The uploaded thumbnail appeared in the per-language list at once, as `Approved`, with an empty alt text. `GET games/v2/games/{universeId}/media` did not list it a minute later. | The per-language list is the right read for thumbnails. |
| Roblox accepts an empty name and an empty description for a translation, and a language with neither has no row in the list of names and descriptions. A supported language with nothing translated has no row either. | Blanking is how a translation is removed, as designed. But the engine took the missing row as an unconfirmed write, called the removal `updated`, kept the address in state, and offered the removal again on the next plan. `rollout state unbind` settled it. To fix: after a removal made by setting values, an item that is gone from its list is removed. |
| Adding and removing a supported language, and writing a translation, each went through with the cookie. Reads the key is refused for were retried with the cookie and said so, once for each operation. | The cookie fallback works live. Twelve localization reads and their writes need the cookie; the README must show 🍪 for them. |
| A plan that removes the last thumbnail prints an order change of `(none) → (none)`. | Noise. To fix: no order entry when both sequences are empty. |
| Roblox's catalog of the scopes a key can be given (a public read) has 99 entries and none named `universe.localization`, the scope the document asks for on twelve localization reads and six writes. | No key can make those calls. They need the cookie; see "Prefer the API key" in `docs/11-decisions.md`. |

### The fixed steps run again on 2026-12-01

Between 15:25 and 15:29, with a binary built from `8fd548f`, which has the fixes the first run led to. Same sandbox, same procedure.

| Step | What was run | Result |
|---|---|---|
| 3 | The Twitch link unset, by giving its title and address as null | **Passed.** The link is sent as one null field and Roblox removes it. The sandbox no longer has the link. |
| 3 | The link written again as `https://www.twitch.tv/roblox`, then unset | **Passed.** The report now reads `Roblox stored "https://twitch.tv/roblox", not what was written; put that in rollout.yml to settle it`. |
| 11 | An event with its times written as `...Z`; its end moved by half an hour, written as `14:30:00-05:00`; then removed | **Passed.** The plan after the create has no changes: Roblox's `+00:00` is the same instant. A time written with another offset is written and confirmed. |
| 12 | A matchmaking attribute and a scoring configuration created, one value changed in each | **Creates passed. The updates were skipped by the plan**, which asked the project to set properties the items do not have. See below. Both items were then removed. |
| | `rollout patch check` with the two patch files made during the first run still in the test project | Each is reported `stale - changes no definition; it can be deleted`, now that the built-in files carry the same fix. The life of a project patch, start to finish. |
| | `rollout state history` | Three revisions, one for each hour in which state was saved, each with `serial ?` and the note that Roblox keeps fewer revisions than there are saves. |
| | Two `rollout apply` runs of the same change started at the same moment (15:34), then three | **The lock held.** Each time exactly one run applied the change. Every other was refused before it sent anything: `another apply holds the lock on sandbox (owner ..., expires ...)`, exit 1. The lock was gone afterwards and the next plan had no changes. This is the first collision the data store's conditional write has met. |
| | A lock left by a run that died (15:40). Killing a real apply at the right moment was tried eleven times and never caught it holding the lock, so the lock entry was written by hand, as a dead run would leave it: first good for ten more minutes, then already expired | **Passed.** With the unexpired lock: `rollout apply` was refused before sending anything; `rollout state unlock` refused too, saying to pass `--force` if the run is really dead; `--force` removed it; the apply then went through. With the expired lock: the next apply that had something to write took it over without being asked, applied, and left no lock behind. An apply with nothing to write does not take the lock, so it leaves an expired one where it is. Two rough edges: the refusal tells the user to run `state unlock` without mentioning `--force`, and it adds "Some changes may have been made before this error" when nothing had been sent. |
| | `rollout state rollback` to the oldest of three revisions (15:35), then to the middle one, whose bindings were those of the state before | **Passed, with a finding.** Each rollback showed the bindings it would add or drop, wrote the old revision back as a new one with the serial raised, and changed nothing on Roblox. Afterwards the bindings equalled a copy taken beforehand, and the plan had no changes. **But the revision from before the first rollback was gone from the history**: the rollback's own save, made in the same hour, took its place. With state in a data store a rollback cannot always be undone from history. Take `rollout state show --json` first. To fix: have `rollback` keep that copy itself. |
| | A plan, with the patch file that takes the API key out of the localization operations | No warning about a refused key: those reads go to the cookie directly. |

What the matchmaking updates need, found by making the calls by hand with `rollout api call` on the two test items:

| Call | Answer |
|---|---|
| Player attribute, with its ID and the whole default value | 500 |
| The same, with the whole value location added | 200, and the value changed |
| Scoring configuration, with its ID, name and weights | `400: CustomSignalWeights cannot be null. (Parameter 'CustomSignalWeights')` |
| The same, with `"customSignalWeights": {}` and only one of its two weights | 200. Read back, **the weight left out was gone**, and the field comes back as `customSignals: {}` |

So both updates replace the whole item, and the scoring configuration's needs a field the definition did not have. Marking the targets `whole` was right, but the rule that went with it was not: it demanded that the project set every property the target writes, including ones the item does not have and alternatives that cannot all be set. The rule is being changed so that a property the project does not set is sent with its live value, or left out when the item does not have it.

### After round 6, on 2026-12-01

Between 15:51 and 15:53, with a binary built from `fa1163b`.

| What was run | Result |
|---|---|
| A matchmaking attribute and a scoring configuration created, then one value changed in each | **Passed.** The plan showed each change and what would be sent with it; both updates were accepted and the next plan had no changes. These are the first matchmaking updates rollout has made. |
| The scoring configuration with only one of its two weights in the project, and that one changed | **Passed.** The weight the project does not set was sent with its live value and was still there afterwards, read back by an import into a throwaway project. Before the fix an update would have cleared it. |
| Spanish added with a translated name and description in one apply; the translation taken out of the project; the language taken out | **Passed.** The translation is reported `removed`, state forgets it, and the next plan has no changes. No `state unbind` was needed. |
| A server attribute created, its constant changed, removed (16:07). Not one of the listed steps: the same calls as a player attribute, in the sandbox, free and removable | **Passed.** The first server-attribute writes. Its unset alternatives, like a player attribute's, read back as explicit nulls. |
| A second apply started 0.6, 1.0, 1.4 and 1.8 seconds behind a first | The first three were refused by the lock; the fourth planned after the first had finished and found nothing to do. The window in which an older plan meets a released lock was not hit. The serial of state rose by one with each apply, though each changed only a setting: the save before the first write is made. |

### A secret, on 2026-12-01

**The sealing, checked against LibSodium itself** (16:18), before anything was sent. Two boxes sealed by rollout's own function to a test key were opened with PyNaCl, LibSodium's Python binding: the right text each time, and 48 bytes longer than it. A box sealed by PyNaCl is opened by a test in `crates/rollout-engine/src/seal.rs`, with the public key LibSodium derives for the same secret key.

**The live run** (16:23 to 16:25), with a binary built from `005058a`. Not one of the listed steps of `docs/15`: it could not be, until rollout could seal a value. A test value, not a real secret, in an environment variable.

| What was run | Result |
|---|---|
| A plan with the variable not set, then set | The first skips the value with `the environment variable ... is not set` and plans nothing. The second plans a create and shows `value: (sealed, from $NAME)`. |
| The secret created, with a domain | **Roblox accepted the sealed value.** The list then shows the secret with its domain and two times, and no value. Whether the value opens inside a game cannot be checked from outside one. |
| Reading it back | **Failed, in rollout's pager.** The list returns a cursor on its last page; the page after it is empty and has another cursor; rollout went on and stopped with `the page cursor ... came back twice`. A patch file in the test project, reading the first page only, got past it. Being fixed: a list can say that an empty page is its end. |
| The domain changed, alone | **Refused: `HTTP 400: Secret content required.`** The doubt recorded on it was right. A change of domain must carry the value again. Being fixed: the value is sealed from its variable and sent with it, and the plan says so. |
| The value sent again with `--rewrite` | **Passed.** Sent with its key ID alone; the domain was kept, and the secret's update time moved. |
| The secret removed from the project | **Passed.** Deleted, and gone from the list. An empty list still carries a cursor. |

### Step 20, a translator, on 2026-12-01

At 17:08, with a binary built from `005058a`, for a second account the owner named.

| What was run | Result |
|---|---|
| The account added under `translators`, by its user ID | **Passed.** The role was granted through the cookie, with the ID sent as a number. The call answers with an empty object; the list, read again, had the account as a row of type `user`, and the next plan had no changes. |
| An import into a throwaway project | Found the translator and wrote it under its user ID. |
| The account taken out of the project | **Passed.** The role was revoked, the list was empty, and the plan had no changes. |

### Step 21, a plugin, on 2026-12-01

At 17:57, with a binary built from `b32a5c5`, for a plugin the owner named.

| What was run | Result |
|---|---|
| `rollout state bind` with the plugin's ID, then an import | **Passed.** A plugin cannot be listed, so it is adopted by ID; the import read its name, description and whether comments are on from the batch read, and wrote them into the project. |
| The description changed, then changed back | **Passed.** Each went through the cookie-only update, alone, and was confirmed by its read-back and a plan with no changes. The plugin is as it was. |
| The plugin taken out of the project | The binding is forgotten; nothing on Roblox is touched. |

With this, all 21 steps of `docs/15-first-live-writes.md` have been run.

**Drift, seen by accident.** The plan made after that import offered one change that had nothing to do with the plugin: `places.start` `file: 7 → assets/places/start/file.rbxl  (changed on Roblox since the last apply)`. rollout had published the place once, as version 5, and recorded that. Something else has published it since, twice. rollout noticed, said so, and would have needed `--publish` to overwrite it; it was not applied, and the place file was taken out of the test project.

### After round 7, on 2026-12-01

Between 17:28 and 17:29, with a binary built from `b32a5c5`.

| What was run | Result |
|---|---|
| A secret created and read back, with no patch file in the test project | **Passed.** The list is read through the built-in pager, which now ends at the empty page. |
| The secret's domain changed | **Passed.** The plan shows the value going with it, as `(sealed, from $NAME)`, and the caution; with the variable not set it skips the change and says why. Roblox took the change, and the list has the new domain. |
| The secret removed | **Passed.** |
| A scoring configuration with one of its two weights in the project, and that one changed | **Passed.** The plan lists what is sent with the change, each with its value: the name, the other weight and the empty custom weights, the last two marked `(from Roblox)`, and the doubt on the custom weights. The other weight was kept. |
| `rollout state rollback` to the oldest revision, then `rollout state push --from` the file it kept | **Passed.** The rollback says where it kept the state it replaced; pushing that file back restored the binding the rollback had dropped, and the plan had no changes. |

With this, a secret has been through its whole round trip against Roblox: created, listed, its domain changed, its value sent again, deleted.

### The watcher's report on a real change, on 2026-12-01

The hourly watcher cannot run until its workflow is on the default branch. At 18:06 its own steps were run by hand, from a clean copy of the commit: Roblox's API document had changed that morning (creator-docs `b7aed4d40c`, 2026-12-01 10:11 UTC, against the pinned `47ec857d6a`), so the newer copy was downloaded and `cargo xtask spec-report` was run on the two.

| What it reported | Checked against a direct comparison of the two documents |
|---|---|
| Class `additive`; title `Spec desync: 1 added (creator-docs 47ec857 → b7aed4d)`; labels `spec-desync` and `opportunity` | |
| One operation added: `GET apis/universe-performance-raqi/v1/events/logging/universe/{universeId}/log-details` | Right. Two models were added with it. |
| None removed, none changed, 13 with text-only edits | Right. Seven operations of the homepage-thumbnail API changed in their descriptions only. Six ownership-transfer operations gained `tags` and `externalDocs`, which a cruder comparison would call structural; the watcher rightly does not. |
| "No operation or field rollout uses is affected", and the contract check passed against the new document | Right: rollout uses none of the fourteen. |

So for this change the watcher would open one issue and one pull request moving the pin. It has still not run on GitHub. Two settings of the repository, read at the same time, will matter when it does: the repository does not let Actions create pull requests (`can_approve_pull_request_reviews` is false), so the pin pull request would fail while the issue is opened; and no repository secrets are set, so the nightly live check will skip itself.

### The watcher on GitHub, on 2026-12-02

The owner merged pull request 1 at 00:06, and the hourly workflow ran from `main` for the first time at 00:48 (scheduled for 00:23; GitHub's scheduler runs late under load). Every step passed. It found the change the hand run above had found, and did what that run said it would: it opened issue 3, `Spec desync: 1 added (creator-docs 47ec857 → b7aed4d)`, labelled `spec-desync` and `opportunity`, saying that no operation or field rollout uses is affected; and, since the contract check passed against the new document, pull request 4, `Spec update: pin creator-docs b7aed4d`, which changes `spec/openapi.json` and `spec/pin.json`. Pull request 4's CI run was started by `github-actions[bot]` and waits as `action_required`: GitHub holds it until a maintainer approves it.

### After round 8, on 2026-12-01

Between 18:34 and 18:52, with binaries built from `0b449a4` (round 8) and then `69e5f8f` (the pager fix that followed).

| What was run | Result |
|---|---|
| A plan with no secrets on the sandbox | **Passed** with round 8: every page of the list is empty and carries the same cursor, and the list ends there. |
| A secret created and read back | **Failed with round 8**, with the error of the first live run: `the page cursor ... came back twice`. The list goes round, which the director had not looked for; "The seventh reading" above has the sequence. **Passed with the fix**: the plan is clean with one secret, its domain was changed and confirmed, it was removed, and an import finds none. |
| `rollout apply` while another run holds the lock (a lock written by hand, good for ten minutes) | **Passed.** Refused before Roblox was read: `another apply is running on sandbox (owner ..., until ...). Wait for it to finish and run again.`, exit 1, and no line about changes having been made. |
| `rollout plan` under the same lock | **Passed.** It warns once, `another apply is running on sandbox; this plan may be out of date before it is read`, and prints its plan. |
| `rollout state unlock --force`, then the apply | **Passed.** |

CI passed on Linux, macOS and Windows for round 8 (`0b449a4`) at 18:46.

### State in a data store by default, on 2026-12-01

At 19:26, with a binary built from `d23fa8f`.

| What was run | Result |
|---|---|
| A plan with `state: datastore` written in the project | **Passed.** The line saying where state is kept is printed; the warning that the backend had not been checked against Roblox is gone. |
| The `state` key taken out of the project, and a plan | **Passed.** State is read from the data store as before, and the plan has no changes. |
| `rollout doctor` | **Passed.** Under Credentials, after the key and the cookie: `state: ok - data store ... is readable and holds state`. |

Not run live: a project with local state and none in its data store, which is stopped with instructions. The sandbox's data store has state, and emptying it to try this was not worth the risk to the test's own record. It is covered by tests against a simulated store.

### After round 9, on 2026-12-01

Between 20:33 and 20:35, with a binary built from `d12fcec`.

| What was run | Result |
|---|---|
| The list of secrets with none, then with one, and an import with one | **Passed.** Both live sequences end, each having passed through an empty page; the import found the secret; it was removed afterwards. |
| A lock written by hand, as another run would leave it, expired 30 seconds before | **Passed.** `rollout apply` and `rollout import` both stopped before reading Roblox, naming the owner, when it expired, and when it can be taken over (a minute after); `rollout state unlock` without `--force` refused it. |
| The same, expired 70 seconds before | **Passed.** The apply took it over, applied, and left no lock behind. |

### The four new definitions, on 2026-12-01

Between 21:24 and 21:26, with a binary built from `0a5ac6f`.

| What was run | Result |
|---|---|
| `rollout import` and `rollout check`, read-only | `locales: none`, `groupEvents: none`; the new read-only properties are left out of `rollout.yml`, as read-only properties are. **One field is missing, not unset**: an asset made by a user has no `experienceId` in `creationContext.creator` (the first live upload showed the same: only `userId`). `assets.creator.experience` needs to say Roblox leaves it out. |
| A locale, `es_mx`, added | **Refused by Roblox**: `HTTP 400: A language type provided is not allowed.` That error is not among the call's documented ones. |
| The same with Spanish added as a language first | Spanish was added; the locale was refused again. **Adding Spanish added its locales by itself**: the newer list (v2) then showed `es_es` and `es_mx` as Spanish's child locales, as it shows `en_us` and `en_gb` for English. The older list, which the `locale` kind reads, shows only rows of type Language. Spanish was then removed. |

So on this evidence a locale is not something an experience adds: it comes with its language, the list the `locale` kind reads never shows one, and Roblox refuses to add one. The `locale` kind can neither see nor create anything. To be taken out, with the finding recorded where the survey and the definitions can see it.

Not run: an event hosted by a group (it needs a group the test account can host events for), and publishing an asset (the sandbox's only asset is an archived image).

### Ad campaigns, read-only, on 2026-12-01

At 23:44, with a binary built from `8ab7e04`. The test account has no ad account, so nothing could be written; what was run only read.

| What was run | Result |
|---|---|
| A plan with no ad sections in the project | No changes, and no request to the ads API: a kind the project does not name is not read. |
| An import into a throwaway project | Both kinds skipped with the reason: each list answered `403`, by key and by cookie. rollout printed Roblox's generic title, "Forbidden", where Roblox had said "No ad account is associated with this user."; fixed the same evening (`body.rs`), so the reason is now the detail Roblox gave. |

### Homepage thumbnails and personalization, read-only, on 2026-12-02

At 01:49, with a binary built from `58b9070`, an import into a throwaway project with local state (nothing written to Roblox). Both lists answered for the API key, so the key may read them: `homepageThumbnails: none` and `homepagePersonalizations: none`. The sandbox has no homepage thumbnail and no active personalization configuration, and rollout can make neither (no upload, no create), so their writes cannot be tried there, and no field was seen to mark. `creatorStoreProducts` printed `none in state`, as a kind with no list does; a product is not part of the sandbox (decision 32). A plan of the scratch project, which names none of the three, found no changes.

### The nightly check on GitHub, on 2026-12-02

The nightly workflow ran from `main` for the first time at 02:55 (scheduled for 02:47), with the API key and no cookie, since the owner removed that secret. Every step passed. Its report, uploaded as the workflow's artifact `live-check`, was downloaded and searched for the sandbox's IDs, the key and the cookie: none is in it, and the universe reads `<universe>`. The report calls the sandbox healthy, with nothing that disagrees with a definition: passes and products read in full, ten kinds with no items, and fifteen unavailable, each with its reason. Most need the cookie (the legacy experience and place settings, the localization lists, and every kind that takes the source language from a cookie-only read); assets, configs and plugins need rollout's state, which the check does not have; analytics alerts and ad campaigns were refused (403). So no `live-desync` issue was opened. It checked the code on `main` (27 kinds), which has not yet had the homepage and Creator Store kinds merged.

### Thumbnails in another language, on 2026-12-02

With a binary built from `4fbd395`, against the sandbox, one step at a time, each plan read before it was applied. The project was the scratch one with state in the sandbox's data store; the cookie was set, since no key may read the thumbnail list. The test image was a plain 768×432 PNG of two-tone squares.

| Step | When | What was planned and sent | What it showed |
|---|---|---|---|
| 0 | 10:46 | An import into a throwaway project, read only | The list answered for the cookie, grouped by language: the sandbox had no language but its source language, and no thumbnail in another. |
| 1 | 10:46 | `languages.es`: a create | Spanish added; the plan after it had no changes. |
| 2 | 10:46 | `localizedThumbnails.probe` with `language: es` and the image: the per-language upload | Created and confirmed: the upload answered with the `mediaAssetId` the list then gave the thumbnail, so the image's doubt is settled. The plan after it had no changes. |
| 3 | 10:47 | `altText: Probe`: the alt-text call, the ID sent as a number | Written and confirmed; no changes after. |
| 4 | 10:47 | The image changed: a replacement | A new upload, then the old thumbnail's delete, which took the old item's language from the list; an import after it listed one Spanish thumbnail, labelled `probe` from its alt text. No changes after. |
| 5 | 10:48 | The label taken out: the per-language delete | Removed; no changes after. |
| 6 | 10:48 | `languages.es` taken out | Spanish removed; an import after it found no other language and no thumbnail in one, as before step 1. |

So `localizedThumbnail`'s `language`, `image` and `altText` are `verified`, and the image's doubt is gone. Not tried: an empty alt text (the document lists error 19 without saying what an empty one does), two languages at once, and whether two languages can share a thumbnail ID. The source language's thumbnails stay read and import only.

### A place's scoring configuration and custom signals, on 2026-12-02

With binaries built from `4516833` and then `c007be6`, against the sandbox, one step at a time, each plan read before it was applied. State was in the sandbox's data store. The sandbox had no scoring configuration, no player attribute and no custom signal before step M1.

| Step | When | What was planned and sent | What it showed |
|---|---|---|---|
| 0 | 12:40 | A read of the assignments, and an import into a throwaway project | `placeScoringConfigurations` was `{}`: a place with no configuration is left out of the map. The built-in definition then said so (`c007be6`), and an unassigned place read as not set instead of unknown. |
| M1 | 12:50 | A player attribute (a number kept in a data store) and a scoring configuration (two built-in weights): two creates | Both made and confirmed; the configuration's create, which no longer carries `customSignalWeights`, was accepted. No changes after. |
| M2 | 12:51 | `places.start.scoringConfiguration` set to the new configuration: the assign call | Assigned and confirmed; the map's member holds the whole configuration. No changes after. |
| M3 | 12:51 | `customSignals.skill`, a player-numerical signal with weight 1: the signal's create | Made, and every field confirmed **but the weight, which Roblox stored as 0**: the create does not take the weight. |
| M4 | 12:52 | The weight's update, by the signal's PATCH | **Refused: `HTTP 400: Value cannot be null. (Parameter 'value')`.** The same PATCH sent by hand with `scoringConfigurationId` in its body was accepted, so the update needs it there; and the weight was still 0 after it, so the signal's update does not take the weight either. |
| probe | 12:52 | The configuration's PATCH by hand, with `customSignalWeights: {skill: 1}` | Accepted, and the signal's weight then read 1: **the weight is set through the configuration**, as it was before `4516833`. |
| M5 | 12:53 | The signal taken out of the project: the signal's delete | Removed; no changes after. |
| M6 | 12:53 | `places.start.scoringConfiguration: null`: the unassign call | Taken away; the map was `{}` again, and the plan after it had no changes. |

The other types' configurations of a signal come back as `null`, and its description as `""`. So a place's configuration round-trips, and a signal's create and delete do; a signal's weight belongs to the configuration, and its update must carry the configuration's ID. Both are being put right (the definitions and one small format extension), and the signal's create, update and weight will be run again. The player attribute and the scoring configuration are still on the sandbox, for that run.

### Custom signals again, on 2026-12-02

With a binary built from `44b7843`, after the weight was given back to the configuration and the signal's update made to carry the configuration's ID. Same project, same sandbox, the player attribute and scoring configuration left by the first run.

| Step | When | What was planned and sent | What it showed |
|---|---|---|---|
| S1 | 13:44 | `customSignals.skill`, a player-numerical signal with no weight: the signal's create | Made and every field confirmed; listed at weight 0. No changes after. |
| S2 | 13:44 | `customSignalWeights: {skill: 1}` under the configuration: the configuration's update, the whole configuration sent | Written and confirmed: the signal then read weight 1. No changes after. |
| S3 | 13:44 | `description: Rank` on the signal: the signal's update, with `scoringConfigurationId` in its body and no weight | Written and confirmed; the next plan had no changes, so the signal's update left the weight at 1. |
| S4 | 13:45 | The signal and its weight taken out of the project: the configuration's update with `customSignalWeights: {}`, then the signal's delete | The update was taken, but the weight it left out stayed 1 (`unconfirmed: written, but the live value did not change`): **Roblox keeps the weight of a signal the map leaves out.** The delete then removed the signal, and with it its entry; no changes after. |
| S5 | 13:45 | The scoring configuration and the player attribute taken out | Both removed; an import after it found no attribute, configuration or signal, as before the first run. |

So `scoringConfiguration.customSignalWeights` and `customSignal.description` are `verified` too (68 properties in all), and the weights' doubt now says what S4 showed: to take a weight away, set it to 0. Not tried: an entry for a signal that does not exist yet, a change of a signal's type, the other types' fields, and assigning a place a second configuration over a first.

### Custom signals by configuration and name, on 2026-12-02

With a binary built from `c3323f6` (round 18), against the sandbox, one step at a time, each plan read before it was applied. State was in the sandbox's data store, which held no matchmaking item before step L1. The two configurations are called C and R below.

| Step | When | What was planned and sent | What it showed |
|---|---|---|---|
| L1 | 16:26 | A player attribute and two scoring configurations, `casual` (C) and `ranked` (R): three creates | Made and confirmed; no changes after. |
| L2 | 16:27 | `customSignals.casualSkill` in C and `customSignals.rankedSkill` in R, both named `skill`: two creates | Each made in its own configuration and bound as `C/skill` and `R/skill`; no changes after. |
| L3 | 16:28 | `casualSkill`'s description changed, then `rankedSkill` taken out | One update, of C's `skill`, with R's left as it was; then one delete, of R's `skill`, with C's left. No changes after either. |
| L4 | 16:29 | `rankedSkill` made again; `casualSkill` taken out; `rankedSkill` unbound with `rollout state unbind` and taken out of the file, so R's `skill` was on Roblox and unmanaged; then `casualSkill` put back, unbound | **The fifteenth reading's first finding, live:** the plan was a create in C, not an update of R's `skill`, and the apply made C's `skill` and left R's as it was. |
| L5 | 16:30 | `customSignalWeights: {skill: 1}` on C and `{}` on R | The plan showed C's one entry changing (`{"skill":0} → {"skill":1}`, with the note that Roblox keeps every other entry) and R as no change, with the note `1 on Roblox not in the project; Roblox keeps them`. The apply's one update of C was confirmed; C's `skill` read weight 1 and R's 0. `plan --detailed-exitcode` then exited 0. C's map set to `{}` after it: no change, and the weight stayed 1. |
| L6 | 16:31 | `casualSkill`'s name changed to `skill2`: a replacement | The new signal made in C and the old deleted, bound as `C/skill2`; R's `skill` left as it was; no changes after. |
| L7 | 16:31 | R's `skill` bound again with `rollout state bind`, and every matchmaking item taken out: five removals | **Removed in the order of the kinds, parents first**: the player attribute's delete was refused (`HTTP 412: Component still referenced`), since the signals still used it; the two configurations were deleted, and Roblox deleted their signals with them; the signals' own removals then found them gone and were forgotten, each with a warning. The apply exited 1. A second apply removed the attribute; no changes after, and nothing of the run was left on Roblox. |

So a custom signal is matched by its configuration and its name together, and `customSignal.name` is `verified` (69 properties in all); the weights are compared and written as a merge, as round 18 says. Not tried: an entry in `customSignalWeights` for a signal that does not exist yet. Found: **removals are not ordered children first**, so removing a configuration with its signals, or an attribute and the signals that use it, in one apply leaves work for a second.

The sixteenth reading then asked two questions of Roblox, answered on the sandbox the same hour with the same binary, a fresh player attribute and one fresh configuration (`probe`):

| Step | When | What was planned and sent | What it showed |
|---|---|---|---|
| P1–P3 | 16:54 | Two signals, `a` and `b`, in one configuration; then `customSignalWeights: {a: 1, b: 2}` | Made, and both weights set by one update and confirmed. |
| P4 | 16:55 | `{a: 5, b: 2}`: the plan showed `{"a":1} → {"a":5}`, and the update sent `a`'s entry alone | **`a` read 5 and `b` still 2**: Roblox merges a map that names some of its signals, so writing the entries that differ is right. No changes after. |
| P5 | 16:56 | `sigA` unbound with `rollout state unbind`, then named again with another description: a create for the name `a`, which the configuration already had | **Refused: `HTTP 400: Key already exists in map (Parameter 'key')`**, and the signal was as before (description and weight). Apply reported the failure with `rollout state bind customSignals.sigA <configuration ID>/a`, and nothing was left pending. |
| P6–P7 | 16:56 | The signals taken out, then the configuration and the attribute | Removed in two applies, children first by hand; no changes after, and nothing of the probe left on Roblox. |

### Removals children first, on 2026-12-03

With a binary built from `dc24bb6` (round 19, and the spec pinned to creator-docs `92a1139`), against the sandbox, one step at a time, each plan read before it was applied. State was in the sandbox's data store, which held no matchmaking item before step R1.

| Step | When | What was planned and sent | What it showed |
|---|---|---|---|
| R1 | 01:05 | A player attribute and a scoring configuration, then two signals in it, `a` and `b` | Made and confirmed; the signals bound as `<configuration>/a` and `<configuration>/b`. |
| R2 | 01:06 | `sigA` unbound with `rollout state unbind` and left in the file | **No create:** the plan skipped it, `Roblox has the customSignal <configuration>/a already and no label stands for it, so nothing is created: adopt it with rollout state bind customSignals.sigA <configuration>/a`, where round 18 had sent a create that Roblox refused (P5). Bound again as the skip said: no changes after. |
| R3 | 01:07 | Every matchmaking item taken out: the plan listed `- customSignals.sigB`, `- customSignals.sigA`, `- scoringConfigurations.probe`, `- playerAttributes.r18Probe`, in that order | **All four removed in one apply, in that order**, with no warning, exit 0; no changes after, and nothing of the run left on Roblox. In L7 the same removal took two applies. |

So removals run last and children first, and a signal Roblox lists with no label is not created again, as round 19 says.

### Project fragments, on 2026-12-03

With a binary built from `1b42531`, against the sandbox, reads only: a throwaway project with `state: local`, so nothing was written to Roblox or to the sandbox's state. Its `rollout.yml` held the environment, `passes.rolloutTestPass: { $include: "passes/test.pass.yml" }` and `badges: { $include: { path: "badges/*/*.badge.yml", optional: true } }`; `passes/test.pass.yml` held the pass's six properties; there was no `badges/` folder.

| Step | When | What was run | What it showed |
|---|---|---|---|
| F1 | 02:03 | `rollout plan`, before anything was bound | `note: badges/*/*.badge.yml (optional) matched no files`, and the pass, read from its fragment, planned as a create (the label was bound to nothing, and rollout does not adopt by name). Not applied. |
| F2 | 02:04 | `rollout import` | The other resources written into `rollout.yml` (32 values) and bound in the local state, the pass bound too; `passes.rolloutTestPass comes from passes/test.pass.yml; import left it as it is`. Both `$include` entries were written back with their paths and `optional` as they were (in YAML's block form). The pass's icon was downloaded to `assets/` though the fragment does not set it, as import does for any resource it leaves alone. |
| F3 | 02:04 | `rollout plan --detailed-exitcode` | `Plan: no changes`, exit 0, with the note. |

The throwaway project, its local state and its downloads were deleted afterwards.

### Localization table entries, on 2026-12-03

With a binary built from `fab4e62` (round 23), against the sandbox, one step at a time, each plan read before it was applied; state was local, in a throwaway project. Making a table on the test account was first refused by the session's permission check, then asked for by the owner ("create a test table").

| Step | When | What was run | What it showed |
|---|---|---|---|
| T1 | 17:21 | `POST localization-table/tables`, by hand, to make a table | **`HTTP 503: Feature is disabled`**: Roblox does not let this call make a table. |
| T2 | 17:22 | `POST .../autolocalization/games/{gameId}/autolocalizationtable`, by hand, with the API key | Answered the sandbox's automatic table: its ID, its asset ID and settings (automatic localization off). A read of the table by ID then gave its name and owner. This call is the one way found to learn an experience's table, and it makes the table when there is none. |
| E1 | 17:23 | An entry `Hello` (context `Greeting`, source `Hello`) with `es: Hola`: the create | **The entry was made but its translation refused** (`LocalizationTargetNotSupported`: Spanish was not a language of the sandbox). rollout reported the whole create as failed and kept a started create; the list showed the entry with no translations, and `entryFormat` as `null` in its identifier. Bound by hand with `rollout state bind`, as the message said. |
| E2 | 17:24 | Spanish added (`languages.es`), then the entry's update with `es: Hola` | Both made and confirmed; no changes after. |
| E3 | 17:24 | `example: A greeting` and `es: Buenas` | One update, both confirmed; no changes after. |
| E4 | 17:24 | `es: null`, taking the translation away: rollout sends `{"locale":"es","delete":true}` | **Refused: `HTTP 500: An unknown error occurred`**, and the translation stayed. By hand, the same deletion with the translation's text (`{"locale":"es","translationText":"Buenas","delete":true}`) took it away, and the answer listed no failure and no modification. So **a translation's deletion needs its text.** |
| E5 | 17:27 | The entry taken out of the project | One read of the table, then the deletion; removed, and the table was empty after. Spanish removed after it; no changes after. |

So a localization entry is made, read back, changed (its example and a translation) and removed through rollout, and the sandbox's automatic table can be found with a documented call. Not working yet: taking a translation away (the deletion needs the translation's text), and a create whose translation is refused (the entry is made, and rollout should bind it and report the translation). Both, and marking what passed as `verified`, are for the round after round 24. The automatic table stays on the sandbox, empty.

### Localization table entries again, on 2026-12-03

With a binary built from `118544e` (round 25), against the sandbox's automatic table (found again with the same call), one step at a time; state local, in the throwaway project.

| Step | When | What was planned and sent | What it showed |
|---|---|---|---|
| F1 | 18:40 | Spanish added, and an entry `Hello` made with `es: Hola` | Both made and confirmed; the list showed the translation. |
| F2 | 18:40 | `es: null` and `example: A greeting` in one update; the deletion now carries the translation's text | **The translation was taken away.** The example was not written (`unconfirmed: example - written, but the live value did not change`): **an update that deletes a translation did not write the entry's example with it.** The next apply, with the example alone, wrote it and confirmed it. |
| F3 | 18:41 | The entry and Spanish removed in one apply, then the entry made again with `es: Hola` while Spanish was not a language | Removed, the entry first (removals run children first). The create was answered with the translation refused (`LocalizationTargetNotSupported`): **the entry was bound** (`the item was made and is bound`) and the translation reported not written, as round 25 says. |
| F4 | 18:41 | Spanish added again | One update wrote the translation, confirmed; then the entry and Spanish were removed in one apply, and nothing was left after. |

So a translation is made, changed and taken away through rollout, and a refused translation leaves the entry bound: `translations` can be marked `verified`. Found: an update that takes a translation away does not write the example sent with it; rollout reported it unconfirmed and the next run wrote it, but such an update should send the deletions apart from the rest.

### An entry's deletions in a call of their own, on 2026-12-03

With a binary built from `8cd53d8` (round 26), against the sandbox's automatic table, state local in the throwaway project.

| Step | When | What was planned and sent | What it showed |
|---|---|---|---|
| G1 | 19:41 | Spanish added, and the entry `Hello` made with `es: Hola` | Both made and confirmed. |
| G2 | 19:41 | `example: A greeting` and `es: null` in one apply: the update in two calls, the example first, the deletion (with its text) after | **Both written and confirmed** (`wrote: example, translations`); the list showed no translation, and the next plan had no changes. In F2 the same change in one call lost the example. |
| G3 | 19:42 | The entry and Spanish taken out | Removed in one apply, the entry first; no changes after. |

### Custom signals through round 27's group hold, on 2026-12-03

With a binary built from `49c0e20` (round 27), against the sandbox, state in its data store.

| Step | When | What was planned and sent | What it showed |
|---|---|---|---|
| H1 | 20:32 | A player attribute and two scoring configurations, then a signal named `skill` in each | All made and confirmed; each signal in its own configuration; no changes after. |
| H2 | 20:33 | A third signal naming a scoring configuration the sandbox does not have | **Held at plan time**, with the configurations this experience lists and what to do; nothing sent. |
| H3 | 20:33 | Everything taken out | Five removals in one apply, children first, no warning; no changes after, nothing left. |

### Homepage-thumbnail uploads, on 2026-12-03

With a binary built from `b541d1e`, against the sandbox, state local in a throwaway project; two plain 1920 by 1080 PNG images made for the run.

| Step | When | What was planned and sent | What it showed |
|---|---|---|---|
| U1 | 23:10 | `homepageThumbnails.hero` with `image: art/one.png`: the upload, its poll, the confirming list | **Made in three seconds** and bound; no changes after. |
| U2 | 23:11 | The file's bytes changed: a replacement | The new image uploaded and bound, the old thumbnail deleted after the list showed the new one; the list then held exactly one thumbnail, `Approved` and `Active`; no changes after. |
| U3 | 23:11 | The label taken out | Removed; the list was empty after, and the next plan had no changes. |

So a homepage thumbnail is uploaded, replaced and removed through rollout, and `image` can be marked `verified`. Not tried: a thumbnail the active personalization shows, a removal Roblox answers `false`, and an upload whose poll does not finish.

### Homepage-thumbnail uploads after round 29, on 2026-12-04

With a binary built from `959091f`, against the sandbox, state local in a throwaway project; three plain 1920 by 1080 PNG images made for the run. Before each step the list was matched against state, so each thumbnail's moderation status was known by label.

| Step | When | What was planned and sent | What it showed |
|---|---|---|---|
| V1 | 00:01 | `homepageThumbnails.hero` created | Made and bound; **state recorded the image from the poll** (no list read decided it); no changes after. |
| V2 | 00:01 | The file changed: a replacement | The new thumbnail was `Reviewing`, so the old one was **kept** as `hero~old=<new ID>`, the outcome `replaced` with a note. Within seconds the new one was `Approved`; the next plan removed the record and the old thumbnail. |
| V3 | 00:02 | A second replacement, and a plan straight after | The new thumbnail `Reviewing`: the plan **held the record** (`not approved yet`), with no changes. A few seconds later it was `Approved`, and the next apply removed the old one. |
| V4 | 00:03 | The label taken out | Removed; the list was empty after, and the next plan had no changes. |

Moderation of these plain images took seconds. Not tried: an image moderation rejects, a removal Roblox answers `false` or without a flag, a thumbnail the active configuration shows, and an upload whose poll does not finish.

### Homepage-thumbnail uploads after round 30, on 2026-12-04

With a binary built from `212fa23`, against the sandbox, state local in a throwaway project; one plain 1920 by 1080 RGB PNG (7,765 bytes) made for the run.

| Step | When | What was planned and sent | What it showed |
|---|---|---|---|
| W1 | 00:46 | `homepageThumbnails.hero` created | Made, recorded from the poll; no changes after; `Approved` at once. |
| W2 | 00:47 | Local state set aside; `rollout import` | **Roblox serves a re-encoded image**: asset delivery gave a 1024 by 576 palette PNG (bit depth 1, 166 bytes), so its bytes are not the uploaded file's. Import named the thumbnail `homepageThumbnail`, wrote the download to `assets/`, and the next plan was `+ homepageThumbnails.hero (create)`: a second upload. |
| W3 | 00:47 | State put back; the label taken out | Removed; the list empty after. |

So matching a found thumbnail to a project label by the bytes of its file (round 30) and recording a file already at the import's path whose bytes match (round 29) never succeed for a homepage thumbnail: an import after state is lost binds by place, and a label whose file was uploaded is planned as a create. The plan shows it before anything is sent.

### Adopting a homepage thumbnail after round 31, on 2026-12-04

With a binary built from `1619275`, against the sandbox, state local in a throwaway project; one plain 1920 by 1080 PNG made for the run.

| Step | When | What was planned and sent | What it showed |
|---|---|---|---|
| X1 | 01:42 | `homepageThumbnails.hero` created | Made, no changes after. |
| X2 | 01:43 | State set aside; `rollout import` | Bound the thumbnail as `homepageThumbnail` and **printed the note for `hero.image`**: no item bound, the next plan uploads, Roblox re-encodes, and the commands that adopt. The plan was `+ hero (create)`. |
| X3 | 01:43 | `state mv` to `hero`, `state bind … --file-is-current`, the imported label taken out | The bind said what it recorded. |
| X4 | 01:44 | `rollout import` a second time (to restore downloads the director had deleted) | **Import replaced the adopted file record** with one for its own download (`assets/homepageThumbnails/hero/image.png`), though `rollout.yml` still names `art/hero.png`; the next plan was `-/+ hero (replace)`, "the local file changed". Not applied. |
| X5 | 01:44 | `state bind … --file-is-current` again; plan; apply | Plan: no changes, with the `(file identity)` note. **The apply changed nothing on Roblox and recorded the identity**; no `unread` left; the next plan had no changes and no note. |
| X6 | 01:45 | The label taken out | Removed (the plan named only it); the list empty after. |

So adoption works and uploads nothing; a second import over an adopted label undoes it (X4). Told to the twenty-eighth reading.

### Import over an uploaded homepage thumbnail after round 32, on 2026-12-04

With a binary built from `e809512`, against the sandbox, state local in a throwaway project; one plain 1920 by 1080 PNG made for the run.

| Step | When | What was planned and sent | What it showed |
|---|---|---|---|
| Y1 | 02:27 | `homepageThumbnails.hero` created | Made, no changes after. |
| Y2 | 02:27 | `rollout import`, state kept | **The file record was left as it was** (the same hash before and after, the project's file's), import said why, nothing was downloaded for the thumbnail, `rollout.yml` kept `image: art/hero.png`; the next plan had no changes (the live run's X4 does not happen). |
| Y3 | 02:28 | The label taken out | The plan named only it; removed; the list empty after. |

### Homepage-thumbnail uploads after round 33, on 2026-12-04

With a binary built from `caee3d6`, against the sandbox; two plain 1920 by 1080 PNG images made for the run.

| Step | When | What was planned and sent | What it showed |
|---|---|---|---|
| Z0 | 03:13 | A plan in the earlier test project, whose state is in a data store at format 1 | Read without a word; no changes (a plan writes nothing, so the store stays at format 1). |
| Z1 | 03:14 | `homepageThumbnails.hero` created, state local | Made; **the state file written at format 2**; no changes after. |
| Z2 | 03:14 | `rollout import`, state kept | The file record left as it was, with the new words; no changes after. |
| Z3 | 03:14 | The file changed: a replacement | The new thumbnail `Reviewing`: the old one kept as `hero~old`; once the new one was `Approved`, the next apply removed it. |
| Z4 | 03:15 | The label taken out | The plan named only it; removed; the list empty after. |

### Asset history, read-only, on 2026-12-04

With a binary built from `3ffe949`, against the sandbox; reads only, nothing written to Roblox.

| Step | When | What was run | What it showed |
|---|---|---|---|
| H1 | 04:24 | `rollout plan` in the earlier test project (state in a data store), whose asset `rolloutTest` is bound | **The asset's versions listed**: one in all, labelled `assets<id>Versions1` with the ID `assets/<id>/versions/1`, `published: true`, a `createTime`, `moderation: approved`, the creator; plan with no changes. |
| H2 | 04:25 | A throwaway project with local state: `assets: {logo: {}}`, `rollout state bind assets.logo <the asset's ID>`, `rollout import --no-files` | `assetVersions: 1 bound, none written to rollout.yml`; the next plan showed it under "Observed" with no changes; `rollout outputs` listed it; `rollout.yml` had no `assetVersions`. |

After round 34 (`b725944`, 05:04) the same plan read the asset's history as before ("1 in all"), no changes. Not seen: an asset with more versions than a page (50), or the order Roblox lists them in. The director first bound the literal text `<id>` by mistake (its wrapper masks IDs in output): `rollout state bind` accepted it, and the reads then answered HTTP 400.

### Config revision history, read-only, on 2026-12-04

With a binary built from `2cabedf`, against the sandbox; reads only. `rollout plan` in the earlier test project (state in a data store), whose config `InExperienceConfig` is bound: **three revisions listed**, versions 3, 2 and 1, newest first, each with its time, publisher, message ("Published by rollout", from the first live writes) and `deploymentResult: Published`, `autoRestoreToVersion: -1`; plan with no changes. `SortOrder=SORT_ORDER_DESCENDING` was accepted. **A revision's ID is text made only of digits**, so its label falls back to the kind's name, numbered (`configRevision`, `configRevision2`, `configRevision3`), which says nothing of which revision is which.

**A probe of the list**, the same day at 05:50, read-only, by the director with the API key, printing counts and version numbers only. **`Skip` does not page**: Roblox takes the newest `MaxPageSize` revisions and then skips within them. With three revisions: `MaxPageSize=2` gave versions 3 and 2; `MaxPageSize=2&Skip=1` gave version 2 alone (an offset of rows would give 2 and 1); `MaxPageSize=2&Skip=2`, `MaxPageSize=1&Skip=1` and `MaxPageSize=2&Skip=3` gave none. So a second page is always empty, and the offset paging of `2cabedf` would call a history of more than 50 whole at 50. **`SortOrder` orders only the page**: `MaxPageSize=2&SortOrder=SORT_ORDER_ASCENDING` gave versions 2 and 3, the newest two. `MaxPageSize=1000` was accepted and gave all three; a cap below that cannot be seen with three revisions. Every `revisionId` was a JSON string. A repository with nothing published (`LeaderboardsConfig`) answered 404. After round 35 (`3a18032`, 06:33) the same plan made one call per config (`MaxPageSize=100`) and listed the three revisions as `inExperienceConfig3`, `inExperienceConfig2` and `inExperienceConfig1`, "3 in all", no changes; `rollout patch check` showed the new patch active. After round 36 (`701b2fc`, 07:12) the plan was the same, no changes.

### Draft experiments, on 2026-12-04

With a binary built from `df17b07`, against the sandbox, in the earlier test project (state in a data store), from 08:59 to 09:05. Two drafts were added to `rollout.yml`, planned, applied, updated and discarded, each step planned and read first. **Created, updated (a whole PATCH, exposure 10 to 20) and discarded**, each waiting for its operation; the next plan after the discards had no changes. Roblox refused the first creates, and each refusal is a rule the spec does not state, read from Roblox's own message:

- **A name** "must start with a letter, may include letters, numbers, underscores (_) and periods (.), and be at most 100 characters" (`rollout test A` was refused; `rolloutTestA` was taken).
- **A duration** "must be between 14 and 60 days" (86,400 seconds was refused; 1,209,600 was taken).
- **A variant's config key must be published** in the experience's config first ("Publish the config before experimenting on it"). With a `rolloutTest` entry added to `configs.InExperienceConfig` in the same project, one apply published the config before it created the experiments.
- **The baseline variant's value must be left unset** ("The control defers to the published config value"); the control was taken with `configEntry: { key: rolloutTest }` and no `entryValue`.

What was found wrong in rollout:

- **A create whose operation failed leaves its "started, not recorded" mark**, so the next plan holds it ("a previous run started creating … and did not record the outcome") until `rollout state unbind` clears it, after every refusal, although Roblox's answer said the create failed. An unattended job cannot recover from a refused create.
- **The variants read back with fields the project did not write**: `variantId: ""` and `description: ""` on every variant, and `entryValue: null` on the control. So every plan shows both drafts' variants as a change, and every apply sends a whole update.
- The director re-ran an apply to read a message it had cut, which sent the two refused creates again (nothing was made); every later write's output was kept in a file.

Also seen: **the list's `skip` pages** (with two experiments, `maxPageSize=1&skip=1` gave the second, and the two pages together were the list); a discarded experiment is not in the default list; `stateFilters=EXPERIMENT_STATE_DELETED` was refused with 400 ("not valid"). The `rolloutTest` entry stays in the sandbox's config for the next run.

**After round 37** (`04846de`), from 09:52 to 09:54, in the same project: the two drafts created by one apply, and **the next plan had no changes** (the empty fields Roblox adds were no change); a third draft named `rollout test C` **stopped the plan** at `experiments.expC.name` with the rule and its source, nothing sent; renamed, with no baseline variant, it was refused by Roblox ("Exactly one variant must be marked as baseline"), and **the next plan offered the create again** with no mark to clear; one exposure updated 20 to 30, then no changes; both discarded, then no changes, and the list empty.

**After round 38** (`1149b66`), from 10:30 to 10:33, in the same project: two drafts created, then no changes. **A draft at rest reads `operationalStatus: OPERATIONAL_STATUS_READY`** from a read of one (the list's rows do not carry it), so the guard passed and an exposure update (20 to 40) was sent and confirmed. The director then **discarded one draft through the API itself**, outside rollout, as a person would in the Creator Hub: the operation finished, and **a read of the discarded experiment answered 404**, not a Deleted state, and the list no longer showed it. With the project still naming it, the plan sent nothing for it and carried the note "Roblox no longer has … and the project still names experiments.expB …" in the JSON's top-level `notes`, which the example deploy job stops on (exit code 0, as decided). With the label taken out, the plan said "applying this only forgets experiments.expB", and apply forgot it with no call (its warning reads `experiments.expB: : expected …`, an empty property name, cosmetic). The other draft was discarded by rollout; then no changes, and the list empty.

**After round 39** (`afad123`), from 11:09 to 11:11, in the same project: two drafts created, then no changes; with `description` taken out of one draft in the project and only its exposure changed (10 to 15), the whole PATCH carried the description from the read before it, and **Roblox kept it** (read back the same); then no changes; both discarded, no changes, the list empty.

#### The experiment lifecycle, on 2026-12-04

Run by the director through the real binary built from `3ae70b6`, on the sandbox only, one step at a time with each plan read before its apply; every apply's output saved. One experiment (`exposurePercent: 20`, fourteen days, a control and a variant labelled `other` whose `rolloutTest` is `"2"`, while the published config holds `"1"`).

| Time | Step | What rollout did | What Roblox did |
|---|---|---|---|
| 12:55:04 | Created as a draft, no `state` | `1 created`; then no changes | A draft at rest (`OPERATIONAL_STATUS_READY`) |
| 12:55:41 | `state: running` | The plan showed `state: draft → running` with the caution and the doubt. **Apply said the item failed** (exit 1): the start's operation finished with `EXPERIMENT_API_ERROR_TYPE_SYSTEM_ERROR`, "An internal system error occurred. Please try again later." | Read at once: a draft, `OPERATIONAL_STATUS_SYNCING`. Within a minute: **`EXPERIMENT_STATE_RUNNING`**, ready. The start took effect. The next plan: no changes, and no second start. |
| | Running, the project unchanged | No change, no note | Both variants carry a variant ID Roblox assigned (seven characters): `assigned` holds live |
| | Held, plans only: `exposurePercent: 25` while running; `state: completed` with `completeWith: grumpy` | Each a skip with the reason (the draft rule; "`grumpy` is not one of the labels Roblox's read of the item shows (control, other)") and a `(held write)` note; nothing sent | — |
| 12:58:10 | `state: completed`, `completeWith: other` | The plan showed the variant's ID "sent with it"; `1 updated` | `EXPERIMENT_STATE_COMPLETED`, ready, by the first read 28 s later. **The completion published a config revision of its own** (version 5, message `RBLX_PUBLISHED_FROM_EXPERIMENT_VARIANT:{…}`) setting `rolloutTest` to the variant's `"2"` |
| | After the completion | The plan offered the project's `"1"` back to the config, as the guide says; the experiment no change | — |
| | Held, plans only: the completed experiment set to `running`; taken out of the project | Each held with the reason, nothing sent. **Taken out of the project, the discard is held for ever**, and its note stops every deploy until `rollout state unbind` | — |
| 13:00:14 | The config back to `"1"` | `1 updated` (version 6); then no changes | — |

What it settles, and what it leaves to the next round: a start, a guarded hold, `completeWith`'s translation into the assigned ID, and a completion work on Roblox as built, and a completion rolls the variant out by publishing the config. **An operation can say it failed while its move took effect**: the error type is Roblox's own `SYSTEM_ERROR`, which says to try again, so the outcome of such a failure is unknown, not "nothing happened". Apply reported the start as failed though it happened; and round 37's rule that a create whose operation failed made nothing (the mark is cleared and the next plan offers the create again) would make a create twice after such an error. The completed experiment stays bound in the sandbox project, to test the next round's answer to a completed experiment taken out of the project.

**The thirty-fifth reading** (received by 13:15 on 2026-12-04), of the lifecycle (`3ae70b6`), by a twenty-eighth Claude Opus agent new to the code, offline. It found other kinds untouched by the new paths, a label typo, a variant with no ID or an unreadable read each holding the completion, the ID taken from apply's own read, and a create that fails or reads back late holding the start; and, each reproduced but 4's effect on Roblox, which the live run above has since shown:

| # | Finding |
|---|---|
| 1 | A create treats a value meant only for a call as a value of its own: a new experiment with `scheduledStartTime` and no `state` (or `state: completed`) is **scheduled**, which the definition, `docs/13` and the guide say asks for nothing. |
| 2 | Apply reads the guards of an item's calls once, before its first call, not just before each: a create with `state: running` and a start time is started, then **scheduled while running**; an edit then a start reads the start's guard before the edit. |
| 3 | A start goes when the edit of the draft it follows is held or refused at apply, and the run says it succeeded: players get the old values, and the edit is held for good. |
| 4 | The plan of a completion shows only a variant ID, and none of what it does to the config: the next deploy puts the project's config value back and so rolls the winner back for every player. |
| 5 | Two variants that share a label: the completion takes the first, with no note. |
| 6 | Import now writes `state: draft`, so a draft started in the Creator Hub stops every deploy; a `state` the experiment has moved past by itself (scheduled, then running) does the same. The guide says otherwise. |
| 7 | A new start time for a scheduled experiment is ignored with no note. |
| 8 | A completion with no winner reads like one with a winner, and the caution says it rolls a variant out. |
| 9 | A create does not judge `state`: `scheduled` with no time, `draft` or `deleted` plans as a clean create and is skipped at apply. |

Its judgement: **not releasable**, unattended use least of all, for findings 1 to 3; "no flag on apply" defensible for a start once they are fixed, not yet for a completion. Round 40 takes findings 1, 2, 3, 5 and 9 with the outcome of an operation that says a system error; round 41 the rest, with a completed experiment taken out of the project.

Round 40, committed at 13:47 on 2026-12-04 after the gate (4,338 tests), fixed findings 1, 2, 3, 5 and 9 and the system error, each with a test seen to fail first but those its report names: **a value for a call is never written by itself**, on a create as on an update (a new item's starting values are data, `starts-as`, so the plan judges `state` on a create as on an existing item); **each guarded call's guard is read just before that call**; **a move waits for the item's other changes** (`after-changes`): a held, refused, unreadable or failed edit holds the start, schedule or completion beside it and fails the item, so a completion beside an edit of a running experiment is held too; **a label two variants share holds the completion**; **an operation that says a system error has an unknown outcome** (`unknown-when` on every experiment `wait`): a create keeps its mark, and a move is reported as possibly made, still not a success.

Round 41, committed at 14:25 on 2026-12-04 after the gate (4,365 tests), fixed findings 4, 6, 7 and 8 and the finished experiment, each with a test seen to fail first but those its report names: **a completion says what it does** (the winner's label and ID, the cautions of values sent with a change, "stopped with no winner" when none is named); **a completion the project's configs would undo is held** (`translate.publishes`: the winner's entry goes to `InExperienceConfig`, which the spec does not name and the live run and Roblox's own message do), and goes when the project's entry already holds the winner's value; **a state Roblox has moved past is information**, not a held write (`moves-on`), and import leaves a draft's `state` out; **a new start time for a scheduled experiment is held** (`held-when-changed`, compared as times); **a completed or cancelled experiment taken out of the project is forgotten** with nothing sent (`forget-when`); a call's guard speaks of its call (`{found}`).

**After rounds 40 and 41** (`2ddc46c`), from 14:25 to 14:42, in the same project, plans read before each apply. A debug build first, then, after its crash, a release build (the kind a release ships):

| Time | Step | What rollout did | What Roblox did |
|---|---|---|---|
| 14:25 | The completed experiment, the project asking `state: running` (plan only) | `note: state: Roblox has moved on to completed; the project's running asks for nothing`; no change, no skip, no held write; exit 0 | — |
| 14:26:06 | The completed experiment taken out of the project | Forgotten, nothing sent; then no changes. The plan still printed the discard's caution, and apply said "removed" (round 42 words both as a forget) | The experiment stays, completed |
| 14:26:35 | A second experiment created with `state: running` (debug build) | The create, then the start, each waited for; state saved; **then `thread 'main' has overflowed its stack`**, before the item's result was printed. The dead run's lock held the environment until it expired ten minutes later, and one minute more before it could be taken over | Created and running; the next plan: no changes |
| 14:30 | `state: completed`, `completeWith: other`, the project's config still `"1"` (plan only) | Held: "completing with `other` (variant …) publishes rolloutTest = "2" to InExperienceConfig, and the project's configs… has "1" for it…: put "2" at configs.InExperienceConfig.entries.rolloutTest in the same change"; a `(held write)` note; nothing sent | — |
| 14:37:50 | The same, with the project's config at `"2"` (release build) | The plan: the completion with `completeWith: other (variant …)` and its caution, the note "already holds it", and the config update. **Apply sent the config first: refused, `HTTP 400: Configuration is used by active experiment …`**; then the completion: `1 updated, 1 failed` | Completed; the completion published `"2"` itself (revision 7). The next plan: no changes |
| 14:39:05 | A third experiment created with `state: running` (release build) | Create and start, no crash, exit 0; then no changes | Running |
| 14:39:53 | A config key the running experiment does not use (`rolloutProbe`) | The overwrite: **refused, the same 400** | — |
| 14:40:27 | Probe outside rollout: `PATCH …/draft` with only `rolloutProbe`, then publish | — | **Both accepted** (revision 8) |
| 14:40:51 | Probe outside rollout: `PATCH …/draft` with the experiment's own key | — | **Refused**, the same 400 |
| 14:41:10 | `state: completed` with no `completeWith` | The plan: "completeWith not set: stopped with no winner: no variant is rolled out". The operation said `SYSTEM_ERROR`; apply said "its outcome is not known: it may have taken effect; the next plan reads what happened" (round 40), and failed | Completed within the minute; **no config revision** |
| 14:42:08 | Back to the base project | The config back to `"1"` (accepted: no experiment running), both experiments forgotten; then no changes | — |

What it settles: a state moved past, a finished experiment forgotten, the completion held by the project's config and let through once the config holds the winner, the plan's words for a winner and for none, and round 40's unknown outcome, all as built. Two of the five lifecycle operations said `SYSTEM_ERROR` and took effect. Variant IDs repeat across experiments with the same variants. **While an in-game config experiment runs, Roblox refuses every write that would touch a key it uses**: `draft:overwrite`, which always carries every key, is refused even for a change to another key, while a `PATCH` of other keys and a publish are accepted. So a project with a running experiment cannot deploy its config through rollout until the experiment ends, and within one apply a config update must not go before the completion it would follow. Both are for round 43, after round 42's fix of the crash.

Round 42, committed at 14:59 on 2026-12-04 after the gate (4,376 tests): **the binary runs its command on a thread of 16 MB** (`main` builds the same runtime and runs it there; a runtime or thread that cannot start, or a panic, is an error and exit 1), and **the apply path's largest futures are boxed**: the create-then-start apply needed between 512 and 640 KB of stack in a debug build and now needs 288 KB, and the engine and CLI suites pass whole at 512 KB. Tests run the engine's and the CLI's create-then-start apply on a 512 KB thread; each overflowed and aborted before the change. A finished experiment taken out of the project is a `(forget)` note with no discard caution, apply says `forgotten`, and the summary counts it as `1 removed (1 only forgotten)`.

Round 43, committed at 15:41 on 2026-12-04 after the gate (4,391 tests): **a config is changed in part while an experiment runs** (`blocked-by` on `config`, data): the experiments Roblox lists as running, managed or not, and the keys their variants use, are read in the plan and again in apply just before the config's call; with one running, the update is `PATCH …/draft` with only the entries that change (a removed one as `null`) and the draft's `draftHash`, then the publish; a change to a key a running experiment uses, or to the rules, is held with a note naming the experiment; **a draft with unpublished changes holds the update**, so rollout never publishes someone's edits; **a completion goes before the config update**, which is then written whole. The tests were written after the code; with the new logic disabled, eight of the ten engine tests failed (the other two hold either way). A config plan now also reads the experiment list (and `rollout check` the draft); if it cannot, a warning says so and the config is written whole as before. Scheduled and matchmaking experiments are not counted (doubts).

**After round 43** (`9edd081`), from 15:42 to 15:45, a debug build, plans read before each apply:

| Time | Step | What rollout did | What Roblox did |
|---|---|---|---|
| 15:42:04 | A fourth experiment created with `state: running` | Create and start in one apply, **no crash** (round 42), exit 0; then no changes | Running |
| 15:42:54 | A key the experiment does not use added to the config | **Held**, nothing sent: "the draft of InExperienceConfig could not be read (HTTP 404: No draft exists for repository InExperienceConfig …)" | With nothing pending, **the draft does not exist: its read answers 404**, the normal state after a publish |
| 15:43:36 | `state: completed`, `completeWith: other`, the project's config at the winner's `"2"` | The plan: the experiment, then the config as a whole update, no holds. Apply: the completion; then the overwrite, accepted; then **the publish, refused: `HTTP 400 … EmptyDraft: The draft contains no changes from the current published configuration and cannot be published`**; `1 updated, 1 failed` | Completed; the completion had published `"2"` itself (revision 10). A draft was left behind, and **its read gave the whole config** (`entries` with every key), not only what is pending. The next plan: no changes |
| 15:44:46 | Back to the base project | The config back to `"1"`; the experiment forgotten: `(forget)` with no discard caution, `forgotten`, `1 removed (1 only forgotten)` (round 42); then no changes | The draft reads 404 again |

What it settles: round 42's fix of the crash and its words for a forget, and the order of a completion before the config. What it leaves to round 44: round 43 counts a draft read that answers 404 as unreadable, so every partial update is held; it judges a draft "with unpublished changes" by whether its entries are empty, while Roblox's draft is the whole config; and a config change that something else already published (the completion) fails at the publish with `EmptyDraft` and leaves a draft behind.

Round 44, committed at 16:20 on 2026-12-04 after the gate (4,406 tests): **a draft read that answers 404 means nothing is pending** (`absent-on`), and the partial update goes with no `draftHash`; **a draft with unpublished changes is one that differs from the published config** (`against`, `compare`: entries, by each entry's value, and the rules); **after the `PATCH`, the draft is read again** and published only if it is the published config with rollout's changes and nothing else, else the item fails with nothing published; **nothing to publish is no failure**: apply sends no config call when the published config already is what the project asks (after a completion that published the winner), and a publish refused `EmptyDraft` is a success followed by `DELETE …/draft` (`then.nothing-to-publish`). Seven of its nine engine tests failed on the code before it; the other two hold either way.

**After round 44** (`f5980b2`), from 16:21 to 16:23, a debug build, with a fifth experiment started at 16:21:17 (create and start in one apply, exit 0) and left running:

| Time | Step | What rollout or the probe did | What Roblox did |
|---|---|---|---|
| 16:21 | A key the experiment does not use (`rolloutProbe: "y"`) added (plan) | "entries: {"rolloutProbe":"y"} (sent in part: only these entries)", with the note naming the running experiment | — |
| 16:22:03 | Applied | The draft read answered 404, so the `PATCH` went with no hash; then **the check after it failed**: "the draft … now holds changes that are not rollout's as well as rollout's (at /entries)"; nothing published; `1 failed` | **A draft started by a `PATCH` holds only the patched entries**: `{"entries": {"rolloutProbe": {"value": "y", "description": ""}}, "conditionalRules": null}`, while round 44 expected the whole config |
| 16:23:10 | Probe outside rollout, documented calls only: the pending draft (only rollout's patch) published | — | Accepted; **the patch is merged into the published config** (`rolloutTest: "1"`, `rolloutProbe: "y"`); the draft then reads 404, with the problem document `{"type", "title", "status": 404, "detail": "No draft exists for repository InExperienceConfig in universe <id>. A draft is created by updating or overwriting the draft, or by restoring a revision, and is removed when it is published or deleted.", "traceId"}` |
| | Probe: `PATCH` with `{"entries": {"rolloutProbe": null}}`, the draft read, then `DELETE …/draft` | — | The `PATCH` accepted; **a removal reads `{"value": null, "description": ""}`** in the draft; **`DELETE …/draft` accepted** (200, `{}`), and the draft then reads 404; nothing published |

What it settles: a draft is what is pending, in the shape of the call that made it: an overwrite's draft is the whole config (seen at 15:43), a `PATCH`'s only the entries patched, a removal as a `null` value; publishing a `PATCH`'s draft merges it; `DELETE …/draft` resets a draft. Round 44's check after the `PATCH` must expect the entries rollout patched and nothing else when there was no draft before; that is round 45.

Round 45, committed at 16:49 on 2026-12-04 after the gate (4,411 tests, one run of seven minutes): **before the `PATCH`, nothing is pending only when the draft reads 404 or is the whole published config** (a `PATCH`'s draft with fewer entries holds, since it cannot be told from an overwrite that dropped some); **after the `PATCH`, the draft must be exactly rollout's change** of the draft before it: with none before, only the entries rollout sent, a removal as `null`, and no rules. The tests now use Roblox's shapes from the live record; five failed on the code before it.

**After round 45** (`4d5de2d`), from 16:49 to 16:52, a debug build, with the fifth experiment still running:

| Time | Step | What rollout did | What Roblox did |
|---|---|---|---|
| 16:49:41 | `rolloutProbe` changed from `"y"` to `"z"` | The plan: "sent in part: only these entries", with the note naming the running experiment. Apply: the draft read (404), the `PATCH` with no hash, the check after it, the publish; `1 updated`, exit 0; then no changes | Published |
| 16:50:07 | `rolloutProbe` taken away | The plan: `{"rolloutProbe":null}`, "takes away rolloutProbe". Apply as above; `1 updated`, exit 0; then no changes | Published: only `rolloutTest` remains; no draft left (404) |
| | `rolloutTest`, the experiment's key, changed with `rolloutProbe` (plan only) | `rolloutTest` held with the note naming the experiment, a `(held write)` note; `rolloutProbe` still sent in part; exit 2 | — |
| 16:50:46 | `state: completed`, `completeWith: other`, the project's config at the winner's `"2"` | The plan: the experiment, then the config. Apply: the completion, then **no config call** (the published config already held `"2"`); `1 updated`, exit 0; then no changes. Apply printed no line for the config, so its count (1) differs from the plan's (2) without a word | Completed; the completion published `"2"` |
| 16:51:42 | Back to the base project | The config back to `"1"`; the experiment forgotten; then no changes | — |

What it settles: a config changed and taken away in part while an experiment runs, its own key held, and a completion with its config in one apply with no failure, all as built. Left: apply's silence about an item it found already as the project asks.

**The thirty-sixth reading** (Claude Opus, of `3ae70b6` to `6c8a72e`, on a snapshot; 4,411 tests pass there) found it **not fit for unattended use** in a project that manages in-game config experiments. The director ran its repros at 17:12 and saw the first two:

| # | Finding | Harm | Round 46 |
|---|---|---|---|
| 1 | After a completion in the Creator Hub, the next deploy publishes the project's old value over the winner, with no note to stop on: round 41's `moves-on` made the experiment's note informational, and the config's update is ordinary. Also when the project says `completed` with `completeWith`, and when the experiment is taken out of the project | Rolls a winner back for every player | A change that would undo a completed experiment's rolled-out value is a held write; so is the forget of that experiment |
| 2 | A key the approved plan held is published when the experiment ends before the call (the whole overwrite goes), and the report still calls it held; likewise a plan held for a pending draft that is gone at apply | Sends what the plan said it would not | Nothing is sent for the item; it fails with "changed since the plan" |
| 3 | The reset after `EmptyDraft` sends no hash, so it can delete a draft made in that moment | Discards someone's draft (one round trip's window) | The reset quotes the hash |
| 4 | rollout's own draft left by a failed publish holds every later deploy until a person clears it | Stops safely, but cannot clear itself | A draft holding exactly rollout's change is published |
| — | An entry named `null` is offered again every run; a pending description edit is published with rollout's change | Minor | `null` equals absent; the description documented |

It found sound: the thirty-fifth reading's nine fixes; the order of a completion, a start and the config; the draft checks before and after the `PATCH`; the format extensions confined to their kinds; the thread and the boxing; no regression for projects without experiments.

Round 46, committed at 17:55 on 2026-12-04 after the gate (4,444 tests, one run of seven minutes), fixes the five rows above. A winner is inferred, since Roblox's read names none: a completed experiment that rollout's state holds, a non-baseline variant's value that the published config holds at its key (`blocked-by.kept`, checked by the contract against the experiment's schema). A change that would put another value there is a held write, and so is the forget of that experiment; apply compares its holds with the plan's and sends nothing for the item when they differ; the reset quotes the hash (`reset.fixed`); a draft that is exactly rollout's change is published; an entry named `null` equals an absent one. Eleven of its tests failed on the code before it; the new keys' tests could not be built without it.

**After round 46** (`c6aa730`), from 17:56 to 18:00, a debug build, with a sixth experiment created and started at 17:56:14 (exit 0):

| Time | Step | What rollout or the probe did | What Roblox did |
|---|---|---|---|
| 17:56 | Probe: a `PATCH` of the draft with `rolloutProbe: "q"`, nothing published (as a publish that failed would leave it); the project given the same entry | The plan: sent in part, and "a draft holding exactly this change is pending …; it is published with the update" | — |
| 17:57:15 | Applied | `1 updated`, exit 0; then no changes | Published; no draft left (404) |
| 17:57:27 | Probe: a `PATCH`, then `DELETE …/draft` with a wrong `draftHash`, then with the draft's own | — | **The wrong hash refused**: 400, `"The provided draft hash does not match the current draft."`, the draft still there; **its own hash accepted**: 200, the draft then 404 |
| 17:57:37 | Probe, outside rollout: the documented `:complete` with the non-baseline variant | — | Completed within 14 seconds; the config published `rolloutTest: "2"` |
| 17:58 | The project unchanged (`state: running`, `rolloutTest: "1"`): plan, then apply | **Held**: a top-level note and a `(held write)` note, "entries.rolloutTest is "2" on Roblox because the completion of experiment <id> (rolloutTestLife6) rolled out its winner, and the project has "1" for it: applying it would roll the winner back for every player. To keep the winner, set rolloutTest to "2" in the project; …"; the plan's JSON has top-level `notes`, so the example deploy job's step stops; apply sent nothing | — |
| 17:59:04 | `rolloutProbe` changed to `"s"` | "sent whole, with the winner's value kept for the key held below"; `1 updated`, exit 0 | Published `rolloutTest: "2"`, `rolloutProbe: "s"`; no draft left |
| 17:59:26 | The experiment taken out of the project, the config still `"1"` | **The forget held** as well as the config, each with a top-level note; apply sent nothing, and the state still holds the experiment | — |
| 17:59:48 | The project takes the winner (`"2"`), and names `rolloutGone: null`, a key Roblox lacks | The forget only; no config change (the `null` entry equals the absent one); `1 removed (1 only forgotten)` | — |
| 17:59:58 | Back to the base project (`"1"`, a deliberate change once the experiment is forgotten) | An ordinary update; `1 updated`; then no changes | Published |

What it settles: after a completion outside rollout, neither the project's old value nor the experiment's forget rolls the winner back, and the deploy job stops on it; a draft that is exactly rollout's change is published; Roblox checks a reset's `draftHash`. Not run live: apply's holds differing from the plan's (the window is inside one apply), and the reset after `EmptyDraft`.

**The thirty-seventh reading** (Claude Opus, of `c6aa730` and `782db4a`, on a snapshot; 4,444 tests pass there) found round 46 **not yet fit for unattended use** in a project that manages experiments. The director ran its eight repros at 18:23 and saw the bodies of the first two:

| # | Finding | Harm | Round 47 |
|---|---|---|---|
| 1 | A kept key that only apply's judgement finds (the plan's list read failed once, or the completion's publish landed after it) is dropped from the values, and a rules change beside it goes as the whole overwrite with `entries` taken from the project's map: `"rolloutTest":"1"` sent and published, the report saying held | The rollback round 46 exists to prevent | A held key is never sent with the project's value: a companion held in part goes as its held-whole value, one held whole stops the call |
| 2 | A held completed experiment whose list or variants cannot be read holds nothing: a warning, which the deploy job does not stop on, and its forget goes | The same rollback, guarded only by a warning | Fail closed: a held write while state holds experiments of the kind |
| 3 | A draft in the overwrite's shape (rules `{}` / `[]`) whose entries are exactly rollout's is taken for rollout's own and published | Would publish a whole replacement (unlikely: it must predate the experiment) | Only the `PATCH`'s shape (rules `null` or absent) |
| 4 | A rules change beside a kept key offered and never made, or made and also reported skipped; the "winner's value kept" note when nothing is held; an entry named `null` sent as a literal `null` in an overwrite | Misleading; `null` in an overwrite not seen live | Plan and apply agree; `null` left out of an overwrite |

It found sound: the kept hold and the held forget in each scenario, several experiments on one key, the plan's holds against apply's, the reset's hash, rollout's own `PATCH` draft, `null` on the partial path, and no regression for a project with no experiment in its state.

Round 47, committed at 18:53 on 2026-12-04 after the gate (4,461 tests, one run of six minutes), fixes the four rows above: a companion held in part is sent as its held-whole value (`Known::safe`), and one held whole, or with no safe value, stops the call; while rollout's state holds experiments of the kind, a winner that cannot be judged holds the change to `entries`, what goes with it, and the forget, with "run again when Roblox answers"; a draft is rollout's own only with rules `null` or absent; the whole call's note is told only when a key is held, and the plan keeps what the call carries; an entry named `null` is left out of an overwrite or a create, and stays the removal in a `PATCH`. Fifteen engine tests, eleven of which failed on the code before it.

**After round 47** (`7fc4b64`), from 18:53 to 18:56, a debug build, with a seventh experiment created and started at 18:53:44 and completed outside rollout at 18:54:15 (the documented `:complete`, its non-baseline variant: the config published `rolloutTest: "2"`):

| Time | Step | What rollout did | What Roblox did |
|---|---|---|---|
| 18:54 | The project unchanged (`running`, `"1"`) | Held, with a top-level note, as after round 46 | — |
| 18:54:49 | `rolloutProbe: "t"` added beside the held key | "sent whole, with the winner's value kept for the key held below"; `1 updated`, exit 0. The apply's report lists the held `entries` skip **twice** | Published `rolloutTest: "2"`, `rolloutProbe: "t"`; no draft left |
| 18:55:02 | The project takes the winner, `rolloutProbe: "u"` | An update with **no** "winner's value kept" note (nothing is held); `1 updated` | Published |
| 18:55:26 | `rolloutProbe: null` (Roblox has it), no experiment running | The overwrite; `1 updated`; then no changes | **Published without `rolloutProbe`**: an entry left out of an overwrite is taken away |
| 18:55:54 | The experiment taken out, the winner kept | `forgotten`; then the base project (`"1"`) applied as an ordinary update; then no changes | Published |

What it settles: the kept winner, the whole update beside it, the conditional note, and `null` in an overwrite, all as built. Not run live: a rules change beside a held key (the sandbox config has no rules, and a rule's shape has not been checked live), a winner that cannot be judged, and a draft in the overwrite's shape. Left: the doubled skip in apply's report.

**The thirty-eighth reading** (Claude Opus, of `7fc4b64` and `dc72c49`, on a snapshot; 4,461 tests pass there, and the thirty-seventh reading's eight repros now fail, so its findings are fixed) found round 47 **not yet fit for unattended use** in a project that manages experiments. The director ran its four repros at 19:17 and saw the first: `POST …:complete`, then `PUT draft:overwrite {"entries":{"rolloutTest":"1",…}}`, then the publish, exit 0.

| # | Finding | Harm | Round 48 |
|---|---|---|---|
| 1 | A config managed for its rules only, with a completion in the same apply: the overwrite carries `entries` from the plan's read, so it publishes the old value just after the completion published the winner; the plan says the project "does not manage" the config | A silent, lasting rollback | One guard just before every config write: a fresh read, and no key a running experiment uses, a kept winner holds, or a completion in this apply published, sent with any other value than Roblox's; a carried property taken from that read |
| 2 | An experiment list that is not proven whole is used as whole, so a held winner beyond it is never judged | The same rollback, past 100 experiments | Fail closed |
| 3 | An unjudged experiment hides the running hold on a rules change | Misleads; the deploy job goes on where it would have stopped | The partial judgement still made |
| 4 | A failing list holds a draft's discard as an unjudged forget; a shape that stays unreadable is offered only "run again" | Minor | Only a forget held; the way out named |

Three readings in a row have each found a new path to the same harm, so round 48 adds one guard that every config write passes, rather than another path's fix.

Round 48, committed at 19:53 on 2026-12-04 after the gate (4,478 tests, one run of seven minutes): **the guard** (`guard_write`, `blocked::guard_entries`) runs just before the send of every write of a kind with `blocked-by` whose body carries the blocked property (the update's overwrite and `PATCH`, and the create), after every other judgement: one fresh read of the map, a fresh survey, and every key a running experiment uses, a kept winner holds, or a completion of this apply published must go with Roblox's value (every key, when a winner cannot be judged); a completion of this apply not yet seen holds the item for the run; a body that breaks it is not sent and fails the item. A test-only seam (`#[cfg(test)]`) hands it wrong bodies. A carried `entries` comes from a fresh read; a list not proven whole fails closed; an unjudged experiment no longer hides a running hold; only a forget is held for an unjudged winner, its note naming `rollout state unbind`; a held skip is listed once. Eight of its nine scenario tests failed on the code before it.

**After round 48** (`330503d`), from 19:54 to 19:58, a debug build, with an eighth experiment created and started at 19:54:17:

| Time | Step | What rollout or the probe did | What Roblox did |
|---|---|---|---|
| 19:55 | The thirty-eighth reading's scenario: the project manages the config's rules only (no `entries`), adds a rule `rolloutRule: {tokens: []}` (the spec: "an explicit empty rule"), and completes the experiment with `other`, in one change (plan) | The completion first; the config's update with the note "entries is not set by the project, so the call carries it as Roblox has it just before the call …; completing experiments.life8 publishes rolloutTest = "2" into it, and the call is held for this run until …"; exit 2 | — |
| 19:55:22 | Applied | `:complete`; then **the overwrite carried `rolloutTest: "2"` from the read just before it**; `2 updated`, exit 0; "unconfirmed: conditionalRules.rules - written, but the live value did not change" | **The winner kept**: `entries {"rolloutTest": "2"}`. **The empty rule dropped** from `rules` (`{}`), while **`rulesOrder` kept `["rolloutRule"]`** |
| 19:56 | The winner kept and the experiment forgotten; then the base project (`"1"`, `rules: {}`, `rulesOrder: []`) | The forget; the config updated twice; "unconfirmed: conditionalRules.rulesOrder - written, but the live value did not change"; the next plan still offered `rulesOrder: ["rolloutRule"] → []` | `entries` back to `"1"`; **`rulesOrder` still `["rolloutRule"]`**: an overwrite with `rules: {}` and `rulesOrder: []` leaves the order as it is |
| 19:57:35 | Probe: `PUT …/draft:overwrite` with the entries and **no** `conditionalRules` (the spec: "When omitted on overwrite, all published conditional rules are cleared"), then the publish | — | The draft reads `conditionalRules: null`; **the publish refused as `EmptyDraft`**; the dangling order stays. The draft reset with its own hash (200) |

What it settles: **a carried `entries` beside a completion in the same apply keeps the winner**, as built. What it finds: Roblox drops an empty rule and keeps its name in `rulesOrder`, and neither an empty `rules`/`rulesOrder` nor an omitted `conditionalRules` clears that name (it does not count as a change). Whether rollout's "no rules" (`{}` / `[]`) clears a real rule is not known: a real rule's tokens have not been tried live. A spec patch for the empty rule is owed. The sandbox's base project now names the dangling `rolloutRule` in its `rulesOrder`, so that its plan is clean.

**The thirty-ninth reading** (Claude Opus, of `330503d` and `8694331`, on a snapshot; every package passes, and the thirty-seventh and thirty-eighth readings' twelve repros now fail, so their findings are fixed) traced every config write that carries `entries` and found **the guard holds on all of them**; it found five faults around it, the first a release blocker. The director ran its five repros at 20:21.

| # | Finding | Harm | Round 49 |
|---|---|---|---|
| 1 | A completion whose outcome is unknown (its operation says `SYSTEM_ERROR`, seen live to take effect anyway) records no publication, so the guard does not hold the config until the winner shows: the overwrite sends `"1"` and publishes, while Roblox's own publish of `"2"` may land just before | The rollback round 48 holds against, by another door | A completion of unknown outcome is a possible publication |
| 2 | Rules the project leaves out are carried from the plan's read, though round 48's documents say from a read just before the call | A rule added in the Creator Hub after the plan is removed | Every left-out companion from the fresh read |
| 3 | A dangling rule name (or rules emptied, if Roblox does not clear them) is a change that never converges: the plan offers it every run, and while an experiment runs it is a held write, which stops the example deploy job for the experiment's whole life | Stops every deploy for weeks | The dangling name left out of the comparison; a rule with no tokens skipped; a spec patch |
| 4 | A baseline winner ("defers to the one published") is protected with no value, so the guard fails a change the plan approved | A false failure | No value, no protection |
| 5 | A list failure at the guard fails an item that the same failure in the judgement only holds | A false failure | Held, not failed |

Round 49, committed at 21:13 on 2026-12-04 after the gate (4,505 tests, one run of six minutes), fixes the five rows above: a move that carries a `translate.publishes` input and ends with an outcome that is not known (an `unknown-when` error, a 5xx, a poll that gave up) is recorded as a possible publication, so the guard holds the config until the winner shows; every whole companion the project leaves out is carried from the read just before the call; `names-in` on `conditionalRules.rulesOrder` leaves out of the comparison a name with no rule behind it in the same read; `members-need` on `conditionalRules.rules` skips a rule with nothing at `/tokens` (a skip, not a held write), and only those skips are left out of a call's unread companions; a publication with no value protects nothing; a key protected only because the guard's own survey failed holds the item. A spec patch, `overlays/conditional-rule-empty-is-dropped.yml`, corrects the description of `ConditionalRulesPayload.rules`. Twelve of its fourteen engine tests failed on the code before it; the two narrowing tests failed against its first, wider filter.

**After round 49** (`46ea9c2`), from 21:13 to 21:18, a debug build, with Roblox's config still holding the dangling `rulesOrder: ["rolloutRule"]`:

| Time | Step | What rollout or the probe did | What Roblox did |
|---|---|---|---|
| 21:13 | The base project (`rules: {}`, `rulesOrder: []`) | **No changes** (the dangling name is left out of the comparison) | — |
| 21:13:43 | `rolloutTest`, a new `rolloutProbe: "e"`, and a rule `rolloutRule: {tokens: []}` | The plan: the entries change, the rules carried "(from Roblox)", and both rules properties skipped: "`rolloutRule` has nothing at /tokens. Roblox drops a rule with no tokens and keeps its name in the order; give it tokens or take it out"; apply: `1 updated`, the two skips | Published version 29: only `rolloutProbe` added; the rules as they were |
| 21:13:44 | The director's read, a moment after that apply ended | — | **Once, a 200 answer with `entries: {}` and `conditionalRules: null`**; the reads after it, and twenty reads over nine seconds after a probe's publish at 21:14:38, all whole. Not reproduced, not explained |
| 21:15:22 | A ninth experiment created and started; then `state: completed`, `completeWith: control`, and `rolloutTest: "3"` in one change | The plan: the completion ("the variant has no value of its own, so it defers to the one published"), then the config, with no hold; apply: `2 updated`, exit 0 | Completed; **no revision from the experiment**; version 31 by rollout: `rolloutTest` `"1"` → `"3"` |
| 21:17:19 | Back to the base project | The config and the forget; then no changes | — |

What it settles: the dangling name converges, a rule with no tokens is skipped while the rest goes, and a baseline winner does not fail a change to its key. What it finds: one read answered an empty config. A guard's fresh read that answered so would show no winner, so the next reading is asked what rollout does with such a read. Not run live: a completion of unknown outcome (it cannot be forced), and a rule left out of the project carried from the read before the call.

**The fortieth reading** (Claude Opus, of `46ea9c2` and `e20411b`, on a snapshot; 4,505 tests pass there, and the seventeen repros of the thirty-seventh to thirty-ninth readings now fail, so their findings are fixed) found round 49's fixes around experiments sound, and **configs not fit for unattended use**, because of the empty answer seen at 21:13:44. The director ran its ten repros at 21:37.

| # | Finding | Harm | Round 50 |
|---|---|---|---|
| F1 | One empty answer at the read a whole call carries from is sent as the carried value: `rules: {}` or `entries: {}` in the overwrite, published, exit 0; a carried `null` leaves `entries` out. The guard checks only experiment keys | Every rule or every entry of a config taken away for every player | A carried value confirmed by a second read; an empty one held where the plan read members; a read whose version goes backwards unreadable |
| F2 | For the eight repositories `blocked-by` does not name, the carried value is the plan's read (so since 0.6.0): a rule added after the plan is removed, and one empty answer at the plan's read takes the rules away | The same, in every other repository | Every repository carries from a fresh read |
| F3 | `names-in` filters Roblox's order but not the project's: a project order naming a rule it lacks (as an import writes) never converges, and while an experiment runs it stops every deploy | A regression of round 49 | Symmetric |

Read by read, the reading found that one to three empty answers in a row never sent `"1"` over a kept winner (each such run failed or held), and that a running experiment's key is never sent.

A read-only loop at 21:37, before round 50, read the sandbox's published config 300 times about 0.3 seconds apart: **204 whole answers, no empty one**, one HTTP 500, and **95 answers of HTTP 429** (`{"errors":[{"code":0,"message":""}]}`), in two runs of about 25 seconds after roughly 100 reads at that pace: the read's rate limit.

Round 50, committed at 22:25 on 2026-12-04 after the gate (4,533 tests, one run of seven minutes), fixes the three rows above: every config repository carries what the project leaves out from two reads just before the call, which must agree; an empty carried value where the plan read members holds the item (the next plan, reading empty too, lets it go), and so does an empty answer at the guard's read or the judgement's; a carried `null` or absent value with no default is unreadable; `version-at: /metadata/configVersion` on the published read makes a read with no version, or a version lower than one already seen in the run, unreadable; `names-in` filters the project's order by the project's rules too. The other kinds written whole (custom signals, dashboards, player and server attributes, scoring configurations) still carry from the plan's read. Its scenario tests failed on the code before it, the guard's and the judgement's empty reads with the plan's member count set to zero.

**After round 50** (`74a9694`, on the sandbox, 2026-12-04 22:25 to 22:26; config writes only):

| Step | What was seen |
|---|---|
| The base project, planned | No changes and no warning: every config read carried `metadata.configVersion`, so `version-at` refused none of them |
| A project managing the entries only, with a new entry `rolloutProbe` | The plan showed the change with the rules sent with it, `{}` and `[]` "(from Roblox)"; apply made its two extra reads and the overwrite, `1 updated`, with no hold and no "differ" or "read empty". The published config, version 33, held both entries, and `rulesOrder` still named the dangling `rolloutRule` (an overwrite with `[]` does not clear it, as before) |
| A project whose `rulesOrder` names `rolloutRule` with `rules: {}` (the thirty-ninth reading's base, the fortieth reading's F3) | No changes: the symmetric `names-in` |
| Back to the base project | `1 updated` (the entry taken away), then no changes |

Not run live: an empty answer (none came in 204 whole reads at 21:37), two reads that differ, and a version that goes backwards; the offline tests cover them.

**The forty-first reading** (Claude Opus, of `74a9694` and `5c3334e`, on a snapshot; 4,533 tests pass there, and the fortieth reading's seven asserting repros now fail, so its findings are fixed) swept an empty answer with a current version over every read of an apply in windows of one to three for seven `InExperienceConfig` setups and found nothing taken away and no winner rolled back. It counted the reads an apply makes: for `InExperienceConfig`, 6 published and 3 list reads with no experiment, up to 7 published, 3 list and 7 experiment reads with a completion in the same apply; 4 published reads for another repository.

| # | Finding | Harm | Round 51 |
|---|---|---|---|
| F1 | In a repository other than `InExperienceConfig`, three empty answers in a row from apply's own plan read are published: the plan read has no members to compare with, and the two carried reads are back to back | Every rule or entry taken away (window of three) | An empty carried value is confirmed by a read ten seconds later |
| F2 | The holds round 50 added are found only at apply and are skips, so `apply` exits 0 and the example deploy job ends green with the config not written; a 429 is retried for 3.5 seconds against runs of about 25 | A merged change waits silently | A change held at apply time fails the run; a 429 with no `Retry-After` waits 5, 10 and 20 seconds |
| F3 | A config whose `entries` read `null`, managed for its rules only, is offered by every plan and skipped by every apply; `entries: {}` in the project is a change on every plan | Never written | `null` entries are the empty map |
| F4 | `version-at` refuses a read without `metadata.configVersion`, seen only on `InExperienceConfig` | A repository that never shows one is never read | A read with no version is accepted until the run has seen one |
| F5 | One empty answer at the judgement's read while an experiment runs fails the item with a false "changed on Roblox since the plan", because the new hold's text is not counted as a hold | Misleading, exit 1, nothing sent | Holds classified by kind |

**The repositories, read live** (2026-12-04 22:53, one read of each, API key): `AntiCheatConfig`, `DataCaptureConfig` and `ExperienceUserConfig` answer **400 `"Repository 'AntiCheatConfig' is not allowed. Allowed: InExperienceConfig, DataStoresConfig, RecommendationServicesConfig, ExtendedServicesConfig, LeaderboardsConfig, JourneysConfig"`**, though the spec's `Repository` enum lists all nine; `DataStoresConfig`, `ExtendedServicesConfig`, `JourneysConfig`, `LeaderboardsConfig` and `RecommendationServicesConfig` answer 404 "has no published … config"; `InExperienceConfig` answers 200 with `metadata.configVersion` 34. Round 51 records the six in a patch file.

Round 51, committed at 23:32 on 2026-12-04 after the gate (4,551 tests), fixes the five rows above:
- **An empty carried value is confirmed later.** A carried value with no members, whatever the plan read, waits `blocked-by.confirm-empty-after` (10 seconds for configs) and is read once more. That read is what is carried: a value with members never takes anything away. An unreadable later read, or one whose version went backwards, holds the item.
- **A change held at apply fails the run** (configs only). It counts as `held`: a hold the plan did not show makes `succeeded` false and exit 1.
- **`entries` read as `null` is `{}`.** This is `default: {}`, not seen live.
- **A read with no version is accepted** until the run has seen a version for that item.
- **Holds come from where they were made**, not from their text (`is_hold_of` is gone). An item whose map the judgement could not judge sends nothing and is not compared with the plan.
- **A 429 with no `Retry-After`** waits 5, 10 and 20 seconds.
- **`overlays/repository-names-roblox-allows.yml`** is the thirteenth patch file. rollout checks no config label against the enum, so a project naming a refused repository meets Roblox's 400 at the plan's read.

**After round 51** (`7046ffc`, on the sandbox, 2026-12-04 23:33 to 23:34; config writes only):

| Step | What was seen |
|---|---|
| `rollout patch check` | 13 built-in patch files active, `repository-names-roblox-allows` among them |
| The base project, planned | No changes, no warning |
| A project managing the entries only, with a new entry `rolloutProbe` | The plan showed the rules carried as `{}` and `[]` "(from Roblox)". `apply --yes` took 18 seconds (23:33:28 to 23:33:46), against 8 for the apply below: the ten-second confirmation of the empty rules. Then `1 updated`, no hold, exit 0 |
| Back to the base project (all three values managed, nothing carried) | `1 updated` in 8 seconds, exit 0; then no changes |

Not run live: an empty answer, a hold at apply and its exit 1, a 429 with no `Retry-After`; the offline tests cover them.

**The forty-second reading** (Claude Opus, of `7046ffc` and `1f515c7`, on a snapshot; 4,551 tests pass there; the fortieth and forty-first readings' asserting repros now fail) swept an empty answer, with a version and without, over every read of an apply in windows of one to four for eleven setups. No window of one did harm; round 51's later read, `held`, the defaults, the 429 waits and the lock behaved as documented. The director ran its seven asserting repros on 2026-12-05 at 00:15; all seven pass on this commit, so the wrong behaviour is real.

| # | Finding | Harm | Round 52 |
|---|---|---|---|
| F1 | One wrong 404 at the plan's read of a config state binds makes a Create; apply sends the create's overwrite with only what the project manages and publishes it. `InExperienceConfig`'s guard passes it on a 200; other repositories make no read | Every rule or entry taken away, exit 0, from **one** wrong answer | A bound config's 404 is unreadable; a create is sent only when its own read also answers 404 |
| F2 | Empty answers at the plan's, the judgement's and the guard's reads (not consecutive) leave no members to compare with and no winner to keep: the project's value goes over a kept winner | A winner rolled back, exit 0 | A whole config that reads empty is confirmed by a later read at every read; a winner's key missing from a read is unjudged |
| F3 | Round 51 accepts an answer with no version until one is seen, so the empty answer of F2 with no version is trusted | Widens F2 | Covered by the confirmation of an empty config |
| F4 | One empty answer at the "already as asked" read makes a planned change `Unchanged`, with a false note | A change not written, exit 0 | Covered by the confirmation for one empty answer only: two confirmed empty answers still do it (the forty-third reading's F2) |
| F5 | The thirteenth patch file says a refused repository is refused at plan time; no command checks it | Misleading | The reason corrected |
| — | A write retried after a 429 waits up to 35 seconds after the reads that shaped it | A Creator Hub edit in that gap overwritten | The long waits for reads only |

Round 52, committed at 01:00 on 2026-12-05 after the gate (4,582 tests, ten minutes), fixes the rows above:
- **An empty read is confirmed.** A read of the config's published source with no entries and no rules waits `confirm-empty.after` (10 seconds) and reads again, at every read: the plan's, the judgement's, the guard's, the "already" read, the carried reads, the create's own read and import. The later read is used; a later read that fails or goes backwards is unreadable.
- **A missing winner key is held.** A kept winner's key missing from a read holds the item.
- **A bound config is never created.** `never-gone: true` on configs: a bound config that answers 404 is a held write in the plan, not a create, and a create of any repository is sent only when its own read just before the call answers 404 too.
- **The patch file's reason is corrected,** and a refused repository warns once.
- **Writes keep the short backoff** after a 429.

`docs/13` now says in numbers what is not covered:
- eight empty answers in a row over at least 40 seconds take a carried value away;
- a kept winner is rolled back only by two answers of a kind never seen (the key present with another value);
- an unbound config that exists is overwritten only after two wrong 404s (three in `InExperienceConfig`).

**After round 52** (`911c400`, on the sandbox, 2026-12-05 01:01 to 01:02; config writes to `InExperienceConfig` only):

| Step | What was seen |
|---|---|
| The base project, planned | No changes in 7 seconds: a config with members is not delayed |
| A project adding an entry and naming `DataStoresConfig` (unpublished, not bound) | The `InExperienceConfig` change with the rules carried "(from Roblox)", and `+ configs.DataStoresConfig (create)`, in 6 seconds: a 404 of an unbound config is a create and is not confirmed. Not applied: a published config cannot be taken away |
| The entries-only change applied | 18 seconds, `1 updated`, exit 0: the ten-second confirmation of the empty carried rules, as after round 51 |
| Back to the base project | 8 seconds, `1 updated`, exit 0; then no changes |

Not run live: an empty config read, a bound config answering 404, a winner's key missing from a read; the offline tests cover them.

**The forty-third reading** (Claude Opus, of `911c400` and `b99d70c`, on a snapshot; 4,582 tests pass there; all sixteen asserting repros of the fortieth to forty-second readings now fail) was given a release bar: a blocker is harm that needs no wrong answer, or at most two wrong answers of a kind seen live (an empty 200, a 404, a 429, a 5xx). It swept one and two wrong answers of each kind at any reads of an apply, 6,786 runs over fourteen setups. The director ran its six asserting repros on 2026-12-05 at 02:06; all six pass on this commit.

| # | Finding | Wrong answers needed | Round 53 |
|---|---|---|---|
| F1 | A config's create binds state after its overwrite and before its publish; if the publish fails (one 5xx, a 429 run, a cancelled job), every later plan reads a true 404 for a bound config and holds it for ever as `never-gone`. The example job stops for good, and `apply --yes` exits 0 with the config never published. A regression of round 52 | 0 or 1 | A 404 believed only when the revision list agrees |
| F2 | Two confirmed empty answers at the "already as asked" read make a change the plan offered (emptying `entries` or the rules) `Unchanged`, exit 0 | 2 empty 200s | No members where the plan read some is not "already" |
| F3 | An existing config that state does not bind (never written by apply, state rebuilt, unbound) is overwritten with only what the project manages after a 404 at the plan's read and at the create's own read | 2 404s (documented) | The revision list |
| L1 | Six confirmed empty answers leave a kept winner's key out of a whole body, and the guard checks only keys the body sets | 6 empty 200s | The guard holds a body without the key |
| L2 | An empty experiment list or an experiment with no variants at three surveys gives "no winner" | 3 empty 200s | `confirm-empty` on the experiment reads |
| L3 | The missing-key hold's way out (take the experiment out first) still leaves a held note, so the example job never ends it | 0 (needs a person to delete the key) | The message names the way that works |

**The revision list, read live** (2026-12-05 02:05, read-only, `MaxPageSize=1`): `InExperienceConfig` (published) answers 200 with one revision; `DataStoresConfig` and `LeaderboardsConfig` (never published) answer **404 `ResourceNotFound`**. So a config's 404 can be checked against its revision list.

Round 53, committed at 02:48 on 2026-12-05 after the gate (4,603 tests), fixes the rows above:
- **`never-gone` is replaced by `read.published.absent-only-if`.** A config's 404 is believed only when its revision list (`MaxPageSize: 1`) answers 404 or no revisions. A list showing a revision, or one that cannot be read, holds the item, at the plan and at the create's own read. A create whose publish failed is made again.
- **The "already" read.** It holds a change whose property reads empty where the plan read members.
- **The guard and a kept winner's key.** The guard holds a whole call that would take a kept winner's key away, unless the project leaves the key out.
- **Empty experiment answers.** `list.confirm-empty` on the experiment list (only when state holds an experiment) and `confirm-empty` on the experiment's variants make them wait ten seconds and read again.
- **The missing-key hold** names leaving the key out of the project as the way out.

The "Not covered" lines now give these numbers:
- four wrong answers to overwrite an existing config the state does not bind (six in `InExperienceConfig`);
- four to free a kept winner with empty experiment answers;
- two answers of a kind never seen (the key with another value) to roll a winner back;
- eight to take a carried value away.

**After round 53** (`9d74df4`, on the sandbox, 2026-12-05 02:48 to 02:49; config writes to `InExperienceConfig` only):

| Step | What was seen |
|---|---|
| The base project, planned | No changes in 5 seconds |
| A project adding an entry and naming `DataStoresConfig` (unpublished, not bound) | The `InExperienceConfig` change and `+ configs.DataStoresConfig (create)`, in 4 seconds: the config's 404 was checked against its revision list, which answered 404 too. Not applied |
| The entries-only change applied | 15 seconds, `1 updated`, exit 0 (the ten-second confirmation of the empty carried rules) |
| Back to the base project | 5 seconds, `1 updated`, exit 0; then no changes |

Not run live: a 404 that the revision list contradicts, a create whose publish failed, an empty experiment answer; the offline tests cover them.

**The forty-fourth reading** (Claude Opus, of `9d74df4` and `fa44dae`, on a snapshot, against the same release bar) found that all twenty asserting repros of the fortieth to forty-third readings now fail, and swept one and two wrong answers of every kind at every read (the config, the revision list, the experiment list and read), 9,887 runs over fifteen setups. No config was taken away, no running key was changed, and no hold failed to end. The director ran its five asserting repros on 2026-12-05 at 03:52, and all five pass on this commit.

| # | Finding | Wrong answers needed | Round 54 |
|---|---|---|---|
| F1 | The forget of a finished experiment is held only for configs whose plan is an `Update`. When the config's read fails, is doubted or is believed absent, the forget goes, exit 0, and the next clean run publishes the project's value over the winner | 1 (a 404 or a failed read), 3 through the example job | A forget waits for its configs to be judged |
| F2 | Round 53's lost-key rule holds every whole call of a rules-only project once a person has deleted a winner's key. The plan shows nothing, and the message's ways out do not end it | 0 (a regression) | A missing key is confirmed by a later read; missing twice, the call goes |
| F3 | A 404 or a failed read at the experiment's read just before a completion skips it, with no note and exit 0 | 1 | An experiment write skipped at apply counts as held |
| L1 | The confirmation's re-read believes a 404 without the revision list | 4 | Checked too |
| L2 | A person publishes a never-published repository between apply's plan and the create's read, plus two wrong answers | race + 2 | Documented |

**The revision list and drafts, live.**
- **The time window** (2026-12-05 03:48, read only): `InExperienceConfig`'s list gave all 40 revisions, back to the first publish on 2026-12-01, with no window and with `startTime=2000-01-01T00:00:00Z` (200 both).
- **A refused overwrite** (03:50, a sandbox write, nothing published): an overwrite of the never-published `DataStoresConfig` with an unknown key was refused 400:

  ```json
  {"validationErrors":[{"key":"rolloutProbe","code":"UnrecognizedEntryKey","message":"Entry key 'rolloutProbe' is not recognized in the 'DataStores' namespace. Allowed keys: user_data_templates."}]}
  ```

  **The refused overwrite still left a draft**, `{"entries": {}, "conditionalRules": null}` with a hash.
- **With only that draft:** the published read answered 404 and **the revision list 200 `{"revisions": []}`**. A repository with a draft and no publish therefore lists no revisions, and round 53's rule believes its 404: a create whose publish failed is made again.
- **The draft was deleted** with its own hash (200), and the draft then read 404. Nothing remains.

**Round 54**, committed at 04:33 on 2026-12-05 after the gate (4,614 tests), fixes the rows above:
- **A forget waits for its configs.** The forget of a finished experiment that has a winner is held, at the plan and again just before it at apply, unless every config in the project that its key is in was read afresh and judged in this run (the project's value is the winner's, or the project and Roblox both leave the key out). A read that failed, was doubted or believed absent holds it.
- **A missing winner key is confirmed.** In a whole call whose project sets no value for the key, the guard's lost-key rule reads once more after ten seconds. Missing at both reads, the call goes. A later read that shows the key, or cannot be read, holds it. A project that sets its own value for the key is held at once, as before.
- **A skipped experiment write fails the run.** A write the plan offered for a kind with a read just before the call (`guard_read`) is counted as held when that read answers "gone" or cannot be read.
- **The confirmation's 404 is checked.** A 404 at the confirmation re-read is judged by `absent-only-if`.
- **The revision list covers all time.** It is asked with `startTime: 2000-01-01T00:00:00Z`.

**After round 54** (`484c9bf`, on the sandbox, 2026-12-05 04:33 to 04:34; config writes to `InExperienceConfig` only): the base project planned no changes in 6 seconds; a project naming the never-published `DataStoresConfig` with its allowed key `user_data_templates` planned `+ configs.DataStoresConfig (create)` (its revision list, asked from 2000, answered 404; not applied); the entries-only change applied in 17 seconds and the base in 6, exit 0, then no changes.

**An experiment's whole life with round 54** (`484c9bf`, on the sandbox, 2026-12-05 04:35 to 04:38; life10, the tenth experiment made by these runs, stays on Roblox completed and unbound):

| Step | What was seen |
|---|---|
| life10 created with `state: running` | `1 created` in 32 seconds, exit 0; then no changes |
| `state: completed`, `completeWith: other`, the config's `rolloutTest` set to the winner's `"2"` | The plan said the completion publishes `rolloutTest = "2"` and the project already holds it. `1 updated` (the experiment) in 28 seconds, exit 0; the config needed no write (the completion's publish already matched the project); then no changes |
| life10 taken out of the project, `rolloutTest` still `"2"` | Round 54's forget gate read the config afresh and judged the winner kept: the forget was offered with its usual note and no hold (plan 9 seconds, against 5 to 6 without it, exit 2). `1 removed (1 only forgotten)` in 10 seconds, exit 0; then no changes |
| Back to the base project (`"1"`) | `1 updated` in 7 seconds, exit 0; then no changes |

Not run live: a forget held by a config read that failed or was doubted, a missing winner key confirmed, an experiment write held at apply; the offline tests cover them.

**The forty-fifth reading** (Claude Opus, of `484c9bf` and `6be8cdb`, on a snapshot, against the same release bar) found that all twenty-five asserting repros of the fortieth to forty-fourth readings now fail, and the forty-fourth reading's sweep, re-run over fifteen setups, found no harm and no hold that does not end. It found four blockers, three of them round 54's own. The director ran its ten asserting repros on 2026-12-05 at 05:19; all ten pass on this commit.

| # | Finding | Wrong answers needed | Round 55 |
|---|---|---|---|
| F1 | Round 54's forget gate counts every non-baseline variant as a winner and judges only the project's value, never what the config holds. A completion with no winner, a losing treatment, or an earlier experiment on the same key holds the forget for good with a false message, and following the message publishes a value no completion rolled out, or rolls back a later winner | 0 (a regression) | A winner counts only where the config holds it |
| F3 | A rules-only project (its `entries` carried) has its forget held for good; following the message offers to take every other entry away | 0 (a regression) | A project that carries `entries` cannot undo a winner |
| F2 | An entry a person publishes during the ten-second missing-key wait is taken away by the overwrite built before it | 0 (a race the documents did not name) | A config that changed during the wait holds the call |
| F4 | Three skip paths still exit 0: a removal's read that holds (a discard, a forget), the read just before a completion or a start, and a forget held before a config write | 1 failed read | Every skipped experiment write the plan offered fails the run |

The reading also named limits: the "Not covered" line on answers without the key overstates the exposure (four answers of a kind never seen are needed); a discard's 404 forgets the draft; two 404s leave a completion unmade, with a plan note; and a forget re-surveys at apply.

Round 55's brief requires, for every hold it adds or changes, a test that follows the hold's own advice with every answer right and shows the hold ends with the project's values on Roblox.

**Round 55** was committed at 05:51 on 2026-12-05 after the gate (4,633 tests). It fixes the rows above:
- **The forget counts only a winner the config holds.** The forget gate counts a possible winner only where the live config holds its value, and holds the forget only if the project would put another value there or take the key away.
- **A rules-only project never undoes a winner.** A project that sets no `entries` carries them whole, so it never counts as undoing one.
- **A change during the wait holds the call.** After the ten-second missing-key confirmation, a later read that differs from the read the body was shaped from holds the call. Differences that count: entries, rules, order or `configVersion`.
- **A skipped experiment write the plan offered now fails the run.** This covers:
  - a removal whose read holds;
  - the read just before a completion or a start;
  - a forget held before a config write.

Each hold that remains has a test. The test follows the hold's own advice with every answer right, and shows the hold ends with the project's values on Roblox.

Round 55 accepts one limit, written into `docs/13`'s "Not covered" lines. A single wrong answer of a kind never seen can let a held forget go: a whole config read that lacks the winner's key, or holds another value at it.

**A baseline completion forgotten from a rules-only project, with round 55** (`fc081ba`, on the sandbox, 2026-12-05 05:52 to 05:54; life11 stays on Roblox, completed and unbound). This is the forty-fifth reading's F1 and F3 together, which round 54 would have held for good:

| Step | What was seen |
|---|---|
| life11 created with `state: running` | `1 created` in 31 seconds, exit 0; then no changes |
| `state: completed`, `completeWith: control` | The plan said the control defers to the published value. `1 updated` in 24 seconds, exit 0; the config kept `"1"`; then no changes |
| life11 taken out, with the project managing `InExperienceConfig`'s rules only (no `entries`) | The forget was offered with its usual note and no hold (plan 6 seconds, exit 2). `1 removed (1 only forgotten)` in 7 seconds, exit 0; then no changes |
| The base project | No changes |

**The forty-sixth reading** (Claude Opus, of `fc081ba`, on a snapshot, against the same release bar) found that 33 of the 40 asserting repros of the fortieth to forty-fifth readings now fail; the seven that still pass assert right behaviour, a premise, or advice round 55 no longer gives. Its sweep over 23 setups (about 18,450 runs of one and two wrong answers at the config reads, the revision list, the experiment list and the experiment read) found no harm, no silent run and no hold that does not end. It found two blockers. The director ran its six asserting repros on 2026-12-05 at 06:38; all six pass on this commit.

| # | Finding | Wrong answers needed | Round 56 |
|---|---|---|---|
| F1 | A finished experiment's winner on a key that a running experiment also uses is not judged: `shape` puts the key in the running hold and drops the kept winner. With the project at an older value and another entry changed, the forget goes, and once the running experiment ends with no winner the next plan publishes the older value over the winner with no note | 0 | A kept winner is judged even when a running experiment holds its key |
| F2 | The guard's own waits (its config read's retries and empty-answer confirmation, the survey's retries and its ten-second wait for an experiment the list does not show) fall between the reads the overwrite's carried values came from and the overwrite; a change a person publishes in that time is overwritten, exit 0 | 1 (a 429 or an empty 200); 0 where the state holds an experiment the list does not show | The last read before a whole call, after every wait, must equal the read its carried values came from |

Limits it named:
- the sub-second window between the last read and the overwrite, which Roblox's calls give no way to close;
- round 55's accepted limit needs the plan's and apply's reads both wrong, not one;
- a value set by hand that equals a finished no-winner experiment's treatment holds with a false message, and its advice ends it.

**Round 56** was committed at 07:22 on 2026-12-05 after the gate (4,643 tests). It fixes the rows above:
- **A kept winner is judged under a running key.** `shape` now judges the kept winners of a key that a running experiment holds, beside the running hold. When the project would undo one, that experiment's forget is held, and the other entries are still written in part.
- **The last read is compared with the read the call was shaped from.** The guard now surveys the experiments first and reads the config last. That last read, after every wait and retry, is compared with the read the call's carried values came from. Any difference holds the call: "changed on Roblox after rollout read it; run again". This replaces round 55's narrower check.
- **Reads per call.** A whole config call now makes four reads of the config before the overwrite. Each empty-answer confirmation or retry adds one.

Each new hold has a test showing that the next run, with every answer right, ends it and keeps the change a person published. Those tests model a change published during a wait by its place among the reads, not by time.

The documents now name the window rollout cannot close. A change published in the instant between the last read and the overwrite is overwritten, because Roblox's overwrite takes no precondition on the published version.

**Round 56 on the sandbox** (`ffae8d5`, 2026-12-05 07:23 to 07:29). life12 and life13 stay on Roblox, completed and unbound.

| Step | What was seen |
|---|---|
| An entries-only project adds `rolloutProbe` (the rules carried), then the base project takes it away | Each was one overwrite with no hold, exit 0, then no changes. The last-read comparison raised no false hold |
| life12 created with `state: running` (treatment `"2"`) | `1 created` in 34 seconds, exit 0, then no changes |
| life12 completed with its treatment, with the project at `"2"` | `1 updated` in 27 seconds, exit 0. The completion published `"2"`, then no changes |
| life13 created with `state: running` on the same key (treatment `"3"`) | `1 created` in 34 seconds, exit 0, then no changes |
| life12 taken out of the project, with the project at `"1"` and `rolloutProbe: "f1"` added | **The forty-sixth reading's F1.** The plan held `rolloutTest` twice: for life13, which is running, and for life12's winner. It also held life12's forget, with advice to set `"2"`, and offered `rolloutProbe` as a write of that entry alone (plan exit 2). Apply wrote `rolloutProbe` alone in 16 seconds and exited 0. life12 stayed in state and the config kept `"2"`. The next plan showed no changes and 3 properties skipped |
| The advice followed: the project set to `"2"` | life12 was forgotten in 14 seconds. Nothing was written, exit 0, then no changes |
| life13 completed with its control | `1 updated` in 24 seconds, exit 0. Nothing was published, then no changes |
| The base project, with life13 out | life13's treatment `"3"` was not the config's value, so its forget went. The config was set back to `"1"` without `rolloutProbe`, which is the documented way to change a key after a forget. Exit 0, then no changes |

**The forty-seventh reading** (Claude Opus, of `ffae8d5`, on a snapshot, against the same release bar) ran the earlier repros. 39 of the 43 asserting repros of the fortieth to forty-sixth readings now fail. The four that pass assert a premise, or the project's own ask after advice that is no longer given.

It extended the forty-sixth sweep with two things it had not modelled: a person publishing before each request, and a running experiment beside a kept winner on one key. It ran 23,921 runs of one and two wrong answers over 27 setups, and 17,706 runs with a person publishing. Every carried rule and entry survived. It found one blocker and one stop of the example job. The director ran its three F1 repros and their control on 2026-12-05 at 07:49. The repros show the harm and the control holds.

| # | Finding | Wrong answers needed | Round 57 |
|---|---|---|---|
| F1 | A key held for a kept winner goes into a whole overwrite with the judgement's value. The guard compares its last read only with the read the carried values came from: nothing at all when the project manages both `entries` and rules, and a later read for entries only. So a person's change to that key after the judgement is overwritten with the stale value, exit 0, though the guard's own last read shows it. The example job's plan note usually stops first; an attended apply of a plan with a held write does not | 0 (a person publishing); one 429 or empty answer widens the window | The body's values from Roblox are compared with the last read |
| F2 | Completing a second experiment, through the project, on a key that holds an earlier kept winner: the plan's kept judgement does not count the completion's publish in the same plan. Its notes advise "set it to 2" and "put 3 in the same change" in turn, and the example job never gets past them | 0 (the advice loops) | A completion in the same plan counts for an earlier winner |

It named one limit, traced only. A completion's publish that lands between the carried reads and the guard's read holds the call, exit 1, and the next run ends it.

**Round 57** was committed at 08:26 on 2026-12-05 after the gate (4,654 tests). It fixes the rows above:
- **Every value the body took from Roblox is compared with the last read.** Just before a whole config call, every entry in the body that did not come from the project must equal the guard's last read, or the call is held with "changed on Roblox after rollout read it; run again" (exit 1). Such entries include:
  - a key held for a kept winner;
  - a key held for a running experiment;
  - a key a read lacked;
  - every key of a map the project does not manage.

  The carried rules are still compared through the read they were shaped from.
- **A completion in the same plan counts for an earlier winner.** The plan judges kept winners, and their forgets, against the map as it will be once the plan's completions have published. A test plays the example job and reaches the goal within two runs: the second experiment completed, the key at its value, and the first forgotten.

The new tests use a small stateful model of Roblox (`round57_sim.rs`, test-only). The late-publish limit is documented as traced in the code and not seen live.

**Round 57 on the sandbox** (`3e2206c`, 2026-12-05 08:28 to 08:32). life14 and life15 stay on Roblox, completed and unbound.

| Step | What was seen |
|---|---|
| life14 created with `state: running` (treatment `"2"`), then completed with its treatment and the project at `"2"` | `1 created` in 32 seconds, then `1 updated` in 27 seconds. Both exit 0, then no changes |
| life15 created with `state: running` on the same key (treatment `"3"`) | The create went through, but Roblox's start operation finished with `EXPERIMENT_API_ERROR_TYPE_SYSTEM_ERROR` ("An internal system error occurred. Please try again later."). rollout reported the outcome as not known and exited 1. The next plan, at once, held the start while the experiment's operational status was `syncing`. A plan 18 seconds later showed no changes: **the start had taken effect despite the error** |
| One change: life15 completed with its treatment, the project at `"3"`, life14 taken out | **The forty-seventh reading's F2.** The plan showed no held write: the completion publishes `"3"`, and life14's forget was offered with its usual note (plan exit 2). Apply completed life15 and forgot life14 in 32 seconds, exit 0, then no changes. Before round 57 this plan held the key with advice to set `"2"` |
| life15 taken out with the project at `"3"`, then the base project | life15 was forgotten in 7 seconds, then the config was set back to `"1"` in 4 seconds. Both exit 0, then no changes |

**A new live fact.** An experiment's start operation can finish with Roblox's system error and still take effect. Rollout's handling was right: it treated the outcome as not known, exited 1, held the start while the operational status was `syncing`, and the next plan read the result.

**The forty-eighth reading** (Claude Opus, of `3e2206c`, on a snapshot, against the same release bar) ran the earlier repros. 42 of the asserting repros of the fortieth to forty-seventh readings now fail; the rest assert premises, controls, or advice no longer given.

Its sweep, extended for round 57, ran 74,385 runs over five new setups with a second experiment on a kept winner's key, and found no harm. That covers 9,946 runs of one and two wrong answers and 22,812 runs with a person writing before each request. It found two paths where a run ends wrong, both reached only with two wrong answers. The director ran its three asserting repros on 2026-12-05 at 09:00; all three pass on this commit. The director counts both as blockers: F2's third step is a person's ordinary act, not a wrong answer, and the bar names an empty 200 without naming the endpoint.

| # | Finding | Wrong answers needed | Round 58 |
|---|---|---|---|
| F2 | A finished experiment can be forgotten without its judgement. A 404 at its own read just before the forget forgets it with a warning. A failed config read in the partial judgement holds the config but marks it judged with no kept forgets. Once round 57 lets the plan offer the earlier experiment's forget beside the second one's completion, a failed completion followed by either path forgets the earlier winner (exit 1). If a person then completes the second experiment with no winner, the next deploy rolls the winner back with exit 0 | 2 (404 and 404, or 404 and an empty 200), then a person's completion in the Creator Hub | No forget of a finished experiment skips its judgement |
| F1 | Two empty experiment reads before a completion make `completeWith`'s label not found. `update_calls` holds the call, but its holds are recorded only for kinds with `blocked-by`, so the completion is not made and the run exits 0 | 2 empty 200s at the experiment read | Every hold at apply the plan did not show fails the run |

It named two limits: a completion's publish that lands late also holds the earlier forget (exit 1, ended by the next run); and an entry a person adds after the plan, to a project that manages `entries`, is removed by the overwrite without the plan having shown it.

**Round 58** was committed at 09:27 on 2026-12-05 after the gate (4,664 tests). It fixes the rows above:
- **A 404 before a forget is judged like any other answer.** A 404 at the read before a forget now goes through the same kept-winner judgement as any other answer.
- **A failed partial read holds the forgets.** A failed config read in the partial judgement now holds every forget that depends on that config, as the whole-call branch already did.
- **The holds from `update_calls` are counted for every kind,** so a completion held at apply fails the run.

Each new hold has a test in which a person's later completion leaves the winner in place, and the next run with right answers ends the hold.

The worker left one thing open and named it in `docs/13`: the holds that `update_calls` makes while creating an item, or removing it by a set, are still not counted.

**Round 58 on the sandbox** (`1d60dce`, 2026-12-05 09:28 to 09:31). Round 58's fixes are on paths that need wrong answers, and those cannot be called up live. This run checks the regression risk with right answers: now that `update_calls` holds count for every kind, a false hold would fail the run with exit 1.

| Step | What was seen |
|---|---|
| life16 created with `state: running` | `1 created` in 31 seconds, exit 0, then no changes |
| life16 completed with its control | `1 updated` in 24 seconds, exit 0. Nothing was published; then no changes |
| life16 taken out (the base project) | Forgotten in 8 seconds, exit 0, then no changes. life16 stays on Roblox, completed and unbound |
| The sandbox pass's description changed, then set back | `1 updated` in 4 seconds and in 5 seconds, each exit 0, then no changes |

**The forty-ninth reading** (Claude Opus, of `1d60dce`, on a snapshot, against the same release bar) **found no blocker and judged round 58 fit to be released as 0.7.0, unattended use included.**
- **The earlier repros.** 45 asserting repros of the fortieth to forty-eighth readings now fail. Those that pass assert premises, controls, or advice no longer given.
- **The sweep.** Extended with a check that every change the plan offered is made, or the run exits 1, it ran 116,452 runs over 35 setups. The wrong answers were an empty 200, a 404, a 429, a 5xx, a 5xx after the write took effect, and an operation's system error after the completion took effect, one and two at every slot. It found **no harm and no offered change left unmade with exit 0**. Its only silent runs fall in the documented window, a person publishing at or after rollout's last read.
- **No false hold.** Every crate's suite passes: holds counted for every kind give no false exit 1 with right answers.
- **The director's question.** The holds `update_calls` makes at a create or a removal by a set are not counted by the new call, but none is left uncounted. The only one a wrong answer can reach, the guard before a start after a create, is counted where it is made, and the kinds removed by a set have no hold to reach.

It named limits, none of them blocking:
- **L1.** One wrong 404 while a draft experiment is discarded forgets the draft and exits 0, leaving it on Roblox. This is documented since round 55. The director keeps that round's ruling: it is a limit, because a draft serves nothing to players and the run warns.
- **L2.** Since round 58, the forget of an experiment that is really gone also waits on the survey. A failed list read holds it for one run, exit 1, with a message about winners that misleads for a draft.
- **L3.** A `docs/13` sentence said those create-time holds are still a skip. The director corrected it from the reading's trace, and added L2 to "Not covered".

**0.7.0** was prepared at 09:59 on 2026-12-05 from the forty-ninth reading's commit plus its documents: the version is 0.7.0 and `CHANGELOG.md` has its section.

**`docs/14` order row 12 on the sandbox** (`03d91c6`, 2026-12-05 11:41, reads only, with the cookie, through `rollout check --kind experience --kind language` and `rollout api call`).
- **Read correctly.** The automatic-translation quota and the eligibility report: both quotas' `remaining` and `capacity`, the monthly `nextRefreshDate` (RFC 3339, about a month ahead), `isAutomaticTranslationAllowed: true` and `isAutomaticTranslationSwitchesUIEnabled: true`.
- **A live finding.** The monthly `previousRefreshDate` came back as `"0001-01-01T00:00:00"`, .NET's minimum date with no zone, where no refresh has happened. The spec types it `date-time`, so `check` reported it unreadable and exited 1. Round 59 records the disagreement as a patch file and reads the field as text.
- **Not read.** The sandbox has no language beside its source, so the per-language allowed flag was not read.
- **After round 59** (`8074ba7`, 2026-12-05 12:08): `rollout check --kind experience --kind language` on the sandbox read 36 values with none unreadable, and exited 0. The previous refresh date now reads as text.

**The asset-rollback probe** (`docs/16` §2.5, 2026-12-05 12:49 to 12:51; the director, with a script of its own through the API key, not the binary). The owner allowed a test Model on the account (`docs/16` Q2 (ii)). The Model is `rollout rollback probe`: a Model holding one Folder, uploaded as `.rbxmx` files A, B and C that differ only in names. Logs: `model-p*.txt`, kept outside the repository.
- **Content type.** Creating the Model with `application/xml`, which rollout sends for every `.rbxmx`, was refused: 400 `INVALID_ARGUMENT`, "Creating Model from a application/xml file is not supported yet." With `model/x-rbxm`, the type Roblox's guide (`cloud/guides/usage-assets`) gives for `.rbxm` and `.rbxmx`, it was created: `revisionId` 1, `Approved` in the operation's answer, `state: Active`, `isPublished: true`.
- **P1.** An update with file B made `revisionId` 2, `Approved`. The guide says content updates work "only for .fbx files", and the spec says Models and Places: the live API agrees with the spec. The version list comes newest first.
- **P2 (U1, U2, U4).** A rollback to version 1 answered 200 with `path` `.../versions/3`: a new version, not version 1 made current again. The asset read straight after says `revisionId` 3; name, description, `state` and `isPublished` were unchanged.
- **P3 (C1).** Through asset delivery, versions 1 and 3 and the current content were byte-identical to file A (sha256), and version 2 to file B.
- **P4 (U3).** An update with file C made version 4: numbers are not used again.
- **P5.** A rename (`updateMask=displayName`, no file) added no version; `revisionId` stayed 4. A metadata change does not commit a version, despite the asset read's "every change ... commits a new version".
- **P6 (U8, C5).** A rollback to the current version 4 answered 200 naming version 4, and made no version. A rollback to version 2 after the rename made version 5 with B's content, and the name stayed the renamed one: a rollback restores content only. A version that does not exist: 404 `NOT_FOUND`, "Asset with assetId ... does not exist" (the asset exists). Another asset's version path: 400 `INVALID_ARGUMENT`, "AssetId in the url ... does not match AssetId in the request". A bare `1` in place of a path: 500 `INTERNAL`, "Unknown Error.". The refusals changed nothing.
- **P7 (U5, C4).** Every version read `Approved` throughout. An upload of file A's bytes again made version 6, `Approved` in the operation's answer and in the list straight after.
- **Archive.** `POST .../assets/{assetId}:archive` was refused: 400 `INVALID_ARGUMENT`, "Asset ... is not an archivable asset type." The spec does not say which types can be archived; the sandbox's decal was archived on 2026-12-01. The Model stays on the account, `Active`, at version 6 (file A); it is used by no experience.
- **Outcome.** C1, C2, C3 and C5 hold; C4 does not: for a Model, an upload of the same bytes is approved at once, as the rollback is, so a rollback gains nothing over an upload. By `docs/16` §2.2, asset rollback is not built (option (d)). Two faults in rollout follow: the content type of a Model's `.rbxmx` (and, by the guide, `.rbxm`), and `state: archived` for a Model.

**`docs/14` order rows 13 and 14 on the sandbox** (`934af51`, 2026-12-05 14:07 to 14:09, reads only, the base project with `observe: [videoThumbnails, autoGeneratedLogRules, ignoredLogRules]` added).
- **The plan read all three.** It listed `autoGeneratedLogRules: none`, `ignoredLogRules: none` and `videoThumbnails: none` under "Observed", with no changes, exit 0. `--json` had each with `total: 0`, `failed: null` and `incomplete: null`: whole reads.
- **Raw answers** (`rollout api call`). The media list answered `{"data": []}` with no credential. The log-rule list answered `{"universeRegexes": []}` for `AutoGenerated`, `CreatorIgnored` and `CreatorCreated`, with the API key alone. So "none" is an empty list, not a missing list field.
- **`rollout check --kind`** for the three kinds: "no items" for each, exit 0.
- **The base project, which does not ask:** its plan showed only the asset history and the config revisions; the three were neither read nor shown.
- **Not covered.** The sandbox has no video, generated rule or ignored rule, so no property of these kinds was read, and every mark stays `documented`.

**Round 62 through the binary** (`1a59ecf`, 2026-12-05 15:18 to 15:19). The probe Model (`docs/09`, "The asset-rollback probe") was adopted in a scratch project with local state (`rollout state bind assets.probe <id>`, then `assets.probe: { type: model, file: model-B.rbxmx }`). The sandbox's own state was used only for plans.
- **A Model's file update.** The plan offered one update, `file: model-B.rbxmx (not uploaded by rollout yet)`, with its doubt, and listed the Model's six versions as observed. The apply wrote `file`: 1 updated, exit 0. The next plan had no changes. The Model read `revisionId` 7, and its content from asset delivery was file B, byte for byte. So rollout sent the `.rbxmx` as `model/x-rbxm`: Roblox refuses `application/xml`, which rollout sent before round 62. `asset.file` is marked `verified`; its doubt stays for the types not run.
- **The refusals,** each a plan that stopped with exit 1 before anything was sent:
  - the Model with `state: archived`: "Roblox refuses this write while `type` is `model`. Roblox does not archive Models ... (seen live on 2026-12-05)";
  - the Model with `file: model.gif`: "has the extension .gif, and Roblox accepts only .fbx, ... and .mov for this file";
  - the sandbox decal with a new `file` (a PNG made for the run): "Roblox refuses this write while `type` is `decal` ... give the asset a new label ...", with its documented source.
- **Unchanged.** The base project, whose decal has `state: archived`, plans clean as before.
- **The probe Model** is now at version 7 (file B). It stays on the account, unused.

**The fiftieth reading** (Claude Opus, of `0af1ce4`, everything since 0.7.0, on a snapshot, against a release bar widened to creates, removals, uploads, refused deploys and the cookie) **found one blocker: 0.8.0 is not released as it stood.**
- **F1, the blocker (no wrong answer needed).** `parse_desired` judges every asset file's extension against `content-types`, whether or not the plan would send the file. `rollout import` names an asset's download `file.bin`, since the asset kind's `file` has no `extension`. So a project that adopted an asset the documented way (`rollout state bind`, then `rollout import`) planned no change under 0.7.0 and is refused by 0.8.0 with exit 1, every environment with it. The same holds for an asset adopted with `--file-is-current` whose unchanged file is a `.gif`, a `.webp` or has no extension. Reproduced in the engine and end to end through the CLI. The way out the reading found: rename the file to an accepted extension and change the path. State keeps the record by hash, so nothing is uploaded.
- **F2 (misleads; not a blocker).** A file change for an asset that is not a Model is refused with "give the asset a new label". The change may come from no change of the owner's: a binding without `--file-is-current`, Roblox's `revisionId` moving, or a re-import after state is lost, where the decal's download is not its PNG. Then that advice uploads a second asset, and the way out is `rollout state bind <label> <id> --file-is-current`. 0.7.0 sent the update, which Roblox refuses by the spec, so the run failed there too.
- **Sound.** The reading found these sound:
  - every other kind's content types, and the assets' types as the table gives them;
  - extension case and names with dots;
  - what `refused-when` compares;
  - `leaves_items_open` in plan, apply and import;
  - `observe` and what import lets go of;
  - the row rule over the 12 filtered kinds, under an empty 200, a 404, a 429 and a 5xx, once and twice;
  - round 59's load checks and the refresh dates;
  - row 12 with and without the cookie through the CLI (the key alone: `check`, `plan` and `import` exit 0 and make no call that needs the cookie);
  - `init` and `schema`.
- **Regressions: none.** The forty-ninth reading's repros give the same outcomes, the same 45 old asserting repros fail by name, and the r49 sweep ran 116,452 runs with no harm, its silent and stuck counts identical to the forty-ninth's.
- **Limits it named:**
  - L1: rbxm, gltf, glb, tga and mov are not run live, and the documents named only tga and mov as changed.
  - L3: a Place's content update through `assets` is refused, though the spec allows it.
  - L7: some 0.7.0 asset patch files no longer load.
  - L8: a dotted key such as `creator.user: "1"` loads, but the schema warns.
  - L9: `rollout import` rewrites `rollout.yml` without comments, so it drops the schema line `init` writes.
  - The others are documented already.

**Round 63 on the sandbox** (`c497291`, 2026-12-05 16:33 to 16:35, reads only: plans of the base project with its config's values moved into files).
- **A mistake of the director's first.** The first project gave `conditionalRules` a `$json`. `conditionalRules` is not a property of the config kind: its properties are `conditionalRules.rules` and `conditionalRules.rulesOrder`. Loading said so, "unknown property; did you mean `conditionalRules.rules`?", and stopped before anything was read.
- **The values from files.** The project was then written with `entries: { $json: configs/InExperienceConfig.entries.json }` and `conditionalRules.rules: { $json: configs/InExperienceConfig.rules.json }`. The second file starts with a byte-order mark. The plan read state and the config, said "Plan: no changes.", and exited 0. Inline, the same values give the same plan.
- **A missing file.** With the entries file renamed, the plan stopped with exit 1 before it read state or anything from Roblox: "configs.InExperienceConfig.entries.$json: configs/InExperienceConfig.entries.json: no such file".

**The fifty-first reading** (Claude Opus, of `3067142`, rounds 63 and 64, on a snapshot, against the fiftieth's bar) **found one blocker: 0.8.0 is held again.**
- **B1, the blocker (no wrong answer needed).** An environment's override that names a `$json` file is read, then left out. `context.rs` merges the overrides of the environment as `rollout.yml` writes it. Round 63 put the resolved overrides only into the resolved project's environments. So the `{ $json: <path> }` map is merged into the base as if it were data. `check.rs` and `doctor.rs` do the same. Reproduced through the CLI with a fake Roblox:
  - **The base has entries.** The guide's own first example published the base's entries plus an entry named `$json`, exit 0.
  - **The base has none.** Every entry was taken away and the config published Immediate, exit 0.
  - **Both name files.** Only the base's file counted.
  - **The rules.** An override of the rules from files became a rule named `$json` and was skipped, exit 0.

  With the one call changed to the resolved environment, every case sends exactly what the same project sends inline. The tests had used the resolved environment, and round 63's sandbox run put files only in the base.
- **Sound.**
  - F1 and F2 are fixed. The fiftieth's F1 scenarios now plan as 0.7.0 did, and through the CLI `r50_c2` exits 0 with no changes.
  - Every other case of `$json` gives the inline result: base files, overrides over a file base, fragments, variables, `{}`, `null`, a `null` entry, a byte-order mark, and the first and additional imports.
  - Projects without `$json` take the same path as before.
- **Regressions: none.** The r49 sweep's 84 summaries are identical: 116,452 runs, no harm. The old repros give the same outcomes, apart from those that asserted F1 and F2.
- **Limits it named:**
  - A Place-type asset's file under `assets` is not guarded by `--publish`, as in 0.7.0.
  - The extension refusal comes before `refuse_sent`, so it lacks the way out.
  - The way out's command lacks `--env`.
  - A byte-order mark before the schema line loses the line, and a CRLF file ends up with mixed line endings.
  - A `$json` file with a duplicate key is read with the last value winning, where inline YAML refuses it.
  - The schema accepts `{ $json: 5 }` and `{ $json: x, other: 1 }`, which the loader refuses.

**Round 64 through the binary** (`3067142`, 2026-12-05 17:25 to 17:28). A scratch project kept local state, so the sandbox's own state was not touched. Everything on Roblox was a read.
- **The schema line through an import (L9).** The project was made with `rollout init --env sandbox --universe <id>`, which wrote the schema line first, and `state: datastore` was changed to `state: local`. `rollout import` then rewrote the file with 180 values, and the schema line was still its first line.
- **F1, the blocker.** The probe Model and the sandbox's decal were bound with `rollout state bind`, then `rollout import` ran. It wrote the Model's download to `assets/assets/probe/file.bin` and recorded it. The decal's download failed ("the response has no URL at `/location`": the decal is archived), so import gave the decal no `file`. The next plan said "Plan: no changes." and exited 0. Before round 64, the `.bin` file stopped that plan.
- **F2.** The decal was given `file: decal.png`, a PNG rollout has no record of. The plan stopped with exit 1. The message gave, in order:
  - the refusal, "Roblox refuses this write while `type` is `decal`";
  - the reason, which now begins "Roblox does not change the file of an asset in place unless it is a Model or a Place";
  - its documented source;
  - then "... record it as the item's own with `rollout state bind assets.decal <id> --file-is-current`: the next plan then has no change, and nothing is uploaded", with the real ID.

  That command recorded the file, and the next plan said "Plan: no changes." and exited 0, with a note that the file's identity is not read until an apply.
- **`$json` on a group.** `conditionalRules: { $json: x.json }` stopped the plan with "`$json` takes the whole value of one `json` property, and `conditionalRules` is not a property: it holds `conditionalRules.rules` and `conditionalRules.rulesOrder`. Write `$json` under one of them."
- **Not run here:** a `rollout.yml` that import creates, which gets `init`'s line (the alternative is an import with state in the sandbox's data store); a Place's file through `assets`; `.rbxl` and `.rbxlx`.

**Round 65 on the sandbox** (`f099308`, 2026-12-05, plans only, nothing applied). The `sandbox` environment was given an override that takes `configs.InExperienceConfig.entries` from a `$json` file. The base project writes `rolloutTest: "1"` inline, which is what Roblox has.
- **Before the fix** (`3067142`, 18:04). The file held `"rolloutTest": "2"`. The plan showed `entries: {"rolloutTest":"1"} → {"rolloutTest":"1","$json":"configs/sandbox-entries-changed.json"}`: B1, live. It was not applied.
- **After the fix** (18:27):
  - **The file held what Roblox has.** "Plan: no changes.", exit 0.
  - **The file held `"rolloutTest": "2"`.** `entries: {"rolloutTest":"1"} → {"rolloutTest":"2"}`, "Plan: 1 to update.", exit 0, with no `$json` anywhere in the output.
  - **The file had `rolloutTest` written twice.** The load stopped with exit 1, before anything was read from Roblox: "environments.sandbox.overrides.configs.InExperienceConfig.entries.$json: configs/sandbox-entries-dup.json: duplicate key `rolloutTest` at line 3 column 15, in an object of the file; a value that is published whole cannot take one of two, so write each key once".

**The fifty-second reading** (Claude Opus, of `f099308`, round 65, on a snapshot, against the same bar) **found no blocker: 0.8.0 may be released.**
- **B1 is fixed on every path it reached.** It ran seven cases: the fifty-first's five, a `null` member, and a file whose whole value is `null`.
  - Each case was written as an inline override and as a file override.
  - Each ran through 20 command lines: plan, apply, check, doctor, outputs, `state show` and `state bind`, as text and as `--json`.
  - The environment was given with `--env` and also chosen by the git branch.

  In all 140 pairs, the inline run and the file run gave the same exit code, output, requests and bodies.
- **A project with no `$json` is read as before.** A 3,239-line transcript of four such projects through every command was made from `3067142` and from `f099308`. The two differ only in the new `--env production` in the way-out sentence, and in a random lock token.
- **The duplicate-key reader.**
  - For 10,831 of 12,000 random files, and for 237 chosen texts, it gave `serde_json`'s value. The chosen texts cover numbers at the limits, escapes, surrogates, and nesting to a depth of 500.
  - It refused the 1,030 files with a duplicated key.
  - For the 139 malformed files, it gave `serde_json`'s own message.
- **The schema's `not`** refuses nothing the loader accepts. This was tested with 19 `json` properties and 23 values, in sections, overrides and fragments.
- **No regression.**
  - The r49 sweep's 84 summaries are identical: 116,452 runs, no harm.
  - The old repros give the fifty-first's results, apart from those that asserted B1.
- **Limits it named.** None meets the bar. L1 and L2 are to be fixed for 0.8.1, and the CHANGELOG lists both under "Known limits".
  - **L1.** `rollout import` over a `rollout.yml` whose lines end in CR alone takes the whole old file as the schema line. It writes a file that no command loads. This has been so since round 64; 0.7.0 kept no line.
  - **L2.** Take an import for a second environment whose config has no conditional rules, where the project sets them. It writes `rules: null` and `rulesOrder: null` into the override. That leaves an empty `conditionalRules` group, and the next command stops with "unknown property". 0.7.0 does the same.
  - **L3.** An additional import keeps an override that names a file as written. So the next plan sets Roblox's newer values back to the file's. The guide documents this under "Importing".
  - **L4.** The way-out command does not quote an environment name that has a space in it, and it has no `--project`.

**0.8.0** was prepared at 19:28 on 2026-12-05 from the fifty-second reading's commit plus its documents: the version is 0.8.0 and `CHANGELOG.md` has its section.

**0.8.0 released** (2026-12-05).
- Pull request 18 passed CI on Linux, macOS and Windows (26, 29 and 33 minutes) and was merged at 20:10. `v0.8.0` was tagged on the merge, `99dabab`, whose tree is the reviewed `fd5a21a`'s.
- The release workflow ran from 20:10 to 20:53: Verify, then five builds and a draft.
- Every checksum in `SHA256SUMS` matched. The Windows binary printed `rollout 0.8.0` and the spec `92a113929b`.
- The notes were set from `CHANGELOG.md`, and the release was published as the latest at 20:55.
- The schema URL that `rollout init` writes, `https://raw.githubusercontent.com/nightcycle/rollout/v0.8.0/schema/rollout.schema.json`, served the file (HTTP 200), identical to `schema/rollout.schema.json`.

**M9's done-when test** (`docs/10`: "a new user can install rollout, import an existing experience and run a clean `plan` by following the documentation alone"). **Passed on 2026-12-05 at 20:56.**
- **The new user.** A Claude Sonnet agent that had never seen rollout was allowed to read only `README.md` and `docs/guide/`, and to run nothing. It wrote a bash script for a person on Windows with Git Bash and Rokit: install into a new folder, set credentials, import an existing experience, check the setup, and plan. It was told to keep state in local files, because the sandbox's data store holds another project's state.
- **The run.** The director ran the script as written, in a new folder outside the repository, with the sandbox's IDs and the credentials from `.env`. Nothing on Roblox was written.
  - **The first run** stopped after `rokit add` with exit 141. The script piped `yes` into `rokit add` under `set -o pipefail`, and Rokit, already trusting the tool, read nothing. That is a scripting slip, not a gap in the guide: Rokit had already installed 0.8.0. That one line was changed to the guide's own command, `rokit add nightcycle/rollout`.
  - **The second run** took 37 seconds and exited 0:
    - Rokit installed 0.8.0 from the published release, and `rollout --version` printed `rollout 0.8.0`.
    - The script wrote `rollout.yml` by hand with `state: local` and the environment, as the state page says. `rollout import --env production --universe <id>` then read 19 experience properties, the start place, a pass, a product, a thumbnail and 16 experiments. It downloaded three files and wrote 167 values and local state. It skipped three kinds that the sandbox itself refuses: analytics alerts (not enrolled) and ad creatives and campaigns (no ad account), each HTTP 403 with the key and with the cookie.
    - `rollout doctor --env production` said `Result: ok`, and listed 19 scopes to read and 5 to apply.
    - `rollout plan --env production` said "Plan: no changes."
- **What the new user found hard** (12 points; the main ones):
  - The guide names `rollout init` but never shows its usage.
  - The page where the key is made does not list the key's scopes. It points to `rollout doctor`, which needs a key first.
  - Step 5's bare `rollout plan` fails in a folder made by steps 1 to 4: it is not a git repository and has no `branches`.
  - Whether a project needs the cookie before its first import is not said.
  - The guidance on `.rollout/` in `.gitignore` differs between the state page and the continuous-deployment page.
  - `rokit add`'s trust prompt has no scripted form.

  These are for a docs round.

**M9's test again, after the docs round** (round 67, `7dc61e7`; 2026-12-05 21:22). A second agent was a new user under the same brief, with only the guide and the README. It wrote its script from the new getting-started page: `rokit init` and `rokit add`; `rollout init --env production --universe <id>`; `state: datastore` changed to `state: local`; the key alone in `.env`, with no cookie; then `rollout import --env production` without `--universe`, `rollout doctor --env production` and `rollout plan --env production`.
- **The run.** The director ran the script unchanged, with the cookie unset. It took 33 seconds and exited 0.
  - `init` wrote `rollout.yml` and `.gitignore`.
  - The import wrote 149 values. It listed 29 skipped items, each with its reason. The 18 properties that only the cookie reads gave "this operation only accepts a cookie; set ROBLOSECURITY". Six localization kinds gave the same for the translators, or for the experience's language that the other kinds need. Analytics alerts and ads gave HTTP 403, as before.
  - Doctor said "nothing this project sets needs a cookie" and `Result: ok`.
  - The plan said "Plan: no changes."
- **What this second user still found unclear** (14 points; the main ones):
  - `rollout init` is described in step 3, after `.env` is written in step 2.
  - The three `manage` scopes are listed under "read scopes".
  - Doctor's exit code when the result is not ok is not given.
  - `rokit add` asks at the terminal, so a script cannot answer it.

**The fifty-third reading** (Opus, offline; 2026-12-05). It read `4107846` (round 66 and the pin of creator-docs `1527460`) against 0.8.0's `99dabab`. **Verdict: not as it stood.** It found the five failing tests (round 68 fixes them) and F1.
- **F1.** A second-environment import can still leave the project unloadable, with no wrong answer from Roblox. It is not a regression: 0.8.0 does the same.
  - Take a group with two members, where the environment's override gives one member from a `$json` file that holds `null`, and Roblox has nothing for the group.
  - Import writes `null` for the other member. The group is then empty, and every later command for that environment stops with the empty-group message.
  - The guide said that this import "still loads". Round 69 fixes it.
- **F2.** A schema line ended by U+0085, U+2028 or U+2029, which the YAML reader takes as line breaks, still gives an unloadable file after import. No editor writes such a file. Round 69 fixes it.
- **What round 66 fixed, shown on both commits.**
  - **`put`.** On 0.8.0, an ordinary second-environment import dropped the environment's overrides for the whole section, whenever the override held `null` on the path import wrote.
    - The next `apply --env staging --yes` exited 0. It took a config entry away on Roblox and changed the section's other config.
    - In a nested case, `visibility: private` was lost, and the next plan offered to make staging public.
    - On `4107846` everything is kept, and apply sends nothing.
  - **Files.** Lone-CR files and rules-`null` files now load after import.
  - **Way-out commands.** In a POSIX shell, all 22 pastes give the intended arguments.
- **The new pin.** Of the 148 operations the definitions and patch files name, the requests rollout builds are the same for every credential, and no response field a definition reads was removed, renamed or retyped. Doctor's 19 read scopes are unchanged. Two limits come from the pin, and round 70 handles both:
  - **L2.** The universe update's `updateMask` now says fields outside a list "are accepted but not applied", and `visibility` is outside it.
  - **L3.** The asset update and the asset operation poll now list `universe-places:write` and `universe:publish`, each "accepted instead of `asset:write`". Doctor asks for all three.
- **Other limits.**
  - **L1 (to document).** Two empty answers at an additional import, at the read and at its confirmation ten seconds later, make import write `entries: null` and `conditionalRules: null` for that environment. Later shared changes are then not offered to it.
  - **L5 (round 69).** Way-out commands in PowerShell 5.1 fail for a name holding `"` or `’`. A relative `--project` fails from another folder. An environment named `-x` is printed so that clap refuses it.
  - **L6 (round 69).** Import's "N values added" counts a group `null` and the members it replaced.

**Round 68 on `dev`** (`610e63d`). It makes the suite pass with the new pin.
- **Tests.** The five tests now assert the new document's facts: the localization operations, reads and writes, list no OAuth 2, and a field description is longer. Their scope, key and cookie assertions are unchanged.
- **Patch files.** The two localization patch files no longer add OAuth 2 back: the new pin dropped it from all 26 operations they cover. All 14 are still active.
- **The decision.** A scope marked `firstPartyOAuthOnly` stays a scope of the transport, as a Proposed row in `docs/11`. The pin marks 196 operations, 40 of them used by the definitions.
- **The director's corrections to the round.**
  - The used count is 40: the worker counted 33.
  - OAuth 2 was dropped on the writes as well as the reads.
  - The guide's scope list is introduced as doctor's list less one.
- **Gate.** The director ran it in the round's own worktree and target directory.

**The target-language read, probed** (2026-12-05 21:42; read-only, on the sandbox, by `rollout api call`). The document lists `GET gameinternationalization/v1/automatic-translation/languages/{languageCode}/target-languages` for an API key only, with scope `universe.localization:read`. It feeds the `language` kind's `targets` read.
- **With the key only:** HTTP 403, `Scope not authorized.`
- **With the cookie only,** through a project patch file in a scratch folder: HTTP 200, with `sourceLanguage` `en` and a `targetLanguages` list.

So no key can make this read, and the cookie can. Until now rollout sent only the key, so the value was always unknown, and `rollout doctor` listed `universe.localization:read`, which no key can be given. Round 70 adds a patch file.

**Rounds 69 and 70 on `dev`** (`c5b975d`, `3e5da7e`; 2026-12-05). The two rounds were written in parallel, on separate files. The director's gate passed on round 69 alone (4,946 tests), and again on the two together (4,949 tests, 22:43), each in the round's own worktree and target directory.
- **Round 69: the fifty-third reading's F1, F2, L1, L5 and L6.**
  - **F1.** Import judges a group by its values as the project loads them. When a member comes from a `$json` file that holds `null` and Roblox has none of the group's values, import leaves the group as written and prints a note.
  - **F2.** The schema line ends at every line break the YAML reader knows. A test over every character pins the set.
  - **L5.** A way-out argument that starts with `-` is joined to its flag.
  - **L6.** A group's `null` is counted once.
  - **L1.** It is documented.
  - **A residual the worker named:** a whole group written as `{ $json: … }`. This cannot reach import: the loader refuses `$json` on a group (`docs/guide/project-file.md`).
- **Round 70: the new pin's corrections.**
  - **`target-languages-read-cookie`.** The target-language read takes the cookie, from the probe above. So `language.automaticTranslationAllowed` is 🍪, and doctor lists no `universe.localization` scope.
  - **`asset-scopes-are-alternatives`.** The asset update and the asset operation poll keep `asset:write` only, as 0.8.0 asked.
  - **`experience.visibility`.** It has a `doubt:` that quotes the new document. The README counts 31 in doubt; it was 30.
  - **The director's corrections.** The new patch file's reason had said the `firstPartyOAuthOnly` flag means no key can have the scope; the evidence is the key-scope catalog and the 403. The guide's sentence on the scope list now holds for 0.8.0 and after. An extra blank line in `docs/11` was removed when the two rounds were joined.

**The new build on the sandbox** (`3e5da7e`, the pin of creator-docs `1527460`; 2026-12-05, 22:44 to 22:46). Read only: `doctor` and `plan`.
- **In the director's scratch project** (data store state, the key and the cookie):
  - Doctor listed 23 scopes for the key: the guide's 18 and the five data store scopes. None of them is a localization scope.
  - The apply scopes were `asset:write`, `developer-product:write`, `game-pass:write`, `universe.place:write` and `universe:write`. `universe:publish` was not among them, so the asset patch file works.
  - The patch files read "Overlays (16 built-in, 0 project) all active", and the result was `Result: ok`.
  - The plan said `Plan: no changes.` and exited 0.
- **In the second new user's project** (local state, the key only): doctor listed 18 read scopes, exactly the list in the guide's getting-started, and `Result: ok`.

**The fifty-fourth reading** (Opus, offline; 2026-12-05). It read `3e5da7e` (rounds 67 to 70) against 0.8.0 (`99dabab`), each from a fresh archive with its own target directory, and compared both with `4107846`. The gate passed on `3e5da7e` (4,949 tests). **Verdict: not by the letter of the bar, because of one finding.**
- **Finding 1, a regression from 0.8.0.** Import dropped the `# yaml-language-server:` first line when the line held U+FFFD. Round 69's `schema_line_for` read the file with a lossy decode and refused a line that held U+FFFD, to catch bytes that are not UTF-8. The loader already refuses such a file, so the test only ever caught a real U+FFFD. 0.8.0 and `4107846` kept the line. The project still loaded and meant the same; the editor lost its schema hint.
- **The fifty-third's findings are fixed:** F1 in both shapes; F2 (the NEL, LS and PS shapes load after import); L5 (all 8 way-out pastes give the intended arguments, in Git Bash and in PowerShell 5.1); L6 (a collapsed group is counted once); and L3 (an asset project's apply scope is `asset:write` alone, as in 0.8.0).
- **Round 69's group collapse**, in 16 additional-import shapes through the CLI. No shape that loaded before import is unloadable after it, no override that should stay is dropped, production's plan is unchanged, and a second import changes nothing. On 0.8.0, 9 of the 14 shapes that loaded before were left unloadable for staging.
- **Requests by credential**, over the 168 operations either release names: only the target-language read changes, from the key to the cookie. Doctor's read scopes go from 19 to 18, exactly the guide's list.
- **`experience.visibility`'s doubt** is printed by plan and apply, and given in `--json`. The request and the exit codes are unchanged.
- **No other regression.** The r49 sweep's 84 summaries still read HARM 0, SILENT 0, STUCK 0.
- **Limits not in the documents:**
  - doctor without `--env`, outside a git repository, checks nothing and still ends with `Result: ok`;
  - the F1 note advises a `null` even where the plan already shows no changes;
  - a shared `$json` file that holds `null` leaves the project refused, as in 0.8.0;
  - with `state: local`, an import whose every read fails exits 0;
  - the continuous-deployment `.gitignore` lines left a stopped write's `.tmp` file trackable.

**Fixed by the director in `b890fbd`** (2026-12-05).
- `schema_line_for` decodes up to the first byte that is not UTF-8, as `4107846` did, and still ends the line at CR, LF, NEL, LS and PS. A test pins U+FFFD, an accented letter, trailing spaces, a file of one line, and a line cut short by a byte that is not UTF-8.
- The guide now says what doctor does without `--env` and when import exits 1. It also ignores `.rollout/state/**/*.tmp`, checked with `git check-ignore`.
- The gate passed (4,950 tests).

**The reading's follow-up** (of `b890fbd`, offline).
- Finding 1 is fixed: the U+FFFD line is kept, and import and the next plan exit 0. A first line with a Latin-1 byte is still refused with exit 1, and the file is left unchanged. The 15 file shapes of F2 behave as on `3e5da7e`.
- Three of the four guide passages were true. The fourth, on import's exit codes, held only for data store state. With `state: local`, a first import whose universe read answers 404, 403 or 503 exits 0 with warnings and writes only state. `89fba57` corrected the guide and the changelog.
- A footnote: an import that is killed can leave `rollout.yml.tmp` in the project folder, and the `.gitignore` lines do not cover it. A deploy job does not run import.

**0.8.1 released** (2026-12-06).
- The version bump, `817f395`, changed only the ten workspace crates' versions in `Cargo.lock`. The gate passed (4,950 tests).
- Pull request 19 passed CI on Linux, macOS and Windows (30, 16 and 46 minutes) and was merged at 00:59. `v0.8.1` was tagged on the merge, `7e2423c`, whose tree is the reviewed `89fba57`'s.
- The release workflow ran from 00:59 to 01:30: Verify, then five builds and a draft.
- Every checksum in `SHA256SUMS` matched. The Windows binary printed `rollout 0.8.1` and the spec `15274606f1`.
- The notes were set from `CHANGELOG.md`, and the release was published as the latest at 01:31.
- The schema URL that `rollout init` writes for 0.8.1 served the file (HTTP 200), identical to `schema/rollout.schema.json`.
- **Rokit 1.0.0, in the second new user's project.** `rokit update nightcycle/rollout` changed `rokit.toml` to 0.8.1 but downloaded nothing, and `rollout` then failed with "The system cannot find the path specified. (os error 3)". `rokit install` downloaded the release, and `rollout --version` printed `rollout 0.8.1`. Every changelog section from 0.2.0 on had said to run `rokit update` alone. The changelog, the published 0.8.1 notes and the getting-started guide now say to run `rokit install` after it.
- Pull request 16 and issue 15 were closed: `main` pins creator-docs `1527460`, and the spec watcher's run on `7e2423c` found nothing newer.

**Rounds 71 and 72 on `dev`** (`f7f5085`, `d0face5`; 2026-12-06). The director's gate passed on round 71 alone (4,957 tests), and again on the two together (4,984 tests and 40 definitions, at 02:43), each in a worktree with its own target directory.
- **Round 71: the fifty-fourth reading's first limit.**
  - Doctor chooses its environment as `check` does. Outside git, or on a detached HEAD, with neither `--env` nor `--universe`, it stops with plan's error and exits 1.
  - A doctor that checked nothing against Roblox ends `Result: nothing was checked against Roblox: no universe is selected.`, exits 1, and gives `"healthy": false` in `--json`.
  - `rollout init` ends by naming `--env`, and `--project` when it was given a folder.
  - **The director's corrections.** Two doctor tests ran on a project without `--env`. The CLI tests' scratch folders are inside the checkout, and CI checks pull requests out on a detached HEAD, so both failed when tried that way; they now name the environment. Init's next line had dropped `--project`.
- **Round 72: the asset quota report** (`docs/14` §12, rank 1). `assetQuotas` is read only when the project names it in `observe`. The user is the owner the universe read gives as `users/<id>`, taken through a context value with the new `strip-prefix` key. An observed kind may now have context values.

**The asset quotas on the sandbox** (`d0face5`; 2026-12-06, 02:44 to 02:45; reads only). The director's scratch project was given `observe: [assetQuotas]` for one plan, then put back as it was.
- **The plan** exited 0. It said `assetQuotas: none read (a row of the list had no usable ID, so it is not counted)`, with the warning `list assetQuota: /path: expected an item ID, found no usable ID; the item was skipped (x6)`. The list call answered with six rows, so the owner was read and its prefix taken off as the definition says.
- **The answer itself,** by `rollout api call` with the owner from the universe read: six items on one page, with no `nextPageToken`. Each item had four fields: `quotaType`, `assetType`, `capacity` and `period`. No item had `path`, `usage` or `usageResetTime`. The document marks no field of `AssetQuota` required, so the answer does not contradict it.

  | `quotaType` | `assetType` | `capacity` | `period` |
  |---|---|---|---|
  | `RATE_LIMIT_UPLOAD` | `AUDIO` | `"100"` | `MONTH` |
  | `RATE_LIMIT_UPLOAD` | `VIDEO` | `"20"` | `DAY` |
  | `RATE_LIMIT_CREATOR_STORE_DISTRIBUTE` | `DECAL` | `"10"` | `MONTH` |
  | `RATE_LIMIT_CREATOR_STORE_DISTRIBUTE` | `MESH_PART` | `"10"` | `MONTH` |
  | `RATE_LIMIT_CREATOR_STORE_DISTRIBUTE` | `MODEL` | `"10"` | `MONTH` |
  | `RATE_LIMIT_CREATOR_STORE_DISTRIBUTE` | `PLUGIN` | `"2"` | `MONTH` |

- Every value of the three enums is one the definition lists.
- `usage` and `usageResetTime` are probably left out because nothing was used: proto3 JSON leaves out a zero. That has not been confirmed with a quota in use.
- Round 73 makes the ID from `assetType` and `quotaType`, and marks `usage` and `usageResetTime` as left out when unset.

**Round 73 on `dev`** (`10c0345`; 2026-12-06). The gate passed (4,989 tests, at 03:38).
- `assetQuota`'s list ID is `[/assetType, /quotaType, /period]`, for example `AUDIO/RATE_LIMIT_UPLOAD/MONTH`. The label is still the two types, and import numbers a label that is taken.
- `usage` and `usageResetTime` are `omitted-when-unset`.
- **The director's change.** The worker's first version made the ID of the two types alone. A daily and a monthly limit on the same uploads would then have been one quota, and the second would have been dropped without a warning. The period was added: a real quota always carries one (the spec's `Period` calls `UNSPECIFIED` invalid, and all six live items had one). The docs now say that the two fields were probably left out because nothing was in use, not that they were.

**The asset quotas on the sandbox, with round 73** (`10c0345`; 2026-12-06, 03:29 to 03:30; reads only). The scratch project was again given `observe: [assetQuotas]` for two plans, then put back as it was.
- The plan said `assetQuotas: 6 in all` and showed each quota under its label and ID, for example `audioRateLimitUpload (AUDIO/RATE_LIMIT_UPLOAD/MONTH): quotaType: rateLimitUpload, assetType: audio, capacity: 100, period: month`. It printed no warning, ended `Plan: no changes.` and exited 0.
- `--json` gave the six with `usage` and `usageResetTime` null, `unknown` empty, and `"warnings": []`.
- `e281c97` marks `quotaType`, `assetType`, `capacity` and `period` `probed`. `usage` and `usageResetTime` stay `documented`. The README counts 36 probed; it was 32. Its gate passed (4,989 tests).

**The fifty-fifth reading** (Opus, offline; 2026-12-06). It read rounds 71 to 73 and `e281c97` against 0.8.1 (`7e2423c`), from fresh archives of `7e2423c`, `d0face5`, `10c0345` and `e281c97`, each with its own target directory. **Verdict: 0.9.0 can be cut from `e281c97` plus a version bump.** No finding meets the bar, and nothing regressed from 0.8.1.
- **Checks.** `d0face5` passed every check (4,984 tests), and `e281c97` with git hidden (4,989 tests).
  - The CLI and engine tests gave the same results with git hidden, on a detached HEAD and on a branch.
  - The 49 predecessor probes failed with the same names on 0.8.1 and on `d0face5`. The r49 sweep's 84 summaries were the same on both, with HARM 0.
  - The repros of r50 to r54 differ only where intended: the asset-quotas operation in the operation lists, doctor's new result lines and exit codes, and init's next line.
- **Finding 1, intended:** doctor's exit codes change. Without `--env`, outside git or on a detached HEAD, it exits 1, `--offline` included. On a branch no environment names, it says nothing was checked and exits 1. A CI step that runs doctor without `--env` on a detached checkout passed on 0.8.1 and fails on 0.9.0. The changelog must say so.
- **Finding 2, the same in 0.8.1:** doctor says ok when no credential is set. With `state: local`, or with no project, it prints `API key: not run - ROLLOUT_API_KEY is not set` and `Result: ok`, having sent no request. In CI, a missing secret makes doctor pass.
- **Finding 3:** in a folder with no `rollout.yml`, doctor ignores `--env` and says to pass `--universe`. `check` says that `--env` needs a project with that environment.
- **Finding 4, the asset quotas, limits only.** The live answer gave the same result through plan, `--json`, import, outputs, `state show`, check and a second import.
  - Before the first import, a second label for one limit follows the order of Roblox's answer.
  - A label moves (`imageRateLimitUpload3`) if a quota's period changes.
  - A type holding `/` could join two rows into one ID.
  - A missing type or period skips the item, with a warning.
  - An empty list sent as `{}` is read as "none read".
  - The universe is read twice on a run that observes the quotas.
  - A group-owned experience also prints the context warning and the `rollout patch new` hint.
  - A context value of `users/..` would send a path with `..` in it.
  - Past twenty items, the heading says "the newest", though the list has no order.
  - The sweep's 56 damaged answers each exit 0, with the plan still offering its change. A failed universe read stops before the quota call.
- **Finding 5:** `strip-prefix` takes a prefix off a number's text, where `docs/13` said a number does not start with the prefix. A blank prefix loads.
- **Finding 6:** init's next line ends in a full stop, which breaks the command if it is pasted with it.
- **Finding 7:** the project-file guide's table of how an environment is chosen gives doctor plan's row, and has no `check`. `docs/14` §12 still says every property is `documented`; the director's `e281c97` missed it.
- **The director's choice.** 0.9.0 already changes doctor's exit codes, so findings 2, 3, 5, 6 and 7, the heading's "newest", the `..` path and the label order go into round 75 before the release. The rest are recorded as known limits.

**Round 75 on `dev`** (`ca70ee8`; 2026-12-06). The gate passed (4,995 tests, at 05:50). The worker also ran the `rollout` crate's tests on a detached HEAD (823 passed).
- Doctor without `ROLLOUT_API_KEY`, and without `--offline`, exits 1 with `"healthy": false`: `Result: ROLLOUT_API_KEY is not set, so nothing that needs it was checked against Roblox: set it, or pass --offline.` A cookie that is set is still checked. With no universe either, one line says both.
- Doctor with `--env` in a folder with no `rollout.yml` stops with `check`'s error, `--env requires a project with that environment`, and exits 1, `--offline` included.
- Init's next line ends with the command: `Next: set ROLLOUT_API_KEY, then run: rollout doctor --env production`.
- An observed kind with no sort says "the first K shown"; one with a sort keeps "the newest". The director made the error for a section of an observed kind say "the items it reads" too.
- Loading refuses a blank `strip-prefix`, and `docs/13` now says a number's text has the prefix taken off.
- The client refuses a path parameter that is exactly `.` or `..` (`ClientError::DotSegment`), and apply counts it as not sent. `...`, `a.b` and `%2e%2e` are encoded as before.
- Docs: the project-file guide's table of how an environment is chosen covers `plan`, `apply`, `doctor` and `check`; `docs/14` §12; `docs/04`, `docs/07`, `docs/11`, `docs/13` and the getting-started guide.

**Round 74, run live on the probe Model** (2026-12-06, 05:04 to 05:30; writes to the probe Model only). Built from round 74's commits, which stay off `dev` until 0.9.0 is cut. The director's scratch project was round 62's: `assets.probe`, a Model at version 7, was given a 6,005,299-byte `.rbxmx`, and a project patch file lowered `above` to 1,000,000 and `chunk-size` to 5,242,880 on both targets, so that the file went in two chunks.
- **The plan's note read as a skip** (`d4b44ee`): `(the local file changed; apply will skip this: sent in 2 chunks of up to 5242880 bytes (Roblox's multipart upload, EXPERIMENTAL))`. Apply does send the file. `0e7a7fc` makes it a plain note, and its test pins the text.
- **Base64 MD5 was refused.** The first apply's start call answered `HTTP 400: Invalid MD5 checksum.` Nothing had started, so nothing was aborted. Exit 1.
- **The first chunk's start position was missing.** With hex MD5, given by the patch file, the start was accepted. rollout refused the answer before sending a chunk (`upload URL 1 of the answer has no usable start position (/contentStart)`) and aborted. Exit 1.
- **The answer's shape**, seen through a start made by `rollout api call` and then aborted, with the URLs' paths and queries hidden. `operationPath` is `operations/<id>`. Each of the two URLs has `httpVerb: PUT`, a URL on `s3.amazonaws.com`, `expirationTimeMs` (an absolute time in milliseconds, about two weeks ahead), `chunkNum` from `"1"`, and `contentLength`; every number is text. The first has no `contentStart`, because proto3 JSON leaves out a zero; the second has `"5242880"`.
- **Round 74c** (`9a29d41`): `md5-encoding: hex` in `asset.yml`, and a new key, `url.omitted-when-zero`, that names `offset`.
- **The update went through** (`9a29d41`; the patch file now lowered only the sizes): `assets.probe: updated`, `wrote: file`, exit 0, in 11 seconds. The two `PUT`s had no `Content-Type`, and each chunk's `ETag` went back as the storage gave it, quotes included. State recorded revision 8 and the file's hash.
- **Checked.** The next plan had no changes, and showed version 8, moderation approved. Version 8, read back through asset delivery (`GET apis/asset-delivery-api/v1/assetId/{assetId}/version/{versionNumber}`, gzip), was 6,005,299 bytes with the local file's SHA-256.
- **Not run:** the create path, since one test Model is allowed. Chunks smaller than 5 MiB were not tried. `9729f62` records the run in `asset.yml`, `docs/13`, `docs/14`, the project-file guide and the README. Marks are unchanged: `file` was already `verified` through the one call.

**The fifty-fifth reading's follow-up** (Opus, offline; 2026-12-06, 05:19 to 06:44). It read round 75 (`ca70ee8`) against `e281c97`, each from a fresh snapshot with its own target folder, and read the first version bump (`aef56f0`) without building it. **Verdict: 0.9.0 can be cut from `ca70ee8` plus a version bump.** No finding meets the bar, the reading's findings 2 to 7 are fixed, and every difference from `e281c97` is one round 75 intended.
- **Checks.** The gate on `ca70ee8` with git hidden passed (4,995 tests). The `rollout` crate (823 tests) and the engine (1,889) gave the same results with git hidden, on a detached HEAD and on a branch. The 49 predecessor probes, the r49 sweep's 84 summaries and the repros of r50 to r55 match `e281c97`, except where round 75 meant them to differ.
- **Doctor's matrix with credentials**, 960 rows a build: four git states, three projects, four credential sets (key and cookie, key only, cookie only, neither), four flag sets and four modes, and `check`. 208 doctor rows changed and no `check` row. 128 are `--env` with no project, which now exit 1 with `check`'s error; 80 have no key and no `--offline`, which now exit 1 with the no-key line. No row without `--offline` ends ok without the key's read. With `--offline` no row sends a request, and credentials do not change the result. A machine with only a cookie now fails doctor, as designed; `plan` still runs there.
- **The dot-segment refusal.** Only `.` and `..` are refused. An empty value, `...`, `a.b`, `%2e%2e`, `.%2e`, `a/..` and the other values tried are sent as before. `e281c97` sent `PATCH` and `DELETE .../secrets/..` with the key, a URL that resolves to `.../universes/100/`.
- **Finding 1, intended:** the two new doctor exit codes. A CI job with only a cookie secret that runs doctor passes on 0.8.1 and fails on 0.9.0. The changelog says so.
- **Finding 2:** no test of apply's mapping of the refusal to "not sent".
- **Finding 3:** `docs/07` could be read as if `--offline` excused `--env` with no project, and the changelog did not say.
- **Findings 4 and 5, limits unchanged from `e281c97`:** with `--offline`, a missing key is ok while a missing cookie for a project that needs one is not; the asset-quota limits recorded before; import binds only the 20 quotas shown of 30.
- **The director's choice.** Findings 2 and 3 were fixed before the release, in round 75b.

**Round 75b on `dev`** (`fdad174`; 2026-12-06). `round75_tests.rs`, made from the reading's probe, with kinds over real spec operations:
- an update or removal of an item whose ID is `.` or `..` fails with the refusal, sends no write, keeps the binding and leaves nothing pending;
- a create of a kind whose IDs Roblox assigns, with `..` in its path, leaves no pending entry;
- a create of an `id: label` kind named `..` is not sent;
- `...`, `a.b` and `%2e%2e` are written and removed as before.

**The director's check:** with the mapping broken (the refusal counted as an unknown outcome), only the pending-entry test failed. For an update, a removal or an `id: label` create the two outcomes look the same from outside; only a create that is written down as pending before it is sent tells them apart, so the test the reading suggested (an update and a removal) would not have caught it. `docs/07`, `docs/11` and the changelog now say that `--env` with no `rollout.yml` exits 1, `--offline` included.

**0.9.0 released** (2026-12-06).
- The version bump, `6082a7e`, changed only the ten workspace crates' versions in `Cargo.lock`, `Cargo.toml` and the changelog. The gate passed on a clean snapshot on a detached HEAD (4,999 tests).
- The new build ran doctor and plan on the sandbox, read only: the key, cookie and state checks were ok, `Result: ok`, and `Plan: no changes.`
- **Pull request 20's first CI run failed on Linux and macOS**, in one test: doctor's check that it writes no file in its project found a new `.git/objects/maintenance.lock`. Doctor wrote nothing. The test's own `git commit` had started `git maintenance run --auto --detach`, which on those systems runs on in the background and took its lock while doctor ran; Windows passed. `ea636ac` turns git's automatic maintenance off in the two test helpers that make commits: with git's trace, a commit then starts none. The gate passed again (4,999 tests).
- The second run passed on Linux, macOS and Windows (28, 34 and 42 minutes), and the pull request was merged at 08:50. `v0.9.0` was tagged on the merge, `fd17d89`, whose tree is `ea636ac`'s.
- The release workflow ran from 08:50 to 09:35: Verify, then five builds and a draft.
- Every checksum in `SHA256SUMS` matched. The Windows binary printed `rollout 0.9.0` and the spec `15274606f1`.
- The notes were set from `CHANGELOG.md`, and the release was published as the latest at 09:36.
- The schema URL that `rollout init` writes for 0.9.0 served the file (HTTP 200), identical to `schema/rollout.schema.json`.
- **Rokit 1.0.0, in the second new user's project:** `rokit update nightcycle/rollout` changed `rokit.toml` from 0.8.1 to 0.9.0, `rokit install` installed it, and `rollout --version` printed `rollout 0.9.0`.

**Round 74 on `dev`** (`31977a1` to `9761ebd`; 2026-12-06). Rebased onto the release's merge; its tree is the one gated on `ea636ac` (5,069 tests). It brings chunked uploads (`docs/13`, "A file sent in chunks"), run live on the probe Model the same morning (above). It is in no release yet.

**The fifty-sixth reading** (Opus, offline; 2026-12-06, 09:39 to about 10:28, and 2026-12-07, 13:08 to 13:52; the account's usage limit stopped it in between). It read round 74 (`fd17d89..9761ebd`) against `fd17d89`, each from a fresh snapshot with its own target folder. No socket was opened: the transports were doubles, and what reqwest does was read in its source or seen in a request that was built and not sent. **Verdict: 0.10.0 can be cut from `9761ebd` plus a version bump.** No finding meets the bar.
- **Checks.** The gate on `9761ebd` with git hidden passed (5,069 tests, 40 definitions). The `rollout` crate (824 tests) and the engine (1,927) gave the same results with git hidden, on a detached HEAD and on a branch. Against `fd17d89` the only test names that differ are the 34 new chunked ones; the r49 sweep's 84 summaries are identical, and the CLI probes of r50 to r75 and doctor's matrix differ in one timestamp line. Both helpers that commit still turn git's maintenance off.
- **The storage request.** Through the CLI with a key and a cookie, every storage `PUT` carried no credential and no header of rollout's; Roblox's calls carried the key. A 500 from the storage was sent again three times, each with no header, then the upload was aborted. A 307 was not followed. `http://`, a URL with no scheme, `javascript:`, `file:` and `data:` URLs, and any verb but `PUT`, were refused with no request. With plain URLs no output quoted a URL: the report, the warnings, the state file, stdout, stderr and `--json`.
- **The sweep.** 697 single damaged answers and 13,425 pairs, over a model of the asset API and the storage: at most one abort a run and none after an accepted completion; no duplicate create, no claimed ID or revision, and no storage request with a header. A completion is sent twice only after a 429. The one duplicate create is the one the one-call upload shares (a poll that reports failure for a create that was made), and is not a kind seen live.
- **Sizes.** A file of exactly `above` goes in one call and `above + 1` in two chunks; an exact multiple has no empty last chunk; 10,000 chunks pass and 10,001 are refused in the plan; above 4 GiB the arithmetic is `u64` throughout (read, not run).
- **Finding 1:** a file that changes between its hash and its last chunk's read is sent as a mix. If Roblox does not check the whole-file MD5 (not known), apply ends ok and state records the hash of a file that was not sent. The next plan offers the file again.
- **Finding 2:** a signed URL is quoted in a failed chunk's error when the URL holds `(`, `)` or `,` after the host, or `'` in the path, and the `PUT`'s last attempt fails to connect. `scrub_urls` stops at those characters, and reqwest's error quotes the URL. A URL in the wrong field of the start answer is also printed: the verb and the expiry as they are, and a number field up to 60 characters.
- **Finding 3:** when another property changes too, the ordinary update is sent before the file is examined. A file that changed after the plan, or that needs 10,001 chunks, then fails with the other property written, and the error does not say so.
- **Finding 4:** a URL with a user name and password is accepted, and reqwest sends them as `Authorization: Basic`. They are the URL's own, not rollout's.
- **Finding 5:** `https://evil.example\@storage.example.test/up` is named as `storage.example.test` in messages and sent to `evil.example`. There is no allow-list: any `https` host is sent the chunk's bytes, with no credential.
- **Finding 6:** two URLs for one chunk number are refused only when they sort next to each other; one URL given three times is accepted; a URL with no usable host is refused only at its turn, after earlier chunks went.
- **Finding 7:** after a completion that answered 5xx or dropped, the abort is sent, to an upload that may be complete. State is right either way.
- **Finding 8:** the plan's hash reads the whole file into memory (`file_sha256`), on every plan, apply and check; the upload itself holds one chunk at a time. Unchanged from `fd17d89`, but files of any size now reach it.
- **Finding 9:** "with no header at all" is true only of rollout's request: reqwest adds `accept`, `user-agent`, `accept-encoding`, `content-length` and `host`.
- **Smaller notes:** the update's start call is a `PATCH`, so it is sent again after a 5xx, and a first upload Roblox had started is never aborted; a chunk has the request's 60 seconds, so a 16 MiB chunk needs about 2.24 Mbit/s; `sent in 1 chunks`; the expiry prints as raw milliseconds.
- **Not settled offline:** the create path, the ordinary update before a chunked one, and the built-in 16 MiB chunk have not been run live; whether Roblox checks the whole-file MD5; and 0.9.0 sent a file of 20,000,001 to 20,971,520 bytes in one call, where it now goes in chunks (a documented choice).
- **The director's choice.** Chunked uploads are in no release yet, so findings 1 to 8 are fixed first, in round 76: the bytes are hashed as they are sent; no text from the transport can quote a URL and no value of the URL list is printed; the file is examined before the ordinary update; a URL is judged with a URL parser, before any chunk goes, and one with a user name, a backslash or whitespace is refused; no abort follows a completion whose outcome is unknown; the plan's hash reads in blocks. No allow-list of hosts is built, since Roblox documents no host; `docs/13` will state it as a limit, with the resent start call and the 60 seconds.

**Round 76 on `dev`** (`ebb8b26`; 2026-12-07). A worker built it offline from 14:01 to 14:29, from the fifty-sixth reading's findings 1 to 8 (`docs/13`, "A file sent in chunks", states each rule). The gate passed (5,089 tests).
- **What it does.** The chunks are hashed as they are read for sending, and the hash is compared before the completion. The storage request is marked, and the transport takes the URL off its own error; a message is cut at the first URL in it; no value of the start answer's URL list is printed. The file is examined before the ordinary update. One judge of an upload URL, built on the `url` crate, is called by the client and by apply for every URL before any chunk goes. No abort follows a completion whose outcome is not known. The plan's hash reads a block at a time.
- **The director's review.** One message was untrue: after an ordinary update, any later failure said `the file was not sent`, also when the completion had answered a 5xx and the file may be on Roblox. The message now goes by the failure's fate: `the file was not uploaded`, or `whether the file was uploaded is not known`. A test pins the second.
- **Each fix was broken in turn** (fourteen mutations), and each was caught by a test: the old order; the note whatever the fate; no judging before the chunks; duplicates only when adjacent; one URL for two chunks; a warning with its value; the verb as it is; the expiry as it is; no hash comparison; the abort after an unknown completion; a user name accepted; a backslash and whitespace accepted; the old `scrub_urls`; the request not marked. The worker had also taken `without_url` out of the transport and seen the loopback test fail.
- **One new test does not test the order:** `a_file_that_cannot_be_read_sends_nothing_with_a_metadata_change` passes with the old order too, because a file that cannot be measured never goes in chunks. Two other tests catch the old order.
- **The loopback test** (`c56_a_secret_url_is_not_in_the_text_of_a_transport_error`) connects to a closed port on `127.0.0.1`, the only socket any test opens. The director gave it a 30-second limit and made it assert that the error is the connection error, so that a timeout cannot pass it empty.

**Round 76, run live on the probe Model** (2026-12-07, with a binary built from `ebb8b26`; the project of round 74's run: local state, and a patch of `above: 1000000` and `chunk-size: 5242880`). Each plan was read before its apply.
- **14:46, a file alone.** The plan had no changes at version 8. A copy of the file with bytes changed in both chunks (the same 6,005,299 bytes) planned as `sent in 2 chunks`. `rollout apply` at 14:46:31: `updated`, `wrote: file`, in 8 seconds. The next plan had no changes and showed 9 versions. Version 9, read back through asset delivery, was the local file byte for byte.
- **14:47, a description and a file.** The plan showed both changes. `rollout apply` at 14:47:33: `updated`, `wrote: description, file`. The next plan had no changes, so the description read back as written, and it showed 10 versions: the ordinary update made no version of its own. Version 10, read back, was the local file byte for byte.
- **Settled:** the ordinary update before a chunked one works against Roblox, and the chunked update, which carries no mask, left the description as the ordinary update had written it.
- **Still not run live:** the create path (one test Model is allowed), the built-in 16 MiB chunk, and a failure after the first chunk.

**The fifty-sixth reading's follow-up** (Opus, offline; 2026-12-07, 14:45 to 15:51). It read round 76 (`9761ebd..ebb8b26`), each build from a fresh snapshot. **Verdict: 0.10.0 can be cut from `ebb8b26` plus a version bump.** No finding meets the bar, and nothing regressed against `9761ebd`.
- **Checks.** The gate on `ebb8b26` with git hidden passed (5,089 tests). The `rollout` crate (824 tests) and the engine (1,943) gave the same results with git hidden, on a detached HEAD and on a branch. Each repro of findings 1 to 8 now gives the fixed result.
- **The judge.** One process ran `upload_host`, the request reqwest builds (never sent) and `http::Uri` over about 13.2 million URLs: 221 by hand, every Unicode scalar value at ten places, every percent-encoded byte in the host, and 2,041,200 combinations of pieces. In no case did the judge name one host and reqwest's request another, and no accepted URL gave the request a header. Every user-name form is refused, a fullwidth backslash before `@` included. `https://@host/` and `https://:@host/` are accepted, and reqwest adds no header for them.
- **Leaks.** 966 cases over URLs holding `( ) , ' " >`, each failure and the retry path: none shows any part of a URL after the host (54 did on `9761ebd`). 72 cases with a URL in every field of the start answer: none.
- **The hash check.** 434 cases of a file changed, grown, cut, replaced or removed at each request: no completion follows a difference, and state is unchanged. An unchanged file completes.
- **The abort rule.** No abort after a completion that answers 5xx, drops or times out (24 aborts reached a completed upload on `9761ebd`, none now); one abort after a 403, a 404 or a 429.
- **Against `9761ebd`.** Of 681 single damaged answers, 583 are identical and the rest differ by the abort that is gone, the note, or the new cut text; one verdict differs (finding 1). The 14,825 pairs flag the same cases. The predecessors' probes, the r49 sweep's 84 summaries and the CLI modules match.
- **The loopback test** passed 20 times of 20 alone and 20 of 20 under load.
- **Finding 1:** after an accepted completion, an operation that reports an error made the note say `the file was not uploaded`. If the report were wrong, the sentence would be too.
- **Finding 2:** when the lease ends while the ordinary update is in flight, its failure has no note. It is the message any one-call update gives.
- **Finding 3:** the loopback test goes to a proxy when `HTTP_PROXY` or `ALL_PROXY` is set, and then fails.
- **Finding 4, needing a hostile start answer:** two URLs that differ only in case or a fragment pass as different; the "host read" of a URL that is not `https` can be any text (`foo://sig=SECRET/` gave `(the host read from it is sig=SECRET)`); a URL in `operationPath` goes back to Roblox as the operation's ID, and is not printed.
- **Finding 5:** a changed file is noticed only after every chunk has gone.
- **Finding 6:** `docs/13` said the start call is sent again after a 5xx; that is true of an update's `PATCH` and not of a create's `POST`.
- **Finding 7:** `put_chunk`'s own verb refusal quoted the verb (apply refuses first); `scrub_urls` cuts only at `://` (the transport cannot give it anything else).
- **Finding 8:** the block reader did not make an interrupted read again, which `std::fs::read` did.
- **Not settled offline:** whether an upload left open after a completion of unknown outcome blocks another start on the same asset.

**Round 76b on `dev`** (`bfe89ae`; 2026-12-07), the director's, from the follow-up's findings 1, 3, 4, 6, 7 and 8. The gate passed (5,092 tests).
- After an ordinary update, a failure the upload's operation reported ends `... and Roblox reported that the upload of the file failed`.
- A refusal names the host only of an `https` URL.
- `put_chunk`'s verb refusal is `only PUT is accepted`, with no verb.
- One block reader (`read_blocks`) serves the plan's hash and the chunked upload's first reading, and makes an interrupted read again.
- The loopback test is not run when a proxy is set in the environment.
- `docs/13` says which start call is sent again.
- Four mutations (the old note for a reported failure, an interrupted read as a failure, the host of any scheme, the verb quoted) were each caught by a test.
- Left as they are: findings 2 and 5, the duplicate URLs that differ in case, and `scrub_urls`.

**The 0.10.0 commit, run live on the probe Model** (2026-12-07, with a binary built from `bd66346`, which printed `rollout 0.10.0`). Round 76b changed the block reader after round 76's live runs, so the release build was run too. The project is the one of round 76's run.
- 16:11:15, `rollout plan`: no changes at version 10. The plan's hash, read through the new block reader, matched the state's.
- A copy of the file with bytes changed in both chunks (the same 6,005,299 bytes) planned as `sent in 2 chunks`.
- 16:11:49, `rollout apply`: `updated`, `wrote: file`, in 12 seconds. The next plan had no changes and showed 11 versions.
- Version 11, read back through asset delivery, was the local file byte for byte.

**`experience.visibility` and `experience.active`, run live on the sandbox** (2026-12-07, the same binary; with the owner's go-ahead for the visibility test, given that day). The project held only `experience: { visibility: private, active: false }`, with local state. Each plan was read before its apply.
- **Before.** The universe read `visibility: PRIVATE`, and the plan had no changes.
- **16:29:03, `visibility: private → public`.** The plan showed the one change, with its doubt. `rollout apply` answered `experience: updated`, `wrote: visibility`, `unconfirmed: visibility - written, but the live value did not change`, and exited 0.
- **After.** Reads of the universe at 16:29:12 and 16:29:31 gave `PRIVATE`, and the plan at 16:29:19 still showed the change. At 16:30:51 the universe's `updateTime` had not moved from 2026-12-01. With the project back at `private`, the plan had no changes.
- **Settled: Roblox accepts a write of `visibility` (HTTP 200) and does not apply it,** as its document says. rollout's report of it was true. The other direction, public to private, was not tried: the sandbox could not be made public.
- **16:30:42, `active: false → true`.** `rollout apply` failed: `POST develop/v1/universes/{universeId}/activate: HTTP 403: You are not authorized to configure this universe.`, exit 1. A dry run shows the call goes to `apis.roblox.com/legacy-develop/...` with the API key. The universe still read `PRIVATE`, and with the project back at `active: false` the plan had no changes.
- **The key has the scope.** At 16:33:01 the key alone read `GET develop/v1/universes/{universeId}/permissions`, which needs `legacy-universe:manage` as activate does: `canManage: true`, `canCloudEdit: true`.
- **Not known:** why activate was refused (the account, the experience, or the key route). Deactivate was not tried. `active` stays `probed`.
- **The sandbox was never public.**
- **The dashboard list, read at 16:28:15:** still no dashboards. The answer is a `capabilities` map (`canCreate`, `canEdit`, `canPublish` and `canDelete` are true, with ten limits) and no `dashboards` field, as on 2026-12-01.
- **What follows:** round 77 makes `experience.visibility` read-only in the built-in definition and gives `experience.active` a doubt.

**0.10.0 released** (2026-12-07).
- The version bump, `bd66346`, changed only the ten workspace crates' versions in `Cargo.lock`, `Cargo.toml` and the changelog. The gate passed on a clean snapshot on a detached HEAD (5,092 tests, at 16:21).
- A build of that commit ran a chunked update on the probe Model (above).
- Pull request 21's CI passed on Linux, macOS and Windows (40, 40 and 39 minutes), and the pull request was merged at 17:03. `v0.10.0` was tagged on the merge, `ce04515`, whose tree is `bd66346`'s.
- The release workflow ran from 17:03 to 17:36: Verify, then five builds and a draft.
- Every checksum in `SHA256SUMS` matched. The Windows binary printed `rollout 0.10.0` and the spec `15274606f1`.
- The notes were set from `CHANGELOG.md`, and the release was published as the latest at 17:37.
- The schema URL that `rollout init` writes for 0.10.0 served the file (HTTP 200), identical to the tagged `schema/rollout.schema.json`.
- **Rokit 1.0.0, in the second new user's project:** `rokit update nightcycle/rollout` changed `rokit.toml` from 0.9.0 to 0.10.0, `rokit install` installed it, and `rollout --version` printed `rollout 0.10.0`.

**Round 77 on `dev`** (`9ca41c2`; 2026-12-07). A worker built it offline from 16:35 to 17:33, from the live run of `experience.visibility` above. The gate passed (5,101 tests, at 19:48).
- **What it does.** `experience.visibility` is read-only in the built-in definition, with a sentence that says why. A project that sets it, also through an environment's `overrides`, is refused before anything is read; import writes no `visibility`; the plan offers no write of it; `rollout init`'s template no longer offers the line. `experience.active` has a doubt that quotes the 403.
- **A breaking change:** a project file that `rollout import` wrote with an earlier version holds `visibility`, and is refused until the line is removed. The message says to remove it.
- **The tests that moved.** About 330 lines of tests used `experience.visibility` as their example of a writable built-in property. They moved to `voiceChat`, and a few to `privateServers.price`, `archived`, `teamCreate` and `genre`. `voiceChat` has a caution, so expected plan text gained a line. The director counted tests and assertions in each changed file before and after: none went down.
- **One thing the move lost, and the director put back:** the `rollout` crate's apply tests had the doubt in their expected plan, and `voiceChat` has none, so nothing asserted any longer that apply prints a doubt. `apply_shows_a_doubt_under_the_change_and_its_note_before_it_writes` does, through `experience.active`.
- **New tests:** eight by the worker (the read-only definition, the refusal by plan and by apply, the override, a project without the line, the import, the doubt on `active` in the definition and in the plan), and the director's one.
- **Both definition changes were broken at once** (`visibility` writable again, `active` without its doubt): eighteen tests failed, among them eight of the nine new tests and the tests of the checked-in schema, the README block and the reference page. The ninth new test, a project without the line, passes either way: a property the project does not set was never planned.
- **The gate's first run was wrong, and the round was not at fault.** It failed with 19 tests. The 0.10.0 snapshot gate had used the same target folder as the main checkout, and cargo reused the snapshot's build of `rollout-resources`: it gives a workspace crate the same unit whatever folder the workspace is in, and it tracks a file outside the crate (`resources/experience.yml`, pulled in with `include_str!`) by the absolute path of the checkout that built it. The crate's own sources had not changed, so the library with the old definition counted as fresh. The ten workspace crates were cleaned out of the folder. A rerun was stopped at about 18:00, when the machine ran low on memory during the full rebuild; the run that passed built with eight parallel jobs.
- **0.10.0 is not touched by this:** its snapshot gate followed the version bump, which changes every workspace unit, and CI and the release workflow built from nothing.
- **From now on:** one target folder for one checkout.

**The fifty-seventh reading: round 77 (`9ca41c2`), read for 0.11.0** (2026-12-07; the Opus reviewer, offline, from 19:59 to shortly before 23:00).
- **Verdict: not from `9ca41c2` and a version bump alone.** One thing had to change first, and the reading asked only for words: finding 1. The code was found sound: no regression against `bd66346`, and no behaviour left unasserted by the move of the tests.
- **What it ran.** The gate on `9ca41c2` with git hidden (5,101 passed, 1 ignored; the contract's 40 definitions with no problem; the three checks). The `rollout` crate's tests (831) and the engine's (1,946 and 1 ignored) with git hidden, on a detached HEAD and on a branch. Its sweeps and its predecessors' probes on a build of `bd66346` and of `9ca41c2`: every difference is about `visibility` and meant. Two probes that set `experience.visibility` themselves are now refused, which is no regression.
- **Finding 1, a harm that needs no wrong answer from Roblox.** The upgrade says to remove the `visibility` line. Where that was the only line under an environment's `overrides.experience`, which is what 0.10.0's import wrote for a second environment that differed only there, the key left behind is a null, and a null in the overrides takes the whole section out of that environment (`docs/guide/project-file.md`, "Overrides"). The plan was then `no changes` with nothing read, `--json` had no warning, apply wrote nothing and exited 0, and `doctor --offline` said `ok`. A top-level `experience:` left empty is refused loudly; this one was silent. The merge rule is as it was in 0.10.0, so this is no regression in the code: the release's own instruction made it.
- **Finding 2, the break as measured.** `plan` and `apply` (with `--json`, with `--detailed-exitcode`) exit 1 with no request and the fixed message; `check`, `doctor`, `state show`, `state history`, `outputs` and `patch check` print what 0.10.0 printed. Import over a project that holds the line exits 0, leaves the line and says nothing; a second environment gets no override for it. State holds IDs and file bindings and never held `visibility`. No panic, no loop, nothing writes the line back.
- **Finding 3, the refusal did not always say where the line is.** Under an environment's overrides it gave the shared address, and for a fragment it still said to remove the line from `rollout.yml`. `Visibility` in another case gets ``unknown property; did you mean `visibility`?``, which points at a property that is then refused (left as it is).
- **Finding 4, the note under a doubt contradicted it.** "have not been tried against Roblox" stood under "Roblox refused the activate call". The doubt is shown for a change to `active` either way, in the text and in `--json` of plan and of apply.
- **Finding 5, docs.** `getting-started.md` still showed 4 experience properties and 14 values beside an example of 3 and 13, and said a write Roblox was seen to refuse is not offered at all, which `active` now contradicts. "Refused before anything is read" is exact only for local state: with data-store state the state and the lock are read first (read from the code; not run).
- **Finding 6, patches.** `read-only: null` with `write: cloud:/visibility` in a project patch brings 0.10.0's behaviour back, and each alone is coherent. It is not documented, by choice: Roblox's document says the write is never applied.
- **Did a test lose meaning in the move?** No. Test names went from 5,093 to 5,102 and assertions from 22,644 to 22,683; no file's count fell, and no `assert_eq!` became a `contains`. What is gone is the experience as the end-to-end example of an enum: the enum code is still covered through ad campaigns, experiments and assets. Of eleven mutants of the enum and doubt code, none is caught on `bd66346` and missed on `9ca41c2`. One survived on both: nothing asserted the `doubt` field of apply's `--json`.
- **The definition changes broken one at a time.** `visibility` writable again: 17 tests fail and the three checks exit 1. The doubt off `active`: 9 tests fail and two checks exit 1.
- **Not run or not settled:** anything against Roblox; data-store state; finding 1 on 0.10.0's own build (it rests on the merge code being unchanged in the diff); four mutants ran on the touched modules and not the whole `rollout` crate.

**Round 77b on `dev`** (`90f823c`; 2026-12-07). The director's answer to the fifty-seventh reading, written from 22:50 and gated at 23:42 (5,115 tests, built with eight parallel jobs).
- **Finding 1, in code as well as in words.** `plan`, `apply` and `import` print a `warning:` line on standard error for each whole section that the environment's overrides take away with a null, when the project has that section. Nothing else changes: the merge rule, the plan, `--json` and the exit code are as they were. The upgrade paragraph, the Mantle page, the decisions file and the changelog say to remove an `experience:` that the edit leaves empty.
- **It was a note first, and that was wrong.** The first version put it among the plan's top-level `notes`. `docs/guide/continuous-deployment.md`'s deploy job stops on a plan that has `notes`, so a person who leaves a section out of an environment on purpose would have had a job that never runs and no way to say so. It was changed to a warning before the gate.
- **Finding 3.** An error about a value the overrides set names them after the address (`experience.visibility (under environments.staging.overrides): ...`), and only for a value the overrides give themselves: no map at the address or on the way to it. The read-only refusal says `remove it from the project`.
- **Finding 4.** The line under a plan with a doubt reads `Some of these writes are in doubt: Roblox may refuse them, or not do what they ask; each says why.`
- **Finding 5.** The counts and the `in doubt:` paragraph of `getting-started.md` are corrected. The new text says "before any resource is read"; the older "before anything is read", written for other properties, is left, and means the same.
- **Left as they are, and said in the changelog's known limits:** `doctor` says `ok` for a project that plan refuses, and import runs over the line. A test now pins import's.
- **New tests (14):** the warning in plan, apply and import, and where it must not fire; the overrides named and not named; a fragment and an override in one project; apply's `--json` carrying the doubt (the mutant that survived on both commits); a second environment that differs only in visibility; an import over a project that holds the line; three unit tests in `context.rs`. One test of the includes was renamed and asserts the new words.
- **Nine mutants, eight caught.** No warning printed; a warning for every override of a section; one for a section the project lacks; the overrides never named; named for a map; named for an address they do not hold; the old words of the note; the old words of the refusal. The ninth asks the fragment before the overrides and survives: the two orders differ only for an address below a value that is no map, and no error has such an address. **That last claim is wrong:** the follow-up reading below found such an address, where one label with a dot begins with another label (its finding 3).

**The fifty-seventh reading's follow-up: round 77b (`90f823c`), read for 0.11.0** (2026-12-07 to 2026-12-08; the Opus reviewer, offline, from 23:44 to about 00:50).
- **Verdict: yes, 0.11.0 can be cut from `90f823c` and a version bump,** with one sentence of the changelog changed first (finding 1; words only, and no new reading asked for). Nothing found on `90f823c` meets the bar, and the reading's finding 1 is answered in code.
- **What it ran.** The gate on an untouched snapshot with git hidden (5,115 passed, 1 ignored; the contract's 40 definitions with no problem; the three checks). 36 cases of its own over four commands. Its seven probes of `9ca41c2` against `90f823c`: they differ only by the two rewordings, the overrides named (18 lines) and the new warning (5 lines). Its predecessors' probes give the same results on both builds.
- **Finding 1, the upgrade followed to the letter leaves a file that does not load.** Remove the `visibility` line, then the `experience:` it leaves empty, and where that was all the overrides held, `overrides:` has nothing under it. Every command then exits 1, for every environment, with `environments.staging.overrides: expected a map, found null`. The loader is as it was, the error is loud and names the key, and nothing is written; `overrides: {}` loads. **Fixed in words:** the changelog, the guide's Overrides section and upgrade paragraph, the Mantle page and the decisions say to remove an `overrides:` left empty too.
- **Finding 2, the reading's finding 1 is answered, and what is left is a limit.** The warning is printed once, as the first line of standard error, by `plan`, `plan --json`, `apply --yes`, `apply --yes --json` and `import`; never on standard output; no exit code changes, and `--json` is still one JSON value with no `notes`. "As if the project had none" is exact: for `experience`, `passes` and `places`, with and without state, the null override and the same project without the section gave the same output, requests and state. For a keyed section with state the plan says `- passes.vip (remove)` and apply takes the pass off sale, which is the documented rule and is shown. The limit: it is said, not stopped. The plan's JSON does not carry it, `doctor` does not say it, a run for another environment does not say it, and the guide's deploy job prints it into the job's log and goes on.
- **Finding 3, the overrides named for a value they did not set, where a label has a dot. Round 77b's ninth mutant is not equivalent.** A fragment holds the labels `vip` and `vip.gold`, `vip.gold` has a misspelt property, and the overrides hold `passes.vip` as a null: the error says `passes.vip.gold.pric (under environments.staging.overrides)`, and the line is in the fragment. With the fragment asked first it says `(from shop.passes.yml)`, which is right; over the 36 cases that is the only line the two orders change. With the label in `rollout.yml` both orders name the overrides wrongly. The cause is that `set_by_overrides` splits the address on dots. Only the message is wrong; left for a later round and said in the changelog's known limits.
- **Finding 4, the address stays bare though the overrides set the value:** a dotted key under the overrides, a label with a dot that the overrides add, `observe[0]` (while `observe` is named), a missing icon file, and import's own error for a bad `observe`. `extra` and an empty group are maps and bare by design. None is worse than before the round.
- **Finding 5, no warning for `observe: null`** under the overrides, which removes the shared `observe` for that environment: `observe` is not one of the loader's sections. A null for a misspelt section is silent too and takes nothing away. The guide and the changelog now say so of `observe`.
- **Finding 6, four sentences of the changelog section were looser than the code:** "reads nothing" (nothing of the experience); "on every run" (`plan`, `apply` and `import` of that environment); refused "under an environment's overrides" (of the environment a command runs for); and the error naming one place at a time. All four are rewritten in the section as committed.
- **Finding 7, tests.** Nine mutants of its own against the 366 tests of the touched modules. Seven are caught, among them apply's `--json` losing the doubt, which survived in the reading. Two survive: the fragment asked first (finding 3), and an empty map (`experience: {}`) warning as a null does. The code is right there, and nothing asserted it.
- **Readers of the old words:** none outside this file and `docs/STATUS.md`. No workflow reads them, and the guide's deploy job matches two prefixes of standard output and the JSON's `notes` only.
- **Not run:** the new cases on a build of `9ca41c2`; the fifty-sixth reading's pairs sweep; the mutants against more than the touched modules; data-store state; anything against Roblox.
- **What the director did with it (2026-12-08, from 00:53).** The words of finding 1, 5 and 6. One assertion added to `an_override_that_takes_no_whole_section_away_is_no_warning`: an empty map under the overrides gets no warning and the experience is still read, which catches the second surviving mutant. No other code changed. Findings 3 and 4, an `overrides:` with nothing under it that could load as no overrides, and a warning that `doctor` and the plan's JSON could carry, are listed in `docs/STATUS.md` for a later round.

**0.11.0 released** (2026-12-08).
- The version bump, `6be2e84`, changed only the ten workspace crates' versions in `Cargo.lock`, `Cargo.toml` and the changelog. The gate passed on a clean snapshot on a detached HEAD, with a build folder of its own (5,115 tests, at 01:07).
- No build of this release was run against Roblox: it takes a write away and adds messages. The runs that led to it are those of 2026-12-07 above.
- Pull request 22's CI passed on Linux, macOS and Windows (27, 35 and 31 minutes), and the pull request was merged at 01:33. `v0.11.0` was tagged on the merge, `1c626de`, whose tree is `6be2e84`'s.
- The release workflow ran from 01:33 to 02:24: Verify (42 minutes), then five builds and a draft.
- Every checksum in `SHA256SUMS` matched. The Windows binary printed `rollout 0.11.0` and the spec `15274606f1`.
- The notes were set from `CHANGELOG.md`, and the release was published as the latest at 02:25.
- The schema URL that `rollout init` writes for 0.11.0 served the file (HTTP 200), identical to the tagged `schema/rollout.schema.json`.
- **Rokit 1.0.0, in the second new user's project:** `rokit update nightcycle/rollout` changed `rokit.toml` from 0.10.0 to 0.11.0, `rokit install` installed it, and `rollout --version` printed `rollout 0.11.0`.

**Round 78 on `dev`** (`5e8618b`; 2026-12-08). A worker built it offline from 02:28 to 03:06, from what the follow-up to the fifty-seventh reading left. The director read it, added three tests and one assertion, and ran mutants. The gate passed (5,143 tests, at 04:05).
- **An `overrides:` with nothing under it is no overrides** (the follow-up's finding 1). A YAML null for an environment's `overrides` loads as when the key is absent; any other value that is no map is refused as before (`expected a map, found number`). No warning: nothing is taken away. The editor schema gives `overrides` the type `["object", "null"]`. Import writes a second environment's own values under a key that is there with nothing after it, and the file has one `overrides:` key afterwards (the director's test).
- **`set_by_overrides` reads an address by the keys that are there** (findings 3 and 4). At each map the next key is one segment or several joined by dots, and every way is tried; any way that ends in "set" counts. At the end of the address a value that is no map is set, a null too. Before the end a map is walked into, a null is not followed (it removed what was there, so an error further down is about something else), and any other value counts as set. A list index at the end (`observe[0]`) is looked up without it. With that, the reading's N15 names the fragment, N14 is bare, and a dotted key at the top of the overrides, a label with dots that the overrides add and `observe[0]` name the overrides.
- **`rollout import` puts an engine error into words as `plan` does,** in both of its paths, so it names the overrides or the fragment.
- **`rollout doctor` judges the project's values, for every environment.** The first pass of the engine's plan (unknown sections, `observe`, each item's values, the kinds that are only observed) moved into one function that `plan` calls first and `check_sections` calls alone; doctor calls that for each environment, with no request. An environment `plan` would refuse is a failed check under `Project values`, with the words `plan` prints, and doctor exits 1, with and without `--offline`: the code any failed check of doctor gives. The warning of an emptied section is listed for every environment and changes no exit code. `--json` gains `projectValues` (`status`, `message`, `refused`) and `warnings`, for a project only.
- **Left, by choice:** a missing file under the overrides is another kind of error and is not renamed; `name_the_fragment` is untouched; no warning for `observe: null`; the plan's JSON does not carry the warning; import does not judge the project's values.
- **Tests.** The worker's 25: the loader and the schema; five unit tests of the rule and one test of the command for each of the reading's cases; import naming the overrides; eight of doctor (refused offline and online, an environment that is not the chosen one, two refused for different reasons, a sound project, the warning, an empty `overrides:`, `--json`, no project) and one of `check_sections`. It rewrote none but for what changed on purpose: one case of a null on the way, and the count of keys in doctor's JSON (11 to 13). The director's: a fragment's line refused by doctor with the file named; import of a second environment naming its overrides (the worker's test reached only the first environment's path); import into an `overrides:` with nothing under it; and that a longer key which does not set the value does not hide a shorter one that does.
- **Seventeen mutants, sixteen caught.** A null on the way followed; one segment only; the first key found deciding; no index taken off; a map at the end counting; the null refused again; the null as an empty map; the schema's type; the engine's check passing everything; doctor healthy whatever is refused; no warning collected; the first environment only; the bare error; the shared sections judged for every environment; each of import's two paths bare again. The one that survives tries the shortest key first: every way is tried and any that sets counts, so the order cannot change the answer.
- **Not run against Roblox:** nothing in the round makes or changes a request.

**The fifty-eighth reading** (2026-12-08, of round 78, `5e8618b`; the reviewer, offline, on snapshots of `6be2e84` and `5e8618b`). **Nothing blocks 0.11.1.** The owner asked that this be the last reading, so what does not block is recorded here and left.
- **`plan` does what it did.** The first pass moved verbatim; no line differs between the two builds in the earlier readings' sweeps and probe modules, but for what round 78 meant (doctor's section and codes, the schema, the empty `overrides:`, the named cases) and one contrived message (3 below). No error changed order.
- **doctor's check, both ways.** 137 projects, 271 environments: doctor refuses alone 0; `plan` refuses alone before any request 6; both refuse with identical words 145; neither 120. Refused environments are listed once, in the file's order. Standard error is empty and `--json` is one value in 134 runs.
- **The empty `overrides:`** is none in every command (28 outcomes each for `overrides:`, a comment after it, `null`, `~` and `{}`), import writes a right file into each, and `5`, `[]`, `false`, `''` and an empty `staging:` are refused as on 0.11.0.
- **`set_by_overrides`:** of its 36 cases six changed as meant. The director's surviving mutant is equivalent: 400,000 random overrides and addresses against a shortest-first copy differ in none. Its own 13 mutants: 11 caught; the survivors were that one and the noun for one environment.
- **The gate** on untouched `5e8618b` with git hidden passed (5,143 tests).
- **Findings, none blocking:**
  1. doctor's exit code depends on every environment, so a job for production stops for a value in staging's overrides; with no environment chosen `plan` exits 0 and doctor exits 1; every environment is judged with this run's variables. By design; **now said** in the changelog and the CI guide.
  2. doctor's line said "the checks `rollout plan` makes before it reads anything", and `plan` refuses with no request for a missing file and for local state that is not JSON (and, by reading, `--rewrite` refusals and a missing state key), which doctor passes. **The line now says "the checks `rollout plan` makes of the project's values",** and four guide pages say what is not checked.
  3. A regression of words, contrived: a shared label `vip[0]` and an override `passes: {vip: null}` name the overrides for the shared line, because the index is taken off. **Left;** a known limit in the changelog.
  4. Naming that 0.11.0 has too: a shared label `vip.gold` with a typo and an override `passes: {vip: 5}` name the overrides; a top-level key `passes.vip` names them or stays bare for `unknown section`; by reading, import's `{kind}.list` error could be given a fragment's or the overrides' name. **Left.**
  5. doctor's `Result:` line names one failed check (unknown operation, credential, state store, values, nothing checked or no key, cookie, in that order). **Left;** the guide's sentence is corrected and the changelog lists it.
  6. `rollout doctor --offline` exits 1 for a sound project that sets a cookie property when no cookie is set, as on 0.11.0. **Left;** the CI guide says it.
  7. An empty `overrides:` gets no warning, so a block emptied by a bad merge applies the shared values where 0.11.0 refused. As decided; the changelog says it.
  8. Wording: the changelog's "or the included file" for import (taken out); `check_sections` "called by both" in `docs/07` and `docs/11` (`plan` calls `check_project`, which `check_sections` wraps; corrected); "refused with that message" in the project-file page (corrected); `1 of 1 environments` (**now `1 of 1 environment`**).
- **The director's fixes** are words only: the two strings in `doctor.rs`, one new test of a project with one environment (both lines), four test strings, six doc pages. doctor's `Result:` order, the index rule and import are untouched.
- **Not run by the reading:** the binary and anything live; `s56_pairs` and `r43_p4`; refused projects across the git-state matrix; the variable case of finding 1 and the `{kind}.list` case of finding 4 (by reading only); the release workflow and a Rokit install.

**0.12.0 released** (2026-12-30).

- rollout runs on the rbx-web library, 0.1.0, which was published first. Locally on Windows 4,773 tests passed (1 ignored). There are fewer than for 0.11.1 because the moved crates' tests went with them; the library has 495.
- Before the document was updated, 22 offline commands were compared with the released 0.11.1. The list of all operations, `doctor`, errors and exit codes were the same. The rest differed only in what was added and in reworded help and patch text.
- Pull request 47's CI passed on Linux, macOS and Windows. `v0.12.0` was tagged on the merge, `7a6fbd2`, whose tree is `8e1c16b`'s. The release workflow built five targets; every checksum in `SHA256SUMS` matched, and the Windows binary printed `rollout 0.12.0` and the spec `09adc49c00`.
- **Rokit 1.0.0, with a home of its own:** `rokit update nightcycle/rollout` moved a project from 0.11.1 to 0.12.0, and `rollout --version` printed `rollout 0.12.0`. The schema URL that `rollout init` writes served the tagged file.
- The new spec watcher ran once by hand on GitHub and found no change. Its path for a breaking change has not run there.
- **No build of this release was run against Roblox with a credential.** Two badge reads were sent with none, by `curl`, for the library's new patch.

**0.11.1 released** (2026-12-08).
- The version bump, `d130193`, changed only the ten workspace crates' versions in `Cargo.lock`, `Cargo.toml` and the changelog. The gate passed on a clean snapshot on a detached HEAD, with a build folder of its own (5,144 tests, at 06:14): round 78's 5,143 and the one test of the fifty-eighth reading's wording fixes (`99ad9be`).
- No build of this release was run against Roblox: nothing in it makes or changes a request.
- Pull request 25's CI passed on Linux, macOS and Windows (41, 37 and 52 minutes), and the pull request was merged at 07:08. `v0.11.1` was tagged on the merge, `4aad057`, whose tree is `d130193`'s.
- The release workflow ran from 07:08 to 07:42: Verify (26 minutes), then five builds and a draft.
- Every checksum in `SHA256SUMS` matched. The Windows binary printed `rollout 0.11.1` and the spec `15274606f1`.
- **The released Windows binary's `doctor --offline`, on two scratch projects with no network:** staging's overrides holding `experience.visibility` gave exit 1, ``failed - 1 of 2 environments would be refused by `rollout plan`: staging`` with the overrides named, and nothing on standard error; an `overrides:` with nothing under it gave exit 0 and ``ok - 2 environments pass the checks `rollout plan` makes of the project's values``.
- The notes were set from `CHANGELOG.md`, and the release was published as the latest at 07:43.
- The schema URL that `rollout init` writes for 0.11.1 served the file (HTTP 200), identical to the tagged `schema/rollout.schema.json`.
- **Rokit 1.0.0, in the second new user's project:** `rokit update nightcycle/rollout` changed `rokit.toml` from 0.11.0 to 0.11.1, `rokit install` installed it, and `rollout --version` printed `rollout 0.11.1`.
- **The spec watcher ran during the release** (04:28): issue 23 and pull request 24, creator-docs `1527460` to `016eec0`; 99 operations removed (the `auth` web API and two others, none used by rollout), 33 changed, 8 added. Four that rollout uses changed in the document's words only: the two badge reads now also accept an API key with `badge:read`, and the secrets reads list their scope twice. The contract check passed in the watcher. **Not reviewed and not merged:** 0.11.1 ships the pin `1527460`, and the pull request waits for the owner's word.

## Tests

### Unit tests

- Spec loading, overlay merging and operation identity.
- Diffing two specs.
- State format, migration, and preservation of unknown keys.

### Forgiveness tests

These are the tests for requirement 1. Take a recorded response and damage it in every way Roblox has been seen to:

- remove a field;
- rename a field;
- change a number to a string and back;
- change an enum from a name to a number;
- add unknown fields;
- wrap the body in an extra object;
- return an HTML error page instead of JSON.

For each case the test asserts three things: nothing panics, only the affected property becomes unknown, and the warning names the operation and the field.

A property-based version generates the damage randomly.

### Contract tests

For every resource definition, check against the pinned spec that:

- every operation it names exists;
- every field path it reads exists in the response schema, unless the binding is flagged as undocumented;
- every field it writes exists in the request schema;
- every overlay still changes something.

These run on every pull request. They are what turns a spec change into a failing check instead of a failing deploy.

### Recorded tests

The client and the engine run against recorded HTTP exchanges. Recordings are scrubbed of credentials and IDs before they are committed.

### Live tests

A sandbox experience, owned by a test account, is the target for a nightly run:

- every read binding is called and its fields are checked;
- every write binding does a round trip where that is free and reversible;
- operations that cost Robux, or that cannot be undone, are excluded by a flag in the definition.

A failure opens a `live-desync` issue; see [08-spec-watcher.md](08-spec-watcher.md). The credentials are repository secrets and the job does not run on pull requests from forks.

## CI

| Check | When |
|---|---|
| Format, Clippy with `unwrap` and `panic` denied, unit and forgiveness tests | Every pull request |
| Contract tests against the pinned spec | Every pull request |
| README coverage table is up to date | Every pull request, from M8 |
| Spec watcher | Hourly |
| Live tests | Nightly |
| Release builds for Windows, macOS, Linux x86-64 and Linux aarch64 | On tag |

Mantle users asked for Linux aarch64 builds in issue #248.
