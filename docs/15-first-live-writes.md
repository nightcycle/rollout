# The first live writes

**Run on 2026-12-01**, with the owner's go-ahead: steps 1 to 19. What happened at each is in [09-verification.md](09-verification.md), under "First live writes on 2026-12-01". Step 20 was run at 17:08 the same day and step 21 at 17:57, once the owner had named an account and a plugin: all 21 steps have been run. The owner has also decided that rollout stays away from undocumented calls, so the question in the last paragraph of "The steps, in order" is answered: they will not be tried. The rest of this page is the plan as it was agreed, kept for the record.

When this was written, nothing rollout writes had been run against Roblox. Every write is built and passes its tests against a simulated Roblox, and every written field exists in Roblox's published document, but that is not the same as working. This page says exactly what the director will do in the sandbox experience once the project owner allows it, so the owner can see what they are agreeing to.

## What is being asked

Permission to write to **one experience**: the sandbox named by `ROLLOUT_TEST_UNIVERSE_ID` in `.env`, and its place. Nothing else is touched.

- **No Robux is spent.** The only steps that could cost Robux are creating a badge and uploading an asset. Both are sent with an expected cost of 0, so Roblox refuses them if they would cost anything.
- **Every step is one `rollout` command**, run through the real binary, so what is tested is what a user would run.
- **After every step** `rollout plan` must report no changes, and the result is recorded in `docs/09-verification.md`. A step that fails stops the run until the cause is understood.

## The steps, in order

| # | What is run | What it changes in the sandbox | How it is undone | What it proves |
|---|---|---|---|---|
| 1 | A scratch project with `state: datastore`, then `rollout state push` | Creates a data store named `rollout` with a `state` entry and a `lock` entry | The entries are deleted afterwards | Conditional writes, the lock, history and rollback of state kept in Roblox, which has never run |
| 2 | `rollout apply` changing one experience setting written with the API key (the `vr` device flag), then changing it back | The flag, twice | The second apply | The Cloud v2 update, its field mask, and that a write is confirmed by reading back |
| 3 | The same with a social link's title and address, then with only the title changed | The link | Applying the original values | Whether Roblox clears a sibling field under a mask, which the document does not say |
| 4 | The same with one setting written with the cookie (genre) | The genre, twice | The second apply | The legacy update, the cookie's CSRF handshake on a write, and the names the legacy endpoint expects |
| 5 | A place setting through the key (maximum players) and one through the cookie (allow copying), each changed and changed back | Those two settings, twice each | The second apply | Both place updates |
| 6 | `rollout apply --publish` with the place file that import downloaded, unchanged | A new version of the place with the same content | Not undone; the content is identical | Publishing, and that the version it returns is the one read back afterwards |
| 7 | A pass: created with a name, price and icon; its price changed; then removed from the project | One pass, left off sale. Roblox cannot delete a pass | Not undone | Create, the multipart form, the icon upload and its identity, update, and removal |
| 8 | A developer product, the same | One product, left off sale | Not undone | The same for products |
| 9 | A badge, with `--allow-purchases` and an expected cost of 0 | One badge, left disabled. If the free daily quota is used up, Roblox refuses and nothing is created | Not undone | Badge create, the two different icon fields, update, and the purchase guard |
| 10 | A notification string: created, changed, removed | One string, then archived | The removal | Body fields filled from an ID, and removal by a call |
| 11 | An event: created, changed, removed | One event, then deleted for good | The removal | The event writes, including the list fields |
| 12 | A matchmaking player attribute and a scoring configuration: created, changed, removed | One of each, then deleted | The removal | Whether an update that names only some nested fields keeps the others, which the document does not say |
| 13 | An asset: one small image uploaded with an expected cost of 0, renamed, archived | One image in the test account's inventory, left archived. Roblox cannot delete an asset | Not undone | Waiting for an upload, the JSON document in the form, a new version, archive and restore |
| 14 | A config: one entry written to the in-experience repository and published, then removed | One published config revision, then another without the entry | The second publish | The draft, the follow-up publish and its hash |
| 15 | `rollout check`, with one of each kind now present | Nothing: it only reads | | Which fields each kind's read leaves out when unset, so they can be marked |

Steps 16 to 18 need the `universe.localization:read` scope on the key, which it lacks today:

| # | What is run | What it changes in the sandbox | How it is undone | What it proves |
|---|---|---|---|---|
| 16 | The experience's icon uploaded through the per-language call, for the source language | The sandbox's icon, if Roblox accepts it. **The document says it will refuse** (error 26) | Not undone | Whether the document is right. If it is, rollout has no documented way to upload the source language's icon |
| 17 | Two thumbnails uploaded, reordered, one replaced, both removed, through the per-language calls for the source language. **The document says each will be refused** (errors 26 and 23). If so: one thumbnail uploaded through the documented upload that takes no language (`POST publish/v1/games/{gameId}/thumbnail/image`, cookie only) | Thumbnails, then none; or, by the second route, one thumbnail that rollout cannot yet remove | The removal, or by hand | Which call the source language's thumbnails go through, what ID the upload returns, and whether a thumbnail's ID is an asset ID |
| 18 | A supported language added; the experience's name and description translated into it, changed, then blanked; the language removed | One language and its translation, then neither | The removal | A request body that is a list, a failure reported inside a success, whether a language with nothing translated has a row, whether Roblox accepts an empty name, and whether removing a language deletes its translations |

