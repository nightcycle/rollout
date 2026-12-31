# Continuous deployment

Run a plan for review, then apply from the branch you deploy. Give every project command an explicit environment and keep its state somewhere the next run can read.

## Before you start

The first live writes ran against Roblox under supervision, in one sandbox experience, on 2026-12-01, and so did the data store state backend: more than a hundred saves, applies started at the same moment, a dead run's lock, a rollback and a restore. The results are recorded in [Verification](../09-verification.md#first-live-writes-on-2026-12-01). Use this on a test experience first, and keep a copy of the state before deploying, because Roblox keeps only about one revision of the state an hour.

```
rollout state show --env staging --json > rollout-state-before.json
```

The examples use an invented environment named `staging` and invented IDs. Substitute your environment and universe ID.

## What CI needs

**The binary.** Each release on GitHub has an archive for Windows, macOS and Linux and a `SHA256SUMS` file. A project that uses Rokit names the version in its `rokit.toml` (see [Getting started](getting-started.md#1-install-rollout)), and CI installs that version with `rokit install --no-trust-check`, since nobody is there to answer Rokit's trust prompt. The example below downloads the release a repository variable names and checks it against `SHA256SUMS`, with no setup action. To run a revision that has not been released, build it from source with `cargo` and Rust 1.90 or later, in the rollout source checkout:

```
cargo build --locked --release -p rollout
```

The binary is `target/release/rollout`, or `rollout.exe` on Windows. Pin the version your CI installs, so that a tool update is a separate decision from a project change.

**An API key.** Store it as a CI secret and pass it through the `ROLLOUT_API_KEY` environment variable. In the project folder, check what the environment needs:

```
rollout doctor --env staging
```

Read both `Scopes the API key needs (N)` and `Scopes the API key needs to apply (N)`. The second heading, when present, lists additional write scopes; grant those to the deploy key as well. The first list covers the definitions' reads and, for state in a data store (the default), its state operations. Doctor checks whether credentials work, and reads the state entry with the key, so a key that Roblox refuses for the data store fails it with what to do. It does not test every listed scope: `Result: ok` is not proof that every planned write is permitted. To list requirements without credential requests:

```
rollout doctor --env staging --offline
```

Doctor also judges the project's values for every environment, with or without `--offline`, as `rollout plan` does before its first read. A project that `plan` would refuse in any environment (a read-only property, an unknown property, a wrong value) fails the job with exit code 1 and the words `plan` prints, each environment named, so `rollout doctor --offline` is a cheap first step of a job and needs no key. Three things to know before you add it: a job for one environment stops for a value in another environment's overrides; doctor judges the values and does not open the files they name or the state, so `plan` can still refuse a project doctor passed; and a project that sets a property that needs a cookie fails doctor when the cookie is not set, with `--offline` too.

**A cookie, only where needed.** Doctor's `Needs a cookie` and `Needs a cookie to write` sections name the properties your project sets that need one. If required, pass a separate secret through `ROBLOSECURITY`. Prefer the key, use `auth: key-only` when the project needs no cookie, and keep this full account login out of shared CI settings unless you must; see [Authentication](authentication.md#the-cookie-is-a-full-login).

**The values of secrets.** A secret's value is not in `rollout.yml`: the file names an environment variable (`value: { env: DISCORD_WEBHOOK_URL }`), and the job supplies it. Store the value as a CI secret and pass it to the step that runs `rollout plan` or `rollout apply`, for example `env: DISCORD_WEBHOOK_URL: ${{ secrets.DISCORD_WEBHOOK_URL }}` in GitHub Actions, as the API key is passed. A variable that is not set skips the create with `the environment variable DISCORD_WEBHOOK_URL is not set`. rollout sends a value when it creates a secret, and afterwards only when the job says so with `--rewrite secrets.DISCORD_WEBHOOK.value`; a job that should rotate a value does so on purpose, with that flag.

**Persistent state and the project files.** Check out `rollout.yml`, its `patches/`, and every file it references, or build those files before planning. Paths are relative to the project folder. State needs one of the two arrangements below.

## State in CI

### Keep state in the experience

This is the default, and what `rollout init` writes:

```yaml
state: datastore
```

A project that leaves out `state` means the same. Each environment uses its `universe` to open the data store named `rollout`, with entries named `state` and `lock`. There is no local state to commit: commands using this backend do not read or write `.rollout/state/`. Two environment names pointing at the same universe share state, so use separate experiences for separate deployment targets.

The backend ran against Roblox on 2026-12-01, and no command warns about it. Still run one job at a time for an environment, with the concurrency control of your CI system.

Every machine needs `ROLLOUT_API_KEY`, including for state inspection; a cookie alone is not enough. The key needs read and write on the experience's data stores. When the key is missing, or Roblox refuses it for the data store (HTTP 401 or 403), the job fails with the way out: grant the key read and write on the experience's data stores, or add `state: local` to keep state in the project folder. With this setting, doctor adds these scopes from the pinned spec:

```
universe-datastores.objects:read
universe-datastores.objects:create
universe-datastores.objects:update
universe-datastores.objects:delete
universe-datastores.versions:list
universe-datastores.versions:read
universe-datastores.control:create
```

The delete scope is used to release the lock. Roblox asks for `universe-datastores.control:create` when the first save makes the data store, and for `universe-datastores.versions:read` when an earlier version of the state is read. This setting applies to all environments in the file.

### Commit the local folder

Local state works too. Select it with `state: local`; a project that leaves out `state` uses the data store:

```yaml
state: local
```

Commit `.rollout/state/<env>/state.json` and its `history/` folder so a fresh checkout has the bindings. Keep the temporary `lock.json`, the empty `state.lock` and any `.tmp` file that a run stopped part-way leaves out of version control. `rollout init` adds a `.rollout/` rule to `.gitignore` that would hide these files: replace it with the lines under [`.gitignore` with local state](state.md#gitignore-with-local-state). A person at a desk who keeps state local alone leaves that rule as it is.

A CI runner that starts fresh keeps nothing from one job to the next. With `state: local` and no state folder committed or restored, a job starts with no bindings, and its plan offers to create second copies of the passes, products and badges the first job made. Roblox cannot delete most of those. Local state in CI is safe only where the next job gets the state folder the last one left; where it cannot, keep state in the experience (the default, above).

Every apply that changes bindings or file records produces state changes to commit. The job must commit and push them back, including changes saved before a partial failure, and the next deploy must start with that latest state. An apply with no changes, or only ordinary property updates, need not change state.

This is awkward: CI needs repository write permission, has to handle a branch moving while it runs, and must preserve state even when deployment fails. A cancelled job can lose state that was saved only in its checkout. Separate checkouts also have separate local locks, so those locks do not coordinate jobs. Arrange serialization outside rollout if you choose this option.

### Move an existing snapshot

A project made when local state was the default may leave out `state` and have its state in `.rollout/state/<env>/`. A CI job that checks it out is not moved to the data store behind your back: when `state` is not set, the folder holds state for the environment, and the data store holds none, every command that reads state stops with exit code 1 before it reads anything from Roblox's resources, and says to add `state: local` to keep the state where it is, or to run `rollout state push --env <env>` to move it. See [State](state.md#a-project-that-has-state-in-its-folder).

Changing the setting does not copy state. While the current local copy is available, push it first:

```
rollout state push --env staging
```

After it succeeds, the project uses the data store: leave out `state`, or select `state: datastore`. To return to local state:

```
rollout state pull --env staging
```

Then select `state: local`, since leaving out `state` means the data store, and commit the local snapshot and history. Both commands require the API key and always copy in these directions, whatever the current setting says. They copy the current snapshot, including file bindings, keep the source, and neither copy its history nor edit `rollout.yml`.

An empty source or an occupied destination is an error with exit code 1. After comparing the copies, add `--force` if you intend to replace the destination. That still takes its lock and checks its version; the copy becomes a new destination revision. See [State](state.md#rollout-state-push-and-rollout-state-pull) for the transfer and recovery commands.

## Choose the environment

Pass `--env` explicitly in every CI command that uses the project, even if it has only one environment:

```
rollout plan --env staging
rollout apply --env staging --yes
```

Without the flag, plan and apply ask git for the branch in the project folder:

| Checkout | What plan and apply do without `--env` | Exit code |
|---|---|---|
| A named branch that matches no environment | Print the branch and known environments, say there is nothing to do, and make no deployment. | 0 |
| Outside a git repository, or git cannot run | Report that rollout cannot tell which environment to use and ask for `--env`. | 1 |
| Detached HEAD | Report that there is no branch to look up and ask for `--env`. | 1 |

A detached HEAD is common in CI. A named branch with no match is easier to overlook because it succeeds without doing anything:

```
No environment deploys from branch `scratch-branch` (environments: production, staging). Nothing to do. Pass --env to choose one.
```

As an alternative to naming the environment, configure `branches` and ensure the checkout is on the intended named branch:

```yaml
environments:
  staging:
    universe: 6789012345
    branches: [main]
```

The first matching environment in file order wins. Patterns match the whole branch name: `*` matches any number of characters, including `/`, and `?` matches one character. Other characters are literal. This cannot select an environment from a detached HEAD, and it does not use CI event variables to recover a branch name. An explicit environment takes precedence over `branches`; it is not restricted to those branches. Import and state commands require `--env` regardless.

## A pull request job

Run this in the project folder, with `staging` replaced by your environment name:

```
rollout plan --env staging --detailed-exitcode
```

| Exit code | Meaning |
|---|---|
| 0 | The completed plan has no changes and no create waiting to be settled. It may still contain skipped properties. |
| 1 | The command failed, for example because the project or state could not be loaded. |
| 2 | The completed plan has changes, holds back a create that an earlier run started and never recorded, which a person has to settle (see "Locks and interrupted runs" below), or has a change that commits money and could not be judged because its live value could not be read. Nothing else exits 2. |
| 64 | The command was used wrongly: an unknown flag, a missing value, or a bad argument. Nothing ran. A job that mistypes a flag cannot mistake this for a plan with changes. |

Without the detailed flag, a completed plan exits 0 whether it has changes or not. Save standard output as the plan and standard error as its diagnostics, and upload both as CI artifacts for reviewers. The example below also prints both in the job log. If another program needs the report, JSON is available:

```
rollout plan --env staging --detailed-exitcode --json
```

Plan reads live values and state, and writes neither. It compares the properties you set, so a clean plan does not check omitted settings or properties it skipped. It does not try writes, prove write permissions, or guarantee the result of applying. Missing write credentials can appear as an `apply will skip this` note rather than an error. Review the changes, skips and warnings together.

The report is for review, not an input to a later apply. The deploy command makes its own plan from the then-current project, state and live values. There is no flag to apply a saved plan file.

## A deploy job

```
rollout apply --env staging --yes
```

Apply prints a plan and carries out that plan. Use `--yes`. When changes exist and standard input is not a terminal, as in CI, apply without `--yes` does not wait for an answer and never approves by itself: it prints the plan, then `Not applying: there is no terminal to ask. Run again with --yes to apply this plan without asking.`, makes no write and exits 1. Only at a terminal does it ask, and then anything other than lower-case `yes` prints `Cancelled. Nothing was changed.` and exits 1. With no changes it exits 0 without asking, unless state holds a create that an earlier run started and never recorded (the plan holds it back, or names it when its label has left `rollout.yml`): then it prints the plan and `1 create(s) started by an earlier run need settling: see above.`, asks nothing, writes nothing, and exits 1. It does the same when a change that commits money could not be judged because its live value could not be read, with the last line `1 resource(s) with a change that commits money could not be judged: see above. Nothing was sent for them, and the run fails.`

A successful property update ends like this:

```
experience: updated
    wrote: voiceChat
Apply complete: 0 created, 0 replaced, 1 updated, 0 removed, 0 skipped, 0 failed.
```

Exit 0 means no resource or order write was reported as failed, no create is waiting to be settled, no change that commits money went unjudged, and no change the plan offered was held by apply. Skips the plan already showed and `unconfirmed` values still allow exit 0; read them before declaring a deployment complete. Exit 1 covers a failed resource or order write, a config change that the plan offered and apply held (when apply read the config again just before the call it found two reads that differ, an empty read that a read 10 seconds later did not confirm, a value it could not read, a read with no version after one that had one, a failed or rate-limited read, or a hold of the guard, so it sent nothing for the change; a create whose own read just before the call shows the config (`Roblox has configs.X now ...; run rollout plan again`, held: the plan's 404 was wrong or the config appeared since) or cannot be read, and a key a kept winner was published at that the read lacks (held, `... is not in the config Roblox answered with ...`); the summary line says `N held` and the last line says `N change(s) the plan offered were held ...: see above. The run fails; run rollout apply again.`, and a job that runs apply again goes on once Roblox answers as it should; a config whose read answers 404 is believed only when its revision list agrees: a list that answers 404 or has no revision means the config was never published, and the plan offers the create, bound or not, so a create whose publish failed is made again by the next run; a list with a revision means the 404 is wrong, and the plan holds the config with a note (`Roblox answered 404 for configs.X, but its revision list shows a published revision; run again`, exit 0 at the plan, nothing offered; exit 1 when it is the create's own read just before the call that finds it), and so does a list that cannot be read; a read just before a config call that finds no entry or rule where the plan read some is held rather than taken as "already as the project asks" (exit 1: if the config was really emptied the next plan has no change); a key a completed experiment's winner was published at that Roblox no longer has is held, and **the way out in a job that stops on notes is to leave the key out of the project's `entries`** (with the experiment still in the project or taken out of it as well; taking the experiment out and keeping the key leaves the note); a survey that reads an experiment list with no experiment, or an experiment with no variant, while the state holds an experiment waits 10 seconds and reads again (a project that holds no experiment never waits for it), and a plan or apply of a config that reads with no entries and no rules waits 10 seconds at each read and reads again, so a job against a really empty config is slower (about 10 seconds a read; a config with any entry or rule is not delayed); a hold that the plan already showed, such as a key a running experiment uses, keeps exit 0), a create that an earlier run started and never recorded, whatever `rollout.yml` now says of its label (the run does the rest of its plan first, and its last line is `N create(s) started by an earlier run need settling: see above.`; with `--json` that line is on standard error), setup or state errors, a held lock, declined confirmation, and no terminal to ask when `--yes` is missing. Usage errors exit 64; requesting JSON without `--yes` also exits 64. To keep a machine-readable report, use both flags. A change the plan offered to an experiment (a completion, an update) that apply skipped because its read just before the call answered 404 or could not be read is held too (exit 1, `N held`); the forget of a finished experiment that apply holds because a config of the project was not read and judged in this run is held (exit 1, run again); and a winner's key a person deleted no longer fails a rules-only project on every run: rollout reads once more after 10 seconds and, with the key missing at both reads, sends the call without it. A finished experiment's forget is held only where the live config holds the winner's value and the project would change it (a baseline winner, a losing treatment, an earlier experiment on the same key, and a project that sets no `entries` no longer hold a forget for ever); a config that changed on Roblox during the 10-second wait holds the call (exit 1, `the config <id> changed on Roblox after rollout read it; run again`: the last read before a whole call must equal the read the call was shaped from) and the next run sends it with the change kept; and a discard, a completion, a start, or a forget the plan offered that apply held (a failed read just before it, or the judgement before a config write) is held too (exit 1, `N held`, run again). Every such hold fails the run for every kind, not only a kind with `blocked-by` (a completion whose experiment read answered empty twice just before the call is held, exit 1, and the next run with right answers makes it), and a forget whose read just before it answered 404 is judged like any other forget (held, exit 1, when a config of the project could undo the winner).

```
rollout apply --env staging --yes --json
```

After a plan has been produced, this writes one JSON object with `plan` and `apply` on standard output, with readable output on standard error. `apply.succeeded` means what the exit code means: it is true only when the run exits 0. It is false for a failed resource or order write, for a run with a held change (each resource's `held` lists them, and is also in `skipped`), and also for a run whose changes all went through but which found a create that an earlier run started and never recorded (the changes are in the report, the line that counts the creates is on standard error, and `plan.unsettledCreates` lists the ones no resource holds back). A run whose plan has no changes applies nothing, and has no report of changes to give. When it exits 0 (nothing waits to be settled, and no change that commits money went unjudged) `apply` is null. When it exits 1, whatever the reason (a create that an earlier run started and never recorded, a change that commits money that could not be judged, or both), `apply` is a report with nothing in it, `{"succeeded": false, "resources": [], "orders": [], "warnings": [], "stateSaves": 0}`, so that `apply.succeeded` is there and agrees with the exit code; the line that says why is on standard error. `apply` is null in one other case: when the run stopped on an error before it had a report (a lock another run holds, a plan that went stale, a state that could not be saved), the exit code, 1, is the answer, and the error is on standard error. An earlier setup or planning error can leave standard output empty.

Leave `--publish` and `--allow-purchases` out of a default job. The first includes changed place files and publishes them as live versions; without it they are skipped with `file - needs --publish`. The second permits creates marked as potentially costing Robux, currently badges and assets; both definitions request a cost of zero. Without the flag they are skipped with `creating this can cost Robux; pass --allow-purchases`. Add either flag only when that action is intended.

A CI job that may create an ad campaign, resume one, or change its budget (a raise, or a cut), its automatic reload, its schedule or its creatives must pass `--allow-spending` itself, and should do so only from the branch that deploys production. A campaign spends real money (a card, an invoice or ad credit), and the flag is not `--allow-purchases`: without it `rollout apply` skips the create or the change with `this spends money; pass --allow-spending`, and still exits 0, like any skip, so a job that never passes it does not fail on one. A job on any other branch should leave it out. `rollout plan` takes no flag, and ends with a line that counts the resources that would commit money, with a `spends money:` line under each, so a review of the plan shows what a merge would spend. Cancelling a campaign, by taking it out of the project, needs no flag and is permanent.

A project split into files with `$include` needs one step more before `apply`: stop the job when the plan has a note. An `optional` include that finds no file is not an error. The plan goes on without what the include would have found, says so in a note, and `apply --yes` would then remove the resources that only those files hold, with nobody to read the note. `rollout plan --json` has the notes under `notes`, a list that is there only when the plan has a note, so the step stops when the key is there (it reads the report with `jq`, which GitHub's runners have); a project with no `$include` has none, and the step passes. The notes are not only about includes: a record of a replacement that waits for a person (a homepage thumbnail whose label is bound to nothing, or to the old thumbnail) is a note too, so the same step stops the job over it ([Homepage thumbnails](project-file.md#homepage-thumbnails)). So is an edit or a discard of an experiment that rollout holds because it is not a draft at rest (running, scheduled, being started, and so on), and a label the project names whose experiment Roblox no longer has: the project asks for a write that is not sent, so the step stops the job, and `--detailed-exitcode` does not change for it (a hold is no change, so a job that only checks that code does not see it) ([Experiments](project-file.md#experiments)). The worked job below has it, and [Splitting the project into files](project-file.md#what-changing-the-files-changes) says why.

### Locks and interrupted runs

Run one deploy at a time per environment: rollout rejects a second writer while a lock is held in the same state store, and a lock stays held for a minute after it expires (see "Clocks" below). A held lock gives exit 1 and an error shaped like this:

```
error: another apply holds the lock on staging (owner other-run, expires 2027-01-15T08:10:00Z). If that run is dead, run rollout state unlock --env staging --force.
Some changes may have been made before this error. Run rollout plan to see where things stand.
```

Once the lock has run out, and until a minute after, the message says when it can be taken over: `(owner other-run, expired at 2027-01-15T08:10:00Z; it can be taken over at 2027-01-15T08:11:00Z)`.

The lock lasts ten minutes, and apply renews it as it runs: when less than half of it remains, before each resource and before each wait for an operation. A renewal replaces the lock in one step, so there is never a moment with no lock for another run to take. The lease is counted on the monotonic clock and on the wall clock, and it ends when either says so, so a run whose machine was suspended past the lease does not wake up and write. A run that finds its lock gone or taken by someone else stops before its next write, leaves that lock alone, and reports that another run may be writing. A renewal is held to the lease it renews: rollout does not send it, or retry it, after that lease ends. A renewal that Roblox carried out and answered with a failure is sent again, and the retry is refused because the first attempt moved the version: rollout reads the lock entry, and when it holds the record that was sent the renewal was made and the run goes on (the same for the release at the end); when it holds anything else the lock is lost, as before. When the entry cannot be read, or the retries end on the rate limit after an attempt that may have been carried out, nobody can say whether the renewal was made: the run stops before its next write, says `the state lock could not be renewed, and whether the renewal was made is not known, so apply stopped before its next write` (it does not say that another run may be writing), and releases the lock at its end, which does nothing if the record is no longer its own. It used to leave the record it had renewed, which held the next job off until it expired. If a renewal that was sent comes back after the old lease had ended (a slow answer, a rate limit), another run may have read the lock in the gap, seen it expired, and planned. The run then stops, sends nothing more, releases the lock record it had just renewed, and says what is true of the resource it was on: `the lease ended while the lock was being renewed; another run may have planned in the gap. Nothing was sent. Run rollout plan.` when nothing of that resource had been sent; and when something had, what: an upload or other create whose operation was being waited for says `after POST apis/assets/v1/assets was sent; whether it was carried out is not known, operation <id>`, and how to settle it (look on Roblox, then `rollout state bind <address> <id>` if the item is there, or `rollout state unbind <address>` if it is not; for a replacement, whose address is bound to the old item still, `rollout state bind <address> <id> --force` if the new item is there, or `rollout state bind <address> <old id>` to keep the old one and clear the entry), and a create whose answer came but whose ID could not be saved says the ID and the command that adopts it, and, for a campaign the project wants paused, that its pause was not sent and why (`Apply could not send what the definition says cannot wait for the save of adCampaigns.summer (ID 555): status paused (the lease ended while the lock was being renewed, so nothing more was sent).`). A create that was started stays pending, so the next plan holds it back and `rollout apply` ends in failure until it is settled (below). The report of the run is kept either way. Keep CI concurrency control as well, including for long jobs; the example does not cancel a running deploy when a newer push arrives.

The lock cannot recall a request Roblox has already been sent, and Roblox may act on one after rollout gave it up. rollout sends nothing that the lease could not outlast (a write goes out only while more than one request's time limit, 60 seconds, remains), and it does not trust a call that comes back after the lease ended, but a run whose lease has expired can still have a request in flight. So run one rollout job at a time for an environment, with your CI system's own concurrency control (the `concurrency` group in the workflow below). The lock is the backstop, not the scheduler.

**Clocks.** The lock compares times that were read on different machines: the expiry the holder wrote, and the clock of the run that wants the lock. A run takes over a lock, or plans over one, only when its own clock reads at least 60 seconds past the lock's expiry, and `rollout state unlock` without `--force` waits the same minute. So the clocks of your runners, and of any machine where someone runs rollout by hand, must agree to within that minute. A clock that runs more than a minute ahead of the holder's can take the lock while the holder is still sending.

**One concurrency group for every writer.** The group must hold every writer for an environment, not only the deploy job: the deploy job, any other workflow that applies, `rollout import`, the `rollout state` commands that write (`bind`, `unbind`, `mv`, `rollback`, `push` and `pull`), and a person running rollout by hand, who should do so when no job is running or queued. An import or a state command that is not in the group can make a running apply's next save of state fail, and the apply then stops. Each of these takes the lock for its writes and stops if another run holds it, but that is the backstop: the group is what keeps them apart.

**Do not run `rollout import` from a job.** Import writes in three steps (it moves its files into the project, writes `rollout.yml`, and saves state), and a job that is killed or cancelled between two of them leaves files that nothing names, or labels that state may not bind, which the next plan would create again. It is for a person who reads what it says. After an import that was stopped or killed, run `rollout import` again before any apply (see [State](state.md#if-state-is-lost)).

A killed run can leave its lock behind. Once you know the run has stopped:

```
rollout state unlock --env staging
```

With no lock this succeeds and says so. It removes a lock that expired at least a minute ago, but refuses a live one, or one that expired less than a minute ago, with exit 1. Only when the holder is dead, remove a lock that is still held:

```
rollout state unlock --env staging --force
```

Apply saves changed state after each resource, and saves a newly created ID before attempting the resource's remaining writes. If that save fails, apply stops with an error that names the item and how to adopt it (`rollout state bind <address> <id>`), and, for a definition that says so, first sends what must not wait for the save: a campaign the project wants paused is made running and paused by an update straight after, and that pause goes out even when the ID could not be saved, so that the campaign is not left running with no run able to pause it (the record of the started create holds its address). The message ends with what was sent, or why not. A save whose outcome is not known (it failed after an attempt that may have been carried out, or it was carried out and Roblox's answer could not be read) stops the run: nothing more is sent or saved, and the message says `Whether the state was saved is not known` and to check `rollout state show` for the serial it names. A save that Roblox carried out and answered with a failure, and whose retry was refused, is found made, and apply says so on standard error: `note: the save of the state was sent more than once: ...`. It does not wait until the whole deploy succeeds. Completed writes stay on Roblox after failure or cancellation; there is no automatic undo. A process killed between a successful create and its state save can still leave an item without a binding, so inspect the next plan before rerunning:

```
rollout plan --env staging
rollout apply --env staging --yes
```

The new plan reads current values and the saved bindings. If it offers to create an item that already exists, repair state first, as below. A create that was started and never recorded is not offered again: the plan skips it, says `a previous run started creating <address> and did not record the outcome`, and tells you to look on Roblox and run `rollout state bind <address> <id>` or `rollout state unbind <address>`. Until you do, every `rollout apply` for that environment exits 1 with the last line `N create(s) started by an earlier run need settling: see above.`, so a deploy job does not stay green over it, and `rollout plan --detailed-exitcode` exits 2. That holds when the label has since been taken out of `rollout.yml` or renamed: the plan then lists the record under `Creates an earlier run started and never recorded:`, and makes no create and no replacement in that section until it is settled, since a create under the new label may be the same item. If the label was renamed and the item is on Roblox, bind it under the new label first and then forget the old one (`rollout state bind <section>.<new label> <id>`, then `rollout state unbind <address>`): binding the old address to it would have the next apply take it down and create another under the new label. The plan says which command fits which case, in the order to run them.

## A nightly check

Use the check command to find API fields that no longer match rollout's definitions:

```
rollout check --project . --env staging
```

It sends GET requests only, uses the project's patches, and writes nothing on Roblox or on disk. It checks definitions rather than comparing live values with your desired settings. By default it visits every kind and reads up to five items per non-singleton kind, in its source's order. With `--project`, it also checks kinds Roblox cannot list, such as assets, by the IDs bound in the selected environment's state, and kinds with `id: label`, such as config repositories, by the labels in the project after environment overrides; a kind with a list still uses that list. State in a data store, the default, is read as the state entry with a GET, and requires `ROLLOUT_API_KEY`; `state: local` is a file read. Without `--project`, these additional kinds remain unavailable and state is not read. Use `--kind` to select kinds, `--limit` to change that count, and `--json` for a JSON report whose per-kind `source` is `list`, `state` or `project`.

The report counts `ok`, `unset`, `missing`, `unreadable` and `unavailable` properties. Missing or unreadable fields make it exit 1. No such mismatch means exit 0, even when reads were unavailable or no items could be checked; read the final count of kinds that could not be checked. That count includes kinds with `no items in state`, `none named in the project`, or only items `not on Roblox yet`: for a project-named item, a 404 from its first non-optional read source means it is not on Roblox yet, rather than a mismatch. State that cannot be opened or read makes only the kinds that need it `unavailable`, with a reason. Setup errors also exit 1, without a report; usage errors exit 64.

The repository's [live.yml](../../.github/workflows/live.yml) is an example of scheduling this nightly and opening or updating a `live-desync` issue. It checks that its secrets exist, builds from source, runs outside the checkout with an explicit universe, uploads reports, and validates that a JSON report exists before opening an issue for exit 1. It needs `issues: write` for that step. A project check can use `--project . --env staging` as above to include state-bound and project-named items; the repository's standalone check uses `--universe` because it needs no project.

## Example: GitHub Actions

This example has not been run. Save it as `.github/workflows/rollout.yml` in your game repository after preparing the test experience and its state.

It assumes:

- Your imported project is at the repository root, keeps its state in a data store (`state: datastore`, or no `state` at all) and says `auth: key-only`, and has an environment called `staging`. Keep the imported resource sections and bindings.
- Files referenced by the project are committed. If they are generated, add your game's build step before plan and apply.
- The repository variable `ROLLOUT_VERSION` names the rollout release both jobs install, such as `0.1.0`.
- Repository secrets `ROLLOUT_PLAN_API_KEY` and `ROLLOUT_DEPLOY_API_KEY` hold the keys for this test experience. Give the plan key the required reads, including reading state, and the deploy key the apply and state scopes doctor lists.
- Pull requests from this repository are trusted to use the plan key. The plan job below excludes forks; it uses `pull_request`, not `pull_request_target`.

The workflow needs only `contents: read`: state is in the experience, reports are artifacts, and it posts no comments or issues. Use the same deploy concurrency group in any other workflow that deploys this environment.

```yaml
name: Rollout staging

on:
  pull_request:
  push:
    branches: [main]

permissions:
  contents: read

jobs:
  plan:
    if: github.event_name == 'pull_request' && github.event.pull_request.head.repo.full_name == github.repository
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false

      - name: Install rollout
        shell: bash
        env:
          GH_TOKEN: ${{ github.token }}
          ROLLOUT_VERSION: ${{ vars.ROLLOUT_VERSION }}
        run: |
          set -euo pipefail
          test -n "$ROLLOUT_VERSION"
          archive="rollout-${ROLLOUT_VERSION}-linux-x86_64.zip"
          mkdir -p "$RUNNER_TEMP/rollout"
          cd "$RUNNER_TEMP/rollout"
          gh release download "v${ROLLOUT_VERSION}" --repo nightcycle/rollout --pattern "$archive" --pattern SHA256SUMS
          grep "  ${archive}\$" SHA256SUMS | sha256sum --check -
          unzip -q "$archive"
          chmod +x rollout
          printf '%s\n' "$RUNNER_TEMP/rollout" >> "$GITHUB_PATH"

      - name: Plan
        shell: bash
        env:
          ROLLOUT_API_KEY: ${{ secrets.ROLLOUT_PLAN_API_KEY }}
        run: |
          set -euo pipefail
          test -n "$ROLLOUT_API_KEY"
          status=0
          rollout plan --env staging --detailed-exitcode > "$RUNNER_TEMP/rollout-plan.txt" 2> "$RUNNER_TEMP/rollout-plan-errors.txt" || status=$?
          cat "$RUNNER_TEMP/rollout-plan.txt"
          cat "$RUNNER_TEMP/rollout-plan-errors.txt" >&2
          case "$status" in
            0|2)
              # Exit 2 means the plan has changes, or holds back a create an earlier run started; a usage error exits 64.
              grep -q '^rollout plan: staging (universe ' "$RUNNER_TEMP/rollout-plan.txt"
              grep -q '^Plan: ' "$RUNNER_TEMP/rollout-plan.txt"
              ;;
            *) exit "$status" ;;
          esac

      - name: Upload plan for review
        if: always()
        uses: actions/upload-artifact@v4
        with:
          name: rollout-staging-plan
          path: |
            ${{ runner.temp }}/rollout-plan.txt
            ${{ runner.temp }}/rollout-plan-errors.txt
          if-no-files-found: ignore

  apply:
    if: github.event_name == 'push' && github.ref == 'refs/heads/main'
    runs-on: ubuntu-latest
    concurrency:
      group: rollout-deploy-staging
      cancel-in-progress: false
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false

      - name: Install rollout
        shell: bash
        env:
          GH_TOKEN: ${{ github.token }}
          ROLLOUT_VERSION: ${{ vars.ROLLOUT_VERSION }}
        run: |
          set -euo pipefail
          test -n "$ROLLOUT_VERSION"
          archive="rollout-${ROLLOUT_VERSION}-linux-x86_64.zip"
          mkdir -p "$RUNNER_TEMP/rollout"
          cd "$RUNNER_TEMP/rollout"
          gh release download "v${ROLLOUT_VERSION}" --repo nightcycle/rollout --pattern "$archive" --pattern SHA256SUMS
          grep "  ${archive}\$" SHA256SUMS | sha256sum --check -
          unzip -q "$archive"
          chmod +x rollout
          printf '%s\n' "$RUNNER_TEMP/rollout" >> "$GITHUB_PATH"

      - name: Save state before applying
        shell: bash
        env:
          ROLLOUT_API_KEY: ${{ secrets.ROLLOUT_DEPLOY_API_KEY }}
        run: |
          set -euo pipefail
          test -n "$ROLLOUT_API_KEY"
          rollout state show --env staging --json > "$RUNNER_TEMP/rollout-state-before.json"

      - name: Upload state copy
        uses: actions/upload-artifact@v4
        with:
          name: rollout-staging-state-before
          path: ${{ runner.temp }}/rollout-state-before.json
          if-no-files-found: error

      - name: Stop on a plan that has a note
        shell: bash
        env:
          ROLLOUT_API_KEY: ${{ secrets.ROLLOUT_DEPLOY_API_KEY }}
        run: |
          set -euo pipefail
          test -n "$ROLLOUT_API_KEY"
          rollout plan --env staging --json > "$RUNNER_TEMP/rollout-plan.json"
          # The plan has `notes` only when reading the project had something to say, such as an
          # `optional` include that found no file. Apply would go on without those files and remove
          # what only they hold, and nobody is here to read the note, so the job stops. A project
          # with no `$include` never has one, and this step passes.
          if ! jq -e 'has("notes") | not' "$RUNNER_TEMP/rollout-plan.json" > /dev/null; then
            jq -r '.notes[]? | "note: " + .' "$RUNNER_TEMP/rollout-plan.json" >&2
            echo "Not applying: the plan has a note, or its report could not be read." >&2
            exit 1
          fi

      - name: Apply
        shell: bash
        env:
          ROLLOUT_API_KEY: ${{ secrets.ROLLOUT_DEPLOY_API_KEY }}
        run: rollout apply --env staging --yes
```

Reviewers can read the plan step's log or download `rollout-staging-plan`. A changed plan passes the job after producing its report; changes are expected in a pull request. A passing job still needs review of skips and warnings.

The deploy job's "Stop on a plan that has a note" step runs `rollout plan` once more before `apply`. A note comes from reading the project's files and variables, and `apply` reads them again in the next step, so a note the step finds is one that `apply` would have gone on past. If a path in `rollout.yml` names an environment variable (`${SEASON}`), give both steps the same value, so that they read the same files.

## When something goes wrong

**The plan shows skipped properties.** Read each `?` line and standard error. Missing scopes, missing cookies and unreadable fields do not fail the plan. Run doctor for the same environment, fix the reason, and plan again:

```
rollout doctor --env staging
rollout plan --env staging
```

**Apply fails partway.** Read `wrote:`, `unconfirmed:`, `skipped:` and `error:` in the report. Some writes may have succeeded. Preserve any changed local state, correct the failure, and review a new plan before applying again. A state-save error needs particular care: a write may exist on Roblox without its new binding being saved.

**A lock is left behind.** Confirm that its owner has stopped, then follow the unlock commands above. Do not force-unlock a running deployment.

**State does not match Roblox.** If existing items appear as creates, stop before applying. Import again, yourself, to rebuild discoverable bindings (while a section has a create that an earlier run started and never recorded, it binds no new item in that section, and says so: settle that record first, as above), then review the resulting project and plan:

```
rollout import --env staging
rollout plan --env staging
```

For a known item, especially a kind Roblox cannot list, bind its ID explicitly:

```
rollout state bind assets.logo 123456 --env staging
rollout plan --env staging
```

Bind refuses an address that is already bound; inspect it before using unbind to change the mapping. If a previous revision has the right bindings, inspect history and preview a rollback:

```
rollout state history --env staging
rollout state rollback <revision> --env staging
```

Use a revision printed by history. If the preview is right, confirm and plan again:

```
rollout state rollback <revision> --env staging --yes
rollout plan --env staging
```

Rollback restores rollout's records as a new revision. It does not undo changes to the managed Roblox resources. See [State](state.md) for the consequences of lost or changed bindings.

**Roblox changed a field.** Follow [When Roblox changes](when-roblox-changes.md) to inspect the warning and add a project patch. Commit that patch so the next CI run uses it.
