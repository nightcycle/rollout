# Asset rollback and config restore: the design

**Status (2026-12-05).** Written by a design reviewer (Claude Opus) before either was built, at the director's request. The director's decisions, recorded in `docs/11`:
- **Config restore is not built** (section 3, option (d)). Reverting the project and applying gives the same published result through the guarded overwrite. Roblox's restore clears a pending draft with no condition, and it is a route the config guard cannot see. One loading rule is added so that a patch file cannot add such a route: "A kind whose writes the guard sees".
- **Asset rollback is not built** (section 2, option (d)). The owner allowed a test Model on the account (Q2 (ii)), and the director ran the probe of 2.5 on 2026-12-05 (`docs/09`, "The asset-rollback probe"). A rollback makes a new version holding the old content, byte for byte; numbers are not used again; name, description, `state` and `isPublished` are untouched; refusals are clean 4xx. So C1, C2, C3 and C5 hold. C4 does not: an upload of the same bytes was `Approved` at once, as the rollback was, so for a Model a rollback gains nothing over the upload rollout makes today. A person can still roll back with `rollout api call` (`Assets_RollbackAssetVersion`). Q1 is answered by 2.2's own rule; Q3 by the decision above; Q4 stays open as a suggestion.

The proposal follows as the reviewer wrote it.


Written 2026-12-05 for the director, by a design reviewer, for `docs/14` §8 (asset rollback) and §21 (config restore). Nothing is built and no file in the repository was changed. Facts about Roblox come from `spec/openapi.json` and `overlays/` only; what was seen live is cited from `docs/09-verification.md`. A sentence that is an inference says so.

## Summary

- **Asset rollback: (b), a rollback made in place of an upload, but only after a sandbox probe.** When the project goes back to a file that rollout itself uploaded before (a `git revert`, say), the plan offers to roll the asset back to the version that upload made, instead of uploading the file again. It is built only if the probe shows five conditions (C1 to C5, section 2.2). If any fails: (d), not built, with the reason in the coverage table. (a) and (c) are rejected.
- **Config restore: (d), not built, plus one loading rule.** The project is the config's desired state, so the way back to an earlier revision is to revert `rollout.yml` and apply, through the overwrite the guard protects. Roblox's restore stages a revision that no call can read first, clears any pending draft with nothing to make that conditional, restores what the project does not manage (and a kept winner), and carries no body for `guard_write` to judge. One new loading rule makes sure that no update target or removal call of a kind with `blocked-by` can change a repository without `guard_write` seeing it, even when a project patch adds one (`then` calls and `rollout api call` stay as they are; 3.2 and 3.6). (a) and (b) are rejected; (c) only if the owner asks for it (Q3), and then with the guard extended to the draft a restore stages.
- Four questions for the owner (section 5).

## 1. What the spec says, what it leaves unsaid, and what rollout has

### 1.1 Asset rollback

The spec says:

- `POST apis/assets/v1/assets/{assetId}/versions:rollback` (`Assets_RollbackAssetVersion`): BETA, API key or OAuth2, scope `asset:write`, 100 a minute. The body is `RollbackAssetVersionRequest`, one required string `assetVersion`, "The asset version path in the format of `assets/{assetId}/versions/{versionNumber}`", with `additionalProperties: false`. The answer is 200 with an `AssetVersion` (`path`, `createTime`, `creationContext`, `moderationResult`, `published`), directly: there is no operation to poll. 400, 403 and 404 ("Asset or Asset Version not found") answer `AssetsUploadApi.Status`.
- `GET apis/assets/v1/assets/{assetId}/versions/{versionNumber}` reads one version (600 a minute, `asset:read`). The list (`GET .../versions`) is what `assetVersion` already reads.
- The asset read's `revisionId`: "Revision ID of the asset. Equivalent to `versionNumber`. Every change of the asset automatically commits a new version." The update's description: "Updating content creates a new asset version and is supported for **Models** and **Places**."

The spec leaves unsaid:

