# State

**Decided:** state is stored in a Roblox data store, not with a third party.

Everything else in this file is **Proposed**.

## Why state can be small

Mantle stored every input and output of every resource, because it never read anything back from Roblox. rollout reads live values on every run, so its state only holds what Roblox cannot tell it:

- **Labels.** Which Roblox ID belongs to which name in the project. Roblox has no idea that pass `123456` is the one the project calls `vip`.
- **File bindings.** For each uploaded file, the local hash next to the ID or version Roblox returned for it.

Property values are never stored. If state is lost, `rollout import` rebuilds the labels from the live experience. Only the file hashes are gone, and those files are treated as unknown until they are uploaded or imported again.

## Where it lives

State lives in the experience it describes.

| Item | Value |
|---|---|
| Data store | `rollout` (configurable) |
| State entry | `state` |
| Lock entry | `lock` |

Each environment is a different experience, so each has its own state. There is no shared file and nothing to merge across branches. Mantle kept every environment in one file.

Because Roblox publishes no operation to create an experience, the experience always exists before rollout runs. That removes the bootstrapping problem of storing state inside the thing being created.

**The data store is the default.** A `rollout.yml` with no `state` key means `state: datastore`; `state: local` keeps state in `.rollout/state/<env>/` instead; no other value is accepted. `rollout init` writes `state: datastore` explicitly, with a comment that names `state: local`. The key is told apart from its absence: a file that is written again, by `rollout import`, says again only what it said, so `state: local` is never dropped as if it were the default.

**A project is not moved without being asked.** Local state used to be the default. When `state` is not set in the file, the project folder holds state for the environment in use (`.rollout/state/<env>/`, with a state file in it), and the data store has none for it, the commands that read state stop before they read any of Roblox's resources: they exit 1 and say that the project has state in the folder and none in its data store, that leaving out `state` now means the data store, to add `state: local` to keep the state where it is, or to run `rollout state push --env <env>` to move it. Without the stop, the first run would plan a create for everything in an empty data store, and most of what Roblox creates cannot be deleted. `state push` and `state pull` name their own directions and are not stopped. A state file that cannot be read counts as state. A data store that already has state, or a folder that has none for that environment, is not a reason to stop, and nothing is said. See [the state guide](guide/state.md#a-project-that-has-state-in-its-folder).

## Format

```json
{
  "format": 1,
  "serial": 42,
  "writtenBy": "rollout 0.1.0",
  "writtenAt": "2026-12-01T10:00:00Z",
  "resources": {
    "places.start": {
      "id": "508693446",
      "files": {
        "file": { "sha256": "9f2c…", "remoteId": "57" }
      }
    },
    "passes.vip": {
      "id": "123456",
      "files": {
        "icon": { "sha256": "41ab…", "remoteId": "987654", "lossy": false }
      }
    }
  }
}
```

- `pendingCreates`, when there is one, is a map from an address to `{ "at": "<time>" }`: creates that an apply started and whose outcome was never recorded. It is written before the first create of an apply and emptied as each ID is saved; an entry that stays means a run died, or Roblox's answer never arrived. A plan will not create such an address until it is adopted (`rollout state bind`) or cleared (`rollout state unbind`), and it does not let the entry go unnoticed: `rollout apply` that finds one does everything else it was asked, then exits 1 with the last line `N create(s) started by an earlier run need settling: see above.` (a run with nothing else to do prints the plan and that line and exits 1; with `--json` the line goes to standard error), and `rollout plan --detailed-exitcode` exits 2 for it, as for a change. Other skips keep their exit codes. A state without the key has none. An older rollout keeps the key and ignores it, so it has no such protection. An entry is settled by the apply that records the new ID, or by the user's `rollout state bind` or `unbind`; finding the item it would have replaced again, as an import does, settles nothing, and import says the entry is still there. A `pendingCreates` that is present and is not a map makes the state unreadable: every command stops and names the key, and the file is left as it is, to be repaired by hand.
- `format` is the schema version. A newer rollout migrates an older format on read. An older rollout refuses a newer format and says so.
- `serial` goes up by one on every save. An apply that is going to send any write to Roblox saves once before its first write (in the same save as the pending creates, when it has creates), so the version moves and every other plan made from the version before is refused as stale, however far this apply gets. An apply with nothing to write saves nothing.
- Unknown keys are preserved on rewrite, so a newer version's additions survive an older version's save.
- Nothing secret goes in state. Any server script in the experience can read this data store.

