# Remaining resources: pinned-spec survey

This survey follows the original **32 resource units**: six icon/thumbnail rows, seven asset units, six localization rows, the secret-value write, and twelve other experience resources. It is updated against the committed format and definitions on **2026-12-01**; rows 2 to 4, 6, 10 and 12 were brought up to date on **2026-12-02, at 31 registered kinds**, and row 27 and the counts here on the same day **at 32**; row 18 and row 6 on **2026-12-03, at 33**. The standings are **10 built (one of them not run live, and one in part), 12 partly built, 3 needs more, 2 not built by decision 33, 2 not scheduled, 3 not possible, and none refused by Roblox**. Live writes have been run in one sandbox, as recorded in [09-verification.md](09-verification.md); these standings describe implementation and format, not general API verification.

“Built” names implemented settings in a registered kind; the row names any omitted reporting fields or deliberate limits. “Partly built” names the implemented subset and what remains. “Refused by Roblox” means the source-language writes were refused live and removed from the definition; the row distinguishes them from unfinished support for other languages. “Fits now” means the stated resource can be expressed under [13-resource-definitions.md](13-resource-definitions.md), including its contract rules, without a format addition. Owner decisions and missing APIs take precedence over mechanical fit; decision 23 rules out undocumented calls. All fit judgments and priorities are inferences.

## Where each resource stands

| Section | Standing | What remains |
|---|---|---|
| 1. Experience icon | partly built | `experience.icon` reads and imports the source-language icon; its upload was refused live, and decision 23 excludes undocumented alternatives. `icon` creates, replaces and removes icons for other languages using `id: label` and `list.except`. The moderation state of an icon is reported, read-only, by `icon.moderation` and `experience.iconModeration`. |
| 2. Thumbnail images | partly built | `thumbnail` reads and imports source-language images; it has no create, replacement or remove target, since the per-language writes were refused live for the source language, and the upload with no language returned an ID different from the list's, so it supplies no usable create binding. `localizedThumbnail` creates, replaces and removes the images of every other language: its list reads each language's group, every thumbnail keeps its language, and the language is in the path of the upload and the delete. Built on 2026-12-02 and tested offline, not run live; three doubts from the document remain (the language must be supported, and a thumbnail's ID is unique across languages, which the spec does not say; the upload's ID is the list's; an empty or moderated alt text). The source language's thumbnails stay read and import only. |
| 3. Thumbnail order | needs more | `thumbnail` has no `order` target after the source-language call was refused live. For other languages the order call is made once for each language, with that language's thumbnails in their order; `order` is one call with one sequence for the whole kind. Needs an `order` made for each group of a list in groups (for each value of a kept member, here `language`), with the group's value in its parameters, written after that group's creates and removals, with an entry in the plan for each group and a confirmation for each. Not built, so `localizedThumbnail` has no `order`, and the spec still does not say whether the list's order is the display order or whether the call may leave an image out. |
| 4. Thumbnail alt text | partly built | `thumbnail.altText` is read and import only after the source-language write was refused live. `localizedThumbnail.altText` writes the alt text of every other language through the per-language call, with the language in its path and the thumbnail's ID sent as an integer (`fixed` with `type: integer`, from the text the list gives). Built on 2026-12-02 and tested offline, not run live; the document lists errors 19 (empty or too long) and 20 (moderated) for the call and does not say what an empty text does. |
| 5. Video thumbnails | reported only | The API has no operation to attach, update or remove a video in this media collection, so none is built. `videoThumbnail` reports the videos (read-only, built 2026-12-05, not run live, read on request: the project names `videoThumbnails` in `observe`): `where` keeps `YouTubeVideo`, the ID is `/videoId`, and the reader leaves an image out before it judges an ID, so a mixed page is counted whole and import binds the videos. A video with no `videoId` is skipped with a warning and the count says "at least". |
| 6. Homepage thumbnails | partly built | `homepageThumbnail` lists, imports (with the image, downloaded by its asset ID), uploads, replaces and removes the experience's homepage thumbnails, and reports the asset, moderation, availability, and whether it is in the active configuration. A label is the project's own, state holds Roblox's ID, and `image` is a file: a new label is one upload of one image, a changed file is a replacement (the new one uploaded, the old one removed once the list shows the new one), and taking a label out deletes the thumbnail (with a caution). `homepagePersonalization` lists the active configuration and replaces its thumbnail IDs (`json` with `each: /homepageThumbnailId`) through the update call, which keeps its ID and statistics; that write carries a doubt from the document. Built offline on 2026-12-02 (reads, personalization) and 2026-12-03 (uploads, replacement, removal), not run live. Three format extensions for the upload: an operation that is a member of a map (`wait.finished-in`, with `$only` naming the operation), a removal whose answer says per ID whether it was made (`confirmed-by`), and a replacement that waits for the list (`replace-after-listed`). Left out: several files in one upload (one file is sent in each call), a hold on removing a thumbnail the active configuration shows (the document does not say what Roblox does; the plan warns, and a `false` answer fails the removal), a personalization that names its thumbnails by label (a replacement gives the thumbnail a new ID, so the configuration's list is IDs the project updates after it: `rollout outputs`), creating a configuration (Roblox assigns its ID, and a create deactivates the active configuration and starts new statistics), and a configuration that is not active (the list takes one status at a time and the update is described for the active one). |
| 7. Asset upload and metadata | partly built | `asset` implements ordinary upload, metadata updates, file import and async completion. It also reads the experience that created an asset (`creator.experience`, written at creation), whether its current revision is published (`published`, written through the update's `published` field) and when that revision was made (`revisionTime`, read-only); the first two carry a `doubt` from the document. The price ceiling is fixed at zero, while privacy and additional upload parameters have no reads for reconciliation. Icon, previews and social links are left to the Creator Store listing (section 10). A file above 20,000,000 bytes goes in chunks through the five multipart calls (round 74, EXPERIMENTAL); a content update that way was run live on 2026-12-06, and the create path was not. Content updates remain documented only for Models and Places. |
| 8. Asset versions and rollback | partly built | `asset.file` uploads a new revision and imports its current revision. History, individual historical downloads and rollback are not defined; path-suffix extraction and an explicit rollback action are still missing. |
| 9. Asset archive and restore | built | `asset.state` selects archive or restore with `write-when`. Removing an asset from the project only forgets it; that deliberate choice leaves no archive/restore setting unimplemented. |
| 10. Creator Store listing | partly built | `creatorStoreProduct` adopts a product by its ID (`rollout state bind`), reads and writes whether it is published and its base price (currency, significand and exponent as integers, in one mask field), and reports the asset it sells, whether it is purchasable, the seller and the restrictions; removing one from the project unpublishes it. Built and tested offline only: a product is not part of the sandbox experience (decision 32), and four of its properties carry a doubt from the document. There is no create: it still needs extraction of the bare product ID from the create response's resource path, and new product identity must not be guessed from the asset ID. The asset's icon, previews and social links are not built; they fit using context, `json`, multipart documents, masks and `wait`. |
| 11. Asset permissions | not possible | The API grants permissions but provides no permission read or revoke operation. JSON lists and `failed` can express a grant request/result, but cannot make permission ownership readable. |
| 12. Asset upload quota | reported only | `assetQuota` (`resources/asset-quota.yml`, section `assetQuotas`) reports the upload quotas of the user that owns the experience: `GET apis/cloud/v2/users/{user_id}/asset-quotas` (BETA, key, `asset:read`), listed by cursor 100 at a time, with `quotaType`, `assetType`, `usage`, `capacity`, `period` and `usageResetTime`, all read-only. Built 2026-12-06 (round 72); read live on the sandbox the same day, where Roblox sent no `path`, so round 73 makes the ID of the asset type, the quota type and the period. Read again with that ID: all six quotas, no warning. `quotaType`, `assetType`, `capacity` and `period` are `probed`; `usage` and `usageResetTime`, never seen with a value, stay `documented`. The user comes from the experience: the universe read gives the owner as `users/123` and a context value takes `123` out of it with `strip-prefix: users/` ("A value taken without a prefix" in `docs/13`, Proposed). It is read only when the project names `assetQuotas` in `observe`. **A group-owned experience** has no `user`, so its report says it could not be listed (Roblox lists quotas per user), and the rest of the plan runs. No quota is written: the document has no call that changes one. |
| 13. Named asset aliases | not possible | Alias resolution exists, but the API has no list/create/update/delete contract and no readable target-ID schema. The definition format cannot fill those API gaps. |
| 14. Source language | built | `experience.sourceLanguage` reads the code and writes it through a query parameter. `experience.sourceLanguageName` and `experience.sourceLanguageNativeName` report the language's `name` and `nativeName`, read-only. |
| 15. Supported languages | built | `language` manages the entries of type `Language`, excluding the source language. Locales are not managed, and need not be: adding a language brings its locales with it (seen live on 2026-12-01: adding Spanish made Roblox list `es_es` and `es_mx` as its child locales), and Roblox refused to add a locale on its own (`A language type provided is not allowed`, not among the call's documented errors). A `locale` kind was built and taken out the same evening. |
| 16. Translated experience name and description | built | `translation` manages names and descriptions in separate calls by language code, excluding the source language. Removal blanks both fields and accepts the row disappearing from a successfully read list; that removal passed in the sandbox. |
| 17. Automatic translation settings | partly built | `language` implements all three per-language switches using shared sources and `$id` selection. Quota, eligibility and allowed target languages built 2026-12-05, read-only; the experience's quota and eligibility were read live on the sandbox on 2026-12-05 (the language's allowed flag was not: the sandbox has no language beside its source), and the previous refresh date came back as `"0001-01-01T00:00:00"` with no zone, so it is read as text (`overlays/translation-quota-refresh-text.yml`): `experience.translationQuota.*` and `experience.translationEligibility.*` (cookie), `language.automaticTranslationAllowed` (the document lists an API key only). They are ordinary read-only properties, so import and check read them and no command prints their values yet. Whether the table-settings POST is a harmless planning read is not established. |
| 18. Localization table entries | partly built | `localizationEntry` manages the text entries of the tables a project names: an entry is its table and its key, context and source (the ID is the four, each part escaped and the four joined by `/`, `id: pieces`), with its example and its translations, a map from locale to text compared as a merge, where a locale the project leaves out is left as Roblox has it and a `null` takes one away. The list is made once for each table the project names and each table state's entries are in (`list.scope`), and one call, the table's update, makes an entry, changes it and removes it (`failed` reads a failed entry as the entry's failure). Built on 2026-12-03 and run live on the sandbox the same day (an entry made, read back, changed and removed; `table`, `key`, `context`, `source` and `example` are `verified`), with two faults found and fixed in round 25 and not yet run again (a translation's deletion sends the text Roblox has beside the flag; a create whose translations Roblox refuses still makes the entry, which rollout binds and reports); four doubts remain. Three format extensions: an ID made of pieces that can be taken apart (`id: pieces`, `$id.<n>`), a list made for each value of a property (`list.scope`), and a map kept as a list (`as-list`). Left out: making a table (Roblox's call answered `503 Feature is disabled` on 2026-12-03) and giving an experience access to one (cookie, and a step of its own), the automatic table (its call is a POST that makes the table when there is none, so a person runs it by hand, see the guide), the entry's format (every call says Legacy), where an entry is used, who made a translation, entries of images (a read and no write), the count and the limits, and one call for several entries (a call is made for each entry, and each write is confirmed by listing the table again). |
| 19. Translator roles | built | `translator`, `translatorGroup` and `translatorGroupRole` grant and revoke the role for a user, a group and a role within a group, using `id: label`, `list.where`, typed `fixed`, and create/remove calls. One kind for each type, because their IDs can collide in Roblox's one list. |
| 20. Secret value (only the missing write support) | built | Decision 25 approved the dependency. `secret.value` is `sealed`, supplied by an environment variable on create, on `--rewrite`, and with a domain change through `sent-with: [value]`; it is never compared or imported. The sandbox accepted create, domain change, rewrite and removal; opening the value inside a game was not checked. |
| 21. Configs | partly built | `config` replaces published entries and conditional rules through draft overwrite followed by immediate publish. Revision history is built, read-only (`configRevision`, 2026-12-04, not run live); restore, draft reset and configurable publish options are left out, and entry descriptions have no writer. |
| 22. Experiments | needs more | Draft experiments built 2026-12-04 (`experiment`, not run live): offset list with `total`, `wait` on removal and a kind-level `only-when` guard. Start, schedule and complete built 2026-12-04 (`state` declares the lifecycle; a guard on each call; the completion variant by label), not run live. |
| 23. Data store entries | not built (decision 33) | The owner chose configs for values a running game reads, and no data store management. Research kept for the record: A fixed store/scope now fits CRUD, but runtime ownership must be decided first. |
| 24. Ordered data store entries | not built (decision 33) | As §23. Research kept for the record: Numeric CRUD in a fixed store/scope fits; increment and ownership of live scores remain separate decisions. |
| 25. Memory store items | not scheduled | Not named in the owner's answer on runtime data (decision 33); callable with `rollout api`. Research kept for the record: Maps have readable values, but relative TTL and stateful queue reads do not define stable reconciled settings. |
| 26. User restrictions (bans) | not scheduled | Not named in the owner's answer on runtime data (decision 33); callable with `rollout api`. Research kept for the record: Bans need an explicit moderation policy; import still needs the restriction ID extracted from its resource path. |
| 27. Matchmaking attributes and scoring configurations | built; in part run live | `playerAttribute`, `serverAttribute` and `scoringConfiguration` cover attributes, built-in weights and `customSignalWeights`, read with `each: /weight` and written by the configuration's update; pointer-valued `omitted-when-unset` handles absent built-in signals, and `whole` updates carry live values; they were run live (custom weights by rollout only as an empty map; a map with an entry was sent by hand on 2026-12-02, and accepted). Built on 2026-12-02: `customSignal` (every field of a signal, a label of the project's own, an ID that is its configuration's ID and its name joined (`id: [/scoringConfiguration, $key]`), listed over the members of each configuration's `customSignals` map; made, renamed by replacement and deleted by that ID, so two configurations may each have a signal of one name: round 18, after the fifteenth reading) and a place's `scoringConfiguration` (read from the member of the assignments map whose key is the place's ID, with the `$id` pointer segment; set by the assign call, taken away by the unassign call through `unset`). **Run live on the sandbox on 2026-12-02** (`docs/09`): a place's configuration assigned and taken away, and a player-numerical signal made and deleted. Not run through rollout: a signal's update, which needs its configuration's ID in its body (`$property.<name>` in the update's `fixed`, added after that run), a weight written through the configuration, and the fields of the other three types. A signal's weight is the configuration's: Roblox ignores a weight sent to a signal's create or update, so `customSignalWeights` sets it and `customSignal.weight` is read-only. `customSignalWeights` is a map Roblox merges into, compared as "has every entry the project sets" (`merge`, round 18): a signal the map leaves out is no change. Left out: the default-weights and eligibility reads, which are reports and not settings; the start-place override and game-instance calls, which are outside this row; a signal names its configuration by ID, since a configuration made in the same run has no ID to name before it exists (dependency resolution); and a place with no assignment is unknown until a patch says Roblox leaves it out of the map. |
| 28. Game events | built | `event` covers scalar fields, times compared as instants, category/thumbnail JSON arrays and deletion for events no group hosts; `moderated` visibility is read-only. `groupEvent` is the same kind for events a group hosts, filtered by `/host/hostType`, with the group's ID read from the host and written when the event is created (in doubt). The format cannot require that ID, so a create without it is hosted by the user and is listed under `event`. |
| 29. Analytics alerts and custom dashboards | built | `analyticsAlert` covers conditions and collection fields; `dashboard` covers metadata, an inline document, publish and delete with fresh `headEtag` values. Optional validation before publish remains (JSON-file authoring is built: `document: { $json: <path> }`, round 63); a valid Creator Hub document is needed for live verification, and default-field omissions remain unsettled. The hand-written dashboard was refused for validation, not for a missing format feature. |
| 30. Log attribute rules | partly built | `logAttributeRule` manages existing `CreatorCreated` rules, including per-rule order and deletion. Create lacks a returned ID or documented unique discovery key; ignore is omitted because it moves the rule out of that filtered list. The other two statuses are reported, read-only, by `autoGeneratedLogRule` and `ignoredLogRule` (built 2026-12-05, not run live; read on request: the project names the section in `observe`). |
| 31. Ad campaigns and creatives | built, not run live | `adCampaign` and `adCreative`, built on 2026-12-01 (`8ab7e04`) with the format work below, and tested offline. Not run live: the test account has no ad account, and live checks stay on the sandbox for now (decision 32). Ads within a campaign are left out. As surveyed before it was built: wanted by the owner (decision 31): a project should be able to start a campaign from a pull request. A campaign spends real money (card, invoice or ad credit), not Robux, so it needs a guard of its own beside `--allow-purchases`, and the plan must show every amount it would commit. Format work: a key that is the same for the same request body, so a create sent twice makes one campaign; a list that can only be added to (creatives), compared as "contains"; a budget decrease that Roblox applies at the next midnight, confirmed as scheduled; fields fixed at creation refused rather than recreated, since a second campaign spends again. Seen live on 2026-12-01: the test account cannot use the API at all until it has an ad account (`403 ... No ad account is associated with this user`, reason `BILLING_ACCOUNT_REQUIRED`); `campaign-options` answered with a key. Roblox's catalog offers `ad.campaign:read` and `:write` to keys, but not on keys owned by a group. |
| 32. Plugins as a deploy target | partly built | `plugin` manages the name, description and comment setting of a plugin adopted by its ID. Icon writing lacks a read identity, content updating lacks documented Plugin support, and owner inventory is not established. |

