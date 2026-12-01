# Remaining resources: pinned-spec survey

This survey covers **32 resource units**: six icon/thumbnail rows, seven asset units (upload/metadata, versions, archive/restore, Store listing, permissions, quota and named aliases), six localization rows, the missing secret-value write, and the twelve remaining “Other experience resources” rows. Combined README rows stay combined. **2 fit the definition format today**, **10 fit apart from the named properties/cases**, and **20 do not fit**. These are format assessments, not verified API coverage: archive/restore is a property pair on the future asset kind; quota is read-only. “Today” means the expressive contract in [13-resource-definitions.md](13-resource-definitions.md), including proposed writes, not a claim that every executor feature has shipped.

Inference: the highest-reach work is dependent call workflows, structured collections, response selection/joining, caller-chosen/adopted identity, and composite identity/parent context. Asynchronous polling, explicit write-only inputs, desired properties in query parameters, root JSON booleans/arrays, multipart JSON fields, offset pagination and full-body write groups finish particular families. The final tables count resources helped by each extension; counts overlap and **do not mean resources fully enabled by that extension alone**. Missing APIs or unreadable secrets/permissions cannot be repaired by syntax, and live data (entries, queues, bans) needs a different ownership model from configuration.

**Evidence and notation.** Offline inspection on 2026-12-01: [spec/openapi.json](../spec/openapi.json), loaded with `rollout_overlay::load_spec(None)` into `rollout_spec::Spec` (958 merged operations, both built-in overlays applied). Scratch Rust export and `python -I` exploration stayed under ignored `target/w-survey/`. Every operation row uses the merged `Operation::id`; credentials are the union of each `Operation::transports` auth flags (`api_key`, `cookie`, `is_public()`), and scopes are deduplicated from key-capable transports. Key/cookie together means alternatives, not both required. Some transports also advertise OAuth2; the requested column reports key/cookie/public only. Public is an auth result, never inferred from GET. Missing annotations say “the spec does not say”; a rate on one transport does not establish a rate on an unannotated cookie twin. No credentials, network, live API or `rollout` binary were used; no coverage mark is upgraded.

Source/target names are in each operations table. `item` means the selected list item. `—` means no binding in this contract. “Write-only” includes non-readable action inputs; “read-only” means no supported write here. `*`, `{key}`, brace alternatives and “same pointers” in property tables are **survey notation**, not executable RFC 6901: expand literal alternatives into separate properties; dynamic arrays/maps need the stated extension. The root pointer is empty (`target:`), never `/`, which names an empty-string member. Path/query bindings are marked where no `target:/pointer` exists. No new `flags` property is proposed: these collections use arrays/maps, not fixed named boolean members. All fit judgments, identity/label suggestions and priority recommendations are inferences. Missing operations means absent from this pinned contract, not a claim about undocumented Roblox behavior.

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

**Fits the format today?** yes, apart from named properties. Existing-language image updates and deletion fit. Creating a new language icon needs a caller-chosen identity: upload returns an empty object, not an ID. Import needs a URL from the selected list item; file imports can only make another call and follow a fixed response pointer. A singleton alternative needs language selection in `/data`, not `/data/0`. These need selection, caller-chosen identity and selected-item download support.

**Risks.** The spec does not say whether deleting an icon restores a fallback or whether the upload spends Robux. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** The upload response has no image ID. Public thumbnail GET has no response schema, so its download pointer cannot be established here. Width/height default to 512 on the localized read; the public endpoint enumerates sizes through 512x512, but the spec does not establish original-byte downloads.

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

**Fits the format today?** no. A list must flatten nested language/media arrays while retaining the language for later calls; the language and image ID must both remain addressable. The file import must use the selected item URL. There is an upload and delete, but no in-place replacement operation: inference, replacing an image means create then remove and preserve its order through the order call.

**Risks.** The spec does not say whether deletion is recoverable or whether uploads cost Robux. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Image IDs are strings here and integers in the alt-text/order requests. The public thumbnail response schema is absent. A safe original-file download cannot be derived from that schema.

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

**Fits the format today?** no. An ordered collection of IDs is not a `flags` value. It needs projection of the selected language’s media IDs, string-to-integer conversion, and one collection-level call carrying the desired sequence after uploads/removals. The order write says “List of thumbnail ids in desired order”; it does not explicitly require every existing ID, so completeness must be resolved before apply.

**Risks.** Inference: the visible media sequence changes. The spec does not say what omitted IDs do. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** The read describes localized IDs, without explicitly promising response ordering matches display ordering. The spec does not say whether partial permutations are legal.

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