## The API

Cloud v2 data store entries, which Roblox marks STABLE:

| Need | Operation |
|---|---|
| Read | `GET /cloud/v2/universes/{id}/data-stores/{store}/entries/{entry}` |
| Create | `POST .../entries?id={entry}` |
| Update | `PATCH .../entries/{entry}` |
| History | `GET .../entries/{entry}:listRevisions` |

Scopes the API key needs: `universe-datastores.objects:read`, `universe-datastores.objects:create` and `universe-datastores.objects:update`. The v1 documentation also lists `universe-datastores.control:create` for the first write to a data store that does not exist yet; whether v2 needs it is untested.

## Concurrent runs

Mantle had no protection against two deploys at once (issue #51). rollout uses two mechanisms.

**Conditional writes.** Every entry carries an `etag`. The document says it "may be sent on update and delete requests to ensure the client has an up-to-date value." rollout reads the etag with the state and sends it back on every save. A mismatch means another run changed state, and rollout stops.

**A lock for the runs that write.** Before the first write, rollout creates the `lock` entry. Creation fails if the entry exists, which makes it a lock. The entry records who took it, when, and when it expires. `rollout apply` takes it, and so does every other command that writes state: `rollout import` (for its writes, and it looks at the lock before it reads Roblox; see "Import checks that state has not moved" below), `rollout state bind`, `unbind`, `mv`, `rollback`, and `push` with or without `--from`, and `pull`, which takes the lock of the folder it writes. `rollout state unlock` removes one by hand: it is the one writer that does not take it.

**The grace.** A lock past its expiry is not at once free. A run judges another run's lease by its own clock, and the holder stops sending by its own, so a taker whose clock is ahead could take the lock, or plan, while the holder is still at work. A lock counts as expired (to be taken over, for a plan's look at it, and for `rollout state unlock` without `--force`) only once the taker's clock is at least 60 seconds past the record's expiry. Until then it is held, and the message says when it can be taken over: `(owner <owner>, expired at <time>; it can be taken over at <time>)`. It is one constant, `LOCK_GRACE_SECONDS`, used wherever a lock is judged expired; there is no setting for it. A holder's own view of its lease is unchanged, and `--force` ignores the grace.

Taking over, renewing and releasing a lock are each conditional on the record that was read: a takeover replaces the lock only if it is still the expired one this run saw, so two runs that read the same expired lock cannot both take it, and a release removes it only if it is still this run's. A plan that saw the lock expired takes it over only as that same record (below). In a data store the condition is the entry's etag. Roblox's delete takes no etag, so a release there writes a marker over the entry that says it is released, which reads as no lock and is taken over like one. On disk every compare-then-change is made while holding an exclusive operating-system lock on one file in the state directory, `state.lock`. A second process waits for up to ten seconds and then fails, naming the file and saying that another rollout process is using the state. The system releases the lock when the process that holds it ends, however it ends, so a killed run leaves nothing to clear, no age is judged, and `rollout state unlock` has nothing to do with it. The file itself is never deleted and its contents mean nothing; a `.guard` file left by an older version is no longer looked at and may be deleted. A filesystem that cannot lock files (some network shares) is an error that says so and points to `state: datastore`; there is no fallback.

**`state.lock` must not be deleted, renamed or replaced while a run is going.** The operating-system lock is on that file. A second process that finds no file creates a new one and locks that, and then two runs hold the lock at once (a reviewer admitted two holders by renaming it under one). rollout never removes the file itself.