- **U1.** Whether a rollback makes the old version current again (`revisionId` then reads the old number) or commits a new version holding the old content (a new number). `docs/14` §8 already notes the spec "does not say that the requested old revision number becomes current".
- **U2.** Which version the 200 answer's `path` names: the one asked for, or the one the rollback made.
- **U3.** Whether a version number can be used again after a rollback.
- **U4.** Whether a rollback also restores the old version's name, description or publication (`isPublished`), or changes `state`.
- **U5.** Whether the version rolled back to keeps its moderation result or is reviewed again.
- **U6.** Which asset types accept a rollback. Content updates are documented only for Models and Places.
- **U7.** Whether a Place rollback publishes (the README already says the document does not say).
- **U8.** What a rollback to the current version does, and what a version path of another asset does.

The two descriptions also disagree: "every change of the asset ... commits a new version" against "updating content creates a new asset version". The sandbox's image asset was renamed, archived and restored on 2026-12-01 (`docs/09`, first live writes, step 13) and listed one version on 2026-12-04 (`docs/09`, H1). That suggests, as an inference and not a probe, that a metadata change adds no row to the version list. Whether it moves `revisionId` was not recorded.

### 1.2 Config restore

The spec says:

- `POST apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/revisions/{revisionId}/restore` (`CreatorConfigsPublicApi_RestoreRevision`): BETA, key or cookie, scope `universe:write`, 10 a minute. **No request body.** The answer is 200 `DraftHashResponse` (`draftHash`). Summary: "Stages a revert to a previous revision." Description: "Attempts to restore configs to the provided revision. This will clear the staging and stage a revert commit. You must call publish for the revert to take effect."
- No call reads a past revision's whole config. The revision list gives deltas only: `changes` (each key's `before` and `after`, "Null if the key was added" and "Null if the key was deleted") and `conditionalRulesChanges` ("Minimal delta"). The list is one page of the newest `MaxPageSize`; `Skip` does not page (seen live; the overlay `config-revision-skip-does-not-page`).
- `PublishDraftRequest` and `DeleteDraftRequest` take a `draftHash` that makes the call conditional. The restore takes none, so nothing can make its clearing of the staging conditional.

The spec leaves unsaid:

- **V1.** Whether it stages the config as it was at that revision, or the inverse of that revision's changes ("a revert to a previous revision" against "a revert commit").
- **V2.** Whether the rules and their order are restored with the entries.
- **V3.** The shape of the staged draft: the whole config, as an overwrite's draft is, or only the entries that differ, as a `PATCH`'s is. `docs/13` records live that the two differ, and the draft checks depend on the shape.
- **V4.** Whether "clear the staging" deletes a pending draft whatever it holds. A person's unpublished Creator Hub edits are kept nowhere else.
- **V5.** Whether it is refused while an experiment runs (the overwrite is, live), and whether the refusal comes at the restore or at the publish.
- **V6.** What a restore of the newest revision does (perhaps `EmptyDraft` at the publish; not seen).
- **V7.** Whether `revisionId` is stable (already a doubt in `config-revision.yml`).

### 1.3 What rollout has today

- **The asset file record.** `asset.file` reads `main:/revisionId`, an identity grade, which counts as seamless (decision 26). State keeps for each file property `{ sha256, remoteId, lossy }` (`FileBinding`, `docs/06`). The plan uploads when the local hash differs from `sha256` ("the local file changed"), or when the hash is equal and the live identity differs from `remoteId` ("changed on Roblox since the last apply"). An upload's identity is the operation's `/response/revisionId` (`update.main.identity`). A later write to the same target brings `remoteId` up to date while the local file is unchanged (`Applier::refresh_identities`). An `unread` record (round 31) is taken as the item's own until an apply reads the identity (`Plan::records_identities`).
- **The config guard.** `Applier::guard_write` runs before every call of a kind with `blocked-by` whose JSON body carries `entries` at a pointer the property's `write` names: the overwrite, the `PATCH`, the create. It returns `Guarded::Clear` at once for a call whose body is not JSON, and for a target the blocked property does not write to. `docs/13` "The guard before every config write", "Not covered", relies on there being no other route: "A kind with `blocked-by` makes no write that carries its property by another route than a call whose target the property's `write` names". **A restore is such a route**: it changes the entries and the rules and carries none of them.
- **`rollout api call`** can make both calls today (decision 29), and neither is guarded. After a hand rollback, the next plan sees a new `revisionId` and uploads the project's file again ("changed on Roblox since the last apply"); the file record is not touched, so it stays true. After a hand restore and publish, the next plan offers the project's values again, through the guarded overwrite. But the hand restore itself is judged by nothing: it can delete a pending draft and roll back a kept winner, and once the winner's value is gone from the published config, round 55's rule ("a possible winner counts only where the live config holds its value at its key") no longer protects it.