**Fits the format today?** no. The write itself fits (`fixed` integer ID plus one string). Import/read still need the nested language/media selection and both language and image identity. No new body-context feature is needed.

**Risks.** The spec does not say whether text moderation delays visibility. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Localized read calls the text `mediaAssetAltText`; the write calls it `altText`. ID types differ. The spec does not say how the nonlocalized media list maps to a language.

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

**Fits the format today?** yes, apart from named properties. A mixed-media list-only report fits. A video-only resource needs a list predicate, and ID fallback if `/videoId` is missing. No operation explicitly attaches/updates/removes a video in this experience media collection. Asset previews (§10) allow GamePreviewVideo on Place assets, but the spec does not say that this populates the games media collection; do not treat that as an established attachment binding.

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

**Fits the format today?** no. Upload returns filename→operation ID map `/fileToOperationIdDict`; poll query needs those IDs, then `/uploadThumbnailStatusDict/{operationId}/homepageThumbnailId` supplies the resource identity. The format cannot encode arrays of file parts, dynamic map selection, polling, or aggregate config membership. Asset import can use `/assetId` with the delivery operation, but its response pointer is not schematized.

**Risks.** Creating a personalization config deactivates the previous active config and starts new statistics; update preserves its ID/statistics. The spec does not say whether deleting thumbnails is reversible. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Aggregate upload status has numeric enum 1,2 with no meanings in the schema. Asset delivery only describes `location` in prose. The spec does not state an authoritative ID-to-file-byte equivalence.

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

**Fits the format today?** no. Needs JSON metadata serialized inside multipart field `request`; update masks on multipart targets; async result capture/polling. Optional chunk upload additionally needs file slicing/checksum/size, requests to returned URLs, captured ETags, and completion/abort sequencing. `fixed` context cannot serialize nested multipart JSON. Write-only upload controls need explicit input policy, not invented read bindings.

**Risks.** `expectedPrice` limits an upload fee in Robux; actual price above it yields 400. Publishing a Place version changes published content. The spec limits content updates to Models and Places, so Plugin content must not be assumed supported. Chunk URLs expire. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** AssetType includes far more types than upload support is documented for. The creator inventory candidate has no stability mark and an unconstrained assetType string; do not assume all types enumerate there. `published` is write-only; `isPublished` is its read counterpart. POST prose prohibits SocialLink on create although the shared request schema includes it. Asset delivery lacks a response schema. The multipart update prose says metadata or content, but its 200 schema always requires operationId.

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

**Fits the format today?** yes, apart from named properties. History fits a list-only read using `/path` as ID. Reading/downloading one version needs its suffix extracted or an addressable resource-path ID. New version upload needs §7 extensions; rollback is an imperative action rather than a desired mutable version field. The spec does not say rollback makes the old version number become current, so a naïve revision equality check is unjustified.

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

**Fits the format today?** yes. `write-when` and operation-based `remove` already express this behavior once an asset ID is available. No archive-specific extension.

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

**Fits the format today?** no. Scalar product price and published fields fit after adoption. Complete listing management needs product identity extraction/discovery and asset/product linkage; arrays of previews; nested multipart metadata, its mask and poll. Setting published=false through remove:set already fits. Price exponent/significand can remain separate integer properties.

**Risks.** Distribution makes assets available to acquire; the spec says restrictions can prevent purchase despite published=true. Asset icons/images must be Open Use. Store distribution has a quota category (§12). The spec does not say these mutations themselves spend Robux. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Price prose requires exponent -9, but its free-product example uses 0; do not silently normalize this contradiction. Asset preview field allows one StorePreviewVideo for Model/MeshPart/Plugin or GamePreviewVideo for Place, while PATCH prose says previews must be Image. `purchasePrice` is described as effective user price but lacks readOnly. SocialLink prose lists nine names, schema also has tryAssetSocialLink.

Social link fields present in the asset schema: `facebookSocialLink`, `twitterSocialLink`, `youtubeSocialLink`, `twitchSocialLink`, `discordSocialLink`, `githubSocialLink`, `robloxSocialLink`, `guildedSocialLink`, `devForumSocialLink`, `tryAssetSocialLink`. The schema prose says at most three links. Read metadata with `readMask` including the desired fields. Product PATCH has `updateMask`.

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

**Fits the format today?** no. No read binding exists, so automatic management violates read-before-write irrespective of syntax. An explicit grant action could use arrays and inspect per-asset `/successAssetIds` and `/errors`; a successful HTTP status is not universal success. Do not invent a revoke action.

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