**A lock record that cannot be read.** `lock.json` is written to a temporary file in the same directory and renamed into place while the operating-system lock is held, so the record is whole or absent, and a crash leaves at most a temporary file, which is ignored and removed by the next successful write. A record that still cannot be parsed (an older version's crash, or something else wrote there), and a data store lock entry whose value is not a lock, is damaged: taking the lock fails with `the lock record for <env> is damaged; run rollout state unlock --env <env> --force`; `rollout state unlock` without `--force` says the same and exits 1; with `--force` it removes the record and says so.

**Planning while another run applies.** An apply takes the lock before its first save and holds it until after its last write. A plan reads the stored state first, then the stored lock, then Roblox. If the lock is held by another run and has not expired (the grace included), `rollout apply` and `rollout import` stop before they read Roblox: `another apply is running on <env> (owner <owner>, until <time>). Wait for it to finish and run again.`, and `rollout plan` goes on, with one warning on standard error: `warning: another apply is running on <env>; this plan may be out of date before it is read`. Why this closes the gap: a plan that read the state before the other run's first save is refused by version when it is applied. A plan that read the state after that save reads the lock next, and sees it held, unless the other run has already finished or its lock ran out more than the grace ago; and then everything the plan reads from Roblox comes after the other run's last write. So, while the two machines' clocks agree to within the grace and no request outlives the transport's time limit (see "What a lease can and cannot do" below), no plan can read Roblox while the other run writes without having seen the lock held or the moved state. A lock past its expiry and its grace, a released one or none is not a reason to wait.

**A plan that saw an expired lock.** A plan records what it saw of the lock. A lock seen expired may belong to a run that is alive after all (the two clocks may differ, or its renewal may be slow), and that run may have written without the plan seeing it. So the apply that carries such a plan out takes over exactly the record the plan saw, the same owner and the same expiry. If the record is anything else by then (renewed, released, or another run's), the lock has moved since the plan was made, and the apply stops with `the state lock changed after this plan was made (it was <owner>'s, expired at <time>). Nothing was sent. Run again.` A plan that saw the lock free goes on as before: the save before the first write and the check of the state's version cover it. `rollout import` takes the lock by the same rule.

The rule is the engine's, so every caller has it, not only the binary. `plan_for_apply` and `apply_with` read the lock before Roblox and refuse a lock another run holds; `plan_guarded` (used by `rollout plan`) records what it saw and never refuses. The `Plan` carries the record (`Plan::lock`: free, expired past the grace, held by whom until when (or expired and still within the grace), damaged, or unreadable). `apply_plan_with` refuses a plan that was made while another run held the lock, and a plan that carries no record, because it was made some other way (`plan` and `plan_with`, which do not look at the lock): `this plan was not made under the engine's protection ...`.

**Import checks that state has not moved.** `rollout import` reads the state, looks at the lock, reads Roblox, takes the lock, writes `rollout.yml` and saves the state, conditionally on the version it read. The labels it chose, and what it found bound, were made from the state as it was read at the start, and another job's apply may have saved it while import read Roblox (an apply that finished, with its lock released, between import's look at the lock and its taking it). Saving then would be refused as stale, but `rollout.yml` would already be written, with a label for an item that the other job's state binds under another label: running import again would bind the other label and leave the extra one unbound, and the next plan would create a second copy of the item, which Roblox cannot delete (the ninth review reproduced it with a pass). So, once import holds the lock and before it writes `rollout.yml` or state, it reads the stored state's version, as `apply` does (`state changed after this plan was made`), and compares it with the one it read at the start (absent counts as a version). If it moved, import releases the lock, writes nothing, and stops with exit 1: `state for <env> changed while this import was reading Roblox (someone else saved it). Nothing was written; run rollout import again.` (Files import downloaded while it read Roblox are not part of that: they are written before the lock is taken, and are left where they are.) A state that cannot be read for that check stops it the same way, saying so. A save that is refused as stale all the same, because another writer got in after the check (one that does not take the lock), says that the state was not written, and, when `rollout.yml` was, that it was, and what to check before running import again: the labels import added, against the bindings in state (`rollout state show`), for one that state binds under another label.

A run's lock owner is `rollout-<process>-<time>-<32 random hex digits>`, made in one place for every command that takes the lock, so two runs can never share one. A run that asks again for a lock it already holds only refreshes it.

**The lease.** A lock is held for a time and renewed while an apply runs. The lease is counted from the moment the lock is asked for. Before every write the run must hold a lease that has not run out by the clock, and after a renewal the clock is read again. Each write to Roblox also carries the time by which it may still be sent, on both clocks: a monotonic time and a Unix second. The HTTP layer sends nothing at or after either, checks both before every dispatch (the first, each retry and after every wait), and does not start a wait or a retry that would end after either, so a rate limit cannot carry a write past the lease, and a machine that sleeps through a retry wait does not wake up and write under another run's lock. The wall clock is read through the client's own clock, so there is one source. A wall clock that cannot be read (before 1970) is a lease that has ended: nothing is sent. A request already on its way is not interrupted. A lease that has run out is not renewed: the run stops. The lease is measured on two clocks, and it has run out when either says so, with a second taken off each for rounding. One is the monotonic clock the HTTP layer uses. The other is the wall clock, compared with the lock's `expires_at` each time the lease is checked: a monotonic clock can stop while the machine sleeps, and a run that was suspended past its lease must not wake up and write. A wall clock set forward ends the lease early, which is safe; one set back cannot extend it, because the monotonic clock still counts. A lease of a second or less cannot be used. A call that ran out of time is not a lost lock: when the lease still holds, the run stops sending writes, saves what it knows (a create that was never sent is no longer pending), releases the lock, and says the time allowed for the call ran out. The save of state is held to the lease as a renewal is (below): it is checked before it starts, and a data store sends none of its requests, and retries none, at or after the end of the lease.