## 2. Asset rollback

### 2.1 The four ways weighed

| | (a) A property in the project | (b) A rollback in place of an upload | (c) A command outside plan and apply | (d) Not built |
|---|---|---|---|---|
| How a person asks | `file: { version: 5 }`, or `rollbackTo: assets123Versions5` | Puts back a file rollout uploaded before (`git revert`); nothing new to write | `rollout asset rollback assets.logo assets123Versions5 --yes` | Reverts the file and lets `apply` upload it; or `rollout api call` by hand |
| Idempotent | Only with a new record of what the rollback made (U1). A version number differs per environment (decision 30), so every environment needs its own override | Yes: after the call the record holds the project's hash beside the revision Roblox reports, and the next plan sees no change | No: the next apply undoes it, since the record still holds the project's file | Yes, as an upload is |
| The next plan | No change, if the record is right | No change for `file`; one more row under the observed `assetVersions` | `file: ... (changed on Roblox since the last apply)`: the project's file goes back | After a hand rollback, as for (c) |
| What state must record | A record of a new kind: "the content is version v", in place of a hash | `earlier` entries and `uploadedAs` on the file record (2.3) | Nothing. It must not record the project's hash for content that is not the project's file | Nothing |
| The file record | Two ways to say one property (a path and a version) | Stays true: a version is taken to hold a hash only when rollout uploaded that hash and got that version back | Stays true only if it records nothing | Stays true |
| What cannot be undone | The content changes at once for every experience that uses the asset, as with an upload | The same as an upload | The same | Nothing new |
| What the spec leaves unsaid that it depends on | U1 to U8 | U1 to U6 and U8; the probe settles them first | U1, U2, U4 to U6 | Nothing |

**(a) is rejected.** The project names the content it wants by a file, which every environment can use; a version number is one environment's (decision 30: each environment uploads its own copy). A version in the project would be a second way to say one property's value, and the plan could check it only through a record of what the rollback made, which is (b)'s record without (b)'s portability. A project that pins a version also fights every later edit of the file.

**(c) is rejected.** It does nothing the project cannot do, and the next deploy undoes it. It needs a new command family with its own preview, lock and report; its only gain over `rollout api call` is that preview and a warning, which the guide can give in words.

**(d)** is safe and costs nothing: the file record and the plan already handle a hand rollback.

**(b)** is the only form that keeps every principle: the project stays the desired state, the plan shows the call before it is made, the identity read decides (decision 26, rule 4), and the record holds only facts rollout saw. Whether it is worth a second write path for `asset.file` depends on U5. If a version rolled back to is usable at once where an upload of the same bytes waits in review, (b) is the fast way back in an incident. If not, it saves one upload, which is not worth the code.

### 2.2 Recommendation

Probe first (2.5). Build (b) only if all five hold:

- **C1.** The rollback's answer names the revision that is current after it, or the asset's read straight after it does; and that revision serves the old version's content (U1, U2).
- **C2.** Version numbers are not used again (U3). If they can be, (b) needs the version's creation time in each record and compares it (2.3); if that does not tell them apart either, (d).
- **C3.** A rollback changes nothing the plan cannot show: the name, the description, `isPublished` and `state` read the same before and after (U4). The version read gives none of these, so the plan could not show such a change before apply makes it.
- **C4.** A benefit: a version that reads `Approved` is still `Approved` straight after the rollback, while an upload of the same bytes reads `Reviewing` (U5).
- **C5.** Refusals are clean: a version that does not exist, and a version path of another asset, are refused with a 4xx and change nothing (U8).

If any fails, (d), and the coverage table and `docs/14` §8 say which. U6 and U7 limit (b) to the types the probe covered; the limit is data (`earlier.types`, 2.3), so a later probe widens it with a definition change only.

### 2.3 The design of (b)

**Behaviour.**

