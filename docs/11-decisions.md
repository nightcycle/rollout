# Decisions

## Decided

Stated by the project owner on 2026-11-30.

| # | Decision |
|---|---|
| 1 | rollout is inspired by Mantle. |
| 2 | The API translation layer must be forgiving. Mantle broke whenever Roblox changed a response's formatting. |
| 3 | The workflow must allow patching within a project. |
| 4 | State is stored in a Roblox data store, not with a third party. |
| 5 | The goal is full coverage of the APIs at <https://create.roblox.com/docs/cloud>. |
| 6 | Changes to that documentation should open an issue about the desync. |
| 7 | "If we can't read it seamlessly, we don't write it seamlessly." |
| 8 | Using a `.ROBLOSECURITY` cookie is acceptable, and anything that needs one must be clearly marked in the documentation. |
| 9 | Downloads that are not byte-perfect are still worth supporting, because populating a new project does not need exact equality. |
| 10 | The README tracks every property rollout attempts to cover, with import, read and write marks (✅, 🍪, ❌), including things the API cannot do but people will ask for. |
| 11 | The build plan lives as a set of Markdown files in `docs/`. |
| 12 | Claude's share of the build runs on Claude Opus 5.5. |
| 13 | Codex and Antigravity (`agy`) join the build partway through. See [12-build-agents.md](12-build-agents.md). |
| 14 | Claude may query Codex and Antigravity from the terminal when it has a question. |
| 15 | The build uses a director: Claude Opus directs and reviews, and implementation is split roughly half to Claude Sonnet and half to Codex and Antigravity. Decided 2026-12-01; it replaces the milestone-by-milestone split first written in [12-build-agents.md](12-build-agents.md). |
| 16 | Everything is unit tested. |
| 17 | Live checks use credentials the project owner supplies locally in `.env`: an Open Cloud API key with every permission, and a `.ROBLOSECURITY` cookie. The director asks for them when they are first needed. |
| 23 | rollout uses only the calls in Roblox's published API document. Asked on 2026-12-01 whether to try the three undocumented calls Mantle used for the source language's icon and thumbnails, the owner said: "Let's stay back from anything undocumented as that will likely change / break without warning." Where the documented calls cannot do something, rollout reads and imports it and does not write it. This answers open question 2 as well. |
| 24 | Writing to the sandbox experience is allowed for live checks ("yes, write to the sandbox", 2026-12-01): that experience only, nothing that costs Robux, one step at a time with the plan read first. |
| 25 | A cryptography dependency may be added, to seal a secret's value (2026-12-01). |
| 26 | Changed icons and asset files are uploaded by `apply`: an identity read counts as seamless for them. A place file is published only with `--publish`. Built to the director's recommendation and run live; confirmed by the owner on 2026-12-01 ("your four choices seem fine"). Answers open question 1. |
| 27 | The cookie comes only from the `ROBLOSECURITY` variable or `.env`, never from a Roblox Studio login. Confirmed by the owner on 2026-12-01. Answers open question 4. |
| 28 | A pass or product removed from the project is taken off sale, a badge is disabled, and each is dropped from state; nothing is renamed. Confirmed by the owner on 2026-12-01. Answers open question 5. |
| 29 | The README's table covers experience infrastructure; every operation in the document stays callable with `rollout api`. Confirmed by the owner on 2026-12-01. Answers open question 6. |
| 30 | Assets are uploaded per environment: each environment's project uploads its own copy and records it in its own state, though Roblox would let one upload serve two experiences. The owner, 2026-12-01: "why wouldn't we want to upload per universe". Answers open question 7. |
| 31 | Ad campaigns are to be managed like other infrastructure: a project can start a campaign from a pull request. The owner, 2026-12-01: "why are ad campaigns being excluded? I could imagine wanting to start one of those with a pr". They are taken out of the question about data that changes while a game runs (open question 8). |
| 32 | Live checks stay on the sandbox experience for now. A kind that needs more than the sandbox and the owner's two credentials to be tried live (an ad account, a group, a listing on the Creator Store) is built and tested offline, left without a live round trip, and marked as such. The owner, 2026-12-02: "just sandbox for now, we can do more testing in the future if we want". |
| 33 | rollout does not manage data that changes while a game runs. Data store entries, ordered data stores and messages sent through the messaging service are not built; values a running game should read belong in configs (the `config` kind), which rollout manages. The owner, 2026-12-02: "actually, we handle configurations right? no need to do datastores / messaging service". Memory stores and bans were not named: nothing is scheduled for them, and each stays callable with `rollout api`, as recommended. Answers open question 8. |