**Fits the format today?** yes. List-only kind with read-only properties and fixed userId fits. Numeric-looking usage/capacity are strings, so do not claim integer bindings. A composite display label is optional polish, not a blocker.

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

**Fits the format today?** no. Missing management/readback API contract, not a format problem. The README “not in the document” needs this qualification: alias resolution exists, alias management does not.

**Risks.** Read-only resolution; the spec does not say how aliases are changed. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Both responses have no schema; several headers are required without explanations. No defensible binding for alias target ID.

## 14. Source language

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET gameinternationalization/v1/source-language/games/{gameId}` | read one; `language` | key | `universe.localization:read` | EXPERIMENTAL | 6000/Minute |
| `PATCH gameinternationalization/v1/source-language/games/{gameId}` | update; `set` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |

**Shape.** Experience ID is path gameId. Singleton setting on the experience; no list, own ID or pagination. `/languageCode` is the candidate label if represented separately. The write takes languageCode in the query, not JSON.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| languageCode | string | language:/languageCode | query:languageCode | No target:/pointer exists for this query write |
| name; nativeName | string | language:/name; language:/nativeName | — | Read-only |

**Fits the format today?** yes, apart from named properties. The read fits on the experience. Writing languageCode needs desired-property-to-query binding; target params support constants/context IDs, not desired properties. Enumerating every language as write-when targets would invent an exhaustive language set the spec does not give.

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

**Fits the format today?** no. Needs a root JSON array and a composite ID. Create returns an empty object, so identity must come from desired language fields, not create.id. Removal needs per-item identity components in its body. A boolean membership action is not a readback property.

**Risks.** Inference: removing a supported language changes player language availability. The spec does not say whether translations are deleted. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** No response identifies individual changes, and partial-failure behavior is unspecified.

## 16. Translated experience name and description

**Operations**

| Operation ID | Purpose; binding name | Credentials | API key scope | Stability | Stated rate |
|---|---|---|---|---|---|
| `GET gameinternationalization/v1/name-description/games/{gameId}` | list; `translations` | key | `universe.localization:read` | EXPERIMENTAL | 6000/Minute |
| `PATCH gameinternationalization/v1/name-description/games/{gameId}` | update/create translations; `update` | key, cookie | `legacy-universe:manage` | EXPERIMENTAL | 100/Minute |

**Shape.** Experience ID in path. `/data`, no pagination; languageCode is the candidate ID/label. Body `/data` repeats languageCode plus name/description/updateType. Inference: the spec does not promise one row per language, so confirm whether updateType can split rows before using it as sole identity.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| languageCode | string | item:/languageCode | update:/data/*/languageCode | Caller identity |
| name | string | item:/name | update:/data/*/name |  |
| description | string | item:/description | update:/data/*/description |  |
| updateType | enum: Invalid, Name, Description | item:/updateType | update:/data/*/updateType | Control field; purpose of Invalid unspecified |

**Fits the format today?** no. Read-only per-language items can fit if languageCode is unique. Writes need an array changeset with each language’s fields and a policy for updateType; creation/upsert returns successOperations/failedOperations, not a single create ID. Must inspect per-language failure even after HTTP 200.

**Risks.** Inference: changed text becomes experience-facing content. The spec does not say how quickly moderation or translation updates propagate. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** The contract does not explain how one updateType expresses simultaneous name+description, row uniqueness, or removal/reset of a translation.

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
| remaining; capacity | integer | quota:/monthlyQuota/remaining; quota:/monthlyQuota/capacity; quota:/bankQuota/remaining; quota:/bankQuota/capacity | — | Read-only |

**Fits the format today?** no. Needs root-scalar JSON writes and a language join across two lists. Combined table settings require treating a POST response as a read only after its side effects are known; the spec does not establish it is a safe read. Individual item-source reads and body:none removal are already supported; neither solves the bare-boolean body.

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

**Fits the format today?** no. Needs composite identities, repeated entry/translation changesets and keyed matching by locale; `/identifier` cannot be a scalar list ID. Table create→association requires capture of table UUID plus assetId and subsequent calls. Failures are per-entry/translation in `/failedEntriesAndTranslations` despite 200. Deletion flags must be generated from removal intent. A JSON file input would require decoding its contents into request JSON, which current file properties prohibit.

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

**Fits the format today?** no. A list-only read fits for a fixed role. General assignment creation/removal needs composite identity, caller-chosen IDs and typed identity components in the write body. `fixed` can already send a single scalar ID, but cannot unpack type+id or bind a desired role/assignee field into removal.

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

**Fits the format today?** no. Fetch universe key, encrypt plaintext with LibSodium sealed box, base64-encode ciphertext, then send it and the matching key_id. Requires secure transform/response dependency and explicit write-only input semantics. The value cannot meet read-before-write and must not become an automatically reconciled plaintext property; metadata support already exists.

**Risks.** Max 500 secrets per universe. Only owner/authorized group members can manage them. Inference: replacing a secret can affect HTTP calls from the game. Neither plaintext nor encryption inputs should enter logs/state. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Shared Secret schema includes secret on list responses, but list prose explicitly says content is not returned; do not treat it as readable. The schema mentions environment but provides no environment field. The spec does not say key lifetime/rotation behavior, sealed-box parameters beyond LibSodium sealed box, plaintext encoding, or ciphertext size limits; linked guides were not opened.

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

**Shape.** Universe and repository in path. Repository enum: InExperienceConfig, RecommendationServicesConfig, DataStoresConfig, ExtendedServicesConfig, LeaderboardsConfig, ExperienceUserConfig, JourneysConfig, AntiCheatConfig, DataCaptureConfig. Entries are a key→value object at `/entries`, not an item array; inference: each key is ID and label under repository context. History `/revisions` has `/revisionId`; MaxPageSize+Skip offset paging, no next cursor or total field.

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

**Fits the format today?** no. Map entries cannot be enumerated as a list; values/rules need structured JSON and explicit null deletion. Draft mutation returns draftHash, which a mandatory subsequent publish must receive. Listing targets in order does not trigger publish or transfer its hash. Full overwrite must send the entire desired object, and history needs offset paging. Optimistic hash checks must use freshly read values, including reset/remove calls.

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

**Shape.** Universe and experiment ID in paths. `/experiments`, ID `/id`, label `/name`; offset query maxPageSize+skip and response `/total`. Read one wraps fields in `/experiment`. Mutations return `/operation`, with operationId/done/error and eventually experiment. Variant IDs are assigned only when running; drafts identify variants by label.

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
| state | enum: `EXPERIMENT_STATE_DRAFT`, `EXPERIMENT_STATE_SCHEDULED`, `EXPERIMENT_STATE_RUNNING`, `EXPERIMENT_STATE_COMPLETED`, `EXPERIMENT_STATE_CANCELLED`, `EXPERIMENT_STATE_DELETED` | main:/experiment/state | start/complete/remove actions | Lifecycle; not arbitrary assignment |

**Fits the format today?** no. Needs offset pagination; structured variant/targeting arrays; async creation/result ID capture and polling after every mutation; full replacement of mutable fields on PATCH. Start/schedule/complete are lifecycle transitions with prerequisites, not independent field writes. Completion selects a variant ID only assigned after start; dependencies must survive across phases.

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

**Fits the format today?** no. Needs structured JSON, multiple identity/context components, desired ID in query and revision-path composition. Update requires value every time; omitted users/attributes are cleared, so all companion properties must be sent together without a field mask. etag must flow from live read to write. With only one fixed store/scope, basic scalar reads fit; that does not solve safe general reconciliation.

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

**Fits the format today?** yes, apart from named properties. A fixed store/scope with adopted IDs can list/read/update/delete numeric values today. General creation needs property-to-query binding for a chosen key; reusable definitions need store+scope context beyond a single parent ID. Increment is an action, not reconciliation. An explicit runtime-data policy is needed before treating rows as owned configuration.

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

**Fits the format today?** no. Needs structured values; map context/chosen IDs; fresh sorted-map etags (hash-map conditional semantics are not stated); update companion rules (omitting both sort keys clears existing sort key, sending both is invalid). Sorted-map/queue ttl is write-only and relative, so cannot be reconstructed from a decaying expiry as a stable desired property. Queue read is stateful and cannot be a planning list; discard needs the previous read batch ID. Flush requires an async operation workflow and path capture. These should be explicit tools, not automatic resource removal.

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

**Fits the format today?** no. Import cannot extract the restriction ID from `/path`. New bans need caller-supplied identity/upsert instead of server-generated create ID. All gameJoinRestriction companions must be sent atomically: existing mask grouping can do this; it is not a new format gap. Runtime expiry/inheritance must not cause automatic re-bans, and optional idempotency key/timestamp should be generated per request if used.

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
| custom signal name; weight; description; type | string; number; string; enum: Invalid, PlayerCategorical, ServerCategorical, ServerNumerical, PlayerNumerical | scoring:/scoringConfiguration/customSignals/{name}/{name,weight,description,customSignalType} | signalCreate:/signalConfiguration/{name,weight,description,customSignalType}; signalUpdate: same | Dynamic named map |
| custom signal attributes and comparison | string IDs; string/number constants; number difference; enums below | scoring:/scoringConfiguration/customSignals/{name}/{typeConfiguration}/... | signalCreate:/signalConfiguration/{typeConfiguration}/...; signalUpdate: same | Detailed scalar leaves below |
| place scoring assignment | string | places:/placeScoringConfigurations/{placeId}/id | assign:/scoringConfigurationId | assign:/placeId is integer context |

**Fits the format today?** yes, apart from named properties. Player/server attributes and fixed built-in scoring weights fit, including no-read list-only attributes and typed context fields. Custom signals need dynamic map enumeration and selecting map entries by name, caller-assigned signal identity (create returns the whole scoring config), and named property binding for signalName. Place assignment reads need map-key identity; creating linked attributes/configs/assignments by project labels needs cross-resource dependency references. Explicit numeric/string IDs avoid that last need. Write-only template must be an explicit creation option.

**Risks.** Inference: changing assigned scoring or attribute defaults changes matchmaking for players. Feature flags expose whether customization/experiments are allowed. The spec does not say propagation timing or recovery guarantees for deletes. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Scoring GET summary incorrectly says updates. Server-create/update wrapper is named playerAttributeDefinition despite carrying a server definition. PATCH omission semantics for nested defaults/weights are not stated; do not assert replacement without evidence.

Custom signal scalar leaves: `playerCategoricalSignalConfiguration/playerAttribute/id` and `curveType` (Invalid, PositiveLinear, NegativeLinear); `serverCategoricalSignalConfiguration/{serverAttribute/id,playerAttribute/id,constantValue,comparisonType}` (constant string; comparison Invalid, EqualityToPlayer, EqualityToConstant); `serverNumericalSignalConfiguration/{serverAttribute/id,playerAttribute/id,constantValue,maxRelevantDifference,comparisonType}` (numeric values; comparison Invalid, AbsoluteDifferentToPlayer, AbsoluteDifferentToConstant); `playerNumericalSignalConfiguration/{playerAttribute/id,constantValue,maxRelevantDifference,comparisonType,aggregation/aggregationFunction}` (same numeric comparison; aggregation Invalid, Average, Median, Sum). Substitute these exact suffixes for `{typeConfiguration}/...` above. The separate start-place override and game-instance shutdown/update APIs are outside this README row’s attributes/scoring scope.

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

**Fits the format today?** yes, apart from named properties. Scalar event fields and operation removal fit. Ranked category/thumbnail arrays need collections; groupId’s read needs a hostType condition. Null cannot clear fields because PATCH explicitly treats null/omitted as unchanged; a nullable-value extension must respect that endpoint-specific meaning.

**Risks.** Delete is explicitly permanent. Inference: event visibility/timing affects public event promotion. The spec does not state any Robux cost. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** No required-field lists on create despite title/timing semantics; the spec does not say which omissions are accepted or how to clear nullable fields. Allowed visibility includes moderated but owner control over that value is not explained.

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

**Fits the format today?** yes, apart from named properties. Scalar alert conditions fit with list-only reads and ordinary create/delete. Alert filters, breakdown and receivers need collections. Dashboards need nested authoring documents and current headEtag in metadata/publish/delete bodies. Publishing is already a single update operation; it does not require a server draft, and should not be conflated with configs’ draft→publish protocol. Optional validate→publish needs a result-dependent step if adopted.

**Risks.** Alert deletion is explicitly irreversible. Inference: changing alerts can suppress notifications or trigger webhook receivers. Dashboard capability limits are returned dynamically (document bytes, cards, tiles, pinned count, etc.); no fixed limits are given. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** Capabilities and pinned GET are assigned the same snapshot response/summary as get-dashboard, despite different paths. Enums often accept integer or name without documenting number/name correspondence. The spec does not say whether empty expectedHeadEtag bypasses concurrency, nor which service-managed configState values a caller may set.

Dashboard `config/page` is a union of `untabbed`, `fixedTab`, `breakdownTab`. Untabbed has metadata/surface; fixedTab has metadata/tabs/tabOrder; breakdownTab has metadata/tabBreakdownDimensionKey/tabSurface/noTabEmptyState/preTabNodes. Their surfaces contain nested layout/query/control objects and arrays, not flags. The pinned schema `CustomDashboardDocument` is the contract for the full document; its description explicitly keeps drafts local until create/publish. Inference: a validated JSON document input is smaller and more robust than hundreds of fixed scalar properties. Fixed-tab and breakdown-tab authoring are marked unsupported by Creator Hub; that is not an explicit API prohibition.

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

**Shape.** Universe ID in list query and create body; rule ID in mutation paths. List `/universeRegexes`, ID `/id`, candidate label `/pattern`; no pagination. Create/update/reorder return only `/order`, not rule ID.

**Properties**

| Field | Type in rollout | Read | Write | Qualification |
|---|---|---|---|---|
| pattern; output | string | item:/pattern; item:/output | create:/pattern; update:/pattern; create:/output; update:/output |  |
| regexOperation | enum: Invalid, Ignore, Group | item:/regexOperation | create:/regexOperation; update:/regexOperation |  |
| order | integer | item:/order | order:/order |  |
| regexStatus | enum: Invalid, CreatorCreated, AutoGenerated, CreatorIgnored | item:/regexStatus | write-when: CreatorIgnored → ignore | Only ignore action; no inverse described |
| matchedCount; sampleMessage | integer; string | item:/matchedCount; item:/sampleMessage | — | Read-only |

**Fits the format today?** yes, apart from named properties. Existing-item scalar reads/writes, order and delete fit. Create cannot obtain `/id`; matching the next list by pattern/output would require a post-create discovery rule and uniqueness guarantees absent here. Do not mistake `/order` for the ID. Only CreatorIgnored can be targeted by the status action.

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

**Fits the format today?** no. Scalar metadata/creative archive fit after adoption, but campaigns require collections, immutable/create-only constraints, and append semantics rather than whole-set replacement. Need preflight options/validation result handling, body-bound idempotency keys, scheduled-write confirmation, and lifecycle rules for running/ended/cancelled campaigns. New creative content uses §7 upload before registration/campaign creation. Symbolic asset/billing references need dependency resolution. Monetary side effects exceed costs-robux alone: credit-card/invoice spending and ongoing auto-reload need explicit action controls.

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

**Fits the format today?** yes, apart from named properties. Known-ID metadata fits. GET plugins is batch-get, not owner inventory; creator inventory can supply a list if its Plugin filter is established. Until then, discovery is a spec gap; adopting supplied IDs is an optional alternative, not a mandatory new format feature. Icon lacks a validated read identity; do not treat upload targetId as one. Content would need §7 multipart/polling and create-only asset-type support, but the spec does not establish Plugin content updates. Creator Store distribution is covered separately in §10.

**Risks.** Details/icon writes require a cookie. Inference: plugin content publication can affect plugin users, so it deserves an explicit deployment action. The spec does not state cost or rollback behavior for plugin content. Rates, where published, are in the operations table; absence means the spec does not say.

**Spec doubts.** AssetType contains Plugin, but Assets PATCH prose explicitly supports content updates only for Models and Places. This is insufficient to promise plugin upload support. The plugin-icon endpoint has no stability annotation and no readable icon identity in the plugin details response.

## Format extensions wanted

Inference: ordered by the number of surveyed units whose gaps they address. A resource may need several rows; API omissions remain blockers. Identity/workflow rows name subfeatures so the director can split them into implementation briefs.

| Extension | Resources helped | Resources | Exact capability |
|---|---:|---|---|
| Dependent operation workflows | 14 | §2 Thumbnail images; §3 Thumbnail order; §6 Homepage thumbnails; §7 Asset upload and metadata; §10 Creator Store listing; §18 Localization table entries; §20 Secret value (only the missing write support); §21 Configs; §22 Experiments; §25 Memory store items; §27 Matchmaking attributes and scoring configurations; §29 Analytics alerts and custom dashboards; §30 Log attribute rules; §31 Ad campaigns and creatives | Capture response values into later requests, trigger required follow-up calls and link newly created resources. Polling is counted separately; workflows cover replacement, draft/publish, association, preflight and read-then-act sequences. |
| Structured values and collection writes | 14 | §3 Thumbnail order; §6 Homepage thumbnails; §10 Creator Store listing; §11 Asset permissions; §15 Supported languages; §16 Translated experience name and description; §18 Localization table entries; §21 Configs; §22 Experiments; §23 Data store entries; §25 Memory store items; §28 Game events; §29 Analytics alerts and custom dashboards; §31 Ad campaigns and creatives | Arrays, maps, arbitrary JSON and explicit null; repeat typed leaves and form changesets. Distinguish ordered sequences, sets, append and deletion semantics. Flags only represent named boolean members. |
| Select, join and project response collections | 11 | §1 Experience icon; §2 Thumbnail images; §3 Thumbnail order; §4 Thumbnail alt text; §5 Video thumbnails; §6 Homepage thumbnails; §17 Automatic translation settings; §18 Localization table entries; §21 Configs; §27 Matchmaking attributes and scoring configurations; §28 Game events | Filter rows, flatten nested arrays with parent context, join by a field, enumerate map keys, project ordered IDs, or condition a read on another field. |
| Caller-chosen identity and adoption without a list | 10 | §1 Experience icon; §10 Creator Store listing; §15 Supported languages; §16 Translated experience name and description; §19 Translator roles; §23 Data store entries; §24 Ordered data store entries; §25 Memory store items; §26 User restrictions (bans); §27 Matchmaking attributes and scoring configurations | Take create identity from desired fields instead of a response ID; allow explicitly supplied resources when no complete inventory exists. The resource can then use the existing scalar $id. |
| Composite identity and parent context | 9 | §2 Thumbnail images; §4 Thumbnail alt text; §15 Supported languages; §18 Localization table entries; §19 Translator roles; §23 Data store entries; §24 Ordered data store entries; §25 Memory store items; §27 Matchmaking attributes and scoring configurations | Retain several identity components and nested parent fields for later path/query/body bindings, without encoding an opaque tuple into a single $id. |
| Explicit write-only inputs and actions | 8 | §7 Asset upload and metadata; §11 Asset permissions; §20 Secret value (only the missing write support); §25 Memory store items; §27 Matchmaking attributes and scoring configurations; §29 Analytics alerts and custom dashboards; §31 Ad campaigns and creatives; §32 Plugins as a deploy target | Supply create/action inputs that cannot be read back without inventing a read or relaxing read-before-write. Some remain outside declarative management even with this feature. |
| Asynchronous operation polling | 7 | §6 Homepage thumbnails; §7 Asset upload and metadata; §8 Asset versions and rollback; §10 Creator Store listing; §22 Experiments; §25 Memory store items; §32 Plugins as a deploy target | Capture operation IDs/paths, poll until done, check terminal errors, and obtain resource/file identity from the completed response before confirming or recording state. |
| Lifecycle and runtime-data actions | 6 | §22 Experiments; §23 Data store entries; §24 Ordered data store entries; §25 Memory store items; §26 User restrictions (bans); §31 Ad campaigns and creatives | Model transitions, expiry, scheduled effects, immutable fields and seed-once ownership; avoid repeatedly imposing configuration on live mutable data. |
| Desired properties in request parameters | 5 | §14 Source language; §23 Data store entries; §24 Ordered data store entries; §25 Memory store items; §27 Matchmaking attributes and scoring configurations | Bind desired fields to path/query/header parameters beyond constants and context IDs. Preserve parameter-specific array encoding. |
| Fresh concurrency and request tokens | 5 | §21 Configs; §23 Data store entries; §25 Memory store items; §29 Analytics alerts and custom dashboards; §31 Ad campaigns and creatives | Copy etag/headEtag/draftHash from current reads into requests including remove; generate and persist body-bound idempotency keys for retries where specified. |
| Structured multipart and large-file upload | 5 | §6 Homepage thumbnails; §7 Asset upload and metadata; §8 Asset versions and rollback; §10 Creator Store listing; §32 Plugins as a deploy target | Serialize nested JSON parts; allow multipart masks and arrays of files. Optional chunk uploads additionally need size/checksum/slicing and returned URLs. |
| Application-level result validation | 4 | §11 Asset permissions; §16 Translated experience name and description; §18 Localization table entries; §31 Ad campaigns and creatives | Interpret per-item failures or valid=false inside 2xx responses; preserve partial success and retry only unresolved items. |
| Full-body and companion write groups | 4 | §21 Configs; §22 Experiments; §23 Data store entries; §25 Memory store items | Always send declared companions for replacement APIs without requiring updateMask; distinguish omitted, clear and unchanged, including exclusive sort-key fields. |
| Resource-path parsing and ID fallback | 4 | §5 Video thumbnails; §8 Asset versions and rollback; §10 Creator Store listing; §26 User restrictions (bans) | Extract the operation parameter from a resource path, or choose an explicitly specified alternate ID field when the primary is absent. |
| Download from the selected list item | 2 | §1 Experience icon; §2 Thumbnail images | Follow an item URL directly, with identity and lossy marker, rather than another call with a fixed array index. |
| Offset pagination | 2 | §21 Configs; §22 Experiments | Advance offset from page size/total or documented termination instead of expecting a returned cursor. |
| Root scalar and array JSON bodies | 2 | §15 Supported languages; §17 Automatic translation settings | Allow the empty pointer to name the entire JSON value; current json bodies require object-field pointers. |
| Typed wire conversions | 2 | §3 Thumbnail order; §18 Localization table entries | Convert integer/string IDs where documented. Do not guess unestablished enum or agent mappings. |
| Post-create identity discovery | 1 | §30 Log attribute rules | After a response without an ID, select a new item from a refreshed list using a documented unique match; missing uniqueness remains a spec blocker. |
| Secret encryption transform | 1 | §20 Secret value (only the missing write support) | Fetch key, LibSodium sealed-box encrypt, base64 encode and attach key_id, with protected plaintext handling. |
| Spending controls beyond Robux | 1 | §31 Ad campaigns and creatives | Represent credit-card/invoice/ad-credit budgets, recurring spending and irreversible campaign activation/cancellation in explicit action policy. |

## Suggested order

Inference: value to an experience developer against remaining effort; partial-resource briefs are appropriate where noted. This research recommendation does not change the project milestones or open decisions.

| Rank | Resource | Reasoning / declarative suitability |
|---:|---|---|
| 1 | §27 Matchmaking attributes and scoring configurations | High deployment value: scalar matchmaking attributes/weights fit; issue those briefs before custom signals and place links. |
| 2 | §28 Game events | Useful release scheduling; scalar event CRUD fits, with ranked media after collections. |
| 3 | §14 Source language | Small change: one property-to-query binding enables the source-language write. |
| 4 | §1 Experience icon | High visibility, narrow upload API; solve caller-chosen language identity and selected-item import. |
| 5 | §4 Thumbnail alt text | Accessibility value; simple write once localized thumbnail identity/selection exists. |
| 6 | §2 Thumbnail images | Core presentation; shares language selection work, then file replacement sequencing. |
| 7 | §3 Thumbnail order | Finish presentation ordering after image identity and collection writes. |
| 8 | §16 Translated experience name and description | Common deployment text; needs array changesets and per-language result checks. |
| 9 | §15 Supported languages | Small language-membership changes once root arrays and identity exist. |
| 10 | §12 Asset upload quota | Low-effort read-only preflight; list-only definitions already fit. |
| 11 | §9 Asset archive and restore | Actions already fit on the future asset kind; clearly expose player-facing impact. |
| 12 | §7 Asset upload and metadata | Broad reuse; multipart metadata and async upload are foundational work. |
| 13 | §8 Asset versions and rollback | Add history early; upload/rollback follow the asset workflow and remain explicit actions. |
| 14 | §21 Configs | High configuration value; maps, null semantics, concurrency and draft/publish make it larger. |
| 15 | §17 Automatic translation settings | Useful localization controls; bounded root-boolean/join work, with table-POST semantics unresolved. |
| 16 | §19 Translator roles | Useful access configuration; composite membership identity is the main obstacle. |
| 17 | §18 Localization table entries | High value for text-heavy games; composite entries, batching, association and spec collision make it substantial. |
| 18 | §29 Analytics alerts and custom dashboards | Ship scalar alerts first; dashboard documents/tokens and alert arrays require more work. |
| 19 | §30 Log attribute rules | Small operational configuration surface; missing create ID blocks new-rule management. |
| 20 | §6 Homepage thumbnails | Homepage value; polling/maps and personalization membership make it harder than ordinary thumbnails. |
| 21 | §10 Creator Store listing | Useful asset/plugin distribution; depends on asset metadata and separate product identity. |
| 22 | §20 Secret value (only the missing write support) | Important input, but encryption cannot make a write-only secret comparable; design an explicit secure action. |
| 23 | §32 Plugins as a deploy target | Known-ID metadata is easy; do not promise content publishing until the contract supports Plugin updates. |
| 24 | §22 Experiments | Advanced configuration experiments; async lifecycle, replacement and traffic impact need deliberate support. |
| 25 | §5 Video thumbnails | Cheap read-only reporting; no video attachment API, so no automatic writer brief. |
| 26 | §11 Asset permissions | Useful explicit grants; no read/revoke means no declarative permission ownership. |
| 27 | §23 Data store entries | Runtime player data: seed-once/migrations for explicitly owned keys, not ordinary reconciliation. |
| 28 | §24 Ordered data store entries | Runtime scores/counters: small numeric API, but repeatedly restoring desired scores is usually wrong. |
| 29 | §26 User restrictions (bans) | Runtime moderation: explicit audited ban/unban; expiry/inheritance must not become deployment drift. |
| 30 | §31 Ad campaigns and creatives | Spends money with delayed/irreversible transitions; separate explicit campaign tooling after core infrastructure. |
| 31 | §25 Memory store items | Ephemeral runtime state and stateful reads: operational tools, generally no declarative resource. |
| 32 | §13 Named asset aliases | Management API absent; document resolution only and wait for an authoritative contract. |