- **When it is offered.** The plan would send the project's file (hash H) to an asset that exists, because the local file changed or because Roblox changed it since the last apply. State records that a version of this very asset was made from H: the current record (its `uploadedAs`), or an `earlier` entry whose `item` is the asset's ID. Never for a create, an `unread` record, a `lossy` record, or a type outside `earlier.types`.
- **Already there.** If the live `revisionId` is that version, nothing is sent: the record is brought up to date to H and that identity, as `Plan::records_identities` does for an `unread` record, and a note says so (`file: Roblox already serves version 5, which rollout uploaded from this file; it is recorded, and nothing is sent`). This is what happens after a hand rollback with `rollout api call` and a revert of the project's file, if U1's answer is "the old number is current".
- **Checked.** Otherwise the plan reads that version (`earlier.check`). The rollback is offered only if the read answers, the moderation is `Approved` (the value is data), and, if C2 fails, the creation time equals the recorded one. Anything else (a 404, a failure, a mistyped field, another moderation, another time) leaves the change an upload, as today, with a note that says why no rollback was offered. An upload is always correct, so a doubt never holds anything.
- **Shown.** One change, as today, saying which call makes it: `file: 7 → assets/logo.png  (the local file changed; rolled back to version 5 (assets/123/versions/5), which rollout uploaded from this file, instead of uploading it again)`. In `--json` the change has `via: { "target": "rollback", "version": "assets/123/versions/5" }`. `--detailed-exitcode` counts it as a change. A plan never makes both calls for one file.
- **Made.** In the order of the update targets: `restore`, `rollback`, `main`, `archive`. An archived asset is restored first, and a metadata change goes after the rollback. Just before the call the version is read again, as a guard of one call is (`docs/13` "A guard of one call"); a hold there counts as held (`N held`, exit 1, by rounds 51 and 58). The body is exactly `{"assetVersion": "assets/<asset ID>/versions/<n>"}`.
- **Recorded.** H, with the identity C1 found: taken out of the answer's `path` and confirmed by the asset's read, or, if the answer names the old version, from the read alone, with the check `Applier::confirm` already makes (an identity equal to the one before the call is `unconfirmed`, and nothing is recorded). A refusal (4xx) fails the item and records nothing; the next plan decides again (after a 404 its check fails, so it uploads). An outcome that is not known (a timeout, a 5xx) records nothing; the next plan sees a new identity and offers the rollback again, which makes the same content. The record the rollback displaces moves to `earlier`.

**State extension** (`docs/06`, "File bindings"; `FileBinding` in `rollout-state`):

```json
"files": {
  "file": {
    "sha256": "9f2c...", "remoteId": "8", "uploadedAs": "7",
    "earlier": [
      { "sha256": "41ab...", "item": "123", "uploadedAs": "5" }
    ]
  }
}
```

- **`uploadedAs`**: the identity the upload, the rollback or import's download recorded. `refresh_identities` moves `remoteId` after a metadata change and never `uploadedAs`, since a revision made by a metadata change may not be a version the list or the rollback knows (the disagreement in 1.1). A record without it (every record today) uses `remoteId`.
- **`earlier`**: rollout's own earlier records of this property for this asset, newest first, one per hash across the record and its entries, at most `earlier.keep`. An entry is added when a new record displaces one with a real identity; `unread` and `lossy` records are not kept. `item` ties an entry to one asset, so after `rollout state bind --force` to another asset the entries are not used. `time` (the version's `createTime`) is added to each entry only if C2 fails.
- **No format change.** Format 2 readers keep unknown members of a file record (`FileBinding.extra`). Rollout 0.7.0 keeps an entry as it is, or drops it when it writes a new record (`FileBinding::new`). An entry is a fact about a version, which does not go stale, so keeping it is never wrong, and dropping it only loses the offer. Lost state loses the entries, and the next change uploads, as today.

**Format extensions** (`docs/13`). All of them are data; no code names assets.