Steps 19 to 21 cover the kinds added last. Two of them need something from the owner first:

| # | What is run | What it changes in the sandbox | How it is undone | What it proves |
|---|---|---|---|---|
| 19 | A custom analytics dashboard: created with a small document, renamed, pinned, its document changed, then removed | One dashboard, then deleted. Deletion is soft, and the spec gives no way to restore one | The removal | A fresh etag quoted in each write, the publish, and which fields this API leaves out when they are unset |
| 20 | A user granted the translator role, then revoked. **The owner names the user**: a second account, since the spec does not say whether an owner can be their own translator | One translator, then none | The removal | A numeric label sent as a number, and the list confirming a create that returns nothing |
| 21 | A plugin's description changed and changed back. **Only if the owner names a plugin** the test account owns; rollout does not create one | The description, twice | The second apply | The cookie-only update, and reading a plugin from the batch read by its ID |

If the document is right about steps 16 and 17, ordering and deleting the source language's thumbnails, and uploading its icon, have no call in Roblox's document. Mantle used three that are not in it (`docs/09-verification.md` lists them). Trying those is a separate question for the owner: they are undocumented, and rollout would label them so.

## What is left behind

One pass and one product off sale, one disabled badge, one archived image, a new place version with unchanged content, one deleted dashboard, and possibly a new icon. Everything else is removed or put back.

As it turned out: no dashboard was created and the icon was not changed, both refused. Two things are left that the plan did not foresee: **one thumbnail** on the sandbox's page, uploaded by the second route of step 17, which no documented call can delete for the source language (it can be deleted in Creator Hub); and **a Twitch link** on the sandbox, which rollout could not unset until a fix made the same day.

## What is not done

- Nothing is written to any experience but the sandbox.
- No price above 0 is ever sent, so nothing is bought.
- A secret is not created: rollout cannot encrypt a secret's value yet. (It can since the afternoon of 2026-12-01; a secret's round trip is recorded in `docs/09-verification.md` when it is run.)
- Nothing is pushed to GitHub. That is a separate question for the owner.

## Afterwards

Each property that came through a full round trip has its mark in the definitions changed to `verified`, the README table is regenerated, and whatever the live API contradicted is fixed, with a patch file where the published document was wrong. If state in a data store works, the warning on `state: datastore` is removed and the default is reconsidered. (Done the same day: the data store is the default, and the warning is gone.)

## Ad campaigns: the live check, when the owner allows it

Ad campaigns were built on 2026-12-01 and have never run against Roblox. A campaign spends real money, so each step below says what it spends, and nothing past step 2 is run without the owner's go-ahead for that step, with the amount named.

**Deferred.** On 2026-12-02 the owner kept live checks to the sandbox for now (decision 32). None of these steps is run until the owner asks for it.

**Before anything:** the test account needs an ad account in Ads Manager (without one every call answers `No ad account is associated with this user`), a way to pay (ad credit of at least the minimum daily budget, or a verified card), a user-owned API key with `ad.campaign:read` and `ad.campaign:write` (Roblox does not offer those on a group-owned key), and an image asset the account may use.

| # | What is run | What it spends | What it proves |
|---|---|---|---|
| 1 | Reads: the campaign options for the sandbox, its campaigns and creatives; `rollout plan` and `rollout import` with empty ad sections | Nothing | The reads, and that an account with no campaigns plans clean |
| 2 | Roblox's validation call (`campaigns:validate`) with the body `rollout plan --json` shows for a campaign | Nothing: Roblox documents it as creating nothing | The body, and the idempotency key's format |
| 3 | A creative registered under `adCreatives`, then removed (archived), then registered again | Nothing | Register, archive, and that registering again unarchives |
| 4 | One campaign, with a start at least a day ahead, a one-day duration and the minimum budget, by `rollout apply --allow-spending` | Nothing before its start, by Roblox's document; that is itself one of the things checked | The create, the key (the same body resent within a day is the same campaign), and a clean plan after |
| 5 | Changes before the start: its name, a creative added, its schedule, paused and active, its budget raised and cut | Nothing before the start | The updates, the guard on spending (budget changes need the flag, and so do a start moved earlier, a longer run and a creative added: each is held without it, and the plan says so under `spends money:`) and the schedule doubt |
| 6 | The campaign removed from the project, which cancels it | Nothing; it is permanent | Cancellation, and that a cancelled campaign refuses edits |
| 7 | Only if the owner wants it: a campaign that runs | Up to one day's budget, then cancelled | A budget cut applied at midnight (the `scheduled` read), and resuming a paused campaign |

Each property that comes through a round trip has its mark changed to `verified`, as for the first live writes.