**Evidence and notation.** Offline inspection on 2026-12-01, from commit `c3f9601`: [openapi.json](https://github.com/nightcycle/rbx-web-cli/blob/main/crates/rbx-web/spec/openapi.json) (then `spec/openapi.json` here), all nine patches under [overlays/](https://github.com/nightcycle/rbx-web-cli/tree/main/crates/rbx-web/overlays), all 24 resource definitions, [13-resource-definitions.md](13-resource-definitions.md) in full, [11-decisions.md](11-decisions.md), [STATUS.md, “Known problems”](STATUS.md#known-problems), and [09-verification.md](09-verification.md) from “First live writes on 2026-12-01” onward. The detailed operation inventories are retained; the fit paragraphs and live notes qualify them, including where localization credentials differ from the pinned spec. Operation rows combine the credentials and key scopes of their transports; key/cookie means alternatives, not both required. Some transports also advertise OAuth2. Public is an auth result, never inferred from GET. Missing annotations say “the spec does not say”; a rate on one transport does not establish a rate on an unannotated cookie twin. No credentials, network, live API, cargo or rollout binary were used for this update; no coverage mark is upgraded. Contract fit is checked by inspection here, not a new test run.

Source/target names are in each operations table. `item` means the selected list item. `—` means no binding in this contract. “Write-only” includes action inputs; “read-only” means no supported write here. The property tables retain the original field inventory and type suggestions: their “No current … type” and “unsupported” notes are superseded by the dated fit paragraphs. `*`, `{key}`, brace alternatives and “same pointers” are **survey notation**, not executable pointers; expand literal alternatives into properties, and use `json` only where a field is read and written whole. A read's empty pointer names the whole source. For writes, docs/13 now gives `target:/` the special meaning “this property's value is the whole body”; indexed pointers build root lists. Path/query bindings in the inventories are descriptive; the dated paragraphs name their current syntax. Missing operations means absent from this pinned contract, not a claim about undocumented Roblox behavior.

## 1. Experience icon

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET gameinternationalization/v1/game-icon/games/{gameId}` | list; `icons` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |
| `POST gameinternationalization/v1/game-icon/games/{gameId}/language-codes/{languageCode}` | upload; `upload` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |
| `DELETE gameinternationalization/v1/game-icon/games/{gameId}/language-codes/{languageCode}` | remove; `remove` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |
| `GET thumbnails/v1/games/icons` | other: rendered download fallback; `thumbnail` | public | — | STABLE | the spec does not say |

**Shape.** `gameId` is the experience path parameter. A localized icon is identified and naturally labelled by `item:/languageCode`, not its changing `imageId`; list `/data`, no paging parameters or next cursor. Upload/removal use the language in the path. Inference: model one icon per language, rather than selecting an arbitrary array index on the experience singleton.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| languageCode | string | item:/languageCode | path:languageCode | Identity; not a body write |
| image | file | item:/imageId | upload:/Files | Identity-only read; rendered URL at item:/imageUrl |
| state | enum: Approved, PendingReview, UnAvailable, Rejected, Error | item:/state | — | Read-only |

**Fits the format today?** (as of 2026-12-01, 24 kinds) partly built: `experience.icon` reads and imports the source-language icon, while `icon` uses `id: label`, `list.except`, multipart upload, removal and file import for other languages. Moderation-state reporting needs a binding; the refused source-language write has been removed, and decision 23 rules out undocumented alternatives.

**Risks.** The spec does not say whether deleting an icon restores a fallback or whether the upload spends Robux. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** The upload response has no image ID. Public thumbnail GET has no response schema, so its download pointer cannot be established here. Width/height default to 512 on the localized read; the public endpoint enumerates sizes through 512x512, but the spec does not establish original-byte downloads.

Seen live on 2026-12-01: Roblox refused the source-language icon upload with `You can't update translations for source language`; the pinned spec has no other upload for it.

## 2. Thumbnail images

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET gameinternationalization/v1/game-thumbnails/games/{gameId}/images` | list; `images` | key | `universe.localization:read` | EXPERIMENTAL | 6000/Minute |
| `POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/image` | upload; `create` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |
| `DELETE gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/{imageId}` | remove; `remove` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |
| `GET thumbnails/v1/games/multiget/thumbnails` | other: rendered download fallback; `thumbnail` | public | — | STABLE | the spec does not say |

**Shape.** `gameId` and `languageCode` are path parameters; removal adds `imageId`. List `/data` contains language objects, each with `/mediaAssets`; no paging. Inner ID `/mediaAssetId`; inference: label by language plus ID or alt text. Creation returns `/mediaAssetId`.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| image | file | images:/data/*/mediaAssets/*/mediaAssetId | create:/Files | Inner URL: /mediaAssetUrl; identity-only |
| languageCode | string | images:/data/*/languageCode | path:languageCode | Parent identity |
| state | enum: Approved, PendingReview, UnAvailable, Rejected, Error | images:/data/*/mediaAssets/*/state | — | Read-only |

**Fits the format today?** (as of 2026-12-01, 24 kinds) the source-language writes were refused by Roblox, so `thumbnail` only reads and imports; no create, `recreate` or removal is defined. A fixed other language fits the existing format, but one reusable kind for every other language still needs traversal that retains each parent language beside its images and later path parameters. **Since then (2026-12-02):** built for every other language as `localizedThumbnail`, with two format extensions (a list in groups, a property's value in a parameter); the source language stays read and import only.

**Risks.** The spec does not say whether deletion is recoverable or whether uploads cost Robux. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Image IDs are strings here and integers in the alt-text/order requests. The public thumbnail response schema is absent. A safe original-file download cannot be derived from that schema.

Seen live on 2026-12-01: the per-language upload and delete were refused for the source language; the no-language upload accepted a file but returned `targetId`, different from the listed `mediaAssetId`, and the thumbnail appeared at once in the per-language list but not in the nonlocalized media list a minute later. The localization reads that requested the unavailable `universe.localization:read` scope needed the cookie.

## 3. Thumbnail order

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET gameinternationalization/v1/game-thumbnails/games/{gameId}/images` | list; `images` | key | `universe.localization:read` | EXPERIMENTAL | 6000/Minute |
| `POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/order` | update; `order` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |

**Shape.** Experience and language are path parameters. The list is the same unpaged nested language/media list as §2. Inference: language is the order resource ID and label; the sequence of media items is the candidate read representation.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| mediaAssetIds | No current collection type; ordered integers | images:/data/*/mediaAssets/*/mediaAssetId | order:/mediaAssetIds | Write IDs are integers; list IDs are strings |

**Fits the format today?** (as of 2026-12-01, 24 kinds) the source-language order call was refused by Roblox, and `thumbnail` has no `order` target. `Order` can send integer IDs for a fixed other language; one reusable kind still needs retained language scope and an order pass per language, while the correspondence between list order and display order remains unestablished by the spec. **Since then (2026-12-02):** still not built: per-language order needs an `order` made once per language, a third format change.

**Risks.** Inference: the visible media sequence changes. The spec does not say what omitted IDs do. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** The read describes localized IDs, without explicitly promising response ordering matches display ordering. The spec does not say whether partial permutations are legal.

Seen live on 2026-12-01: Roblox refused the source-language order call with `You can't update translations for source language`.

## 4. Thumbnail alt text

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET gameinternationalization/v1/game-thumbnails/games/{gameId}/images` | list; `images` | key | `universe.localization:read` | EXPERIMENTAL | 6000/Minute |
| `GET games/v2/games/{universeId}/media` | list: nonlocalized media; `media` | public | — | EXPERIMENTAL | the spec does not say |
| `POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/alt-text` | update; `alt` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |

**Shape.** Experience/language in path; thumbnail ID in integer body `/thumbnailId`, supported by typed `fixed` once the item is identified. Localized shape/paging/ID as §2. Inference: use the image’s label, rather than mutable alt text as identity.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| altText | string | images:/data/*/mediaAssets/*/mediaAssetAltText | alt:/altText | Nonlocalized read also has media:/data/*/altText |
| thumbnailId | integer | images:/data/*/mediaAssets/*/mediaAssetId | alt:/thumbnailId | String read; integer body context |

**Fits the format today?** (as of 2026-12-01, 24 kinds) the source-language write was refused by Roblox, so `thumbnail.altText` reads and imports `item:/mediaAssetAltText` without a writer. A fixed other language fits an ordinary string write and typed `fixed` thumbnail ID; one reusable kind still needs the retained language scope described in §2. **Since then (2026-12-02):** built for every other language as `localizedThumbnail.altText`.

**Risks.** The spec does not say whether text moderation delays visibility. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Localized read calls the text `mediaAssetAltText`; the write calls it `altText`. ID types differ. The spec does not say how the nonlocalized media list maps to a language.

Seen live on 2026-12-01: Roblox refused the source-language alt-text write with `You can't update translations for source language`.

## 5. Video thumbnails

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET games/v2/games/{universeId}/media` | list; `media` | public | — | EXPERIMENTAL | the spec does not say |

**Shape.** `universeId` in path; list `/data`, unpaged. Entries mix images and videos. Candidate video ID `/videoId`, fallback candidate `/videoHash`; inference: label `/videoTitle`. The spec does not guarantee either ID is populated for every video.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| videoHash | string | item:/videoHash | — | Read-only |
| videoTitle | string | item:/videoTitle | — | Read-only |
| videoId | string | item:/videoId | — | Read-only |
| assetType | string (description names Image, YouTubeVideo) | item:/assetType | — | Read-only |
| approved | boolean | item:/approved | — | Read-only |
| altText | string | item:/altText | — | Read-only |

**Fits the format today?** (as of 2026-12-01, 18 kinds) no for managed video thumbnails: the pinned API has no attachment/update/removal operation. A read-only kind can use `list.where: { /assetType: YouTubeVideo }` and `item` properties now. `list.id` still accepts one pointer, not alternatives, so reporting rows without `/videoId` would need a fallback to `/videoHash`; the spec does not guarantee either is present. Asset previews are not an established substitute for this collection.

**Built 2026-12-05 (row 14), read-only, not run live.** `videoThumbnail` (`resources/video-thumbnail.yml`, section `videoThumbnails`) is a kind that is only observed with a list that has no scope: `GET games/v2/games/{universeId}/media` (public, `overlays/public-reads.yml`; `fetchAllExperienceRelatedMedia` is not sent), items `/data`, `where: { /assetType: YouTubeVideo }`, ID `/videoId`, label from `/videoTitle`, ten shown. Properties, all `read-only` and `documented`: `videoHash`, `videoTitle`, `videoId`, `assetType`, `approved`, `altText`, each read from `item:/<name>`. **A video with no `videoId`** is skipped with a warning and the count says "at least"; the read does not fail. **Read on request** (`observed.on-request: true`, round 60): the list is for the experience, so a plan that read it would add a call and a block to every project. A project asks for it with `observe: [videoThumbnails]` at the top of `rollout.yml` ("A kind that is only observed" in `docs/13`; the guide's `observe`); without that nothing is read or shown. **Found by the first build, and fixed:** a row that `where` leaves out used to be judged for an ID, so each image (it has `imageId`, no `videoId`) counted as a row with no usable ID, a page with an image was "at least N in all", and import bound no video. The reader now applies `where` first (`docs/11`, round 60): images are not counted, a mixed page is whole, import binds the videos, and only a video with no `videoId` is a warning and an "at least". A fallback to `videoHash` would need `id: pieces` or a format change; neither was made. The spec and this section agree on every field name; the spec's `GameMediaItemResponseV2` also has `assetTypeId` and `imageId`, which are not read.

**Risks.** Read-only. The spec does not say whether old video hashes can be resolved to downloadable files. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** The media object does not require `videoId`, `videoHash`, or `videoTitle`. There is no attachment contract linking this collection to the asset-preview API.

## 6. Homepage thumbnails

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/thumbnail-personalization-api/v1/universes/{universeId}/thumbnails` | list; `thumbs` | key, cookie | `universe.thumbnail:read` | EXPERIMENTAL | 100/Minute |
| `POST apis/thumbnail-personalization-api/v1/universes/{universeId}/thumbnails/uploads` | upload; `upload` | key, cookie | `universe.thumbnail:write` | EXPERIMENTAL | 50/Minute |
| `GET apis/thumbnail-personalization-api/v1/universes/{universeId}/thumbnails/uploads/status` | other: poll uploads; `poll` | key, cookie | `universe.thumbnail:read` | EXPERIMENTAL | 100/Minute |
| `DELETE apis/thumbnail-personalization-api/v1/universes/{universeId}/thumbnails` | remove; `remove` | key, cookie | `universe.thumbnail:write` | EXPERIMENTAL | 50/Minute |
| `GET apis/thumbnail-personalization-api/v1/universes/{universeId}/personalization` | list: personalization; `configs` | key, cookie | `universe.thumbnail:read` | EXPERIMENTAL | 100/Minute |
| `POST apis/thumbnail-personalization-api/v1/universes/{universeId}/personalization/create` | create; `createConfig` | key, cookie | `universe.thumbnail:write` | EXPERIMENTAL | 50/Minute |
| `POST apis/thumbnail-personalization-api/v1/universes/{universeId}/personalization/update` | update; `updateConfig` | key, cookie | `universe.thumbnail:write` | EXPERIMENTAL | 50/Minute |
| `GET apis/asset-delivery-api/v1/assetId/{assetId}` | other: asset content download; `download` | key | `legacy-asset:manage` | EXPERIMENTAL | 1000/Minute |

**Shape.** `universeId` in every management path. Thumbnails: `/homepageThumbnails`, ID `/homepageThumbnailId`, query `nextCursor` from `/nextCursor`. Configs: `/personalizedConfigs`, ID `/id`, query `cursor` from `/nextCursor`, required status Active/Inactive. Inference: labels use IDs (there is no name). Delete takes query array `homepageThumbnailIds`; config update takes body `/id`.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| images | file, repeated collection unsupported | thumbs:/homepageThumbnails/*/assetId | upload:/files | Upload requires an array of binary parts |
| homepageThumbnailIds | No current collection type; strings | configs:/personalizedConfigs/*/thumbnails/*/homepageThumbnailId | createConfig:/homepageThumbnailIds; updateConfig:/homepageThumbnailIds | At most five |
| moderationStatus | enum: Reviewing, Rejected, Approved, Unspecified | thumbs:/homepageThumbnails/*/moderationStatus | — | Read-only |
| homepageThumbnailStatus | enum: Active, Spammy | thumbs:/homepageThumbnails/*/homepageThumbnailStatus | — | Read-only |
| personalizedConfigStatus | enum: Active, Inactive | thumbs:/homepageThumbnails/*/personalizedConfigStatus | — | Read-only |

**Fits the format today?** (as of 2026-12-01, 24 kinds) needs more for upload: repeated binary parts, filename-to-operation lookup, operation-key lookup in the result map and a completion check beyond `wait.done`'s boolean, with the meanings of aggregate statuses 1 and 2 still absent from the spec. `json` with `each: /homepageThumbnailId` now projects the personalization read to the ID array the update takes, so existing-configuration updates and thumbnail reporting are smaller definition tasks. **Since then (2026-12-03):** built, at 33 kinds, with three format extensions rather than the four wanted, and tested offline, not run live. What the survey found needed, and what was built instead: *repeated binary parts* are not needed, since one file is sent in each upload and `files` (an array of binary parts in the spec) takes a file property as one part; *filename to operation* is `operation: /fileToOperationIdDict/$only`, the one member of the answer's map, whatever its key, so a name Roblox changes does not matter; *operation-key lookup and completion* is `finished-in: /uploadThumbnailStatusDict`, the poll's map of finished operations, whose member for the operation is the response that `id: /homepageThumbnailId` is read from; the *aggregate status* (1 and 2) is never read. A removal reads the delete's answer, a map from each ID to a boolean (`confirmed-by: /$id`), and a replacement removes the old thumbnail only once the list shows the new one (`replace-after-listed`). `homepageThumbnail` stopped naming a thumbnail by its ID (`id: label`): the ID is Roblox's to give when the upload finishes, so the label is the project's and state holds the ID. A thumbnail made in Creator Hub is told from one rollout made by nothing in Roblox's list, so both are one kind, adopted by `rollout import` (which writes the image) or `rollout state bind`, and removed alike when the label leaves the project.

**Risks.** Creating a personalization config deactivates the previous active config and starts new statistics; update preserves its ID/statistics. The spec does not say whether deleting thumbnails is reversible, or what deleting one that the active configuration shows does to the configuration (the removal carries a caution, and a `false` in Roblox's answer for the ID fails it). Replacing a thumbnail gives it a new ID, so a configuration that shows the old one loses it when the old one is deleted, and does not show the new one until the project lists the new ID there. Every upload is moderated (`moderationStatus`: Reviewing, Rejected, Approved, Unspecified); a thumbnail may be listed while it is reviewed or after it is rejected. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Aggregate upload status has numeric enum 1,2 with no meanings in the schema, and the status has no failed state: `homepageThumbnailId` of a finished operation is nullable, which rollout reads as a failure. The poll's map is described as holding "each completed operation ID", so an operation that is not in it is read as not finished, and one that fails and is never listed is waited for until the five minutes end. The upload's answer is keyed by "each uploaded file name", which rollout does not depend on. Which image types and sizes an upload accepts, and whether a rejected image still makes a thumbnail, are not said. Asset delivery only describes `location` in prose. The spec does not state an authoritative ID-to-file-byte equivalence.

## 7. Asset upload and metadata

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/assets/v1/assets/{assetId}` | read one; `asset` | key | `asset:read` | BETA | 600/Minute |
| `POST apis/assets/v1/assets` | upload; `create` | key | `asset:write` | BETA | 120/Minute |
| `PATCH apis/assets/v1/assets/{assetId}` | upload/update; `update` | key | `asset:write` | BETA | 120/Minute |
| `GET apis/assets/v1/operations/{operationId}` | other: poll; `poll` | key | `asset:write` | BETA | 300/Minute |
| `GET apis/asset-delivery-api/v1/assetId/{assetId}` | other: download; `download` | key | `legacy-asset:manage` | EXPERIMENTAL | 1000/Minute |
| `POST apis/assets/v1/assets:multipartUpload` | upload: optional chunk protocol; `startChunks` | key | `asset:write` | EXPERIMENTAL | 100/Minute |
| `PATCH apis/assets/v1/assets/{assetId}:multipartUpload` | upload: optional chunk protocol; `updateChunks` | key | `asset:write` | EXPERIMENTAL | 100/Minute |
| `POST apis/assets/v1/operations/{operationId}:multipartUploadChunkComplete` | other; `chunkDone` | key | `asset:write` | EXPERIMENTAL | 100/Minute |
| `POST apis/assets/v1/operations/{operationId}:multipartUploadComplete` | other; `chunksDone` | key | `asset:write` | EXPERIMENTAL | 100/Minute |
| `DELETE apis/assets/v1/operations/{operationId}:multipartUpload` | remove: abort upload; `abort` | key | `asset:write` | EXPERIMENTAL | 100/Minute |
| `GET itemconfiguration/v1/creations/get-assets` | list: creator inventory candidate; `createdAssets` | key, cookie | `marketplace.item:read` | the spec does not say | 1/Second |

**Shape.** Assets have a creator, not an experience collection. Asset ID travels in the read/update path; body metadata has `/request/assetId`. `/request/creationContext/creator/{userId,groupId,experienceId}` are strings. Assets v1 itself has no list, but `itemconfiguration` provides a created-asset list: required query assetType, optional groupId/isArchived; `/data`, ID `/assetId`, label `/name`, cursor ← `/nextPageCursor`, limit 10/25/50/100. The spec does not enumerate accepted assetType strings or establish coverage of every Assets v1 type. Inference: use this candidate for a known type, or adopt known IDs; Creator Store search (§10) is not a private-upload inventory. Asset read label is `/displayName`. Create/update return an operation, not an immediate asset ID: poll `/done`, check `/error`, obtain `/response/assetId` and `/response/revisionId`.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| displayName; description | string | asset:/displayName; asset:/description | create:/request/displayName; update:/request/displayName; create:/request/description; update:/request/description | Description limit 1000; both described as required on create |
| content | file | asset:/revisionId | create:/fileContent; update:/fileContent | Identity-only |
| assetType | enum: see exact list below | asset:/assetType | create:/request/assetType | Creation choice; enum membership does not promise upload support |
| creator.userId; creator.groupId; creator.experienceId | string | asset:/creationContext/creator/userId; asset:/creationContext/creator/groupId; asset:/creationContext/creator/experienceId | create:/request/creationContext/creator/userId; create:/request/creationContext/creator/groupId; create:/request/creationContext/creator/experienceId | Creator description says only one creator ID |
| expectedPrice | integer | — | create:/request/creationContext/expectedPrice | Write-only upload fee ceiling |
| assetPrivacy | enum: Unspecified, Default, OpenUse, Restricted | — | create:/request/creationContext/assetPrivacy | Write-only; only supported types |
| published | boolean | asset:/isPublished | create:/request/published; update:/request/published | Version publication, distinct from Store distribution |
| moderationState | enum: Unspecified, Reviewing, Rejected, Approved | asset:/moderationResult/moderationState | — | Read-only |
| additionalParameters | No current map type; string values | — | create:/additionalParameters; update:/additionalParameters | Write-only; semantic keys not specified |

**Fits the format today?** (as of 2026-12-01, 18 kinds) partly. `asset` uses kinds without a list, nested JSON in multipart `request`, multipart `mask`, `wait`, and file identity from the completed response. Name, description, user/group creator, type, content, state and moderation are defined; `expectedPrice` is fixed at zero. `creator.experienceId` and `published`/`isPublished` need only bindings; privacy and additional parameters have no read and cannot become reconciled settings. Optional chunk upload still needs file size/checksum/slicing, requests to returned URLs, response-header ETag capture and multi-call completion/abort handling. Content updates remain documented only for Models and Places.

**Risks.** `expectedPrice` limits an upload fee in Robux; actual price above it yields 400. Publishing a Place version changes published content. The spec limits content updates to Models and Places, so Plugin content must not be assumed supported. Chunk URLs expire. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** AssetType includes far more types than upload support is documented for. The creator inventory candidate has no stability mark and an unconstrained assetType string; do not assume all types enumerate there. `published` is write-only; `isPublished` is its read counterpart. POST prose prohibits SocialLink on create although the shared request schema includes it. Asset delivery lacks a response schema. The multipart update prose says metadata or content, but its 200 schema always requires operationId.

**Chunked upload (round 74, 2026-12-06).** Built offline from the pinned spec and the guide. A content update was then run live (below); the create path was not. Every mark stays as it was: `file` was already `verified` through the one call. The five EXPERIMENTAL calls above carry a file larger than `above` (20,000,000 bytes, the guide's 20 MB read as 10^6) in chunks of up to 16 MiB: start, a `PUT` of each chunk to its pre-signed URL with no credential, a record of each `ETag`, completion, and abort on any failure. `asset.yml` has the block on `create` and on the `main` update. An update sends only the asset's ID and the file; with other changes the ordinary update goes first. The director tested it by updating the probe Model, with a project patch file that lowers `above` and `chunk-size`.

**Seen live, 2026-12-06** (a content update of the probe Model, a 6,005,299-byte `.rbxmx`, with a patch of `above: 1000000` and `chunk-size: 5242880`). The MD5 is `hex`: base64 was refused (`HTTP 400: Invalid MD5 checksum.`) and 32 lowercase hex digits were accepted (round 74c changed `asset.yml`). The `operationPath` carries the `operations/` prefix. `chunkNum` starts at 1 and, like the other numbers, is text. `expirationTimeMs` is an absolute time in milliseconds since 1970, about two weeks after the call; it is still only quoted in a refusal. The first URL had no `contentStart`, because proto3 JSON leaves out a zero; rollout refused it and aborted (accepted), and the definition now has `omitted-when-zero: [offset]`. After round 74c the same update went through, by `rollout apply` in 11 seconds: the start, two `PUT`s to the storage (`s3.amazonaws.com`) with no `Content-Type`, a record of each chunk with its `ETag` as received, quotes included, the completion, and the wait, which gave revision 8. The next plan had no changes, and version 8, read back through asset delivery, was the local file byte for byte.

**Doubts still open.** Whether the create path works (not run live). Whether Roblox enforces a minimum chunk size (chunks of 5 MiB were accepted; smaller ones were not tried). Whether 20 MB is 10^6 or 2^20 bytes. What a content-only update does to the asset's fields other than the description. (Settled live: the `ETag` goes back with its quotes, and a chunk's `PUT` needs no `Content-Type`; and, on 2026-12-07 with round 76's build, the ordinary update before a chunked one works, makes no version of its own, and the chunked update leaves the description as the ordinary update wrote it. Settled in review: no abort is sent once the completion is accepted; a later failure is the ordinary wait failure.) The 10,000-chunk guard is rollout's own. A file that changes while it is sent is caught (round 76): the chunks are hashed as they are read, and the hash is compared with the one taken at the start before the completion is sent; on a difference the upload is aborted and nothing is recorded (`docs/13`, "A file sent in chunks").

Asset type enum (schema values, **not** an upload-support claim): `Unspecified`, `Image`, `Tshirt`, `Audio`, `Mesh`, `Lua`, `Html`, `Text`, `Hat`, `Place`, `Model`, `Shirt`, `Pants`, `Decal`, `Avatar`, `Head`, `Face`, `Gear`, `Badge`, `GroupEmblem`, `Animation`, `Arms`, `Legs`, `Torso`, `RightArm`, `LeftArm`, `LeftLeg`, `RightLeg`, `Package`, `YoutubeVideo`, `GamePass`, `App`, `Code`, `Plugin`, `SolidModel`, `MeshPart`, `HairAccessory`, `FaceAccessory`, `NeckAccessory`, `ShoulderAccessory`, `FrontAccessory`, `BackAccessory`, `WaistAccessory`, `ClimbAnimation`, `DeathAnimation`, `FallAnimation`, `IdleAnimation`, `JumpAnimation`, `RunAnimation`, `SwimAnimation`, `WalkAnimation`, `PoseAnimation`, `LocalizationTableManifest`, `LocalizationTableTranslation`, `EmoteAnimation`, `Video`, `TexturePack`, `TshirtAccessory`, `ShirtAccessory`, `PantsAccessory`, `JacketAccessory`, `SweaterAccessory`, `ShortsAccessory`, `LeftShoeAccessory`, `RightShoeAccessory`, `DressSkirtAccessory`, `FontFamily`, `FontFace`, `MeshHiddenSurfaceRemoval`, `EyebrowAccessory`, `EyelashAccessory`, `MoodAnimation`, `DynamicHead`, `CodeSnippet`, `AdsVideo`, `OtaUpdate`, `Screenshot`, `RuntimePropertySet`, `StorePreviewVideo`, `GamePreviewVideo`, `CreatorExperienceConfig`, `FaceMakeup`, `LipMakeup`, `EyeMakeup`, `VoxelFragment`, `AvatarBackground`, `TextDocument`, `Post`, `AnimatedImage`, `ComputeFunction`, `Voice`.

## 8. Asset versions and rollback

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/assets/v1/assets/{assetId}/versions` | list; `versions` | key | `asset:read` | BETA | 100/Minute |
| `GET apis/assets/v1/assets/{assetId}/versions/{versionNumber}` | read one; `version` | key | `asset:read` | BETA | 600/Minute |
| `POST apis/assets/v1/assets/{assetId}/versions:rollback` | other: rollback; `rollback` | key | `asset:write` | BETA | 100/Minute |
| `PATCH apis/assets/v1/assets/{assetId}` | upload: new version; `upload` | key | `asset:write` | BETA | 120/Minute |
| `GET apis/assets/v1/operations/{operationId}` | other: poll upload; `poll` | key | `asset:write` | BETA | 300/Minute |
| `GET apis/asset-delivery-api/v1/assetId/{assetId}/version/{versionNumber}` | other: version download; `download` | key | `legacy-asset:manage` | EXPERIMENTAL | 1000/Minute |

**Shape.** `assetId` and `versionNumber` in paths. List `/assetVersions`, item ID `/path` (`assets/{assetId}/versions/{version}`), `pageToken` ← `/nextPageToken`; maxPageSize 1–50, default 8. Inference: label by version suffix, requiring extraction. Rollback body `/assetVersion` is the full version path.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| version path | string | item:/path | rollback:/assetVersion | Action input, not a mutable version |
| published | boolean | item:/published | — | No write on the version resource; publication belongs to asset upload |
| created | string | item:/createTime | — | Read-only |
| content | file | item:/path | upload:/fileContent | Upload creates another revision; metadata envelope and polling as §7 |

**Built 2026-12-04 (`assetVersion`, Proposed, not run live).** A read-only child kind of `asset`: `list` is `GET .../assets/{assetId}/versions` with `maxPageSize` 50, once for each asset state binds, following `/nextPageToken`; the label is the path in camel case and the ID is the path (the exact value the rollback body takes). Nothing writes it, a project does not name it, the plan shows the newest five and a count (at most three pages of fifty are read for each asset; past that the count is "at least"), and import binds the five shown in state and lets go of the rest. A later rollback would take an explicit action with the bound ID as `/assetVersion`; historical downloads need `versionNumber` out of the path, so the "Resource-path extraction" row below stays open.

**Asset rollback is not built** (decided 2026-12-05, `docs/16-rollback-and-restore.md` section 2, option (d); Q1 settled by section 2.2's own rule, Q2 answered by the owner: a test Model). The director's probe on a Model (`docs/09`, "The asset-rollback probe") found that a rollback makes a new version holding the old content, byte for byte, and leaves name, description, `state` and `isPublished` alone; but condition C4 of `docs/16` section 2.2 failed live: an upload of the same bytes was approved as fast as the rollback, so a rollback gains nothing over the upload rollout already makes. The same probe found two faults in rollout, both fixed in round 62 (`content-types`, a Model's `.rbxmx` goes as `model/x-rbxm`; `refused-when`, a Model cannot be archived and only a Model's file can be changed in place; "Files" and "A write Roblox refuses for some values of another property" in `docs/13`). A person can still roll an asset back with `rollout api call` (`Assets_RollbackAssetVersion`, body `{"assetVersion": "assets/<id>/versions/<n>"}`).

**Fits the format today?** (as of 2026-12-01, 18 kinds) partly. New revision upload and the current revision's download are built in `asset.file`, including multipart JSON and `wait`. A history-only child kind can list `/assetVersions` and use each full `/path` as its ID today. Turning that ID into `versionNumber` for an individual read/download still needs resource-path extraction, and rollback needs an explicit action with a version-path input and confirmation semantics; the spec does not say that the requested old revision number becomes current. It is not a missing general polling feature.

**Risks.** Rollback changes the asset; inference: consumers can observe changed content. The spec does not say how rollback interacts with published Place revisions. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** There is no standalone versionNumber field in AssetVersion; only path. Version delivery has no response schema.

## 9. Asset archive and restore

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/assets/v1/assets/{assetId}` | read one; `asset` | key | `asset:read` | BETA | 600/Minute |
| `POST apis/assets/v1/assets/{assetId}:archive` | remove/update; `archive` | key | `asset:write` | BETA | 100/Minute |
| `POST apis/assets/v1/assets/{assetId}:restore` | update; `restore` | key | `asset:write` | BETA | 100/Minute |

**Shape.** Asset ID in path; no experience ID or independent collection. This is a property/action pair on the asset kind (§7), not another discovered resource. Label `/displayName` on that kind.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| state | enum: Unspecified, Active, Archived | asset:/state | write-when: Archived → archive; Active → restore | Both targets have body:none; Unspecified is unused |

**Fits the format today?** (as of 2026-12-01, 18 kinds) yes. `asset.state` binds Active and Archived to `restore` and `archive` through `write-when`, in an order that restores before editing and archives afterwards. `remove: none` deliberately only forgets the asset; automatic archival on project removal is not the definition's policy. No format addition is needed, and no live write is claimed.

**Risks.** The spec explicitly says archived assets disappear from the website and become unusable/invisible in experiences. Restore exists. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** The spec does not say how quickly archiving/restoration propagates or which asset types have additional restrictions.

## 10. Creator Store listing

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/assets/v1/assets/{assetId}` | read one: metadata; `asset` | key | `asset:read` | BETA | 600/Minute |
| `PATCH apis/assets/v1/assets/{assetId}` | update: metadata; `metadata` | key | `asset:write` | BETA | 120/Minute |
| `GET apis/assets/v1/operations/{operationId}` | other: poll metadata; `poll` | key | `asset:write` | BETA | 300/Minute |
| `GET apis/cloud/v2/creator-store-products/{creator_store_product_id}` | read one: distribution; `product` | key | `creator-store-product:read` | BETA | 30/Minute |
| `POST apis/cloud/v2/creator-store-products` | create: first distribution; `create` | key | `creator-store-product:write` | BETA | 30/Minute |
| `PATCH apis/cloud/v2/creator-store-products/{creator_store_product_id}` | update; `productUpdate` | key | `creator-store-product:write` | BETA | 30/Minute |
| `GET apis/toolbox-service/v2/assets:search` | list: Store search; `search` | key, cookie | `creator-store-product:read` | BETA | 1000/Minute |
| `GET apis/toolbox-service/v2/assets/{id}` | read one: Store details; `details` | key, cookie | `creator-store-product:read` | BETA | 1000/Minute |

**Shape.** No experience parameter. Asset metadata path uses assetId; Store product path uses creator_store_product_id. Product create returns `/path`, not a bare product ID. Store search takes userId/groupId and category; `/creatorStoreAssets`, item `/asset/id`, label `/asset/name`, `pageToken` ← `/nextPageToken` (also pageNumber alternative). The spec does not establish that asset ID equals product ID or that search enumerates undistributed/private products.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| published | boolean | product:/published | create:/published; productUpdate:/published | Store distribution; different from asset version published |
| price currency | string | product:/basePrice/currencyCode | create:/basePrice/currencyCode; productUpdate:/basePrice/currencyCode | Only USD described |
| price significand; exponent | integer | product:/basePrice/quantity/significand; product:/basePrice/quantity/exponent | create:/basePrice/quantity/significand; productUpdate:/basePrice/quantity/significand; create:/basePrice/quantity/exponent; productUpdate:/basePrice/quantity/exponent | Keep exact decimal components; no float conversion needed |
| underlying asset IDs | string | product:/modelAssetId (also pluginAssetId, audioAssetId, decalAssetId, meshPartAssetId, videoAssetId, fontFamilyAssetId) | create:/modelAssetId (same alternatives) | Typed asset selector; mutation semantics not specified |
| icon | string | asset:/icon | metadata:/request/icon | Existing Open Use image resource path, square icon |
| preview asset; altText | string in repeated objects | asset:/previews/*/asset; asset:/previews/*/altText | metadata:/request/previews/*/asset; metadata:/request/previews/*/altText | Variable array unsupported |
| social title; uri | string | asset:/{socialLink}/title; asset:/{socialLink}/uri | metadata:/request/{socialLink}/title; metadata:/request/{socialLink}/uri | Expand socialLink names below; update only |
| purchasable | boolean | product:/purchasable | — | Read-only |
| userSeller; groupSeller | string | product:/userSeller; product:/groupSeller | — | Read-only |

**Fits the format today?** (as of 2026-12-01, 18 kinds) not for the complete create/read/update lifecycle. An adopted product with a supplied bare ID fits price and publication updates; a no-list definition can obtain its typed asset ID through `context` for metadata reads, or metadata can remain on `asset`. Previews fit a `json` property inside `/request/previews`, alongside scalar icon/social fields, multipart `mask` and `wait`. Creation returns only `/path`, so it still needs extraction of `creator_store_product_id` before later calls. `id: label` cannot manufacture a server-issued product ID, and the spec does not say that it equals the asset ID. A file authoring shortcut and symbolic asset references are optional, not blockers for adopted IDs and inline previews.

**Risks.** Distribution makes assets available to acquire; the spec says restrictions can prevent purchase despite published=true. Asset icons/images must be Open Use. Store distribution has a quota category (§12). The spec does not say these mutations themselves spend Robux. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Price prose requires exponent -9, but its free-product example uses 0; do not silently normalize this contradiction. Asset preview field allows one StorePreviewVideo for Model/MeshPart/Plugin or GamePreviewVideo for Place, while PATCH prose says previews must be Image. `purchasePrice` is described as effective user price but lacks readOnly. SocialLink prose lists nine names, schema also has tryAssetSocialLink.

Social link fields present in the asset schema: `facebookSocialLink`, `twitterSocialLink`, `youtubeSocialLink`, `twitchSocialLink`, `discordSocialLink`, `githubSocialLink`, `robloxSocialLink`, `guildedSocialLink`, `devForumSocialLink`, `tryAssetSocialLink`. The schema prose says at most three links. Read metadata with `readMask` including the desired fields. Product PATCH has `updateMask`.

Seen live on 2026-12-01: `readMask` narrowed the asset read to the fields it named; without it every field came back, so the built-in asset read omits it. This was an asset upload and rename, not a Creator Store distribution check.

## 11. Asset permissions

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `PATCH apis/asset-permissions-api/v1/assets/permissions` | update: grant; `grant` | key, cookie | `asset-permissions:write` | BETA | 100/Minute |

**Shape.** No experience path. A Universe subject uses body `/subjectType` and `/subjectId`; asset IDs occur in `/assetIds` or `/requests/*/assetId`. No list, read, stable permission ID, or revoke operation is exposed. Inference: a label would need subject type + subject ID + action + asset ID.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| subjectType | enum: Invalid, User, Group, GroupRoleset, All, Universe, CommunicationPlatformMessage, IpPlatform | — | grant:/subjectType | Write-only |
| subjectId | string | — | grant:/subjectId | Write-only |
| action | enum: Invalid, Edit, Use, Download, CopyFromRcc, UpdateFromRcc | — | grant:/action | Write-only |
| asset IDs | integer elements; no collection type | — | grant:/assetIds; grant:/requests/*/assetId | Write-only |
| grantToDependencies; enableDeepAccessCheck | boolean | — | grant:/requests/*/grantToDependencies; grant:/enableDeepAccessCheck | Write-only |
| parentVersionNumber | integer | — | grant:/requests/*/parentVersionNumber | Write-only |

**Fits the format today?** (as of 2026-12-01, 18 kinds) no for automatic management. `json`, lists in a body and `failed: /errors` now cover the grant payload and application-level failures, but the API still has no read or revoke binding. An explicit grant action would need action execution outside reconciliation; no format feature can supply the missing permission state or reverse operation.

**Risks.** Grants access, optionally to dependencies. The spec gives permission/dependency/batch-limit and RateLimited errors without numeric limits. Reversibility is not specified. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** The relationship between requests and assetIds is not explained. No read/revoke contract. An imperative write-only action is an inference, not a relaxation of the project rule.

## 12. Asset upload quota

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/cloud/v2/users/{user_id}/asset-quotas` | list; `quotas` | key | `asset:read` | BETA | 60/Minute |

**Shape.** User ID in path; no experience ID. `/assetQuotas`, ID `/path`, label may use the full path; inference: quotaType+assetType would be friendlier but is optional. `pageToken` ← `/nextPageToken`, maxPageSize default 10, max 100; filter accepts quotaType/assetType equality joined by &&.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| quotaType | enum: UNSPECIFIED, RATE_LIMIT_UPLOAD, RATE_LIMIT_CREATOR_STORE_DISTRIBUTE | item:/quotaType | — | Read-only |
| assetType | enum: exact values below | item:/assetType | — | Read-only |
| usage; capacity | string | item:/usage; item:/capacity | — | Read-only |
| period | enum: UNSPECIFIED, MONTH, DAY | item:/period | — | Read-only |
| usageResetTime | string | item:/usageResetTime | — | Read-only |

**Fits the format today?** (as of 2026-12-06, 40 kinds) yes, with one small extension. The survey of 2026-12-01 said it fitted as it stood and left out where the user ID comes from; round 72 found that no value the format had gave one (`$experience.id` and `$parent.id` are the universe, `$value` exists only in a file import and a `body: none` update, and `$id` would make the user ID the label of a kind the project names), and that the universe's `user` is the resource path `users/123`, where the call takes `123`. The way found uses what the experience already reads: a context value reads `user` from the universe (`$experience.id` in the source's `params`) and `strip-prefix: users/` takes the prefix off ("A value taken without a prefix" in `docs/13`, Proposed). A kind that is only observed was refused `context`; it may now have one. A list-only kind with `/assetQuotas` items, IDs (`/path` in the survey; Roblox sends none, so the two types and the period make it: see the live finding below), cursor paging and read-only `item` properties otherwise passes as the survey said, and usage and capacity stay strings. A group-owned experience has `group` and no `user`: the context value cannot be read, so the report says so with the generic reason (``context value `user` could not be read: the field `/user` is not in the response``) and the rest of the plan runs; the format has no way to word that reason for one definition, so the header of `resources/asset-quota.yml` says what it means.

**Built 2026-12-06 (round 72), read-only; read live, read only, on 2026-12-06, before and after round 73; four marks `probed`.** `assetQuota` (`resources/asset-quota.yml`, section `assetQuotas`, child of `experience`) is a kind that is only observed and read on request (`observed: { show: 20, on-request: true }`; a project names `assetQuotas` in `observe`, and a plan that does not makes no request for it, the universe read included). `list` is `GET apis/cloud/v2/users/{user_id}/asset-quotas` with `user_id: $context.user` and `maxPageSize: 100`, items `/assetQuotas`, ID `[/assetType, /quotaType, /period]`, `page: { param: pageToken, next: /nextPageToken }`; the label is the asset type and the quota type in camel case (`audioRateLimitUpload`). Properties, all `read-only`, each read from `item:/<name>`; four are marked `probed` (`quotaType`, `assetType`, `capacity` and `period`) and `usage` and `usageResetTime` `documented`: `quotaType`, `assetType` and `period` are enums whose values are the spec's (`QuotaType`, the Cloud `AssetType` of 66 values, `Period`, `UNSPECIFIED` included; names are the wire values in camel case), `usage` and `capacity` are text, and `usageResetTime` is text; `usage` and `usageResetTime` are `omitted-when-unset`. `rollout import` binds the quotas shown (`assetQuotas.<label>`) and writes none to `rollout.yml`, as for the videos. **`rollout doctor`** adds no scope: the list needs `asset:read`, which another kind already needs, and the universe read is the experience's own. **Seen live on 2026-12-06 (round 73; read only, the sandbox owner's quotas), and fixed:** the answer had six items and no `nextPageToken`, and each item had four fields (`quotaType`, `assetType`, `capacity`, `period`): no `path`, no `usage` and no `usageResetTime`. The first build took the ID from `/path`, so every row had no ID and the report said `none read`. The document marks no field of `AssetQuota` required (its model is shared with `GET publish/v1/asset-quotas`, which rollout does not use), so no patch file: the ID is now made of the item's own asset type, quota type and period, `AUDIO/RATE_LIMIT_UPLOAD/MONTH` (an enum's wire value has no `/`, so not `id: pieces`; the same multi-pointer form as `configRevision`), and no definition reads `path`. The period is in the ID so that two windows on one limit (a daily and a monthly limit on the same uploads) stay two quotas: a real quota always carries its period (the spec's `Period` has `UNSPECIFIED` as invalid, and all six live items had one). The label stays the two types, so the second is numbered (`imageRateLimitUpload2`) and the plan shows each period. Before a quota is first imported, which of two quotas with the same label gets the number follows the order of Roblox's answer; after import, each label stays with its ID. All six items lacked `usage` and `usageResetTime`, probably because none of these quotas was in use (proto3 JSON leaves out a zero); a quota in use has not been read. `usage` and `usageResetTime` are `omitted-when-unset` either way: a missing one is not set, with no warning. The six seen were `AUDIO` and `VIDEO` (upload, 100 a month and 20 a day) and `DECAL`, `MESH_PART`, `MODEL` and `PLUGIN` (Creator Store distribution, 10, 10, 10 and 2 a month). A second row with the same three values is the row already listed (the reader's rule for a repeated ID): the first is kept and the later one dropped, with no warning. An item that lacks any of the three has no ID, is skipped with a warning, and the count says "at least". Round 73's build was read live the same day (`10c0345`; the sandbox owner, read only): the plan showed all six quotas under the IDs and labels above, with no warning, nothing unknown, and `usage` and `usageResetTime` not set. So `quotaType`, `assetType`, `capacity` and `period` are `probed`, and `usage` and `usageResetTime` stay `documented`. Left: filtering by `quotaType` or `assetType` (the `filter` parameter), and the user of a group-owned experience (Roblox lists quotas per user and gives a group none).

**Risks.** Read-only. Quotas distinguish upload from Creator Store distribution; examples are illustrative, not universal quota values. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Description examples use RateLimitUpload/Audio while enum wires are RATE_LIMIT_UPLOAD/AUDIO. The spec does not say whether filtering normalizes them.

Quota assetType enum: `UNSPECIFIED`, `IMAGE`, `TSHIRT`, `AUDIO`, `MESH`, `LUA`, `HAT`, `PLACE`, `MODEL`, `SHIRT`, `PANTS`, `DECAL`, `HEAD`, `FACE`, `GEAR`, `ANIMATION`, `TORSO`, `RIGHT_ARM`, `LEFT_ARM`, `LEFT_LEG`, `RIGHT_LEG`, `YOUTUBE_VIDEO`, `APP`, `CODE`, `PLUGIN`, `SOLID_MODEL`, `MESH_PART`, `HAIR_ACCESSORY`, `FACE_ACCESSORY`, `NECK_ACCESSORY`, `SHOULDER_ACCESSORY`, `FRONT_ACCESSORY`, `BACK_ACCESSORY`, `WAIST_ACCESSORY`, `CLIMB_ANIMATION`, `DEATH_ANIMATION`, `FALL_ANIMATION`, `IDLE_ANIMATION`, `JUMP_ANIMATION`, `RUN_ANIMATION`, `SWIM_ANIMATION`, `WALK_ANIMATION`, `POSE_ANIMATION`, `LOCALIZATION_TABLE_MANIFEST`, `LOCALIZATION_TABLE_TRANSLATION`, `EMOTE_ANIMATION`, `VIDEO`, `TEXTURE_PACK`, `TSHIRT_ACCESSORY`, `SHIRT_ACCESSORY`, `PANTS_ACCESSORY`, `JACKET_ACCESSORY`, `SWEATER_ACCESSORY`, `SHORTS_ACCESSORY`, `LEFT_SHOE_ACCESSORY`, `RIGHT_SHOE_ACCESSORY`, `DRESS_SKIRT_ACCESSORY`, `FONT_FAMILY`, `FONT_FACE`, `MESH_HIDDEN_SURFACE_REMOVAL`, `EYEBROW_ACCESSORY`, `EYELASH_ACCESSORY`, `MOOD_ANIMATION`, `DYNAMIC_HEAD`, `CODE_SNIPPET`, `ADS_VIDEO`.

## 13. Named asset aliases

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET assetdelivery/v1/alias/{universeId}/{assetName}` | other: resolve existing alias; `resolve` | cookie | — | EXPERIMENTAL | the spec does not say |
| `GET assetdelivery/v2/alias/{universeId}/{assetName}` | other: alternate resolve; `resolve2` | cookie | — | EXPERIMENTAL | the spec does not say |

**Shape.** Universe ID and alias name in path. No list/paging/item-ID contract or alias create/update/delete operation was found. Inference: assetName would label a known alias.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| assetName | string | — | — | Caller supplies path; no readable metadata field |
| resolved asset/content | file candidate | — | — | 200 response has no schema |

**Fits the format today?** (as of 2026-12-01, 18 kinds) no. Known-name addressing is possible with `id: label` and a kind without a list, but the API still provides neither alias mutations nor a response schema for its target identity. A permissive contract check on an unschematized response is not evidence of a read binding. This is an API gap, not missing identity syntax.

**Risks.** Read-only resolution; the spec does not say how aliases are changed. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Both responses have no schema; several headers are required without explanations. No defensible binding for alias target ID.

## 14. Source language

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET gameinternationalization/v1/source-language/games/{gameId}` | read one; `language` | key, cookie | `universe.localization:read` | EXPERIMENTAL | 6000/Minute |
| `PATCH gameinternationalization/v1/source-language/games/{gameId}` | update; `set` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |

**Shape.** Experience ID is path gameId. Singleton setting on the experience; no list, own ID or pagination. `/languageCode` is the candidate label if represented separately. The write takes languageCode in the query, not JSON.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| languageCode | string | language:/languageCode | query:languageCode | No target:/pointer exists for this query write |
| name; nativeName | string | language:/name; language:/nativeName | — | Read-only |

**Fits the format today?** (as of 2026-12-01, 18 kinds) yes. `experience.sourceLanguage` reads `/languageCode` and writes through a `body: none` target whose `languageCode` parameter is `$value`; the property's write is `sourceLanguage:/`. The read-only name/native-name labels can be added with ordinary string bindings. No format addition remains; context users keep the source language read at the start of the run.

**Risks.** Inference: changing source language changes the localization baseline. The spec does not say how existing translations are treated. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** No allowed-language enum or effect on existing translations is specified.

## 15. Supported languages

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET gameinternationalization/v1/supported-languages/games/{gameId}` | list; `languages` | key, cookie | `universe.localization:read` | EXPERIMENTAL | 1000/Minute |
| `PATCH gameinternationalization/v1/supported-languages/games/{gameId}` | create/remove membership; `change` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |

**Shape.** Experience ID in path. `/data`, no pagination; item fields languageCode and languageCodeType, label `/languageCode`. Inference: identity is the pair to distinguish a Language from a Locale. PATCH takes a top-level array; each element selects a language and whether to delete it.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| languageCode | string | item:/languageCode | change:/*/languageCode | Array element identity |
| languageCodeType | enum: Language, Locale | item:/languageCodeType | change:/*/languageCodeType | Identity component |
| name | string | item:/name | — | Read-only |
| delete | boolean | — | change:/*/delete | Write-only membership action, not persistent state |

**Fits the format today?** (as of 2026-12-01, 25 kinds) built: `language` manages the entries of type `Language` (with `list.except` for the source language), with `id: label`, `list.where` on the type and root-list `fixed` entries for adding and removing.

Seen live on 2026-12-01: adding a language adds its locales (the v2 list shows them as the language's `childLocales`; the v1 list shows only rows of type `Language`), and adding an entry of type `Locale` is refused with `A language type provided is not allowed`, an error the document does not list for this call.

**Risks.** Inference: removing a supported language changes player language availability. The spec does not say whether translations are deleted. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** No response identifies individual changes, and partial-failure behavior is unspecified.

## 16. Translated experience name and description

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET gameinternationalization/v1/name-description/games/{gameId}` | list; `translations` | key, cookie | `universe.localization:read` | EXPERIMENTAL | 6000/Minute |
| `PATCH gameinternationalization/v1/name-description/games/{gameId}` | update/create translations; `update` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |

**Shape.** Experience ID in path. `/data`, no pagination; languageCode is the candidate ID/label. Body `/data` repeats languageCode plus name/description/updateType. Inference: the spec does not promise one row per language, so confirm whether updateType can split rows before using it as sole identity.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| languageCode | string | item:/languageCode | update:/data/*/languageCode | Caller identity |
| name | string | item:/name | update:/data/*/name |  |
| description | string | item:/description | update:/data/*/description |  |
| updateType | enum: Invalid, Name, Description | item:/updateType | update:/data/*/updateType | Control field; purpose of Invalid unspecified |

**Fits the format today?** (as of 2026-12-01, 24 kinds) built: `translation` uses `id: label`, `list.except` and separate name and description calls, each carrying one indexed change with its fixed `updateType` and checking `failedOperations`. Removal sends empty strings and treats an item gone from a successfully read list as removed, so no format gap remains for these settings.

**Risks.** Inference: changed text becomes experience-facing content. The spec does not say how quickly moderation or translation updates propagate. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** The contract does not explain how one updateType expresses simultaneous name+description, row uniqueness, or removal/reset of a translation.

Seen live on 2026-12-01: Roblox accepted the Spanish name and description in separate calls and blanked both on removal, after which the language had no translation row; after round 6 rollout also dropped the state binding and the next plan had no changes.

## 17. Automatic translation settings

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET gameinternationalization/v1/supported-languages/games/{gameId}/automatic-translation-status` | list; `status` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |
| `GET gameinternationalization/v1/supported-languages/games/{gameId}/universe-display-info-automatic-translation-settings` | list; `display` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |
| `PATCH gameinternationalization/v1/supported-languages/games/{gameId}/languages/{languageCode}/automatic-translation-status` | update; `text` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |
| `PATCH gameinternationalization/v1/supported-languages/games/{gameId}/languages/{languageCode}/image-translation-status` | update; `image` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |
| `PATCH gameinternationalization/v1/supported-languages/games/{gameId}/languages/{languageCode}/universe-display-info-automatic-translation-settings` | update; `displayUpdate` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |
| `GET gameinternationalization/v1/automatic-translation/games/{gameId}/feature-status` | other: eligibility; `feature` | key, cookie | `universe.localization:read` | EXPERIMENTAL | 6000/Minute |
| `GET gameinternationalization/v1/automatic-translation/games/{gameId}/quota` | other: quota; `quota` | key, cookie | `universe.localization:read` | EXPERIMENTAL | 6000/Minute |
| `GET gameinternationalization/v1/automatic-translation/languages/{languageCode}/target-languages` | other: allowed targets; `targets` | key | `universe.localization:read` | EXPERIMENTAL | 6000/Minute |
| `POST localizationtables/v1/autolocalization/games/{gameId}/autolocalizationtable` | other: returns settings; side effects unspecified; `tableSettings` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |
| `PATCH localizationtables/v1/autolocalization/games/{gameId}/settings` | update: automatic entry settings; `tableUpdate` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |

**Shape.** Experience/language IDs in paths. Both status reads have unpaged `/data`; label languageCode. Text/image status has languageCodeType as well; display settings do not. The three per-language PATCH bodies are bare booleans. Table-settings POST has no request body and returns a settings object.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| isAutomaticTranslationEnabled | boolean | item:/isAutomaticTranslationEnabled | text: (whole JSON boolean) | The empty pointer is the root, not / |
| isImageTranslationEnabled | boolean | item:/isImageTranslationEnabled | image: (whole JSON boolean) |  |
| isUniverseDisplayInfoAutomaticTranslationEnabled | boolean | display:/data/*/isUniverseDisplayInfoAutomaticTranslationEnabled | displayUpdate: (whole JSON boolean) | Must join by languageCode |
| isAutolocalizationEnabled; isAutomaticEntriesSettingEnabled; shouldUseLocalizationTable; shouldUseImageLocalizationTable; isAutoLocalizationForImageEnabled | boolean | tableSettings:/isAutolocalizationEnabled; /isAutomaticEntriesSettingEnabled; /shouldUseLocalizationTable; /shouldUseImageLocalizationTable; /isAutoLocalizationForImageEnabled | tableUpdate: same-named pointers | Each is a separate boolean property |
| automatic entry deletion | boolean | tableSettings:/isAutomaticEntriesDeletionEnabled | tableUpdate:/isAutomaticEntriesDeletionsEnabled | Singular read, plural write |
| remaining; capacity; previousRefreshDate; nextRefreshDate | integer; time | quota:/monthlyQuota/remaining; quota:/monthlyQuota/capacity; quota:/monthlyQuota/previousRefreshDate; quota:/monthlyQuota/nextRefreshDate; quota:/bankQuota/remaining; quota:/bankQuota/capacity | — | Read-only; the bank has no refresh date. Eligibility: `isAutomaticTranslationAllowed`, `isAutomaticTranslationSwitchesUIEnabled` (booleans). Allowed targets: `targetLanguages/[languageCode=…]/isAutomaticTranslationAllowed`. |

**Fits the format today?** (as of 2026-12-01, 18 kinds) partly. `language.automaticTranslation`, `imageTranslation` and `nameTranslation` select their rows with `[languageCode=$id]` from shared sources and send a boolean as the whole JSON body. Quota/eligibility fields are ordinary read-only bindings (built 2026-12-05). Table settings could be bound to their POST source and PATCH target mechanically, but the spec does not say whether that POST changes anything, so this survey does not endorse it as a planning read. There is no remaining root-boolean or array-join format gap.

**Risks.** Monthly and bank quotas are exposed, with refresh dates for monthly quota. The spec does not say enabling translation spends Robux. Inference: automatic deletion settings can remove generated entries. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Table-settings POST has no summary describing its effect; cannot infer a harmless GET substitute. The deletion field names differ between read/write. Text/image status has languageCodeType; display settings and update path omit it.

## 18. Localization table entries

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET localizationtables/v1/localization-table/tables/{assetId}` | read one: table metadata; merged twins; `table` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |
| `GET localizationtables/v1/localization-table/tables/{tableId}/entries` | list: text; `entries` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |
| `GET localizationtables/v1/localization-table/tables/{tableId}/asset-entries` | list: images; `assetEntries` | key, cookie | `universe.localization:read` | EXPERIMENTAL | 100/Minute |
| `GET localizationtables/v1/localization-table/tables/{tableId}/entry-count` | other; `count` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |
| `GET localizationtables/v1/localization-table/limits` | other; `limits` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |
| `POST localizationtables/v1/localization-table/tables` | create table; `createTable` | key, cookie | `universe.localization:write` | EXPERIMENTAL | 100/Minute |
| `PATCH localizationtables/v1/localization-table/tables/{tableId}` | create/update/remove entries; `update` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |
| `PATCH gameinternationalization/v1/localizationtable/gametables/{gameId}` | update: table association; `associate` | cookie | — | the spec does not say | the spec does not say |
| `PATCH localizationtables/v1/autolocalization/games/{gameId}/autolocalizationtable` | update: automatic table; `selectTable` | key, cookie | `universe.localization:write` | EXPERIMENTAL | 6000/Minute |

**Shape.** Table UUID in entry paths; optional gameId query is the experience. `/data`, `cursor` ← `/nextPageCursor`; no individual-entry GET. Entry identity is object `/identifier` with key/context/source/entryFormat; inference: label by key, then source, disambiguated by context. Table create takes ownerType/ownerId/name, returns id UUID and assetId, and explicitly does not associate the table with a universe. Association takes gameId path and `/tables/*/{id,dissociate}`; automatic-table selection takes `/tableId`.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| key; context; source | string | item:/identifier/key; item:/identifier/context; item:/identifier/source | update:/entries/*/identifier/key; update:/entries/*/identifier/context; update:/entries/*/identifier/source | Composite identity |
| entryFormat | enum: Invalid, Legacy, Icu | item:/identifier/entryFormat; item:/metadata/entryFormat | update:/entries/*/identifier/entryFormat; update:/entries/*/metadata/entryFormat | Two schema locations; meaning of mismatch unspecified |
| example | string | item:/metadata/example | update:/entries/*/metadata/example |  |
| game location path | string in collection | item:/metadata/gameLocations/*/path | update:/entries/*/metadata/gameLocations/*/path |  |
| locale; translationText | string in collection | item:/translations/*/locale; item:/translations/*/translationText | update:/entries/*/translations/*/locale; update:/entries/*/translations/*/translationText |  |
| delete entry/translation | boolean | — | update:/entries/*/delete; update:/entries/*/translations/*/delete | Write-only action |
| change agent type; ID | enum: Invalid, User, Automation, Default; string | item:/translations/*/translator/agentType; item:/translations/*/translator/id | update:/entries/*/translations/*/changeAgent/ChangeAgentType; update:/entries/*/translations/*/changeAgent/Id | Read enum only User/Automation and ID integer: not equivalent without a conversion contract |
| updatedTime | string | item:/translations/*/updatedTime | update:/entries/*/translations/*/updatedTime |  |
| sourceAssetId; sourceAssetVersion; assetType; assetClass; assetProp | integer; string; integer; integer; integer | assetEntries:/data/*/sourceAssetId; /sourceAssetVersion; /assetType; /assetClass; /assetProp | — | Image-entry identity has no matching update schema here |

**Fits the format today?** (as of 2026-12-01, 18 kinds) no for the complete entry/translation model. `json` carries nested values, indexed writes build changesets, `failed: /failedEntriesAndTranslations` detects partial failures, and `then` with `$response:/id` can associate a newly created table. Missing are a compound `/identifier` used as item identity with components retained for writes, locale-keyed comparison that emits translation deletions, and aggregation of paginated entries if the table is authored as one document. A file property decoded into request JSON is still absent, but inline `json` avoids that optional file requirement. Association additionally returns `/success`: `failed` treats false as success, so a required-true result check is needed. The table-address collision and absent image-entry mutation remain spec limits, not syntax gaps. **Since then (2026-12-03):** built as `localizationEntry` for the text entries and their translations, not run live, with three format extensions, each documented in docs/13: **an ID made of pieces** (`id: pieces`: the table and the three parts of the identifier, each escaped so that two entries are never taken for one, any of them empty, and taken apart again by `$id.<n>` so that an update or a removal is built from the ID alone), **a list made for each value** (`list.scope`: the list is made once for each table the project names and each table state's entries are in, since the document has no read of an experience's tables and none of one entry), and **a map kept as a list** (`as-list`: the translations as a map from locale to text, written as the list of objects Roblox takes, with a flag that takes one away for a `null`). `failed: /failedEntriesAndTranslations` reads a failed entry as the entry's failure. **Seen live on 2026-12-03:** `POST localization-table/tables` answered `503 Feature is disabled`, so a table cannot be made with Roblox's documented calls today; `POST localizationtables/v1/autolocalization/games/{gameId}/autolocalizationtable` with the API key answered the experience's automatic table (`autoLocalizationTableId`, `assetId`, settings), making it when there is none, which is the one documented way found to learn an experience's table (the guide gives the `rollout api call` for it); the list gives `entryFormat` as `null` in an entry's identifier and metadata while every call sends `Legacy`, and the calls named the entry all the same; a translation's deletion needs the translation's text beside the flag (without it, `HTTP 500`); a create whose translation's locale is not one of the experience's languages is answered 200 with the entry listed as failed (`LocalizationTargetNotSupported`) and the entry is made with no translations; and the deletion of an entry read its table first, was sent, and the table was empty after. Not built: the association of a table with an experience and the creation of a table (a cookie, and a step of its own), image entries, a table authored as one document, and the other items of the survey's list (`entryFormat`, `gameLocations`, the change agent and the update time).

**Risks.** Deletion flags remove entries/translations. `/limits` exposes maximum lengths and maxEntriesPerUpdate at runtime; values are not fixed in this spec. Inference: changing active tables changes localized game text. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Spec merges GET tables/{assetId} and GET tables/{tableId}, because only parameter names differ, despite integer asset ID versus UUID parameter types (the response schema is the same). This must be resolved before choosing a transport. Entry-count default is numeric 1 against a string enum. No safe universe-wide table discovery is specified, nor an image-entry mutation matching the asset-entry read.

## 19. Translator roles

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET translationroles/v1/game-localization-roles/games/{gameId}/roles/{role}/assignees` | list; `assignees` | key, cookie | `universe.localization:read` | EXPERIMENTAL | 300/Minute |
| `PATCH translationroles/v1/game-localization-roles/games/{gameId}` | create/remove assignment; `assign` | key, cookie | `universe.localization:write` | EXPERIMENTAL | 30/Minute |

**Shape.** gameId and role in list path; role enum is only translator. Unpaged `/data`, item id integer, type user/group/groupRole, name. Inference: identity needs type+id; label name plus type where ambiguous. Write body assigneeId/assigneeType/role/revoke; no returned assignment ID.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| assigneeId | integer | item:/id | assign:/assigneeId |  |
| assigneeType | enum: user, group, groupRole | item:/type | assign:/assigneeType |  |
| role | enum: translator | list path:role | assign:/role | Collection context; no item field |
| revoke | boolean | — | assign:/revoke | Write-only membership action |
| name | string | item:/name | — | Read-only |

**Fits the format today?** (as of 2026-12-01, 18 kinds) yes. The three written kinds `translator`, `translatorGroup` and `translatorGroupRole` separate user/group/groupRole with `list.where`, take the assignee ID from `id: label`, and send it as an integer through `fixed`; role, type and revoke are constants. Their create/remove calls need no returned ID, and the list confirms membership. They were registered the same day, as kinds 19 to 21.

**Risks.** Inference: granting a role gives translation-edit access; revoke removes it. The spec does not say whether revocation affects published translations. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** List summary says users but schema includes groups/groupRole. No uniqueness guarantee across assignee types and no assignment ID in the response.

## 20. Secret value (only the missing write support)

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/cloud/v2/universes/{universeId}/secrets/public-key` | other: encryption key; `key` | key | `universe.secret:read` | BETA | 120/Minute |
| `POST apis/cloud/v2/universes/{universeId}/secrets` | create; `create` | key | `universe.secret:write` | BETA | 120/Minute |
| `PATCH apis/cloud/v2/universes/{universeId}/secrets/{secretId}` | update; `update` | key | `universe.secret:write` | BETA | 120/Minute |

**Shape.** Universe ID in path; secret ID in create body `/id`, update path secretId. Existing secret.yml supplies listing/domain/removal and is not resurveyed here. Public-key response `/id` is always public-key; `/secret` is its public-key material and `/key_id` identifies that key.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| id | string | existing item:/id | create:/id | 1–64 alphanumeric/underscore, not starting with a number |
| secret content | string input; encrypted byte/base64 wire | — | create:/secret; update:/secret | Write-only secret; never a readback value |
| key_id | string | key:/key_id | create:/key_id; update:/key_id | Derived request field, not user-authored desired state |
| public key | string (byte/base64) | key:/secret | — | Read-only key material |
| domain | string | existing item:/domain | create:/domain; update:/domain | Existing property; included only because create shares its body |

**Fits the format today?** (as of 2026-12-01, 24 kinds) built: decision 25 approved the dependency, and `secret.value` uses `sealed` to encrypt an environment variable on create, on `--rewrite` and when `domain` lists it in `sent-with`. The value is never compared, imported or printed, the key and key ID come from context, and the pager's ordinary rule handles this list, which goes round: a list ends when a cursor comes back with nothing that was not already listed.

**Risks.** Max 500 secrets per universe. Only owner/authorized group members can manage them. Inference: replacing a secret can affect HTTP calls from the game. Neither plaintext nor encryption inputs should enter logs/state. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Shared Secret schema includes secret on list responses, but list prose explicitly says content is not returned; do not treat it as readable. The schema mentions environment but provides no environment field. The spec does not say key lifetime/rotation behavior, sealed-box parameters beyond LibSodium sealed box, plaintext encoding, or ciphertext size limits; linked guides were not opened.

Seen live on 2026-12-01: Roblox accepted a sealed test value, rewrite and deletion, but refused a domain-only change with `Secret content required`; after round 7 the domain change passed with the sealed value, and the built-in pager read the list to its end despite the cursor on its last page. Opening the value inside a game was not checked.

## 21. Configs

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}` | read one; `published` | key, cookie | `universe:read` | BETA | 100/Minute |
| `GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/full` | read one: metadata; `full` | key, cookie | `universe:read` | BETA | 100/Minute |
| `GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/draft` | read one: staged changes; `draft` | key, cookie | `universe:read` | BETA | 100/Minute |
| `PATCH apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/draft` | update: changeset; `stage` | key, cookie | `universe:write` | BETA | 50/Minute |
| `PUT apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/draft:overwrite` | update: replace draft; `overwrite` | key, cookie | `universe:write` | BETA | 50/Minute |
| `POST apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/publish` | other: commit draft; `publish` | key, cookie | `universe:write` | BETA | 10/Minute |
| `DELETE apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/draft` | remove: draft; `reset` | key, cookie | `universe:write` | BETA | 50/Minute |
| `GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/revisions` | list: revisions; `history` | key, cookie | `universe:read` | BETA | 100/Minute |
| `POST apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/revisions/{revisionId}/restore` | other: stage rollback; `restore` | key, cookie | `universe:write` | BETA | 10/Minute |

**Shape.** Universe and repository in path. Repository enum: InExperienceConfig, RecommendationServicesConfig, DataStoresConfig, ExtendedServicesConfig, LeaderboardsConfig, ExperienceUserConfig, JourneysConfig, AntiCheatConfig, DataCaptureConfig (the document's enum; Roblox allows only six of them with an API key, not `ExperienceUserConfig`, `AntiCheatConfig` or `DataCaptureConfig`, seen live on 2026-12-04, and a built-in patch narrows the enum to the six). Entries are a key→value object at `/entries`, not an item array; inference: each key is ID and label under repository context. History `/revisions` has `/revisionId`; MaxPageSize+Skip offset paging, no next cursor or total field.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| entry value | No current arbitrary-JSON type (scalar, object, array or null) | published:/entries/{key}; full:/entries/{key}/value | stage:/entries/{key}; overwrite:/entries/{key} | Dynamic key and nullable value |
| entry description | string | full:/entries/{key}/description | — | Draft GET includes description; stage schema does not specify how it is written |
| conditional rule tokens | No current collection type; operator enum plus operand | published:/conditionalRules/rules/{rule}/tokens | stage:/conditionalRules/rules/{rule}/tokens; overwrite:/conditionalRules/rules/{rule}/tokens | Operators AND, OR, NOT, EQ, NE, GT, LT, GTE, LTE, IN, NIN with OPERATOR_ prefix; operand.attributeReference string or literalValue arbitrary JSON |
| rulesOrder | No current collection type; strings | published:/conditionalRules/rulesOrder | stage:/conditionalRules/rulesOrder; overwrite:/conditionalRules/rulesOrder |  |
| message | string | history:/revisions/*/message | publish:/message | Revision metadata, not a current config property |
| deploymentStrategy | enum: Invalid, GradualRollout, Immediate | — | publish:/deploymentStrategy | Write-only action option |
| draftHash | string | draft:/draftHash; stage:/draftHash | stage:/draftHash; overwrite:/draftHash; publish:/draftHash; reset:/draftHash | Response/read dependency |
| configVersion | integer | published:/metadata/configVersion | — | Read-only |

**Restore is not built** (decided 2026-12-05, `docs/16` section 3, option (d)). The project is the config's desired state, so the way back to an earlier revision is to revert `rollout.yml` and apply: the guarded overwrite publishes the same result, with the plan shown first. Roblox's restore stages a revision that no call can read first, clears any pending draft with nothing to make that conditional, restores the rules, entries and winners the project does not manage, and carries no body for `guard_write` to judge. A restore by hand is `rollout api call`, which the guard does not see. One loading rule keeps a project patch from adding such a route: a kind with `blocked-by` is refused an update target its blocked property does not write to, and a `remove` that is a call ("A kind whose writes the guard sees" in [13](13-resource-definitions.md)).

**Fits the format today?** (as of 2026-12-01, 18 kinds) partly. `config` has `id: label`, inline `json` entries/rules/order, `whole: true`, and `then` passing `$response:/draftHash` to publish. The old map-type, full-body and two-call blockers are gone; individual entry resources are unnecessary when the repository is the unit. `$read` can provide a fresh draft hash for updates/removal, but the definition currently omits the optional overwrite hash. Offset pagination and the read-only history are built since (below); reset is an explicit action (restore is not built, by decision, `docs/16`), and a file authoring option still needs JSON decoding. Publish message/strategy are fixed in the definition, and descriptions remain unwritable by the documented API.

**Built 2026-12-04 (`configRevision`, Proposed; read live on the sandbox, reads only): history only.** A read-only child kind of `config`, listed for each config state binds: `list` is `GET .../repositories/{repository}/revisions` with `MaxPageSize: 100` and nothing else, read as **one page** (`page: { size: MaxPageSize }`, "A list that is one page" in [13](13-resource-definitions.md)), `observed: { sort: /time, show: 5 }`. **A live probe on 2026-12-04 showed that `Skip` does not page** (Roblox takes the newest `MaxPageSize` revisions and skips within them, so a second page is always empty) **and that `SortOrder` orders only the page**; `MaxPageSize=1000` was accepted, and a repository with nothing published answered 404. So the kind sends neither, reads one call for each config (the plan shows five, and the response carries each revision's changes, so a larger page costs more for nothing shown), and a page of 100 is "at least 100". The overlay `config-revision-skip-does-not-page` takes `Skip` out of the operation, so no definition can send it. The spec's `RevisionResponse` gives `revisionId` (nullable string; live a JSON string of digits), `version` (int64), `time` (date-time), `publishedBy` (a user ID, nullable), `message` (nullable), `deploymentResult` (nullable string), `autoRestoreToVersion` (int64, -1 when not applicable), `changes` (a map from entry key to `before` and `after`) and `conditionalRulesChanges`; the kind reads the first eight and leaves `changes` out, since it can be large. **ID** `InExperienceConfig/<revisionId>` (the repository's name, which has no `/`, then the revision ID: what a restore call needs, and unique across repositories; not `id: pieces`, since there a missing field is an empty piece and a revision with no ID must be a row that is not counted); **label** the repository and the version in camel case (`inExperienceConfig3`; `label.from` is a list of two pointers), numbered when two revisions share a version. A project may not declare `configRevisions`; plan and import show and bind the newest five of each bound config, and state keeps only those; nothing is written. A config with 100 revisions or more is "at least", but the list is newest first (`observed.newest-first`, round 36), so import binds the five shown and lets go of the others, as for a history read whole. Left: restore and reset. A later restore would name a revision by the ID import bound (the repository for the path, the rest for `{revisionId}`), then needs a publish. **Doubts:** the largest `MaxPageSize` (1000 was accepted with three revisions, so a cap cannot be seen), and whether `revisionId` is stable.

**Risks.** PATCH uses null to delete; overwrite removes omitted keys and omitted conditional rules. Restore clears staging and still needs publish. Immediate/GradualRollout are deployment choices; inference: published config affects runtime consumers. Entry/value-size limits are mentioned but their numbers are not given. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Published GET says copy directly to draft, whereas full/draft values have different metadata wrappers. Hash described as required for publish is not in a schema required list. Null is both deletion sentinel and a possible JSON value; the spec does not say how to persist a literal null config.

## 22. Experiments

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/experiments` | list; `experiments` | key, cookie | `universe:read` | EXPERIMENTAL | 100/Minute |
| `GET apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/experiments/{experimentId}` | read one; `main` | key, cookie | `universe:read` | EXPERIMENTAL | 100/Minute |
| `POST apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/experiments` | create; `create` | key, cookie | `universe:write` | EXPERIMENTAL | 10/Minute |
| `PATCH apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/experiments/{experimentId}` | update; `update` | key, cookie | `universe:write` | EXPERIMENTAL | 10/Minute |
| `POST apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/experiments/{experimentId}:start` | other: start; `start` | key, cookie | `universe:write` | EXPERIMENTAL | 10/Minute |
| `POST apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/experiments/{experimentId}:schedule` | other: schedule; `schedule` | key, cookie | `universe:write` | EXPERIMENTAL | 10/Minute |
| `POST apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/experiments/{experimentId}:complete` | other: stop and roll out variant; `complete` | key, cookie | `universe:write` | EXPERIMENTAL | 10/Minute |
| `DELETE apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/experiments/{experimentId}` | remove: discard; `remove` | key, cookie | `universe:write` | EXPERIMENTAL | 10/Minute |
| `GET apis/creator-configs-public-api/v1/experimentation/universes/{universeId}/operations/{operationId}` | other: poll; `poll` | key, cookie | `universe:read` | EXPERIMENTAL | 100/Minute |

**Shape.** Universe and experiment ID in paths. `/experiments`, ID `/id`, label `/name`; offset query maxPageSize+skip and response `/total`, which the offset form (`page: { offset, size, total: /total }`, [13](13-resource-definitions.md)) reads to know the list is whole; whether Skip pages there is to be probed before it is used, since the revisions' `Skip` does not. Read one wraps fields in `/experiment`. Mutations return `/operation`, with operationId/done/error and eventually experiment. Variant IDs are assigned only when running; drafts identify variants by label.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| name; description | string | main:/experiment/name; main:/experiment/description | create:/name; update:/name; create:/description; update:/description |  |
| exposurePercent; durationSeconds | integer | main:/experiment/exposurePercent; main:/experiment/durationSeconds | create:/exposurePercent; update:/exposurePercent; create:/durationSeconds; update:/durationSeconds |  |
| productType | enum: EXPERIMENT_PRODUCT_TYPE_IN_GAME_CONFIGS, EXPERIMENT_PRODUCT_TYPE_MATCHMAKING | main:/experiment/experimentConfiguration/productType | create:/experimentConfiguration/productType; update:/experimentConfiguration/productType |  |
| variant label; isBaseline; weight | string; boolean; integer, in arrays | main:/experiment/experimentConfiguration/{branch}/variants/*/variantMeta/{label,isBaseline,weight} | create:/experimentConfiguration/{branch}/variants/*/variantMeta/{label,isBaseline,weight}; update: same | branch is inGameConfigExperimentConfiguration or matchmakingExperimentConfiguration |
| config key; entryValue; description | string; arbitrary JSON unsupported; string | main:/experiment/experimentConfiguration/inGameConfigExperimentConfiguration/variants/*/configEntry/{key,entryValue,description} | create:/experimentConfiguration/inGameConfigExperimentConfiguration/variants/*/configEntry/{key,entryValue,description}; update: same |  |
| variant placeId; scoring ID; platform default | integer; string; boolean, in arrays | main:/experiment/experimentConfiguration/matchmakingExperimentConfiguration/variants/*/placeMatchmakingConfigs/*/{placeId,matchmakingScoringConfigId,usePlatformDefault} | create:/experimentConfiguration/matchmakingExperimentConfiguration/variants/*/placeMatchmakingConfigs/*/{placeId,matchmakingScoringConfigId,usePlatformDefault}; update: same |  |
| targeting rule | No current collection/JSON type | main:/experiment/targetingCriteria/rule/tokens | create:/targetingCriteria/rule/tokens; update:/targetingCriteria/rule/tokens | Same RPN token fields as §21 |
| universeGoalMetric | enum: `UNIVERSE_EXPERIMENT_METRIC_AVERAGE_SESSION_TIME`, `UNIVERSE_EXPERIMENT_METRIC_PLAYTIME_PER_USER`, `UNIVERSE_EXPERIMENT_METRIC_DAY_1_RETENTION`, `UNIVERSE_EXPERIMENT_METRIC_DAY_7_RETENTION`, `UNIVERSE_EXPERIMENT_METRIC_PAYER_CONVERSION_RATE`, `UNIVERSE_EXPERIMENT_METRIC_AVERAGE_REVENUE_PER_USER`, `UNIVERSE_EXPERIMENT_METRIC_AVERAGE_REVENUE_PER_PAYING_USER` | main:/experiment/universeMetricConfiguration/goalMetric | create:/universeGoalMetric; update:/universeGoalMetric |  |
| scheduledStartTime | string | main:/experiment/scheduledTime | schedule:/scheduledStartTime |  |
| completion variantId | string | — | complete:/variantId | Action input; no persistent selected-result field specified |
| operationalStatus | enum: `OPERATIONAL_STATUS_READY`, `_CREATING`, `_UPDATING`, `_STARTING`, `_STOPPING`, `_SCHEDULING`, `_DELETING`, `_RAMPING_UP`, `_SYNCING`, `_ROLLING_OUT` | main:/experiment/operationalStatus | — (read-only) | The status of an operation in flight (a start, a schedule); a draft is written only while it is ready or not set (round 38). Not seen live |
| state | enum: `EXPERIMENT_STATE_DRAFT`, `EXPERIMENT_STATE_SCHEDULED`, `EXPERIMENT_STATE_RUNNING`, `EXPERIMENT_STATE_COMPLETED`, `EXPERIMENT_STATE_CANCELLED`, `EXPERIMENT_STATE_DELETED` | main:/experiment/state | start/complete/remove actions | Lifecycle; not arbitrary assignment |

**Built 2026-12-04, drafts only; run live on the sandbox on 2026-12-04, round 37 fixed what that found.** Created, updated (a whole PATCH) and discarded, each waiting for its operation. Roblox gave four rules the spec does not, in its own messages (`docs/09-verification.md`, "Draft experiments, on 2026-12-04"): a name starts with a letter, holds letters, digits, `_` and `.`, and has at most 100 characters; a duration is 14 to 60 days; the baseline variant's value is left unset; a variant's config key must be published in the experience's config first. The first two are `check` rules on the properties ("A rule a value must meet" in docs/13), as is the exposure's 0 to 100 from the spec; the other two are in the property's text and the guide. The variants read back with `variantId: ""`, `description: ""` and a null `entryValue` on the control, which `unset-is: ["", null]` makes no change ("Empty values Roblox adds"); a create whose operation failed no longer leaves a pending-create mark (docs/13 "Creates that were started"); and the overlay `experiment-state-filter-not-deleted` takes `EXPERIMENT_STATE_DELETED` out of the list's `stateFilters`, which Roblox refused with 400. `skip` pages on the list. Marked `verified`: name, description, exposurePercent, durationSeconds, productType, universeGoalMetric, inGameConfigVariants and state; not matchmaking variants or the targeting rule. The earlier note follows.

**Round 38 (the thirty-third reading's findings 1 to 5; still Proposed, not run live).** The guard reads every condition the spec gives: `only-when` is now a list, and `experiment` holds a write unless `state` is `draft` **and** `operationalStatus` is `ready` or not set (a draft whose start or schedule is in flight reads `draft` until the operation is done). A kind-level `gone-when: { property: state, is: deleted }` says that a read value means the item is no longer on Roblox, and a 404 on the item read says the same: a removal of such an experiment only forgets the label (no call), so a discard that finished after the wait is forgotten by the next run, and a label the project still names is said to be gone, with a note and the ways out. The whole PATCH carries the values the guard's fresh read gave for what the project leaves out. A held update or removal is a `(held write)` note of the plan, so the example deploy job stops on it. "A write that waits for the item's state" and "An item that is gone" in docs/13.

**Built 2026-12-04, drafts only.** `resources/experiment.yml` is the `experiment` kind: list by offset with `total: /total` (100 a page; deleted records left out with `list.except`), create, whole-body PATCH update and discard, each with `wait` on the operation (`wait` on `remove` was lifted, "A removal that waits for its operation" in docs/13), and `only-when: { property: state, is: draft }` ("A write that waits for the item's state"): an update or discard of a non-draft, or of one whose state cannot be read, is held with a note, in the plan and again at apply. Matchmaking variants are a `json` property. **Lifecycle built 2026-12-04 (not run live, nothing `verified`).** `state` is the declared lifecycle: `running` chooses `:start` (`body: none`), `scheduled` chooses `:schedule` with `scheduledStartTime`, and `completed` chooses `:complete` with the variant `completeWith` names by label (turned into a `variantId` from the running experiment's read). Each call waits for its operation and has an `only-when` of its own (start and schedule from a draft, complete from running, each with `operationalStatus` ready or unset), judged in the plan and again from a fresh read before the call; any other move is held with a note. Created, edited and started in one apply: create, then the edit of the draft, then the start. No flag on apply (decision proposed in docs/11). Doubts: the spec says nothing of the states each call is allowed from (rollout holds all but draft to running or scheduled, and running to completed), whether a private or inactive experience can run an experiment, or how to repeat a start safely.

**Fits the format today?** (as of 2026-12-01, 18 kinds; superseded by the paragraph above for drafts) not in full. Draft create/update can use `json` variants and targeting, `whole` for PATCH, and `wait` on `/operation/done`, with ID `/operation/experiment/id` from the completed response. The list still needs offset/total pagination, and `writes.rs::parse_target` rejects `wait` on `remove`, although discard is asynchronous too. Start/schedule/complete need state-guarded action calls; completion's variant ID is an action input with no persistent result field to compare. `write-when` only selects `body: none` targets, and one `then` has no nested wait or property writes, so those features do not express the full lifecycle.

**Risks.** Start acts immediately; complete stops the experiment and rolls out the selected variant. Discard retains a Deleted record. Exactly one baseline is required for config variants. Inference: traffic exposure/config/matchmaking changes affect players. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Most described required fields are not required in schemas. The spec does not specify safe repeated start/complete behavior or how to match draft labels to assigned variant IDs after edits. Variant metadata says weights need not total 100, while a matchmaking error enum includes weights-unbalanced; product-specific constraints are incomplete.

## 23. Data store entries

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/cloud/v2/universes/{universe_id}/data-stores` | list: store names; `stores` | key | `universe-datastores.control:list` | STABLE | 1000000/Minute |
| `GET apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/entries` | list; `entries` | key | `universe-datastores.objects:list` | STABLE | 1000000/Minute |
| `GET apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/entries/{entry_id}` | read one; `main` | key | `universe-datastores.objects:read` | STABLE | 1000000/Minute |
| `POST apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/entries` | create; `create` | key | `universe-datastores.objects:create` | STABLE | 1000000/Minute |
| `PATCH apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/entries/{entry_id}` | update; `update` | key | `universe-datastores.objects:update` | STABLE | 1000000/Minute |
| `DELETE apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/entries/{entry_id}` | remove; `remove` | key | `universe-datastores.objects:delete` | STABLE | 1000000/Minute |
| `GET apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/entries/{entry_id}:listRevisions` | list: revisions; `history` | key | `universe-datastores.versions:list` | STABLE | 1000000/Minute |
| `POST apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/entries/{entry_id}:increment` | other: increment; `increment` | key | `universe-datastores.objects:create`, `universe-datastores.objects:update` | STABLE | 1000000/Minute |
| `GET apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/scopes/{scope_id}/entries` | list; `entriesScoped` | key | `universe-datastores.objects:list` | STABLE | 1000000/Minute |
| `GET apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/scopes/{scope_id}/entries/{entry_id}` | read one; `mainScoped` | key | `universe-datastores.objects:read` | STABLE | 1000000/Minute |
| `POST apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/scopes/{scope_id}/entries` | create; `createScoped` | key | `universe-datastores.objects:create` | STABLE | 1000000/Minute |
| `PATCH apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/scopes/{scope_id}/entries/{entry_id}` | update; `updateScoped` | key | `universe-datastores.objects:update` | STABLE | 1000000/Minute |
| `DELETE apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/scopes/{scope_id}/entries/{entry_id}` | remove; `removeScoped` | key | `universe-datastores.objects:delete` | STABLE | 1000000/Minute |
| `GET apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/scopes/{scope_id}/entries/{entry_id}:listRevisions` | list: revisions; `historyScoped` | key | `universe-datastores.versions:list` | STABLE | 1000000/Minute |
| `POST apis/cloud/v2/universes/{universe_id}/data-stores/{data_store_id}/scopes/{scope_id}/entries/{entry_id}:increment` | other: increment; `incrementScoped` | key | `universe-datastores.objects:create`, `universe-datastores.objects:update` | STABLE | 1000000/Minute |

**Shape.** Universe, data store, optional scope, entry ID in paths; create selects entry ID with query `id`. Store list `/dataStores` ID `/id`, entry list `/dataStoreEntries` ID `/id`; both use pageToken ← nextPageToken. Entry list only populates path/id. Entry page size max 256, store/history max 100. Wildcard scope - includes different scopes; inference: full identity is store+scope+key, label key within that context. Revision reads append @revisionId; keys containing @ need @latest.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| value | No current arbitrary-JSON type; can be null, number, string, boolean, object, list | main:/value | create:/value; update:/value |  |
| users | No current collection type; strings | main:/users | create:/users; update:/users | Each element is users/{user_id} |
| attributes | No current arbitrary-object type | main:/attributes | create:/attributes; update:/attributes |  |
| etag | string | main:/etag | update:/etag | Fresh conditional-write token, not desired content |
| id | string | main:/id | query:id on create | Read-only in resource schema |
| revisionId | string | main:/revisionId | — | Read-only |
| state | enum: STATE_UNSPECIFIED, ACTIVE, DELETED | main:/state | — | Read-only |
| increment amount | number in schema; prose requires integer | — | increment:/amount | Imperative action, not declarative value |

**Fits the format today?** (as of 2026-12-01, 18 kinds) waits on the owner: “How far should rollout manage data that changes while a game runs: data store entries, memory stores, bans, ad campaigns?” Within a fixed store/scope, `id: label` supplies the create query ID, `json` carries values/users/attributes, `whole` sends update companions, and `$read` supplies the live etag. A reusable multi-store/scope definition still needs those identity components retained, and revision addressing needs path composition/extraction. Seed-once, migrations and increment need explicit action/ownership semantics; ordinary reconciliation is not approved by this format fit.

**Risks.** Runtime data, not experience configuration. Inference: only an explicit seed-once or migration action makes sense for game-owned entries; continuous reconciliation can overwrite live player progress. Delete marks DELETED and permanently removes after 30 days. Increment has a documented out-of-range persistence/clamped-response issue. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** The schema says etag may be used on delete but DELETE exposes neither body nor etag parameter. Increment amount is double despite integer-only prose. The advertised 1,000,000/minute is recorded literally, not a promise of per-experience capacity. The spec does not give safe ownership rules between game servers and deployments.

## 24. Ordered data store entries

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/cloud/v2/universes/{universe_id}/ordered-data-stores/{ordered_data_store_id}/scopes/{scope_id}/entries` | list; `entries` | key | `universe.ordered-data-store.scope.entry:read` | STABLE | 1000000/Minute |
| `GET apis/cloud/v2/universes/{universe_id}/ordered-data-stores/{ordered_data_store_id}/scopes/{scope_id}/entries/{entry_id}` | read one; `main` | key | `universe.ordered-data-store.scope.entry:read` | STABLE | 1000000/Minute |
| `POST apis/cloud/v2/universes/{universe_id}/ordered-data-stores/{ordered_data_store_id}/scopes/{scope_id}/entries` | create; `create` | key | `universe.ordered-data-store.scope.entry:write` | STABLE | 1000000/Minute |
| `PATCH apis/cloud/v2/universes/{universe_id}/ordered-data-stores/{ordered_data_store_id}/scopes/{scope_id}/entries/{entry_id}` | update; `update` | key | `universe.ordered-data-store.scope.entry:write` | STABLE | 1000000/Minute |
| `DELETE apis/cloud/v2/universes/{universe_id}/ordered-data-stores/{ordered_data_store_id}/scopes/{scope_id}/entries/{entry_id}` | remove; `remove` | key | `universe.ordered-data-store.scope.entry:write` | STABLE | 1000000/Minute |
| `POST apis/cloud/v2/universes/{universe_id}/ordered-data-stores/{ordered_data_store_id}/scopes/{scope_id}/entries/{entry_id}:increment` | other: increment; `increment` | key | `universe.ordered-data-store.scope.entry:write` | STABLE | 1000000/Minute |

**Shape.** Universe/store/scope/key in path; create ID in query `id`. `/orderedDataStoreEntries`, ID and candidate label `/id`, pageToken ← nextPageToken, maxPageSize max 100. orderBy supports value (optional desc); filter supplies numeric bounds. No ordered-store/scope enumeration operation in this family. This survey selects the STABLE Cloud v2 CRUD family; the BETA ordered-data-stores/v1 family is an alternative, not another required stage.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| value | number | main:/value | create:/value; update:/value |  |
| id | string | main:/id | query:id on create | Read-only body field |
| increment amount | number | — | increment:/amount | Imperative operation |

**Fits the format today?** (as of 2026-12-01, 18 kinds) waits on the owner: “How far should rollout manage data that changes while a game runs: data store entries, memory stores, bans, ad campaigns?” A fixed store/scope can already list, create, read, update and delete numeric values: `id: label` makes `$id` available to create's `id` query parameter. General store/scope addressing still needs retained scope components, and increment/seeding require explicit actions. No general desired-property-to-query extension is needed for the chosen key.

**Risks.** Runtime leaderboard/counter data. Inference: use only explicit seeding/migration of deployment-owned keys, not continuous replacement of game-managed scores. Delete is exposed; the spec does not promise revision recovery. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Value is double, so do not assert integer semantics from memory. Bounds examples say entry while ordering says value. The spec does not give a conditional-write token here.

## 25. Memory store items

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/cloud/v2/universes/{universe_id}/memory-store/sorted-maps/{sorted_map_id}/items` | list; `sortedList` | key | `memory-store.sorted-map:read` | STABLE | 1000000/Minute |
| `GET apis/cloud/v2/universes/{universe_id}/memory-store/sorted-maps/{sorted_map_id}/items/{item_id}` | read one; `sorted` | key | `memory-store.sorted-map:read` | STABLE | 1000000/Minute |
| `POST apis/cloud/v2/universes/{universe_id}/memory-store/sorted-maps/{sorted_map_id}/items` | create; `sortedCreate` | key | `memory-store.sorted-map:write` | STABLE | 1000000/Minute |
| `PATCH apis/cloud/v2/universes/{universe_id}/memory-store/sorted-maps/{sorted_map_id}/items/{item_id}` | update; `sortedUpdate` | key | `memory-store.sorted-map:write` | STABLE | 1000000/Minute |
| `DELETE apis/cloud/v2/universes/{universe_id}/memory-store/sorted-maps/{sorted_map_id}/items/{item_id}` | remove; `sortedRemove` | key | `memory-store.sorted-map:write` | STABLE | 1000000/Minute |
| `GET apis/cloud/v2/universes/{universe}/memory-store/hash-maps/{hash-map}/items` | list; `hashList` | key | `memory-store.hash-map:read` | EXPERIMENTAL | 1000000/Minute |
| `GET apis/cloud/v2/universes/{universe}/memory-store/hash-maps/{hash-map}/items/{item}` | read one; `hash` | key | `memory-store.hash-map:read` | EXPERIMENTAL | 1000000/Minute |
| `POST apis/cloud/v2/universes/{universe}/memory-store/hash-maps/{hash-map}/items` | create; `hashCreate` | key | `memory-store.hash-map:write` | EXPERIMENTAL | 1000000/Minute |
| `PATCH apis/cloud/v2/universes/{universe}/memory-store/hash-maps/{hash-map}/items/{item}` | update; `hashUpdate` | key | `memory-store.hash-map:write` | EXPERIMENTAL | 1000000/Minute |
| `DELETE apis/cloud/v2/universes/{universe}/memory-store/hash-maps/{hash-map}/items/{item}` | remove; `hashRemove` | key | `memory-store.hash-map:write` | EXPERIMENTAL | 1000000/Minute |
| `POST apis/cloud/v2/universes/{universe}/memory-store/hash-maps/{hash-map}/items:batchGet` | other: read selected keys; `batch` | key | `memory-store.hash-map:read` | EXPERIMENTAL | 1000000/Minute |
| `GET apis/cloud/v2/universes/{universe_id}/memory-store/queues/{queue_id}/items:read` | other: dequeue/read; `queueRead` | key | `memory-store.queue:dequeue` | STABLE | 1000000/Minute |
| `POST apis/cloud/v2/universes/{universe_id}/memory-store/queues/{queue_id}/items` | create; `queueCreate` | key | `memory-store.queue:add` | STABLE | 1000000/Minute |
| `POST apis/cloud/v2/universes/{universe_id}/memory-store/queues/{queue_id}/items:discard` | remove: read batch; `discard` | key | `memory-store.queue:discard` | STABLE | 1000000/Minute |
| `POST apis/cloud/v2/universes/{universe_id}/memory-store:flush` | other: destructive flush; `flush` | key | `memory-store:flush` | STABLE | 1000000/Minute |
| `GET apis/cloud/v2/universes/{universe_id}/memory-store/operations/{operation_id}` | other: flush status; `poll` | key | `memory-store:get` | BETA | 1000000/Minute |

**Shape.** Universe/map-or-queue/item in paths; map create IDs in query `id`. Maps list `/items`, ID/label `/id`, pageToken ← nextPageToken, sorted max 200; hash lists keys only (batch or individual get for values). No map/queue discovery in this family. Queue read `/queueItems` returns a batch `/id` used as discard `/readId`; it is not a per-item cursor. Queue items have `/path`, no separate id.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| map value / queue data | No current arbitrary-JSON type | sorted:/value; hash:/value; queueRead:/queueItems/*/data | sortedCreate:/value; sortedUpdate:/value; hashCreate:/value; hashUpdate:/value; queueCreate:/data |  |
| ttl | string | — | sortedCreate:/ttl; sortedUpdate:/ttl; hashCreate:/ttl; hashUpdate:/ttl; queueCreate:/ttl | Sorted-map/queue writes return expireTime instead; hash-map ttl readback is unspecified |
| expireTime | string | sorted:/expireTime; hash:/expireTime; queueRead:/queueItems/*/expireTime | — | Read-only |
| stringSortKey | string | sorted:/stringSortKey | sortedCreate:/stringSortKey; sortedUpdate:/stringSortKey |  |
| numericSortKey | number | sorted:/numericSortKey | sortedCreate:/numericSortKey; sortedUpdate:/numericSortKey |  |
| priority | number | queueRead:/queueItems/*/priority | queueCreate:/priority |  |
| etag | string | sorted:/etag; hash:/etag | sortedUpdate:/etag; hashUpdate:/etag | Sorted-map condition is documented; hash-map enforcement is not specified |

**Fits the format today?** (as of 2026-12-01, 18 kinds) waits on the owner: “How far should rollout manage data that changes while a game runs: data store entries, memory stores, bans, ad campaigns?” `json`, `id: label` and `$read` now cover fixed-map values, chosen IDs and fresh etags. Remaining mechanics are reusable map context, exclusive companion rules for sort keys, explicit TTL/action inputs, and read/discard action sequencing; flush also needs its returned resource path converted to the polling parameter. The API still has no non-mutating queue inventory. Recreating expired items or hiding queue entries during a plan is not a format solution.

**Risks.** Runtime ephemeral state. Inference: declarative ownership usually makes no sense; reconciliation would recreate expired items or interfere with consumers. Queue reads hide items for invisibilityWindow (default 30s; can be 0s); queue TTL defaults to 45 days, maximum 3888000s. Sorted-map TTL is required on create/update with the same maximum. Flush affects all memory structures in a universe. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Hash list schema includes values but prose says only keys. Sorted-map/queue TTL fields appear in response schemas although prose says expireTime is returned. Hash-map ttl has only “Gets or Sets Ttl”; its readback, limits and etag enforcement are not specified, and its schema description incorrectly says sorted map. No general non-mutating queue inventory or individual queue item read is provided. Flush path uniquely includes cloud/v2; avoid doubling the prefix.

## 26. User restrictions (bans)

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/cloud/v2/universes/{universe_id}/user-restrictions` | list; `list` | key | `universe.user-restriction:read` | BETA | 150/Second |
| `GET apis/cloud/v2/universes/{universe_id}/user-restrictions/{user_restriction_id}` | read one; `main` | key | `universe.user-restriction:read` | BETA | 150/Second |
| `PATCH apis/cloud/v2/universes/{universe_id}/user-restrictions/{user_restriction_id}` | update; `update` | key | `universe.user-restriction:write` | BETA | 150/Second |
| `GET apis/cloud/v2/universes/{universe_id}/places/{place_id}/user-restrictions` | list; `listPlace` | key | `universe.user-restriction:read` | BETA | 150/Second |
| `GET apis/cloud/v2/universes/{universe_id}/places/{place_id}/user-restrictions/{user_restriction_id}` | read one; `mainPlace` | key | `universe.user-restriction:read` | BETA | 150/Second |
| `PATCH apis/cloud/v2/universes/{universe_id}/places/{place_id}/user-restrictions/{user_restriction_id}` | update; `updatePlace` | key | `universe.user-restriction:write` | BETA | 150/Second |
| `GET apis/cloud/v2/universes/{universe_id}/user-restrictions:listLogs` | other: audit history; `logs` | key | `universe.user-restriction:read` | BETA | 150/Second |

**Shape.** Universe, optional place and restriction ID in paths. `/userRestrictions`, pageToken ← nextPageToken, max 100. Items expose `/path` and `/user`, not a bare restriction ID; inference: label the user path, extract endpoint identity from resource path. List includes users ever banned, not just active bans. There is no create/delete; PATCH sets active, removal can set active=false.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| active; excludeAltAccounts | boolean | main:/gameJoinRestriction/active; main:/gameJoinRestriction/excludeAltAccounts | update:/gameJoinRestriction/active; update:/gameJoinRestriction/excludeAltAccounts |  |
| duration | string | main:/gameJoinRestriction/duration | update:/gameJoinRestriction/duration | Omit for permanent; whole seconds |
| privateReason; displayReason | string | main:/gameJoinRestriction/privateReason; main:/gameJoinRestriction/displayReason | update:/gameJoinRestriction/privateReason; update:/gameJoinRestriction/displayReason | Max 1000 / 400 characters respectively |
| startTime; inherited | string; boolean | main:/gameJoinRestriction/startTime; main:/gameJoinRestriction/inherited | — | Read-only |
| user; updateTime | string | main:/user; main:/updateTime | — | Read-only |

**Fits the format today?** (as of 2026-12-01, 18 kinds) waits on the owner: “How far should rollout manage data that changes while a game runs: data store entries, memory stores, bans, ad campaigns?” `id: label` can address an explicitly supplied restriction ID and mask grouping keeps gameJoinRestriction fields together, but importing a list still needs resource-path ID extraction. An explicit ban/unban action must respect expiry and inheritance; the spec does not say that restriction ID equals user ID. Optional request idempotency tokens would need generation/reuse if adopted, not a desired property.

**Risks.** Runtime moderation state, not deployment configuration. A restriction prevents joins and kicks a currently joined player. Omitted duration makes it permanent; excludeAltAccounts defaults false. Inference: explicit audited ban/unban actions are appropriate; routine apply must not restore expired bans or overwrite moderation decisions. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Mask prose spells game_join_restriction while JSON is gameJoinRestriction. The spec does not explicitly explain whether restriction ID equals user ID, so do not infer this just from the schema. No numeric minimum idempotency-key lifetime is given here.

## 27. Matchmaking attributes and scoring configurations

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/matchmaking-api/v1/matchmaking/player-attributes/{universeId}` | list; `playerList` | key, cookie | `universe.matchmaking-configuration:read` | BETA | 100/Minute |
| `POST apis/matchmaking-api/v1/matchmaking/player-attribute` | create; `playerCreate` | key, cookie | `universe.matchmaking-configuration:write` | BETA | 100/Minute |
| `PATCH apis/matchmaking-api/v1/matchmaking/player-attribute/{attributeId}` | update; `playerUpdate` | key, cookie | `universe.matchmaking-configuration:write` | BETA | 100/Minute |
| `DELETE apis/matchmaking-api/v1/matchmaking/player-attribute/{attributeId}` | remove; `playerRemove` | key, cookie | `universe.matchmaking-configuration:write` | BETA | 100/Minute |
| `GET apis/matchmaking-api/v1/matchmaking/server-attributes/{universeId}` | list; `serverList` | key, cookie | `universe.matchmaking-configuration:read` | BETA | 100/Minute |
| `POST apis/matchmaking-api/v1/matchmaking/server-attribute` | create; `serverCreate` | key, cookie | `universe.matchmaking-configuration:write` | BETA | 100/Minute |
| `PATCH apis/matchmaking-api/v1/matchmaking/server-attribute/{attributeId}` | update; `serverUpdate` | key, cookie | `universe.matchmaking-configuration:write` | BETA | 100/Minute |
| `DELETE apis/matchmaking-api/v1/matchmaking/server-attribute/{attributeId}` | remove; `serverRemove` | key, cookie | `universe.matchmaking-configuration:write` | BETA | 100/Minute |
| `GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}` | list; `configs` | key, cookie | `universe.matchmaking-configuration:read` | BETA | 100/Minute |
| `GET apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}` | read one; `scoring` | key, cookie | `universe.matchmaking-configuration:read` | BETA | 100/Minute |
| `POST apis/matchmaking-api/v1/matchmaking/scoring-configuration` | create; `create` | key, cookie | `universe.matchmaking-configuration:write` | BETA | 100/Minute |
| `PATCH apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}` | update; `update` | key, cookie | `universe.matchmaking-configuration:write` | BETA | 100/Minute |
| `DELETE apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}` | remove; `remove` | key, cookie | `universe.matchmaking-configuration:write` | BETA | 100/Minute |
| `POST apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}/signals` | create; `signalCreate` | key, cookie | `universe.matchmaking-configuration:write` | BETA | 100/Minute |
| `PATCH apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}/signals/{signalName}` | update; `signalUpdate` | key, cookie | `universe.matchmaking-configuration:write` | BETA | 100/Minute |
| `DELETE apis/matchmaking-api/v1/matchmaking/scoring-configuration/{scoringConfigurationId}/signals/{signalName}` | remove; `signalRemove` | key, cookie | `universe.matchmaking-configuration:write` | BETA | 100/Minute |
| `GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}/places` | list: assignments; `places` | key, cookie | `universe.matchmaking-configuration:read` | BETA | 100/Minute |
| `POST apis/matchmaking-api/v1/matchmaking/scoring-configuration/place` | update: assignment; `assign` | key, cookie | `universe.matchmaking-configuration:write` | BETA | 100/Minute |
| `DELETE apis/matchmaking-api/v1/matchmaking/scoring-configuration/place/{placeId}` | remove: assignment; `unassign` | key, cookie | `universe.matchmaking-configuration:write` | BETA | 100/Minute |
| `GET apis/matchmaking-api/v1/matchmaking/scoring-configuration/default-weights` | other; `defaults` | key, cookie | `universe.matchmaking-configuration:read` | BETA | 100/Minute |
| `GET apis/matchmaking-api/v1/matchmaking/universe/{universeId}/feature-flags` | other: eligibility; `features` | key, cookie | `universe.matchmaking-configuration:read` | BETA | 100/Minute |

**Shape.** Universe in list paths and create body `/universeId` (integer, supported by typed fixed). Attribute/config ID in mutation path and sometimes repeated in body. Attribute lists `/playerAttributeSchema`, `/serverAttributeSchema`; config list `/scoringConfigurations`; all unpaged, `/id`, label `/name`. Create returns `/playerAttributeDefinition/id` for both player and server attributes, `/scoringConfiguration/id` for configs. Custom signals are map `/scoringConfiguration/customSignals`, keyed by signalName; place assignments map `/placeScoringConfigurations` uses place IDs as keys.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| attribute name; dataType | string; enum: Invalid, Bool, Number, String | item:/name; item:/dataType | playerCreate:/name; serverCreate:/name; playerCreate:/dataType; serverCreate:/dataType | Create-only; no update fields |
| player default boolValue; numericValue; stringValue; type | boolean; number; string; enum: Invalid, Bool, Number, String | item:/defaultValue/{boolValue,numericValue,stringValue,type} | playerCreate:/defaultValue/{boolValue,numericValue,stringValue,type}; playerUpdate: same | Separate scalar leaf bindings fit |
| player value location | enum: Invalid, DataStoreLocation; string leaves | item:/attributeValueLocation/locationCase; item:/attributeValueLocation/dataStoreLocation/{dataStoreName,scope,keyTemplate,valuePath} | playerCreate: same pointers; playerUpdate: same pointers | No arbitrary map needed |
| server default sourceCase | enum: Invalid, Constant, PlayerAttributeReference | item:/defaultValue/sourceCase | serverCreate:/defaultValue/sourceCase; serverUpdate:/defaultValue/sourceCase |  |
| server constant; player reference | boolean/number/string/type enum as player default; string ID | item:/defaultValue/constant/{boolValue,numericValue,stringValue,type}; item:/defaultValue/playerAttributeReference/id | serverCreate: same pointers; serverUpdate: same pointers | Reference needs dependency only if symbolic rather than explicit ID |
| scoring name | string | scoring:/scoringConfiguration/name | create:/name; update:/name |  |
| built-in signal weight | number, one property per named signal | scoring:/scoringConfiguration/signalWeights/{signal}/weight | create:/matchmakingSignalWeights/{signal}; update:/matchmakingSignalWeights/{signal} | Signals: Invalid, Occupancy, Age, Language, Latency, PreferredPlayers, VoiceChat, DeviceType, PlayHistory, TextChat |
| template | enum: NotApplicable, UseDefault | — | create:/template | Write-only create option |
| custom signal name; description; type | string; string; enum: Invalid, PlayerCategorical, ServerCategorical, ServerNumerical, PlayerNumerical | scoring:/scoringConfiguration/customSignals/{name}/{description,customSignalType}, and the name from the member's key | signalCreate:/signalConfiguration/{name,description,customSignalType}; signalUpdate: description and type, with the name and `/scoringConfigurationId` in the body, which the item's own name and configuration fill | Dynamic named map. A signal is its configuration's ID and its name together. The name is read from the key (the member's own `name` field was not relied on: nothing seen live shows it). Seen live on 2026-12-02: signalUpdate is refused without the configuration's ID in its body |
| custom signal weight | number | scoring:/scoringConfiguration/customSignals/{name}/weight | `update:/customSignalWeights/{name}`, the configuration's update (a map of numbers); none in signalCreate or signalUpdate | Seen live on 2026-12-02: signalCreate and signalUpdate ignore the weight they are sent (a signal made with weight 1 was listed at 0.0), and the configuration's update sets it. Read-only on the signal; the map is `customSignalWeights` of the scoring configuration |
| custom signal attributes and comparison | string IDs; string/number constants; number difference; enums below | scoring:/scoringConfiguration/customSignals/{name}/{typeConfiguration}/... | signalCreate:/signalConfiguration/{typeConfiguration}/...; signalUpdate: same | Detailed scalar leaves below |
| place scoring assignment | string | places:/placeScoringConfigurations/{placeId}/id | assign:/scoringConfigurationId | assign:/placeId is integer context |

**Fits the format today?** (as of 2026-12-01, 24 kinds) partly built: the three kinds cover attributes, built-in weights and custom-signal weights through `each: /weight`, with pointer-valued `omitted-when-unset` for absent built-in signals and `whole` targets carrying values from the project or Roblox. Full custom-signal definitions and place assignments still need dynamic map-member reads and enumeration; `each` does not supply those identities, and symbolic links to newly created resources still need dependency resolution. **Since then (2026-12-02):** built: a place's scoring configuration (`place.scoringConfiguration`, read from the member of `placeScoringConfigurations` named by the place's ID, and taken away by the unassign call) and custom signals as a kind of their own (`customSignal`, listed as the members of each configuration's `customSignals` map), with four format extensions, and two more after the live check: `$property.<name>` in an update target's `fixed` (a signal's update carries its configuration's ID in its body), and `read-only` as a sentence that says where a value is set instead. A signal's weight is the configuration's (`customSignalWeights`, written by its update), and `customSignal.weight` is read-only; the format feature "a read-only value a whole call carries", built for the other reading, is used by no built-in now.

**Risks.** Inference: changing assigned scoring or attribute defaults changes matchmaking for players. Feature flags expose whether customization/experiments are allowed. The spec does not say propagation timing or recovery guarantees for deletes. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Scoring GET summary incorrectly says updates. Server-create/update wrapper is named playerAttributeDefinition despite carrying a server definition. PATCH omission semantics for nested defaults/weights are not stated; do not assert replacement without evidence.

Custom signal scalar leaves: `playerCategoricalSignalConfiguration/playerAttribute/id` and `curveType` (Invalid, PositiveLinear, NegativeLinear); `serverCategoricalSignalConfiguration/{serverAttribute/id,playerAttribute/id,constantValue,comparisonType}` (constant string; comparison Invalid, EqualityToPlayer, EqualityToConstant); `serverNumericalSignalConfiguration/{serverAttribute/id,playerAttribute/id,constantValue,maxRelevantDifference,comparisonType}` (numeric values; comparison Invalid, AbsoluteDifferentToPlayer, AbsoluteDifferentToConstant); `playerNumericalSignalConfiguration/{playerAttribute/id,constantValue,maxRelevantDifference,comparisonType,aggregation/aggregationFunction}` (same numeric comparison; aggregation Invalid, Average, Median, Sum). Substitute these exact suffixes for `{typeConfiguration}/...` above. The separate start-place override and game-instance shutdown/update APIs are outside this README row’s attributes/scoring scope.

Seen live on 2026-12-01: partial matchmaking updates failed or cleared an omitted weight; after the fixes, player and server attribute updates and scoring updates passed in the sandbox, with a weight omitted from the project carried from Roblox and kept. Custom weights were tried only as an empty map.

Seen live on 2026-12-02 (`docs/09`): a place's configuration was assigned and taken away (and a place with none is left out of the assignments map); a signal was made and deleted. A signal's create ignored its weight (a signal made with weight 1 was listed at 0.0); a signal's update without `scoringConfigurationId` in its body was refused (`HTTP 400: Value cannot be null`), and the same update sent by hand with it was accepted, and ignored the weight too; the configuration's update with the whole configuration and `customSignalWeights: {"skill": 1}` was accepted, and the signal was then listed at 1.0, the built-in weights unchanged. The other types' configurations of a signal come back as `null` and its description as `""`. Not tried: assigning over a configuration a place already has, a signal's change of type, the fields of the three other types, what the configuration's update does to a signal its map leaves out, and a weight for a signal that does not exist yet (the configuration's update goes before the signals' in an apply, so a weight for a signal that apply makes is set by the next one).

## 28. Game events

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/virtual-events/v3/universes/{universeId}/game-events` | list; `events` | key, cookie | `universe.event:read` | EXPERIMENTAL | 100/Minute |
| `GET apis/virtual-events/v3/game-events/{eventId}` | read one; `main` | key, cookie | `universe.event:read` | EXPERIMENTAL | 100/Minute |
| `POST apis/virtual-events/v3/universes/{universeId}/game-events` | create; `create` | key, cookie | `universe.event:write` | EXPERIMENTAL | 20/Minute |
| `PATCH apis/virtual-events/v3/game-events/{eventId}` | update; `update` | key, cookie | `universe.event:write` | EXPERIMENTAL | 20/Minute |
| `DELETE apis/virtual-events/v3/game-events/{eventId}` | remove; `remove` | key, cookie | `universe.event:write` | EXPERIMENTAL | 20/Minute |

**Shape.** Universe ID in list/create path; event ID in read/update/delete path, `/id` in create response/list items. List `/gameEvents`, pageToken ← nextPageToken, pageSize; label `/title`. endsAfter defaults to now if neither end bound supplied, so inference: a complete historical import must set explicit bounds.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| title; subtitle; description; tagline | string | main:/title; main:/subtitle; main:/description; main:/tagline | create: same pointers; update: same pointers |  |
| startTime; endTime | string | main:/startTime; main:/endTime | create: same pointers; update: same pointers | date-time strings |
| visibility | enum: private, public, moderated | main:/visibility | create:/visibility; update:/visibility |  |
| featuringStatus | enum: enabled, disabled | main:/featuringStatus | create:/featuringStatus; update:/featuringStatus |  |
| placeId | integer | main:/placeId | create:/placeId; update:/placeId |  |
| groupId | integer | main:/host/hostId when hostType=group | create:/groupId | Conditional read, create-only |
| category; rank | enum: contentUpdate, locationUpdate, systemUpdate, activity, newContent, itemDrop, newSeason, newLocation, newMap, moreLevels, newFeature, earlyAccess, expansion, challenge, quest, festival; integer | main:/categories/*/category; main:/categories/*/rank | create:/categories/*/category; create:/categories/*/rank; update: same | Repeated objects |
| thumbnail mediaId; rank | integer | main:/thumbnails/*/mediaId; main:/thumbnails/*/rank | create:/thumbnails/*/mediaId; create:/thumbnails/*/rank; update: same | Repeated objects |
| displayTitle; displaySubtitle; displayDescription | string | main:/displayTitle; main:/displaySubtitle; main:/displayDescription | — | Read-only |
| allThumbnailsCreated | boolean | main:/allThumbnailsCreated | — | Read-only |

**Fits the format today?** (as of 2026-12-01, 26 kinds) built: `event` covers scalar fields, `time` values compared as instants, `json` category/thumbnail lists and deletion, with `moderated` visibility read-only, for events no group hosts (`list.except` on `/host/hostType`); `groupEvent` covers the events a group hosts (`list.where` on the same field), with the group's ID written at creation. The two filters part every row of the list between them. Not established: what permission in the group the caller needs, and whether an API key can host an event for a group.

**Risks.** Delete is explicitly permanent. Inference: event visibility/timing affects public event promotion. The spec does not state any Robux cost. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** No required-field lists on create despite title/timing semantics; the spec does not say which omissions are accepted or how to clear nullable fields. Allowed visibility includes moderated but owner control over that value is not explained.

Seen live on 2026-12-01: Roblox returned event times with `+00:00` instead of `Z`; after the time-comparison fix, creation and an update using another UTC offset were confirmed and the event was removed.

## 29. Analytics alerts and custom dashboards

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/analytics-alert-control-plane/v1/resource/{resourceType}/id/{resourceId}/alerts` | list; `alerts` | key, cookie | `universe.analytics.alert:read` | EXPERIMENTAL | 120/Minute |
| `POST apis/analytics-alert-control-plane/v1/resource/{resourceType}/id/{resourceId}/alerts` | create; `alertCreate` | key, cookie | `universe.analytics.alert:write` | EXPERIMENTAL | 30/Minute |
| `PATCH apis/analytics-alert-control-plane/v1/resource/{resourceType}/id/{resourceId}/alerts/{alertId}` | update; `alertUpdate` | key, cookie | `universe.analytics.alert:write` | EXPERIMENTAL | 30/Minute |
| `DELETE apis/analytics-alert-control-plane/v1/resource/{resourceType}/id/{resourceId}/alerts/{alertId}` | remove; `alertRemove` | key, cookie | `universe.analytics.alert:write` | EXPERIMENTAL | 30/Minute |
| `GET apis/analytics-custom-dashboards/v1/universes/{universeId}/custom-dashboards` | list; `dashboards` | key, cookie | `universe.analytics.dashboard:read` | BETA | 100/Minute |
| `GET apis/analytics-custom-dashboards/v1/universes/{universeId}/custom-dashboards/{dashboardId}` | read one; `dashboard` | key, cookie | `universe.analytics.dashboard:read` | BETA | 100/Minute |
| `GET apis/analytics-custom-dashboards/v1/universes/{universeId}/custom-dashboards/capabilities` | other: capability query; `capabilities` | key, cookie | `universe.analytics.dashboard:read` | BETA | 100/Minute |
| `POST apis/analytics-custom-dashboards/v1/universes/{universeId}/custom-dashboards` | create; `dashboardCreate` | key, cookie | `universe.analytics.dashboard:write` | BETA | 50/Minute |
| `PATCH apis/analytics-custom-dashboards/v1/universes/{universeId}/custom-dashboards/{dashboardId}/metadata` | update; `metadata` | key, cookie | `universe.analytics.dashboard:write` | BETA | 50/Minute |
| `POST apis/analytics-custom-dashboards/v1/universes/{universeId}/custom-dashboard-documents/validate` | other: document validation; `validate` | key, cookie | `universe.analytics.dashboard:write` | BETA | 50/Minute |
| `POST apis/analytics-custom-dashboards/v1/universes/{universeId}/custom-dashboards/{dashboardId}/publish` | update: publish document; `publish` | key, cookie | `universe.analytics.dashboard:write` | BETA | 50/Minute |
| `POST apis/analytics-custom-dashboards/v1/universes/{universeId}/custom-dashboards/{dashboardId}/delete` | remove; `dashboardRemove` | key, cookie | `universe.analytics.dashboard:write` | BETA | 50/Minute |

**Shape.** Alerts: resourceType=Universe and resourceId=experience in path, root response array (items pointer empty), ID `/alertId`, label `/name`, no paging. List-only source suffices; optional ids query can narrow it. Dashboards: universe/dashboard ID in path, list `/dashboards`, ID `/dashboardId`, label `/name`, pageToken ← nextPageToken. Read one `/dashboard/metadata` and `/dashboard/document`; create ID `/dashboard/metadata/dashboardId`.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| alert name; metric; description | string | item:/name; item:/metric; item:/description | alertCreate: same pointers; alertUpdate: same pointers |  |
| severity | enum: SEV_0, SEV_1, SEV_2 | item:/severity | alertCreate:/severity; alertUpdate:/severity |  |
| interval | enum: OneMinute, HalfHour, OneHour, OneDay | item:/interval | alertCreate:/interval; alertUpdate:/interval |  |
| consecutiveOccurrences | integer | item:/consecutiveOccurrences | alertCreate:/consecutiveOccurrences; alertUpdate:/consecutiveOccurrences |  |
| condition operator; threshold; evaluationMode; periodOffsetMultiplier | enum: Gt, Gte, Lt, Lte; number; enum: Absolute, PeriodOverPeriod; integer | item:/condition/{operator,threshold,evaluationMode,periodOffsetMultiplier} | alertCreate: same pointers; alertUpdate: same pointers |  |
| configState | enum: Enabled, Disabled, PausedByRoblox, Syncing, Error | item:/configState | alertUpdate:/configState | Not accepted on create; service-managed values also in enum |
| filter dimension; values | string; collection of strings | item:/filter/*/dimension; item:/filter/*/values | alertCreate: same pointers; alertUpdate: same pointers |  |
| breakdown dimensions | collection of strings in repeated objects | item:/breakdown/*/dimensions | alertCreate: same pointers; alertUpdate: same pointers |  |
| webhookConfigurationId | string in repeated objects | item:/webhookReceiverConfig/receivers/*/webhookConfigurationId | alertCreate: same pointer; alertUpdate: same pointer |  |
| firingStatus | enum: OK, Firing | item:/firingStatus | — | Read-only |
| dashboard name; description; isPinned | string; string; boolean | dashboard:/dashboard/metadata/{name,description,isPinned} | dashboardCreate:/name; dashboardCreate:/description; metadata:/patch/{name,description,isPinned}; publish:/metadataPatch/{name,description,isPinned} | Pinning is update-only |
| dashboard schemaVersion | integer | dashboard:/dashboard/document/schemaVersion | dashboardCreate:/document/schemaVersion; publish:/document/schemaVersion |  |
| dashboard config | No current structured-object type; a JSON file would need content decoding | dashboard:/dashboard/document/config | dashboardCreate:/document/config; publish:/document/config | Page/layout/query tree, see below |
| expectedHeadEtag | string | dashboard:/dashboard/metadata/headEtag | metadata:/expectedHeadEtag; publish:/expectedHeadEtag; dashboardRemove:/expectedHeadEtag | Fresh token; not user-set desired state |
| idempotencyKey | string | — | dashboardCreate:/idempotencyKey | Write-only request option |

**Fits the format today?** (as of 2026-12-01, 24 kinds) built: `analyticsAlert` includes its collection fields, and `dashboard` has cursor paging, metadata updates, an inline `json` document and fresh `headEtag` values for metadata, publish and delete. JSON-file authoring is built since (round 63: `document: { $json: <path> }`); validation before publish remains an optional extension, needing a required-true result check and a guarded follow-up carrying the desired document, and does not block the implemented form.

**Risks.** Alert deletion is explicitly irreversible. Inference: changing alerts can suppress notifications or trigger webhook receivers. Dashboard capability limits are returned dynamically (document bytes, cards, tiles, pinned count, etc.); no fixed limits are given. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Capabilities and pinned GET are assigned the same snapshot response/summary as get-dashboard, despite different paths. Enums often accept integer or name without documenting number/name correspondence. The spec does not say whether empty expectedHeadEtag bypasses concurrency, nor which service-managed configState values a caller may set.

Dashboard `config/page` is a union of `untabbed`, `fixedTab`, `breakdownTab`. Untabbed has metadata/surface; fixedTab has metadata/tabs/tabOrder; breakdownTab has metadata/tabBreakdownDimensionKey/tabSurface/noTabEmptyState/preTabNodes. Their surfaces contain nested layout/query/control objects and arrays, not flags. The pinned schema `CustomDashboardDocument` is the contract for the full document; its description explicitly keeps drafts local until create/publish. Inference: a validated JSON document input is smaller and more robust than hundreds of fixed scalar properties. Fixed-tab and breakdown-tab authoring are marked unsupported by Creator Hub; that is not an explicit API prohibition.

Seen live on 2026-12-01: Roblox refused the hand-written dashboard document with `Dashboard validation failed`; the pending create was cleared, but a document made in Creator Hub and imported is still needed to verify the round trip.

## 30. Log attribute rules

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/log-attribute-http-service/v1/universe-regexes` | list; `rules` | key, cookie | `universe.analytics:read` | EXPERIMENTAL | 60/Minute |
| `POST apis/log-attribute-http-service/v1/universe-regexes` | create; `create` | key, cookie | `universe.analytics:write` | EXPERIMENTAL | 60/Minute |
| `PUT apis/log-attribute-http-service/v1/universe-regexes/{id}` | update; `update` | key, cookie | `universe.analytics:write` | EXPERIMENTAL | 60/Minute |
| `PUT apis/log-attribute-http-service/v1/universe-regexes/{id}/ignore` | update: ignore; `ignore` | key, cookie | `universe.analytics:write` | EXPERIMENTAL | 60/Minute |
| `PUT apis/log-attribute-http-service/v1/universe-regexes/{id}/reorder` | update: order; `order` | key, cookie | `universe.analytics:write` | EXPERIMENTAL | 60/Minute |
| `DELETE apis/log-attribute-http-service/v1/universe-regexes/{id}` | remove; `remove` | key, cookie | `universe.analytics:write` | EXPERIMENTAL | 60/Minute |

**Shape.** Universe ID in list query and create body; rule ID in mutation paths. The list also requires one status, as corrected by overlays/log-rule-list-status.yml; CreatorCreated, AutoGenerated and CreatorIgnored are the documented patched choices. List `/universeRegexes`, ID `/id`, candidate label `/pattern`; no pagination. Create/update/reorder return only `/order`, not rule ID.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| pattern; output | string | item:/pattern; item:/output | create:/pattern; update:/pattern; create:/output; update:/output |  |
| regexOperation | enum: Invalid, Ignore, Group | item:/regexOperation | create:/regexOperation; update:/regexOperation |  |
| order | integer | item:/order | order:/order |  |
| regexStatus | enum: Invalid, CreatorCreated, AutoGenerated, CreatorIgnored | item:/regexStatus | write-when: CreatorIgnored → ignore | Only ignore action; no inverse described |
| matchedCount; sampleMessage | integer; string | item:/matchedCount; item:/sampleMessage | — | Read-only |

**Fits the format today?** (as of 2026-12-01, 18 kinds) partly. (Row 13 below was built after this was written.) `logAttributeRule` implements scalar updates, the numeric per-rule order target, and deletion for the required `status: CreatorCreated` list. Creation still has no returned ID; the spec supplies no unique match that would make post-create discovery reliable, so adding such syntax alone is insufficient. Ignore is deliberately read-only in this definition because it moves the item to another status list; complete status reporting would need separate fixed-status kinds or a list that combines several calls. No general collection-order extension is needed for the existing numeric order field.

**Built 2026-12-05 (row 13), read-only, not run live.** Two kinds of one shape, each a kind that is only observed with a list that has no scope: `autoGeneratedLogRule` (`resources/auto-generated-log-rule.yml`, section `autoGeneratedLogRules`, `status: AutoGenerated`) and `ignoredLogRule` (`resources/ignored-log-rule.yml`, section `ignoredLogRules`, `status: CreatorIgnored`). Both list `GET apis/log-attribute-http-service/v1/universe-regexes` with `universeId: $experience.id`, items `/universeRegexes`, ID `/id`, label from `/pattern`, twenty shown, no `sort` (a rule has no time that orders it). Properties, all `read-only` and `documented`, each read from `item:/<name>`: `pattern`, `output`, `regexOperation`, `order`, `regexStatus`, `matchedCount`, `sampleMessage`; the creation and update times are not read. Credentials: the key (`universe.analytics:read`) or the cookie, as for `logAttributeRule`; none is cookie-only. **Read on request** (`observed.on-request: true`, round 60): each list is for the experience, so a project names the section in `observe` (`observe: [autoGeneratedLogRules, ignoredLogRules]`) to have it read; without that nothing is read or shown. Nothing is written: no create, update, ignore, order or remove, and a project that names the section as a section is refused. `logAttributeRule` is unchanged. The spec agrees with §30 on the fields and on the three statuses.

**Risks.** Inference: regex grouping/ignore affects interpretation of operational logs. The spec does not say whether matching changes historic logs, whether deletion can be undone, or whether rule order is globally renumbered. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** No operation summaries/descriptions, no create ID, no uniqueness constraint. PUT omission behavior is unspecified; a full-body requirement would be a conservative inference, not a stated API fact.

## 31. Ad campaigns and creatives

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET apis/ads-management/v1/campaign-options` | other: required preflight; `options` | key, cookie | `ad.campaign:read` | BETA | 120/Minute |
| `GET apis/ads-management/v1/billing-accounts` | list: funding context; `accounts` | key, cookie | `ad.billing:read` | BETA | 120/Minute |
| `GET apis/ads-management/v1/billing-accounts/{id}` | read one: funding context; `account` | key, cookie | `ad.billing:read` | BETA | 120/Minute |
| `GET apis/ads-management/v1/advertisable-universes` | list: eligibility; `eligible` | key, cookie | `ad.campaign:read` | BETA | 120/Minute |
| `GET apis/ads-management/v1/campaigns` | list; `campaigns` | key, cookie | `ad.campaign:read` | BETA | 600/Minute |
| `GET apis/ads-management/v1/campaigns/{id}` | read one; `campaign` | key, cookie | `ad.campaign:read` | BETA | 600/Minute |
| `POST apis/ads-management/v1/campaigns` | create; `create` | key, cookie | `ad.campaign:write` | BETA | 60/Minute |
| `PATCH apis/ads-management/v1/campaigns/{id}` | update/cancel; `update` | key, cookie | `ad.campaign:write` | BETA | 60/Minute |
| `POST apis/ads-management/v1/campaigns:validate` | other: validation; `validate` | key, cookie | `ad.campaign:write` | EXPERIMENTAL | 120/Minute |
| `POST apis/ads-management/v1/campaigns:batchGetStatus` | other: review-status poll; `status` | key, cookie | `ad.campaign:read` | BETA | 120/Minute |
| `GET apis/ads-management/v1/creatives` | list; `creatives` | key, cookie | `ad.campaign:read` | BETA | 120/Minute |
| `GET apis/ads-management/v1/creatives/{id}` | read one; `creative` | key, cookie | `ad.campaign:read` | BETA | 600/Minute |
| `POST apis/ads-management/v1/creatives` | create: register existing image; `register` | key, cookie | `ad.campaign:write` | EXPERIMENTAL | 60/Minute |
| `PATCH apis/ads-management/v1/creatives/{id}` | update/archive; `creativeUpdate` | key, cookie | `ad.campaign:write` | BETA | 60/Minute |
| `GET apis/ads-management/v1/campaigns/{campaignId}/ads` | list; `ads` | key, cookie | `ad.campaign:read` | EXPERIMENTAL | 120/Minute |
| `GET apis/ads-management/v1/campaigns/{campaignId}/ads/{adId}` | read one; `ad` | key, cookie | `ad.campaign:read` | EXPERIMENTAL | 600/Minute |
| `PATCH apis/ads-management/v1/campaigns/{campaignId}/ads/{adId}` | update: pause/resume; `adUpdate` | key, cookie | `ad.campaign:write` | EXPERIMENTAL | 60/Minute |

**Shape.** Campaign experience in create body `/targetUniverseId`, list query targetUniverseIds (repeat parameter; comma-separated values are rejected). Account/group context is distinct from universe. `/campaigns`, ID `/id`, label `/name`; pageToken ← nextPageToken, default 50/max 100; continue empty pages with tokens. Creatives `/creatives`, operational ID `/assetId`, label `/assetName`, max 500; `/id` is a registration UUID and must NOT be used in read/update path. Creative universe is body/query universeId. Ads list `/ads`, ID `/id`, same cursor, max 100; label candidate creativeAssetId.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| campaign name | string | campaign:/name | create:/name; update:/name |  |
| targetUniverseId; billingAccountId | string | campaign:/targetUniverseId; campaign:/billingAccountId | create:/targetUniverseId; create:/billingAccountId | Create-only; targetUniverseId can use fixed context |
| objective | enum: PLAYS, ENGAGEMENT, ROBUX_SPEND on create | campaign:/objective | create:/objective | Read enum also AWARENESS, REACH, VIDEO_VIEWS, HIGH_VALUE_ACTION |
| paymentType | enum: CREDIT_CARD, ADS_CREDIT, INVOICE | campaign:/paymentType | create:/paymentType | Create-only |
| budget type; amountMicros | enum: DAILY, LIFETIME; string | campaign:/budget/type; campaign:/budget/amountMicros | create:/budget/type; create:/budget/amountMicros; update:/budget/amountMicros | Type immutable; amount decimal micro-USD string |
| startTime; durationInDays | string; integer | campaign:/schedule/startTime; campaign:/schedule/durationInDays | create:/schedule/{startTime,durationInDays}; update: same | Schedule mutable only before start; max duration 3650 |
| status | enum: ACTIVE, PAUSED, CANCELLED | campaign:/status | update:/status | Create does not take status |
| autoReloadAdCreditEnabled | boolean | campaign:/autoReloadAdCreditEnabled | create:/autoReloadAdCreditEnabled; update:/autoReloadAdCreditEnabled |  |
| creativeAssetIds | No current collection type; strings | campaign:/creativeAssetIds | create:/creativeAssetIds; update:/creativeAssetIds | Up to five; update appends, empty list no-op |
| targeting audienceType | enum: ALL_PLAYERS, NEW_USERS, RETENTION, REACTIVATION | campaign:/targeting/audienceType | create:/targeting/audienceType | Immutable after create per prose |
| targeting ageGroups; devices; regions; countries | Collections; enums/string elements below | campaign:/targeting/{ageGroups,devices,regions,countries} | create:/targeting/{ageGroups,devices,regions,countries} | Not boolean flags on wire |
| video source | enum: IMAGE_ONLY, PREVIEW_VIDEO | campaign:/video/source | create:/video/source; update:/video/source |  |
| scheduled budget; effective time; video asset | string | campaign:/budget/scheduledAmountMicros; campaign:/budget/scheduledEffectiveTime; campaign:/video/previewVideoAssetId | — | Read-only |
| idempotencyKey | string UUID | — | create:/idempotencyKey | Write-only, body-specific, 24-hour replay semantics |
| creative assetId; universeId; archived | string; string; boolean | creative:/assetId; creative:/universeId; creative:/isArchived | register:/assetId; register:/universeId; creativeUpdate:/universeId; creativeUpdate:/isArchived | null universeId clears association; archive must be sole field |
| ad status | enum: ACTIVE, PAUSED (read also REMOVED) | ad:/status | adUpdate:/status |  |
| deliveryStatus | enum: SERVING, IN_REVIEW, NOT_SERVING, REJECTED | campaign:/deliveryStatus | — | Read-only |
| creative moderationStatus | enum: PENDING_REVIEW, APPROVED, REJECTED | creative:/moderationStatus | — | Read-only |

**Fits the format today?** (as of 2026-12-01, 18 kinds) waits on the owner: “How far should rollout manage data that changes while a game runs: data store entries, memory stores, bans, ad campaigns?” `json` covers targeting/creative arrays, and adopted creative scalar updates fit. Remaining mechanics include append-only comparison/writes for creative IDs, state/preflight guards, confirmation of scheduled budget effects, body-bound idempotency keys, and spending controls for credit cards/invoices/ad credit. `recreate` must not silently turn immutable campaign fields into a second spending campaign. Symbolic references to newly uploaded creatives also need dependency resolution; no syntax can remove a creative from the API's append-only campaign set.

**Risks.** Campaigns spend budgets; autoReloadAdCreditEnabled automatically reloads low ad credit; the spec does not say its funding mechanism here. Budget increases are immediate; decreases on running campaigns apply at next midnight in the account’s time zone. Cancellation is permanent. Missing idempotency key allows duplicate campaigns on retry; same key with changed body returns the old campaign and ignores changes. Creative archive conflicts with enabled ads. Group accounts support only ADS_CREDIT. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Update schema includes targeting but prose says immutable and rejects it. Read objective enum exceeds creatable values. The spec does not say a campaign can be created paused, so do not assume a safe staging create. Archived creative registration unarchives it; active registration returns 409 even with different universeId. No operation removes a creative ID from a campaign’s append-only set.

Targeting element enums: ageGroups = `AGE_13_17`, `AGE_18_24`, `AGE_25_PLUS`; devices = `PHONE`, `TABLET`, `DESKTOP`, `CONSOLE`; regions = `ALL`, `WESTERN_EUROPE`, `EASTERN_EUROPE`, `EAST_ASIA`, `SOUTHEAST_ASIA`, `MIDDLE_EAST`, `LATIN_AMERICA`, `AFRICA`, `ANZ`, `ROW`, `UAC`; countries are strings. campaign-options supplies currently accepted combinations/limits. Planning estimates, recommendations and payment ledgers are outside configuration reconciliation and are not required stages.

## 32. Plugins as a deploy target

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET develop/v1/plugins` | list: batch of supplied IDs; `plugins` | public | — | EXPERIMENTAL | the spec does not say |
| `PATCH develop/v1/plugins/{pluginId}` | update; `details` | cookie | — | EXPERIMENTAL | the spec does not say |
| `POST publish/v1/plugins/{pluginId}/icon` | upload; `icon` | cookie | — | the spec does not say | the spec does not say |
| `GET apis/assets/v1/assets/{assetId}` | read one: asset metadata candidate; `asset` | key | `asset:read` | BETA | 600/Minute |
| `POST apis/assets/v1/assets` | upload: candidate plugin creation; `createAsset` | key | `asset:write` | BETA | 120/Minute |
| `PATCH apis/assets/v1/assets/{assetId}` | upload: content support not established; `upload` | key | `asset:write` | BETA | 120/Minute |
| `GET apis/assets/v1/operations/{operationId}` | other: poll asset operation; `poll` | key | `asset:write` | BETA | 300/Minute |
| `GET apis/asset-delivery-api/v1/assetId/{assetId}` | other: download content; `download` | key | `legacy-asset:manage` | EXPERIMENTAL | 1000/Minute |
| `GET itemconfiguration/v1/creations/get-assets` | list: creator inventory candidate; `createdAssets` | key, cookie | `marketplace.item:read` | the spec does not say | 1/Second |

**Shape.** No universe scope: pluginIds query array selects known IDs; `/data`, ID `/id`, label `/name`, no paging. Creator inventory candidate uses query assetType and optional groupId/isArchived, `/data`, ID `/assetId`, label `/name`, cursor ← `/nextPageCursor` (limit 10/25/50/100). The spec does not enumerate assetType strings to establish a Plugin filter. Details/icon use pluginId path. Assets route uses assetId. Inference: keep plugin deployment separate from per-experience discovery/state.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| name; description; commentsEnabled | string; string; boolean | item:/name; item:/description; item:/commentsEnabled | details:/name; details:/description; details:/commentsEnabled |  |
| content | file | item:/versionId | upload:/fileContent | Candidate only; Assets metadata multipart/poll requirements apply |
| icon | file | — | icon:/Files | Plugin details do not expose icon identity; upload returns targetId only |
| versionId; created; updated | integer; string; string | item:/versionId; item:/created; item:/updated | — | Read-only |
| asset icon path candidate | string | asset:/icon | — | The spec does not establish equivalence with publish plugin icon |

**Fits the format today?** (as of 2026-12-01, 18 kinds) partly. `plugin`, registered the same day as kind 22, has no list, adopts an existing ID, selects `/data/[id=$id]`, and writes name/description/commentsEnabled through the cookie-only details target; it also reports version and timestamps. No metadata format addition is needed. The file does not publish content or upload an icon: the former is not established for Plugin by the Assets update contract, and the latter has no read identity. Content download could be a read-only file property using versionId and asset delivery; it would not establish a content writer. A complete plugin deploy target remains limited by the API, not multipart or polling syntax.

**Risks.** Details/icon writes require a cookie. Inference: plugin content publication can affect plugin users, so it deserves an explicit deployment action. The spec does not state cost or rollback behavior for plugin content. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** AssetType contains Plugin, but Assets PATCH prose explicitly supports content updates only for Models and Places. This is insufficient to promise plugin upload support. The plugin-icon endpoint has no stability annotation and no readable icon identity in the plugin details response.

## Format extensions wanted

Inference: most-needed first for the remaining experience work. Rows distinguish required mechanics from optional authoring conveniences and owner-blocked actions; a missing API is not a format extension. These are narrower gaps than the original table's general workflows, collections and polling.

| Missing capability | Sections it blocks or helps | Exact remaining work |
|---|---|---|
| Resource-path extraction and composition | §10 creation; §8 historical read/download; §23 revisions; §25 flush; §26 import | Extract a bare ID or version from a documented resource path, and compose revision addresses. A pointer can select the path string today but cannot split it. |
| Dynamic map reads and enumeration | §27 full custom-signal definitions and place assignments | Select an object member by the item's ID and enumerate map entries as resource items for import. `each` already projects custom weights and homepage-thumbnail IDs, but does not turn map keys into resource identities. |
| Nested lists with retained identity components | §§2–4 media in other languages; §§23–25 reusable store/scope/map kinds | Traverse each parent's array, keep its language/store/scope beside the child ID, and bind those components into later calls and per-parent order passes. A fixed parent avoids some of these needs; this would not enable the refused source-language writes. |
| Offset pagination | §22 experiment listing (§21 revision history first took it, then did not: its `Skip` does not page) | Built 2026-12-04, `page: { offset, size, total: <pointer> }`: advance the offset by the rows each page gave, and call the list whole only when the rows read reach the total; anything else is not whole. Used by §22's list (built 2026-12-04); whether its `Skip` pages is still to be probed. A list with no way to page is `page: { size }` (one page, "at least" when full), which §21 uses. |
| Aggregate paginated or multiple reads | §18 document-style table authoring; §30 combined-status reporting | Collect every page into one readable JSON value, or combine fixed-status lists into one kind. Separate status kinds avoid the latter requirement. |
| Several files in one upload | §6 (optional) | Send a list of files in one call, map each to its label, poll several operations and judge the one that fails among them. Built for one file in each call, which needs none of this; the calls are rate limited (50 a minute) and an experience has a handful of thumbnails. |
| Wait for removal | §22 | Permit a removal call to poll its returned operation before forgetting state. Built 2026-12-04: “Waiting for an operation” in docs/13 now allows `wait` on `remove` (not with `then` or `confirmed-by`). |
| Required-true results and guarded follow-ups carrying desired values | §18 association; optional §29 validation; §31 preflight | Fail on `success: false` or `isValid: false`, and send a desired document to a dependent call only after validation passes. `failed` treats false as success; `then` has no property writes, nested `then` or `wait`. |
| Explicit actions and state/ownership guards | §8 rollback (waits on the owner, `docs/16`); §21 reset (restore is not built, `docs/16`); §22 lifecycle; owner-blocked §§23–26, 31; §11 grants outside reconciliation | Supply action-only inputs, enforce allowed source states (a kind-level `only-when`, built 2026-12-04 for experiments and widened in round 38 to several conditions on read properties, covers update and removal of items that meet them all; a guard of one update target is built 2026-12-04 for the experiment lifecycle), and record seed-once/migration or moderation intent without repeatedly imposing it as desired state. The sealed-value `--rewrite` is built, but is not a general action facility and does not supply permission reads or queue inventory. |
| References to other project resources | §6 a personalization's thumbnails by label; optional §10 asset links; §27 attribute/config/place links; §31 creative links | Resolve another label to its created Roblox ID and order dependent creates. Literal existing IDs avoid this requirement; `$parent.id` is not an arbitrary cross-resource reference. |
| Append, exclusive-companion and delayed-confirmation rules | Owner-blocked §§25, 31 | For maps, require exactly one desired sort-key form when a sort key is used; for campaigns, append missing creative IDs without pretending removals are possible and confirm scheduled budget changes against their pending value/time. `whole` does not express these rules. |
| Request-bound idempotency values | §31; optional §§26, 29 | Generate a key per request body, reuse it for retries, and replace it when the body changes; generate a timestamp where the chosen API requires one. Fresh server etags already use `$read`. |
| A file decoded into request JSON | Optional §§18, 21, 29 | **Built for every `json` property** (round 63, 2026-12-05, offline, not run against Roblox): `{ $json: <path> }` takes the property's whole value from a JSON file, read when the project is loaded, so the plan, the guard and apply see the value as if it were written inline (`docs/guide/project-file.md`, "A JSON value in a file of its own"; `docs/11`). Inline `json` is still used by `config` and `dashboard`. Not built: the file is never sent as bytes, and a file is never decoded by any other rule. |
| Chunked file upload | Optional §§7–8 | **Built** (round 74; a content update in two chunks was run live on 2026-12-06, the create path was not): the `chunked` block of `create` and an update target, see `docs/13` "A file sent in chunks" and §7. |
| Conditional object-field reads | Optional §28 in one mixed-host kind | Read hostId as groupId only when hostType is group. A separate `list.where`-filtered group-event kind avoids this addition. |
| Alternative item-ID pointers | Optional §5 read-only reporting | Try videoId then videoHash for a list item's ID. The API does not guarantee either, and still has no video attachment operation. |
| Spending controls beyond Robux | Owner-blocked §31 | Represent credit-card, invoice and ad-credit budgets and recurring reload/activation explicitly. The existing `costs-robux` guard does not describe these effects. |

Extensions from the old table that are now built, using the names in docs/13:

- **Whole values**, **Lists in a body**, and **A property's `write`**: `json` maps/lists, indexed changesets and a value as the body; `each` projects every map value or list element through a pointer, covering custom-signal weights and homepage-thumbnail IDs.
- **Context values**, **Selecting from an array**, **list** (`where` and `except`), **Sources** and **Files**: selection by context or the item's own ID, filtered lists, shared reads, and direct `import.url`.
- **Items named by the project** and **Kinds rollout cannot list**: `id: label` and adoption without enumeration; separate filtered kinds avoid composite IDs for language types and translator assignees.
- **Order** and **Replacing an item**: ordered ID writes with integer conversion, plus `recreate`.
- **Waiting for an operation** and **A JSON document in a form field**: ordinary `wait`, nested multipart metadata and multipart masks.
- **A follow-up call** and **A fresh value in a write**: `then`, `$response` and `$read`.
- **Targets**, **Properties**, and **A property's `write`**: `whole` targets carry the project's values, else live values or defaults, and leave absent values out; `sent-with` adds required companions, including a sealed value from the project.
- **Properties** and **What a read produces**: `omitted-when-unset` can name the exact omitted field by pointer, distinguishing an absent signal from a damaged parent or weight field.
- **Sealed values**: public-key encryption from an environment variable, create, explicit `--rewrite`, and a domain change carrying the sealed value; no comparison, fingerprint or plaintext in output/state.
- **`list`**: a list ends at a missing cursor, or when a cursor comes back with nothing that was not already listed, so a list that goes round, as the secrets list does, needs no key of its own; a row returned twice is listed once; a cursor that cannot be read fails the list.
- **An ID made of pieces**, **A list made for each value** and **A map kept as a list** (2026-12-03): `id: pieces` and `$id.<n>` (the pieces of an ID escaped, any of them empty, and taken apart again), `list.scope` (a list made once for each value the project gives a property), and `as-list` (a map kept by Roblox as a list of keyed objects, with a flag that takes an entry away for a `null`); they carry compound entry identity and keyed changesets for §18.
- **Waiting for an operation**, **A removal whose answer says whether it was made** and **A replacement that waits for the list** (2026-12-03): `wait.finished-in` (an operation is done when the poll's map of finished operations has its member, and the member is the response `id` is read from), `$only` (the one member of the upload's answer is the operation), `confirmed-by` (a delete's answer says per ID whether it was removed) and `replace-after-listed`; they carry §6's uploads, and a form field typed as a list of binary parts takes one file part.
- **Types**: `time` compares RFC 3339 values as instants, and an enum value can be read-only, as an event's `moderated` visibility is.
- **A failure inside a success** and **What Roblox requires**: `failed` checks application-level failures, and required-field checks cover the bodies sent.
- **A property's `write`**: a value in a parameter, using `$value` for the one property of a `body: none` update. Chosen create IDs use `id: label` and `$id`, not `$value`.

## Suggested order

Inference: value to an experience developer against remaining effort. Each row is only the unfinished slice of its survey section. §§23–24 are not built and §§25–26 are not scheduled (decision 33); §31 was built on 2026-12-01, and is not run live while live checks stay on the sandbox (decision 32); §20 is built and its dependency was approved. Source-language icon and thumbnail writes stay out under decision 23, as do plugin writes without a documented read/write contract. §§5, 11 and 13 have no automatic-management brief because the needed API is absent; optional video reporting is listed separately. Existing live-write approval remains separate from definition work.

| Rank | Resource still to build | Reasoning |
|---:|---|---|
| 1 | §12 Asset quota report | Built on 2026-12-06 (`assetQuota`, rounds 72 and 73), read-only, and read live on the sandbox: all six of the owner's quotas, no warning, four properties `probed`. It needed a small format extension: the owner of the experience is the universe's `user`, a resource path (`users/123`), and a context value takes the ID out of it with `strip-prefix: users/` (see §12). Read only when a project names `assetQuotas` in `observe`; a group-owned experience has no user, so its report says it could not be listed. |
| 2 | §6 Existing homepage-personalization updates | Built on 2026-12-02 (`homepageThumbnail` and `homepagePersonalization`), not run live. `each` reads the thumbnail ID array the update takes, so the active configuration is managed. A configuration cannot be created, since Roblox assigns its ID, and one that is not active is not listed. Thumbnails it names are IDs, since a label is the project's own now (see row 8). |
| 3 | §10 Creator Store listing | Adopted product IDs for distribution and pricing: built on 2026-12-02 (`creatorStoreProduct`), not run live, since a product is not part of the sandbox experience (decision 32). Product-path extraction for creation, and the asset's icon, previews and social links, remain. |
| 4 | §31 Ad campaigns, with a guard on spending | Built on 2026-12-01 (`8ab7e04`). A live check waits for an ad account, which live checks on the sandbox alone (decision 32) leave out for now. |
| 5 | §27 Place scoring assignments and full custom-signal definitions | Built on 2026-12-02 (`customSignal`, and `scoringConfiguration` on `place`), and in part run live that day: a place's configuration is read from the assignments map by the place's ID, and each signal is listed from the map in each configuration. A place's configuration and a signal's create and delete passed; a signal's update (with its configuration's ID in its body) and a weight written through the configuration by rollout are to be run again, and the other three types of signal have not been written. Left: the default-weights and eligibility reads, which are reports, and signals that name a configuration made in the same run. |
| 6 | §§2–4 Thumbnail images, alt text and order for other languages | Built on 2026-12-02 (`localizedThumbnail`): images, alt text and removal for every other language, and run live the same day (`docs/09`, "Thumbnails in another language"). Order is left: the call is made once for each language, and `order` is one call for the whole kind. |
| 7 | §18 Localization table entries | Built on 2026-12-03 (`localizationEntry`) and run live the same day (two faults fixed in round 25): text entries and their translations, with `id: pieces`, `list.scope` and `as-list`. Left: making a table and giving an experience access (cookie), image entries, and a table authored as one document. A live run needs a table: the create call answered 503 on 2026-12-03, and the automatic table's call (a POST that makes it when there is none) gave the sandbox's. |
| 8 | §6 Homepage-thumbnail uploads | Built on 2026-12-03 (`homepageThumbnail`: upload, replacement, removal, import with the image), and run live that day and after each of rounds 29 to 33 (`docs/09`, "Homepage-thumbnail uploads"). Three format extensions: a poll whose completion is a member of a map (`wait.finished-in`, `$only`), a removal answered per ID (`confirmed-by`) and a replacement that waits for the list (`replace-after-listed`). Left: several files in one upload, a personalization that names its thumbnails by label (a cross-resource reference), and a hold on removing a thumbnail the active configuration shows. |
| 9 | §8 Asset history, then explicit rollback | History built on 2026-12-04 (`assetVersion`, read-only) and read live the same day (`docs/09`, "Asset history, read-only"): the list with paging, a label and ID from the path, the newest five in the plan, the newest five bound by import (state keeps only those), nothing written. It needed two format extensions ("A kind that is only observed" and `of-parent` in "A list made for each value", [13](13-resource-definitions.md)). Historical downloads still need path extraction. **Asset rollback is not built** (decided 2026-12-05, `docs/16-rollback-and-restore.md` section 2.2, option (d)): the director's probe on a test Model (`docs/09`, "The asset-rollback probe") showed condition C4 failing, since an upload of the same bytes is approved as fast as a rollback, so a rollback gains nothing over an upload. A person can still roll back with `rollout api call` (`Assets_RollbackAssetVersion`). |
| 10 | §21 Config revision history and explicit restore/reset | History built on 2026-12-04 (`configRevision`, read-only, read live on the sandbox): one page of 100 (`page: { size }`, a new form in [13](13-resource-definitions.md); a live probe showed `Skip` does not page, so the offset form it first used is for lists that give a total), a label from the repository and the version (`label.from` as a list) and an ID of the repository and revision, the newest five in the plan, state keeping only those, nothing written. **Restore is not built, by decision** (2026-12-05, `docs/16` section 3, option (d)): the project is the config's desired state, so the way back to an earlier revision is to revert `rollout.yml` and apply, which publishes the same result through the guarded overwrite. Roblox's restore stages a revision that no call can read first, clears any pending draft with nothing to make that conditional, restores what the project does not manage (rules, entries and a kept winner), and carries no body for the guard to judge. One loading rule closes the door a patch file could open ("A kind whose writes the guard sees", [13](13-resource-definitions.md)). Reset (discard the draft) is a deliberate action, not built. |
| 11 | §22 Experiments | Drafts built 2026-12-04 (`experiment`) and run live the same day (`docs/09`, "Draft experiments"): offset paging, asynchronous removal and an `only-when` guard. Start, schedule and complete built 2026-12-04: a guard of each call's own, `{ hold }` values and values for a call (`input-for`, `translate`). Hardened by the fortieth to forty-ninth readings and rounds 46 to 58, run live on the sandbox through seven whole lifecycles (life10 to life16), and **released in 0.7.0** on 2026-12-05. Scheduling has not been run live. |
| 12 | §17 Translation quota and eligibility reporting | Built on 2026-12-05, read-only; the experience's quota and eligibility were read live on the sandbox the same day (marked `probed`; the language's allowed flag was not read, since the sandbox has no language beside its source). **A live finding:** Roblox sent the monthly `previousRefreshDate` as `"0001-01-01T00:00:00"`, .NET's minimum date with no zone, where no refresh has happened, and the document says `date-time`; `check` reported it unreadable and exited 1. The patch file `translation-quota-refresh-text` makes it a plain string and `previousRefresh` is read as text; `nextRefresh` came back as RFC 3339 and stays a time. The quota: the experience's quota (monthly remaining, capacity and both refresh dates; bank remaining and capacity) and eligibility (allowed, switches shown), and each language's `automaticTranslationAllowed` from the allowed-targets list. Table settings still wait for the POST read's side effects to be settled. The values are read by import and check and printed by no command (a plan reads only what the project names). |
| 13 | §30 Other-status log-rule reporting | Built on 2026-12-05 (`autoGeneratedLogRule`, `ignoredLogRule`), read-only, listed live on the sandbox the same day (both lists empty, so no property was read and every mark stays `documented`), read on request (`observe` in `rollout.yml`, round 60): separate fixed-status kinds, each a report of one status. Creation still lacks a reliable returned or discoverable ID, so nothing is created. |
| 14 | §5 Video-thumbnail reporting only | Built on 2026-12-05 (`videoThumbnail`), read-only, listed live on the sandbox the same day (the list empty, so no property was read and every mark stays `documented`), read on request (`observe: [videoThumbnails]`, round 60): a filtered kind that reports videos with a `videoId`. The reader leaves an image out before it judges an ID, so a mixed page is counted whole and import binds the videos; a video with no `videoId` is a warning and an "at least" (see §5 and `docs/11`); attachment remains unavailable. |
| 15 | §§7–8 Optional chunk uploads; §§18, 21, 29 optional JSON files | The JSON-file half is built (round 63, 2026-12-05: `{ $json: <path> }` for any `json` property, see the gap row "A file decoded into request JSON"). Chunked uploads are built (round 74, 2026-12-06), and a content update in two chunks was run live the same day; the create path was not: see §7. |