## Proposed

Choices made while writing this plan. None has been confirmed. Each is small enough to change before its milestone.

These five were made by the director on 2026-12-01 for a secret's value, after the project owner approved a cryptography dependency.

| # | Decision |
|---|---|
| 18 | A secret's value never appears in `rollout.yml`. The project names an environment variable (`value: { env: DISCORD_WEBHOOK }`); a literal there is an error at its location, before anything is read. |
| 19 | A secret's value is sent when the secret is created, afterwards when asked, and with a change that Roblox will not take without it: `rollout plan` and `rollout apply` take `--rewrite <address>.<property>` (repeatable), such as `--rewrite secrets.DISCORD.value`, and a change of a secret's domain carries the value again (seen live: `Secret content required`). rollout cannot read a secret back, so otherwise an existing secret's value is never sent and never shown as a change. |
| 20 | No fingerprint of a secret's value is kept. State may live in a data store the experience's own scripts can read, and a hash of a short secret can be guessed offline, so state holds nothing derived from the value, and rollout does not try to detect a changed value. |
| 21 | A secret is named by the project: its ID is the label in `rollout.yml`, verbatim (`id: label`). |
| 22 | The cryptography dependency is `crypto_box` 0.9 with its `seal` feature (LibSodium's sealed box), and `base64` 0.22 made direct. Nothing else was added: not `zeroize`, not `rand`. |

| Choice | Where | Why |
|---|---|---|
| One Cargo workspace of several crates | [02](02-architecture.md) | The repository holds a single Rust package today. Splitting it keeps the client free of any knowledge of resources. |
| The spec is loaded as data at run time, with no generated Rust types | [03](03-spec-and-overlays.md) | It is the only approach that satisfies forgiveness, patching and full coverage together. |
| Overlays use JSON Merge Patch written as YAML | [03](03-spec-and-overlays.md) | No JSONPath engine, and a patch reads like its target. |
| Operation IDs are synthesized from method, service and path | [03](03-spec-and-overlays.md) | Only 270 of 1,029 operations have an `operationId`. |
| Prefer the API key. Send the cookie to a cookie-only operation, and to a read the key was refused for (a 401 or a 403) when the operation accepts the cookie and the project is not `key-only`; never to a write that way. See "Changed" below | [04](04-api-client.md) | Limits how far the more dangerous credential travels, and still reads what the key has no scope for. |
| Three read grades: full, identity, none | [05](05-resources.md) | Files return an ID, not content. Two grades would force them into the wrong one. |
| State holds only labels and file bindings | [06](06-state.md) | Live values come from Roblox, so state can be rebuilt by import. |
| One state entry per experience, in a data store named `rollout` | [06](06-state.md) | Each environment is its own experience. |
| Project file is `rollout.yml` | [07](07-project-and-cli.md) | Familiar to Mantle users. See the open question below. |
| `plan` and `apply` replace Mantle's `diff` and `deploy`; no `destroy` | [07](07-project-and-cli.md) | The plan compares against live values, and Roblox cannot delete most resources. |
| The watcher polls hourly | [08](08-spec-watcher.md) | A repository cannot subscribe to another's pushes. |
| Marks carry a verification level: documented, probed or verified | [09](09-verification.md) | The document is wrong often enough that an untested mark should look different. |
| Reads ship before writes for every resource | [10](10-roadmap.md) | Decision 7 applied to the schedule. |
| No pass-through `extra` fields; a field rollout does not know is added as a property in a project patch | [05](05-resources.md) | A field written without being read cannot be compared or confirmed, against decision 7. A patch adds the property with its read, and needs no release either. |
| The plan reads the live identity of every file it may upload, also when the local file's hash already shows a change | [13](13-resource-definitions.md) | An upload can then be confirmed only against what Roblox had just before it. The price is a read the plan could otherwise skip. |
| An order that would name an item with no evidence that it exists is skipped whole | [13](13-resource-definitions.md) | Sending the rest would write an order the project did not ask for. |
| State records the creates an apply has started, before it makes them | [06](06-state.md) | A run cut off between a create and the save of its ID would otherwise create the item again, and most of Roblox's items cannot be deleted. The price is one more save in each apply that creates something. |
| A field missing from a response is unknown, not unset, unless its definition says Roblox omits it when unset | [13](13-resource-definitions.md) | Decision 7 again. A renamed field would otherwise read as "not set", and rollout would write the property on every apply without ever being able to confirm it. The cost is one line in a definition for each field Roblox really does omit. |
| A write Roblox was seen to refuse is taken out of the built-in definition, so the plan does not offer it and the README shows it as not writable; a project can put it back with a patch file | [13](13-resource-definitions.md) | Seen live on 2026-12-01 for the source language: the icon upload and a thumbnail's upload, alt text, order and delete. Offering them made every apply fail on writes that were known to fail. |
| With no `state` key the data store is used. A project that has state in `.rollout/state/<env>/` and none in its data store is stopped, with instructions, and not switched. `rollout init` writes the key explicitly | [06](06-state.md) | Decision 4, and the backend ran live on 2026-12-01: more than a hundred saves, applies started at the same moment, a dead run's lock, a rollback and a restore. A project made when local state was the default would otherwise find an empty data store on its first run and plan to create everything again, and most of what Roblox creates cannot be deleted. Choosing is cheap: `state: local` keeps the state where it is, and `rollout state push` moves it. A file that is written again keeps what it said, so `state: local` is never lost as if it were the default. |
| One lock for every run that writes state: `apply`, `import`, and the `state` commands that change it. `import` looks at the lock before it reads Roblox and takes it for its save | [06](06-state.md) | The eighth review found that `import` saved without it: its conditional save could not overwrite a save it had not seen, but it could make a running apply's next save fail. |
| A lock counts as expired, for another run, only 60 seconds after its expiry: one constant, used for a takeover, a plan's look at the lock and `state unlock` without `--force` | [06](06-state.md) | Two machines judge one lease by their own clocks. Without a grace, a run whose clock is ahead can take over or plan while the holder is still sending. |
| A plan that saw the lock expired is carried out only over that same record: the same owner and expiry, taken over as it was | [06](06-state.md) | If the record changed in between, the run that held it may have written after the plan read Roblox. |
| A renewal of the lock that returns after the lease it renews has ended is a lost lock: nothing more is sent or saved, and the record is released. A renewal, and a save of state, is not sent or retried past the lease | [06](06-state.md) | The eighth review reproduced a run that went on writing after such a renewal, under a plan another run had made in the gap. |
| A paged list ends at a missing cursor, or at a cursor that comes back with nothing new after the list has passed through an empty page since that cursor was first followed. Anything else that repeats is a loop, and the list fails | [13](13-resource-definitions.md) | The end Roblox's list of secrets was seen to have. A server that ignores the cursor and returns the first page again has no empty page on the way round, and calling its list whole would hide the items on the pages it never gave. |
| Spending money has a guard of its own: a create marked `spends-money`, or any call that carries a property marked `money`, is skipped unless `rollout apply` is given `--allow-spending`, a flag apart from `--allow-purchases`. For a campaign it holds whatever starts one or makes it spend more or sooner: the budget, the automatic reload, the start and the length of the schedule and the creatives (each `money: true`, whichever way it goes), and a resume (`money: [active]`); only the name, the video setting, a pause and a removal need no flag. The names in a `money` list are checked when a definition is loaded, patch files applied, and a pause is a call of its own, written first | [13](13-resource-definitions.md) | Decision 31: a project can start an ad campaign from a pull request, and a campaign spends real money (a card, an invoice or ad credit), not Robux. The guard on Robux says "Robux" and means a price; folding the two into one flag would let a job that may buy a badge also start a campaign. A CI job passes `--allow-spending` itself, and only from the branch that deploys production. The price is a second flag to remember, and the plan says what would be committed so that nobody has to. The eleventh reading found the first version incomplete: a start moved earlier, a run made endless (`durationInDays: 0`) and a creative added (an ad each) started or enlarged a campaign without the flag; a patch file's `money: [ACTIVE]` switched the guard on a resume off, since only the contract check, which `plan` and `apply` do not run, looked at the names; and a pause shared its call with the name, the schedule and the creatives, so Roblox refusing any of them refused the pause. Rollout holds each change whichever way it goes and does not judge which is cheaper, as for a budget. |
| A 404 to a removal is not "gone" when the definition says so: a `remove` call with `not-found-is-not-gone: <sentence>` fails on a 404, with the sentence, and the item stays in state; every other kind forgets the item on a 404, as before | [13](13-resource-definitions.md) | A campaign is never deleted, and Roblox's document says a retried cancel succeeds, so a 404 to a cancel is a campaign this caller cannot manage (or an ID that is wrong), which may still be spending. Taking it for gone forgot the campaign, and nothing would cancel it later. For an item Roblox can delete, a 404 to its removal does mean it is gone, so the rule stays the default. The key carries a sentence, not a flag, so that the message says what the 404 means for the kind, from Roblox's document, as `caution` and `doubt` do. |
| A list of text: a `json` property marked `text-elements` has each whole number in the project's list turned into its decimal text when the project is loaded, anything else that is not text refused with its location, and Roblox's list is read the same way | [13](13-resource-definitions.md) | Roblox types a campaign's creatives as text and YAML reads an unquoted ID as a number, so `[111]` never equalled `["111"]`: every plan offered to add it, an apply sent a number where the spec says text, and nothing confirmed it. Turning the number into its digits is what a person who left out the quotes meant; refusing a fraction or a map keeps a wrong value from reaching a request. Reading Roblox's side the same way keeps the two equal if a number ever comes back. |
| Import leaves out a value the project could not set (said for each, as `<address>.<property>: <value> is set by Roblox and cannot be written; left out of rollout.yml`), and for a property with a queued value writes that one and notes it | [13](13-resource-definitions.md) | Import wrote a cancelled campaign's `status: cancelled` and an objective the API does not create, and every later command then refused the project, with taking the campaign out of it, which cancels it, the quick way out. It also wrote the budget a queued cut was about to replace, so after midnight the plan offered to raise it back, which spends. The binding is still made, since the item is on Roblox. |
| A key made from the request: `$idempotency` in a create's `fixed` is a UUID of version 8 made with SHA-256 from the experience's ID, the resource's address and the rest of the body | [13](13-resource-definitions.md) | Roblox deduplicates a campaign's creation by a key the caller makes up, and a create sent without one, or with a new one, makes a second campaign that spends again. A key chosen at random each run would make every rerun a new campaign, and one fixed per resource would make Roblox ignore a changed body. A key that follows the request is the same on a retry and a rerun after a lost answer, and new when the body changes. It uses `sha2`, which the engine already has. |
| An add-only list: a `json` property marked `add-only` is compared as "the live list contains every element the project lists", and a write sends only the elements the live list lacks | [13](13-resource-definitions.md) | Roblox appends to a campaign's creatives and nothing removes one. Comparing the list whole would plan a change on every run for a creative added by hand, and a write that sent the whole list could not make the lists equal. What Roblox has that the project does not list is noted once and never called a change. |
| A change Roblox applies later: a property's `scheduled` (and `scheduled-at`) says where the queued value is read; a live value that differs while the queued one is the project's is no change, and a write confirmed by the queued value is reported as scheduled | [13](13-resource-definitions.md) | Roblox applies a budget decrease on a running campaign at the next midnight in the account's time zone, and until then the read shows the old amount. Without this the plan would offer the same decrease on every run until midnight, and the write would be reported as not confirmed. |
| A Creator Store product taken out of the project is unpublished (`remove: { set: { published: false } }`), not only forgotten | [13](13-resource-definitions.md) | Roblox has no call that deletes a product, and decision 28 takes a pass or product off sale when it is taken out; unpublishing can be undone by publishing again. Built on 2026-12-02 and not tried live, since a product is not part of the sandbox (decision 32). |
| An import that stops after it has put its downloaded files in the project puts them back (and the files they replaced), and puts back `rollout.yml` too when the save of state was refused; when the save's outcome is not known, it leaves both and says what to check. It writes `rollout.yml` only if it is still what import read at the start, and while a section has a started create whose address is bound to nothing it binds no new item in that section, under any label | [06](06-state.md) | The eleventh review found an import that stopped after moving its files left them behind, and an import that settled a started create without a word. Restoring `rollout.yml` after a save that may have happened could leave state binding labels the file no longer has, so that case is left as it is. The twelfth review found that an item that would take another label than the entry's was bound beside it, so that settling the entry left two labels for one item. |
| A call that goes last: a `write-when` entry may be `target:/pointer`, which writes the property's value at a field of an update target's `json` body when the value is the entry's, and an update target may say `after-all: <sentence>`, which makes its call go after every other call of the resource and be made only if each of them was. The built-in campaign writes a pause first and a resume last, and a resume beside a call that was refused, held or not sent, or beside a property that commits money and could not be judged, is held, with it named | [13](13-resource-definitions.md) | The twelfth reading's finding 1: a resume was sent before the calls that limit what a campaign spends, so a campaign resumed with a budget cut ran on the old budget until midnight (Roblox applies a decrease on a running campaign then), and when Roblox refused the cut, or a schedule change after the start, the resume stood and the campaign spent on the old values, run after run. A pause must stay first, since a pause that waits for anything can be held up by a refusal, so the order cannot be one rule for the whole status; the value has to choose the call, and the call has to say that it waits. Both are small: `write-when` already chose a call by value, and the order of calls was already the order of the targets. The price is a rule that is blunt: a rename that Roblox refuses holds a resume as a refused cut does, since the run cannot tell which change a call must wait for. A `write-when` entry that names a field is limited to a `json` body with no `mask`, not `whole`, at a plain field, since what shares a field with it is written together by `write`, which does not depend on the value. |
| `money: [...]` is judged by the wire value a change would send, and an enum whose values share a wire value (compared without regard to case, as a read compares them) fails to load, patch files applied, at the second value's `wire` and with both names | [13](13-resource-definitions.md) | The twelfth reading's finding 4: the guard compared the project's value, by name, with the names `money` lists, and two values of one enum may share a wire value, so a patch file that gave `ACTIVE` a second name, or gave `paused` the wire value `ACTIVE` by a slip, loaded, and the project's `status: running` resumed a campaign without the flag with the plan showing no spending. Refusing the enum at load names the slip where it is made; judging by what is sent keeps the guard right for a definition that was built another way, and is the same rule the whole guard rests on: what matters is what the call sends. No built-in definition has such an enum. |
| A property marked `money` that the project sets and whose live value is unknown fails the resource, with the reason, and so the run: nothing is sent for it (read before write), the plan says `! <property> commits money and could not be judged` and gives it under `unjudged` in `--json`, and `rollout apply` exits 1 even when it has nothing else to do; a call that goes last is held for it, so a resume beside a budget cut that could not be judged is not sent, and `rollout plan --detailed-exitcode` exits 2 for it, as for an unsettled create ([07](07-project-and-cli.md)) | [13](13-resource-definitions.md) | The twelfth reading's finding 5: a campaign that could not be read (a 500, or an answer without `status`) had its pause skipped with a warning, and the run exited 0 while the campaign the project says is paused kept spending. Not writing what cannot be read is the rule, and stays; passing over it in silence for a change that commits money is what a job that nobody reads cannot afford. Every other skip, and a property that is not marked `money`, keeps its exit code, and so does `rollout plan` without `--detailed-exitcode`. A resume that went ahead beside a budget cut whose live budget could not be read would resume on the old budget, which is the first finding again; and a plan job that passes over what apply will fail is no check, so the detailed exit code says it, as it does for a create that was started and never recorded. |
| A save of state that was sent again is not taken for a refusal when an attempt of it may have been carried out: a conflict after such an attempt reads the entry and compares it with the state sent (equal: the save was made; otherwise its outcome is not known), and any other refusal after such an attempt is not known. Only a conflict, or a 4xx other than 408, that no attempt could have carried out says that nothing was saved | [06](06-state.md) | The twelfth review found that a save carried out and answered 503 is sent again, the retry meets the version the first made and is refused (412), and import took that for a refusal: it put `rollout.yml` and its files back while state kept the bindings, and the next plan removed what import had bound. |
| `rollout state bind` refuses an ID that another address of the same section is bound to, naming that address; `--force` binds it and says that both addresses now stand for one item | [06](06-state.md) | Two labels for one item mean that taking either out of the project removes the item the other still wants, which for a campaign is a cancel. |
| `rollout import` is run by a person, not by an unattended job; after one that was stopped or killed it is run again before any apply | [06](06-state.md) | Import writes in three steps (the files, `rollout.yml`, state) and is not made safe against a kill between them. |
| A call that is sent when the ID of a new item could not be saved: an update target may say `even-if-unsaved: true`, and a run that created an item, has its ID, still holds the lock and could not save the ID sends the item's marked calls, and only those, before it stops with the error it had, which says which were sent and which were not. The built-in campaign marks its pause. A call that goes after every other call is not one, loading refuses `create`, `remove` and `after-all` with the key, and a call that commits money is not sent that way whatever the flag (the contract check says such a call is not one to mark, and loading accepts it, since a patch file may name `paused` in `money`) | [13](13-resource-definitions.md), [06](06-state.md) | The thirteenth reading's finding 1: Roblox cannot create a campaign paused, so its pause is an update after the create, and a stop between the two (the save of the new ID failed, with a 503 or an outcome not known) left a running campaign that no later run would pause, since the entry that holds the address makes the plan skip it. The pause is the one call that saves money, so it is the one sent without the ID saved; nothing that spends is sent while the run cannot say where its item is. A lost lock sends nothing, and the pending entry and the stop stay, so that the person settles it as before. A key on the target, not a rule in the engine, since which calls are safe to send is the definition's to say. |
| Apply never binds an address to an ID that another address of the same section is bound to: the create fails, nothing is bound, the entry stays, and the message names the other address and says the item is managed under it. `rollout state bind`'s refusal of such an ID says, for an address whose create is waiting and whose label is still in `rollout.yml`, to take the label out of the file before clearing the record, and why | [06](06-state.md), [guide/state.md](guide/state.md) | The thirteenth reading's finding 2: the refusal told a person to clear the record, and with the label still in the project the next apply created the item again. Roblox gave back the same campaign (a create's key holds for a day) and apply bound it beside the other label, the two labels for one item that `state bind` refuses; after the day, or with any change to the body, it would have made a second campaign. Binding is the one place that can refuse it for every caller, and the advice is the one place that can stop a person from getting there. `state mv` onto a waiting address is refused by its own rule, so the advice that gives an item another label clears the record first. |
| A call that goes last waits for the changes to be in effect, whoever made them: before it, when the run wrote a property that has `scheduled`, the item is read afresh, and a change that reads back as queued (with the time), as something else, or not at all holds the call, with the reason, and a later run makes it; and a property the plan found queued (the project's value, which an earlier run or a person left: no change, with the note `scheduled: takes effect at <time>`) holds it the same way, with no read of its own | [13](13-resource-definitions.md) | The thirteenth reading's finding 3: Roblox queues a budget cut rather than applying it, and its document does not say what it does for a paused campaign, so a resume sent after a cut that is queued ran on the old budget until midnight. The call that goes last was asked only that the calls before it were made, and a cut that Roblox accepted and queued was made. Only a property that says Roblox may apply it later is read: a resume alone, or beside a rename, reads nothing, and a change that Roblox normalises (a name) holds nothing. A cut left queued by an earlier run (the plan reads the queued amount as the project's and makes no change, so a resume alone beside it went on the old budget) is known from the plan's own read, which already says when it takes effect, so the call is held for it without another read. |
| After a save of state whose outcome is not known, apply stops, as it does for a lost lock: nothing more is sent, saved or begun, the lock is released, and the message says that whether the state was saved is not known and what to check (`rollout state show`, the serial the save carried) | [06](06-state.md) | The thirteenth reading's finding 4: apply went on, and the next resource's save, meeting the version the run's own first attempt had made, was refused on its first try and reported as someone else's. Import already says the same of the same save. The run does not retry: whether the first attempt was made is what nobody can say, and a second save from a version that may be stale can only be wrong. |
| A renewal and a release of the lock in a data store use the comparison a save of state uses: a conflict that follows an attempt that may have been carried out reads the lock entry and compares it with the record sent (the same, or for a release a record that says it was released: it was made) | [06](06-state.md) | The thirteenth reading's finding 5: a renewal that was carried out and answered 503 read as a lost lock, and the run stopped without releasing, so that its record held the next job off for up to eleven minutes. A run that cannot tell is not told that the lock is lost: an entry that cannot be read is an error, the run stops sending, says that whether the renewal was made is not known, and releases the lock at its end (a release removes only a record that is still the run's), as the fourteenth reading asked. |
| `rollout apply --json` gives the empty report, with `succeeded: false`, whenever the run exits 1 with nothing to change, whatever the reason (a create that waits, a change that commits money that could not be judged), and `rollout apply` prints the note the data store keeps when a save sent more than once was found made, on standard error, as import and the `state` commands do | [guide/continuous-deployment.md](guide/continuous-deployment.md) | The thirteenth reading's finding 6: the two rules came from two rounds, and a run with nothing to change that exits 1 for a campaign that could not be judged gave `apply: null`, so a job that reads `apply.succeeded` found nothing beside the exit code. A save found made was said by every command that saves state but apply. |

### Changed

| Rule | Was | Now | Why |
|---|---|---|---|
| Which credential a call carries | Prefer the API key; send the cookie only to an operation that accepts nothing else. When Roblox refused the key for a missing scope, the call stopped there. | The key is still preferred, and the cookie is still never sent where the key works. A GET made with automatic credentials that the key is refused for (401 or 403) is made once more with no credential if a transport of the operation is public, then once more with the cookie if a transport accepts one, a cookie is set and the project allows cookies (`auth: allow-cookie`). If neither answers, the error is the key's, with a note of what else was tried. A write is never made again with another credential. An explicit override, and `auth: key-only` for the cookie, are unchanged. Each operation's change of credential is reported once in a run. | Twelve localization reads need the `universe.localization:read` scope, which the project owner cannot find in the Creator Hub and which may not be offered for keys at all. The same reads answered 200 to the cookie on 2026-12-01, so a user with a cookie lost the source language, the thumbnails, the languages and the translations for no reason. A write is excluded because a retry with a more powerful credential must not change something the key was not allowed to change. `rollout doctor` does not retry, so its key check still shows the key's own answer. |

## Open

These need an answer. Each lists the milestone it blocks and a recommendation.

### 1. Does an identity-only read count as seamless?

**Answered on 2026-12-01: yes, as recommended (decision 26).**

Icons, place files and asset files return an ID or a version, not content. rollout can still detect a change by keeping the local file's hash beside that ID in state.

- **If yes:** `apply` uploads changed files automatically, and publishing a place is part of `apply`.
- **If no:** files are only uploaded by an explicit command such as `rollout publish`.

Recommendation: yes for icons and assets, with place publishing as a separate command by default and an option to include it in `apply`. A bad place publish reaches players; a bad icon does not.

Blocks: M5.

### 2. Adopt only, or create through an undocumented endpoint?

Roblox publishes no operation to create an experience or a place. Mantle called an undocumented cookie endpoint. The `Universe` schema mentions a `CreateUniverse` method, so a published one may be coming.

**Answered on 2026-12-01: adopt only.** The owner decided against anything undocumented (decision 23). An experience or a place is adopted by its ID; rollout does not create one unless Roblox publishes a call for it.

Blocks: nothing. It affects how a brand-new environment is set up.

### 3. What is the project file format?

Mantle used YAML. Other Roblox tools use TOML or JSON.

Recommendation: YAML. The data is deeply nested, and Mantle users can carry their habits over.

Blocks: M4.

### 4. Where does the cookie come from?

**Answered on 2026-12-01: the variable or `.env` only, as recommended (decision 27).**

Mantle read it from a local Roblox Studio login when the environment variable was missing, and sometimes picked the wrong account (issue #240).

Recommendation: the `ROBLOSECURITY` variable or `.env` only. Reading from Studio stays out unless asked for.

Blocks: M6.

### 5. What happens to a pass, product or badge removed from the project?

**Answered on 2026-12-01: as recommended (decision 28).**

Roblox cannot delete them. Mantle renamed them `zzz_DEPRECATED(<date>)`.

Recommendation: take passes and products off sale, disable badges, drop them from state, and leave the name alone. A rename is harder to undo and shows up in purchase history.

Blocks: M5.

### 6. How far does "full coverage" go in the README table?

**Answered on 2026-12-01: as recommended (decision 29).**

The document has 958 distinct operations. A large share concern accounts, avatars, trades and friends.

Recommendation: every operation is callable through `rollout api`, but the README table lists only experience infrastructure. The table says so.

Blocks: M8.

### 7. Should resources shared across environments exist?

**Answered on 2026-12-01: no; each environment uploads its own (decision 30).**

Assets belong to a user or group, not to an experience, so staging and production could share one upload. State is per experience, which has no place for that.

Recommendation: upload per environment at first. Revisit if duplicate uploads become a cost; audio uploads are quota-limited.

Blocks: the assets work in M8.

### 8. How far should rollout manage data that changes while a game runs?

Data store entries, ordered data store entries, memory stores and bans change while a game is played. Reconciling them on every apply would overwrite what players did.

**Answered on 2026-12-02: not built (decision 33).** Configs cover values a running game reads.

**Partly answered on 2026-12-01:** ad campaigns were taken out of this group; the owner wants them managed from a project like other infrastructure (decision 31).

Recommendation for the rest: rollout does not reconcile them on `apply`. Each stays callable with `rollout api`, and explicit commands for one-off actions (seeding an entry, banning a user) can be added when someone needs them.

Blocks: sections 23 to 26 of `docs/14-remaining-resources.md`, which nothing is scheduled to build.

## Not yet tested

Statements this plan depends on that have only been read from the document:

- Every write whose property is not marked `verified` in the README's table. The writes of 55 properties were run against Roblox on 2026-12-01; `docs/09-verification.md` has each step.
- Whether asset delivery returns the bytes that were uploaded. It does serve place files: confirmed on 2026-12-01.
- Whether the legacy experience configuration read returns the avatar scale, asset override and permission fields the document omits.
- Whether `ageRating` is writable.
- Which asset types the Assets API accepts for upload.