1. **"A file Roblox already has"**: a new key `earlier` on a `file` property.

   ```yaml
   file:
     type: file
     read: main:/revisionId
     write: [create:/fileContent, main:/fileContent]
     earlier:
       keep: 5
       target: rollback
       types: { property: type, is: [model] }          # the types the probe covered (U6, U7)
       check:
         op: GET apis/assets/v1/assets/{assetId}/versions/{versionNumber}
         params: { assetId: $id, versionNumber: $earlier }
         only-when: { at: /moderationResult/moderationState, is: Approved }
         time: /createTime                             # only if C2 fails
       text: "rolled back to {version}, which rollout uploaded from this file, instead of uploading it again"
       doubt: "Roblox's document does not say whether a rollback makes the old version current or commits a new one, ..."

   update:
     restore: { ... }
     rollback:
       op: POST apis/assets/v1/assets/{assetId}/versions:rollback
       params: { assetId: $id }
       body: json
       fixed:
         /assetVersion: { pattern: "assets/{assetId}/versions/{versionNumber}", with: { assetId: $id, versionNumber: $earlier } }
       identity: { at: /path, pattern: "assets/{assetId}/versions/{versionNumber}", take: versionNumber }
     main: { ... }
     archive: { ... }
   ```

   **Loading refuses** `earlier` on a property that is not a file; a `target` that is not an update target, is in the property's `write`, is `whole`, has a `mask`, `after-all` or `after-changes`, or that another property writes to; a `keep` outside 1 to 20; a `check.op` that is not a GET; `types` naming a property that is not an enum, or a value the enum lacks; a `text` that is empty or has a brace other than `{version}`. **The contract** checks the operations, `/assetVersion` against the rollback's request schema (`unknown-write-pointer`), the check's pointers against the version read's response (`unknown-pointer`), and `Approved` against the schema's enum.
2. **"A value made from a pattern"**: `{ pattern, with }` as a value in `fixed` and `params`. It composes a resource path from `$id` and `$earlier`. The placeholders in `pattern` must be exactly the keys of `with`. This is the composition half of `docs/14`'s "Resource-path extraction and composition" row; the pattern is the spec's own words (`RollbackAssetVersionRequest.assetVersion`), kept in the definition, not in code (rule 3).
3. **"A value taken out of a resource path"**: an `identity` (and, later, a create's `id`, which §10's product create needs) may be `{ at, pattern, take }`. The text at `at` must match the whole pattern, and the placeholder named `take` is the value. A text that does not match gives no identity (`unconfirmed`, nothing recorded), never a guess.
4. **`$earlier`** in "Parameter values": in `earlier.check.params` and in the `fixed` of the target `earlier.target` names, the identity of the version the plan chose.

`asset-version.yml` stays read-only. Its comment, the guide's "Rollback is not built", `docs/14` §8 and its order row 9, the README's assets rows, and a Proposed row in `docs/11` change with the build. `asset.file` keeps its mark `documented, in doubt` until the round trip in 2.5.

### 2.4 Tests (offline)

State (`rollout-state`):

- `earlier` and `uploadedAs` read and written back unchanged; a state without them reads as before; a damaged entry is ignored with a warning and written back as it was (rule 1).
- A new record that displaces one with a real identity pushes it to `earlier`, newest first, one per hash, at most `keep`; an `unread` or `lossy` record is not pushed; `refresh_identities` moves `remoteId` and not `uploadedAs`.
- A record written by 0.7.0's path (`FileBinding::new`) has no `earlier`, and nothing else in the state changes.

Loading and contract (`rollout-resources`, `cargo xtask contract`): each refusal in 2.3 at its location; the built-in `asset.yml` loads and passes the contract; a pattern whose placeholder `with` lacks is refused; a path that does not match the pattern gives no identity.

Plan (`rollout-engine`):

- A hash equal to an `earlier` entry, the version read `Approved`: one change, made by `rollback`, with the note and `via` in the JSON.
- The project's hash on the current record, and Roblox changed the file: a rollback to `uploadedAs`.
- The live identity is already the entry's: no call, the record brought up to date, the note.
- The version read answers 404, 5xx or 429, `Reviewing`, `Rejected`, a mistyped field, or (if C2 fails) another time: an upload, with the note.
- An entry of another asset, a type outside `types`, an `unread` record, a `lossy` record, a create: an upload.
- No plan ever has both calls for one file property.

Apply:

- The body is exactly `{"assetVersion": "assets/123/versions/5"}`: no form, no file part.
- The identity is taken from the answer's `path`, confirmed by the read and recorded with H; the old record moves to `earlier`.
- An answer with no `path`, a path of another asset, or a read that shows the identity from before the call: `unconfirmed`, nothing recorded.
- A 404 or 400: the item fails, nothing is recorded, nothing is uploaded in the same run; the next plan (a fixture) uploads.
- A timeout: nothing recorded; the next plan offers the rollback again.
- The version read just before the call answers 404: held, `N held`, exit 1.
- An archived asset: restore, then rollback, then the metadata `PATCH`, whose identity is brought up to date.