**A renewal that lands late.** A renewal is a request like another, and it can take minutes (retries, and waits on a 429). Its requests carry the end of the lease it renews as their limit, on both clocks, as any dispatch does, and the data store sends none of them, and retries none, at or after it; one that cannot be sent in time is a lost lock. One that was sent in time can still return after that end, on either clock. Another run may then have read the lock in the gap, seen it expired, and planned, and what this run has done since is not in its plan. So a renewal that returns after the lease it renews has ended is a lost lock: nothing more is sent or saved, a create in flight keeps its pending entry as for any lost lock, and the run says what is true of the resource in hand, which depends on what was sent for it:

- **Nothing of it was sent** (the renewal fell due before its first call, or between two resources): `the lease ended while the lock was being renewed; another run may have planned in the gap. Nothing was sent. Run rollout plan.`
- **A call of it was sent and its outcome is not known** (a create or an upload whose operation was being waited for, when the renewal that fell due at a poll landed late): `the lease ended while the lock was being renewed, after <operation> was sent; whether it was carried out is not known, operation <id>. It is kept as a create that was started: check on Roblox, then rollout state bind <address> <id> if it is there, or rollout state unbind <address> if it is not. Run rollout plan.` `<operation>` is the call (for an upload, `POST apis/assets/v1/assets`), `<id>` the operation Roblox started for it, as in the wait that gives up after five minutes. The create advice is for the call that makes a new item; an update that was waited for says the same without it, since its item is bound already. The entry stays pending, so the next plan holds the address and `rollout apply` ends in failure until a person settles it (see the pending creates above).
- **A create was sent and answered, and the save of its ID is what met the late renewal**: the resource fails, with the ID in the message and the command that adopts it, and the report of the run is kept, as in any other failed run (the resources done before it as they were, the ones after it stopped): `the lease ended while the lock was being renewed, after <operation> was sent and answered; another run may have planned in the gap. These items were created in this run and are not in the saved state: <address> is ID <id> (rollout state bind <address> <id>). Adopt each with rollout state bind <address> <id>, or it will be created again. Run rollout plan.` For a replacement, the old item is not removed.
- **An earlier call of the resource was sent and its outcome is known** (the renewal fell due between two calls of one resource, or at the save of its state after them): `the lease ended while the lock was being renewed; another run may have planned in the gap. Calls for this resource were sent before that, and what they wrote is listed with it; nothing more was sent or saved. Run rollout plan.` The resource is reported failed, with what it wrote.

The renewal did replace the record, which is therefore this run's own, so, unlike any other lost lock, the run releases it (conditionally, as every release is). A renewal that returns inside the lease goes on as before, and one that is refused (the lock is no longer this run's) is a lost lock as before.