### 2.5 Live checks on the sandbox

Before anything is built, by the director (question Q2 says which asset). Each step reads, writes once, then reads.

- **P1.** Upload a first file, then update with a second, so the asset has two content versions. Record each operation's `/response/revisionId` and `revisionCreateTime`, the version list (its order and numbers), and each version's moderation.
- **P2.** Roll back to the first version. Record the 200 answer's `path`, `createTime`, `published` and moderation; then the asset's `revisionId`, `revisionCreateTime`, `isPublished`, `state`, name and description; then the version list. (U1, U2, U4; C1, C3.)
- **P3.** Download the current content and the first version's content through asset delivery and compare their hashes. (C1.)
- **P4.** Update with a third file and record its number. (U3, C2.)
- **P5.** Rename the asset (metadata only); record `revisionId` and the version list. (The disagreement in 1.1; `uploadedAs`.)
- **P6.** Roll back to the version that is current; to a version number that does not exist; with a version path of another asset. (U8, C5.)
- **P7.** The first version's moderation before P2 and the current revision's straight after it; then an upload of the first file's bytes again, read straight after. (U5, C4.)
- **P8.** If the probe asset is an image: whether P1's update is accepted at all. (U6.)

Each result goes in `docs/09`, and anything the document gets wrong becomes a patch file under `overlays/` with its reason (for example, if the answer names the old version while the asset reads a new one).

After (b) is built: one round trip through the binary (a file changed and applied, then reverted and applied, expecting the rollback, then a plan with no changes). Only then may `asset.file` be marked `verified` (rule 7).

### 2.6 Not covered

- If C1 holds only through the read (the answer names the old version), an upload a person makes between the rollback and that read is recorded as H. `Applier::confirm` has the same window today for files whose call gives no identity. An answer that names the new revision closes it.
- A past version rollout did not upload (made in Studio or the Creator Hub) is never rolled back to: rollout has no hash for it, and Roblox serves re-encoded bytes (`docs/09`, W2), so a download's hash says nothing about the project's file.

## 3. Config restore

### 3.1 The four ways weighed

| | (a) A property in the project | (b) A restore in place of an overwrite | (c) A command outside plan and apply | (d) Not built |
|---|---|---|---|---|
| How a person asks | `restore: inExperienceConfig41` beside `entries` | Nothing: the plan picks a restore when the project equals a past revision | `rollout config restore configs.InExperienceConfig inExperienceConfig41 --yes` | Reverts `rollout.yml` and runs `rollout apply`; the guide shows how to read a revision's `changes` |
| Idempotent | No. The plan cannot read what revision 41 held (no call reads a past revision), so it cannot tell whether the config already equals it. With a "done" mark in state it runs once, and then the project's `entries` overwrite it, or it fights every later publish, a completion's winner among them | Only if rollout rebuilds revision 41 from deltas: at most one page of revisions, a `null` that means both "absent" and "null", rules as "minimal" deltas (V1, V2) | No: the next apply overwrites it with the project's values unless the project changes too | Yes, as the overwrite is |
| What the plan shows before apply | It cannot show what will be published | The same | It cannot show it before staging, and staging clears the draft (V4) before the person agrees | The whole change, from the project |
| What state must record | A "done" mark for each restore | Nothing new | Nothing | Nothing |
| The guard | Not applied: the call carries no entries, so `guard_write` returns `Clear`. The guard would have to judge the staged draft instead | The same | The same | Unchanged, and one rule added (3.2) |
| What cannot be undone | It clears a pending draft with no hash to make that conditional (a person's unpublished edits, kept nowhere); it publishes to every server at once (`Immediate`); it rolls back the whole repository, including what the project does not manage (the rules of a config managed for its entries, the entries of one managed for its rules), what others published since, and a kept winner | The same, for nothing: the overwrite publishes the same values and keeps what the project does not manage | The same | Nothing new |
| What the spec leaves unsaid that it depends on | V1 to V7 | V1 to V7 | V1 to V6 | Nothing |

**(a) is rejected.** It puts a second source of truth for one repository in the project, which the plan cannot read, and it fights later publishes, a completion's winner among them.

**(b) is rejected.** The published result is the overwrite's, so there is nothing to gain. It adds a write route that carries no body, clears the staging without a condition, and restores what the project does not manage. The guard's rules on carried values (rounds 48 to 57) exist so that an overwrite keeps what the project does not manage and what changed on Roblox since the read; a restore keeps none of it.

**(c) is not recommended.** Its one gain is time: a person restores without a pull request. But the next deploy undoes it unless the project is reverted too, and the reverted project, applied, does the same through the guarded overwrite, with the plan shown first. It shares (a)'s problems: it stages before the person agrees, the clearing has no hash, it restores what others published, and the guard has no body to judge. The Creator Hub has its own restore for an emergency outside rollout.

### 3.2 Recommendation: (d), with one guard rule

Do not build restore. Write down why, and close the door the format leaves open.

- **The coverage table and the guide.** The README's configs row and the guide's "Restore and reset are not built" (`docs/guide/project-file.md`) say: the project is the config's desired state, so the way back to an earlier revision is to revert `rollout.yml` and apply, which publishes through the guarded overwrite. Roblox's restore stages a revision that no call can read first, clears any pending draft with nothing to make that conditional, and restores the rules, entries and winners the project does not manage. It can be called with `rollout api call`, which the guard does not see: a restore by hand can delete a pending draft and roll back a kept winner, needs a publish after it, and the next plan offers the project's values again. The guide shows the read that helps a person write the revert: `rollout api call "GET apis/creator-configs-public-api/v1/configs/universes/{universeId}/repositories/{repository}/revisions" -p universeId=<universe> -p repository=InExperienceConfig -p MaxPageSize=5`, whose `changes` give each key before and after.
- **`docs/14`.** §21 and order row 10 say restore is not built, and why; the "Explicit actions and state/ownership guards" row no longer lists §21 restore. A Proposed row in `docs/11` records it when the director adopts it.
- **A guard rule: "A kind whose writes the guard sees"** (a new passage in `docs/13`, under "The guard before every config write"). Today a project patch (a `resources` merge patch, `docs/03`) can add an update target to `config` that the guard never sees: a `body: none` target, or any target that `entries` does not write to; `guard_write` returns `Clear` for both. Loading refuses, for a kind with `blocked-by`, an update target that `blocked-by.property` does not write to, and a `remove` that is a call. The built-in `config` passes: its targets are `overwrite` and `patch`, both written by `entries`, and it has `remove: none`. The contract reports `bad-blocked-by` for a definition built another way. This turns the "Not covered" sentence into a rule that is checked. `then` calls are left as they are: the publish and the reset carry no entries and act on the draft the guarded call made. A patch that changes a `then` call's operation is written down as not covered.

### 3.3 If the owner wants (c) anyway

So that the cost is visible. A `rollout config restore <address> <revision label>` would, under the state lock:

1. Read the draft, and go on only if it answers 404 or is the whole published config (the `blocked-by.draft` rule); else stop. The window between this read and the restore stays open, since the restore takes no hash (V4).
2. Survey the experiments, and stop while one runs on the repository (V5 is not known).
3. Call the restore, then read the staged draft.
4. Judge the draft as a whole body, with the rules of `blocked::guard_entries` and `blocked::body_differs_from_read`: a kept winner's key, a running experiment's key, and the empty-read rules. A hold resets the draft with the restore's hash (`DELETE .../draft`, as `nothing-to-publish.reset` does) and stops.
5. Show the draft against the published config, and ask (`--yes`).
6. Publish with the restore's `draftHash`; treat `EmptyDraft` as today; reset after a refusal.
7. Say that the project still asks for its own values and that the next apply publishes them again.

It needs probes R1 to R6 (3.5), a new command, the guard made to judge a staged draft as well as a body, and tests of its own. A flag that lets a person roll back a kept winner on purpose is a further owner decision (Q3, option iii).

### 3.4 Tests for (d)

- Loading: a project patch that adds `update.restore` with `body: none` to `config` is refused at `update.restore`, with a message that names the guard; so is a target `entries` does not write to, and a `remove` that is a call; the built-in `config.yml` loads.
- The contract reports `bad-blocked-by` for the same on a definition built another way.
- A definition test: no update target, `then` call or reset of `config` uses the restore operation.
- If the reference or the coverage text for `configs` is generated, its check (`cargo xtask reference`, `cargo xtask coverage`) passes with the new words.

### 3.5 Live checks

None for (d). For (c), on the sandbox's `InExperienceConfig`:

- **R1.** Restore an older revision with no draft; read the draft (its shape and rules: V1 to V3); publish; read the published config and the new revision's message.
- **R2.** Restore with a pending draft, and read the draft after (V4).
- **R3.** Restore while an experiment runs (V5).
- **R4.** Restore the newest revision, then publish (V6).
- **R5.** Restore a revision ID of another repository.
- **R6.** Publish with the restore's `draftHash`.

### 3.6 Not covered

- An explicit draft reset is not proposed either. Round 54's limit stays: a refused overwrite's empty draft blocks a later `PATCH` while an experiment runs until someone deletes it, and the hold's message names the way out.
- `rollout api call` stays unguarded (decision 29); Q4 asks whether it should at least say so.

## 4. Order and cost

- **Assets.** The probe (P1 to P8) is one sitting for the director. If it passes, (b) is one worker's round: two value forms, one key on a file property, two state fields, the plan and apply branches, and the tests in 2.4. If it fails, (d) is a change of documents only.
- **Configs.** (d) is a change of documents, one loading rule, and its tests.

## 5. Questions for the owner

- **Q1.** When a project goes back to an asset file that rollout uploaded before, should rollout roll the asset back to the version it made from that file, instead of uploading the file again? (i) Yes, if the probe shows a version rolled back to is usable at once (no new review) and nothing else changes (recommended); (ii) No: always upload, and a rollback stays something a person does with `rollout api call`.
- **Q2.** The probe needs an asset with two content versions, and writes to it. (i) Reuse the sandbox's archived image: restore it, update its file, roll it back, archive it again. The document supports content updates only for Models and Places, so Roblox may refuse the update, which ends the probe. (ii) Upload a new Model asset for the probe. It belongs to the account, not to the sandbox experience, and can only be archived, never deleted; decision 24 allows writes to "that experience only". (iii) No probe, and asset rollback is not built.
- **Q3.** Should rollout restore a config revision at all? (i) No: revert the project and apply (recommended). (ii) A command that does it under the guard (3.3), which the next apply undoes unless the project changes too. (iii) As (ii), with a flag that lets a person roll back a winner an experiment rolled out, on purpose.
- **Q4.** `rollout api call` makes any call without the guard (decision 29). Should it say so when the operation is one a guarded kind writes (a config's restore, overwrite, `PATCH` or publish)? (i) A warning line, and the call is still made; (ii) nothing, as today. Refusing the call would change decision 29, so it is not offered.

## Sources read

`AGENTS.md`; `docs/README.md`; `docs/05-resources.md`; `docs/06-state.md` (file bindings, `unread`); `docs/07-project-and-cli.md` (commands); `docs/03-spec-and-overlays.md` (resource patches); `docs/11-decisions.md` (decisions 23 to 33, the `assetVersion` and `configRevision` rows, the rows of rounds 46 to 58); `docs/13-resource-definitions.md` ("Top-level keys", "Sources", "Parameter values", "Targets", "A property's `write`", "A kind that is only observed", "Files", "A write that waits for the item's state", "A guard of one call", "A write that is refused while another item runs", "A winner a completion rolled out", "A winner that cannot be judged", "The guard before every config write" with its "Not covered", "A carried value that reads empty", "A change held at apply fails the run", "A publish with nothing to publish"); `docs/14-remaining-resources.md` (§7, §8, §9, §21, "Format extensions wanted", "Suggested order"); `docs/09-verification.md` (first live writes step 13, W2, H1 and H2, the revision probe); `docs/guide/project-file.md` (asset and config history); `README.md` (assets and configs rows); `resources/asset.yml`, `asset-version.yml`, `config.yml`, `config-revision.yml`; `overlays/README.md`, `config-revision-skip-does-not-page.yml`, `asset-create-required.yml`; `spec/openapi.json` (the rollback, version, list, restore, revisions, publish and draft operations and their schemas); `crates/rollout-engine/src/apply.rs` (`guard_write`, `refresh_identities`, `finish_files`, `bind_file`), `crates/rollout-engine/src/plan.rs` (`check_file` and the file comparison), `crates/rollout-state/src/format.rs` (`FileBinding`, `bind_file`), `crates/rollout-state/src/bind.rs`.