**What a lease can and cannot do about a request already sent.** Two rules make it as tight as a client can. First, nothing is dispatched that could outlive the lease: a write is sent only while the lease has more than one request can last left, on both clocks (the transport's time limit for one request, 60 seconds in the binary), and the same margin is applied before each retry; a lock whose lease is shorter than that is renewed, and if a renewal does not restore the margin, nothing is sent and the lock is released. Second, a call that returns after the lease has ended, on either clock, is not trusted: the resource is failed with `the lease ended while this call was in flight; another run may have planned without seeing it. Run rollout plan.`, a create's pending entry is kept, and no later write is sent. What no client can do is recall a request Roblox has already been sent, and Roblox may act on one after the client gave it up. A request already sent is not interrupted, so a renewal sent just before the lease ends can return up to one request's time limit after it: that is the late renewal above, and it stops the run. A run whose lease expired can therefore still have a request in flight while another run sees the expired lock, plans from what Roblox says now, and has that request land afterwards. The lock is the backstop, not the scheduler: run one rollout job at a time for an environment, with the concurrency control of the CI system (see [the continuous deployment guide](guide/continuous-deployment.md)).

**Which calls to the state store are held to the lease.** The requests of a renewal (the read of the lock, and the read and the update that replace it) and of a save of state (the write, and the read of the entry's version that follows a conflict), in a data store. These are not held to it: the first look at the lock, which comes before the lease exists; the calls that take the lock and the read of the state before the first write (the lease is counted from before them, and it is checked before the first write); and the release at the end, which only removes the record this run wrote. A local folder sends nothing over a network, so it has nothing to hold to the lease; its wait for the operating-system lock is up to ten seconds and is not tied to the lease. A request that was sent is never interrupted, in any store.

**Clocks and writers.** The lock compares times that were read on different machines: the holder's expiry, and the taker's clock. Their clocks must agree to within the grace, a minute; a clock further ahead than that can take a lock, or plan, while its holder is still sending. And one concurrency group must hold **every** writer for an environment: the deploy job, any other workflow that applies, `rollout import`, the `rollout state` commands that write, and a person running rollout by hand. The lock is the backstop, not the scheduler: it refuses a second writer that gets as far as asking for it, and it cannot make a request that was sent not have been sent.

Both ran against Roblox on 2026-12-01, in a sandbox experience: more than a hundred saves under the etag, applies started at the same moment (the lock let exactly one through each time), a dead run's lock refused, cleared and taken over, a rollback and a restore. See [09-verification.md](09-verification.md#first-live-writes-on-2026-12-01). The v1 API's `matchVersion` and `exclusiveCreate`, which offer the same guarantee, were not needed.

A memory store would give the lock a real time-to-live, but the document flags that scope as first-party OAuth only, so it is not the plan.

## History and recovery

- `rollout state history` lists the entry's revisions. Roblox's list has no contents, so a revision's serial is not known until it is read, and Roblox keeps fewer revisions than there are saves: in a live check, one for each hour.
- `rollout state show --revision <id>` prints one.
- `rollout state rollback <id>` writes an old revision back as a new one. The difference it shows, the copy it keeps and the replacement it makes are tied to one version of the state: it reads the state with its version, shows the difference, asks, saves the copy, and then, under the lock, replaces the state only if the stored state is still that version. If another run saved in between, nothing is written, the copy this run wrote is removed (it is a copy of a state that is no longer the one being replaced, and the newer state was never shown), and the command fails with `state for <env> changed after it was shown (someone else saved it). Nothing was replaced; run the command again.` Before it writes, it saves the state it is about to replace as a file in the project, `.rollout/rollback/<env>-serial-<n>.json` (the state's own JSON, as `state show --json` prints it), for either store: Roblox keeps about one revision an hour, and the rollback's own save can push the revision it replaced out of the history.
- `rollout state push --from <file>` writes the state in such a file as the new current state of the project's store, under the lock, with the serial raised, after showing the difference in bindings and asking (`--yes`); it too saves the state it replaces. A file is a state only if the strict reader takes it without repairing anything: a whole-number `format` this rollout reads, a `resources` object, and every binding an object with a text `id`. Anything else is refused before anything is shown or kept: `<file> is not a rollout state file: <reason>`. The same version check as for `rollback` applies.
- `rollout import --rebind` rebuilds labels from the live experience without touching the project file.

## Limits and risks

| Risk | Handling |
|---|---|
| Entry size limit | State is small: one short record per resource. Confirm Roblox's limit, believed to be about 4 MB, and warn at half of it. |
| Game scripts share the data store | Use a reserved name and store nothing secret. A script that writes to it will fail the etag check, which is the right outcome. |
| The data store is deleted | Recover with `rollout import --rebind`. |
| The API key lacks data store scopes | `rollout doctor` lists the scopes a project needs, and reads the state entry with the key: a 401 or 403 fails it with what to do. It cannot try the write scopes without writing. Every command that meets a refusal says the same: grant the key read and write on the experience's data stores, or add `state: local` to keep state in the project folder. With no key at all, the same advice. |
| Rate limits | A run makes a handful of state requests, far below the documented limits. |

## Backends

State is behind a trait with two implementations:

- **Data store**: the default, and what a project that says nothing about state gets.
- **Local file**: `state: local`, for a project that keeps its state in its folder, and for tests that run against recorded fixtures.
