# State

**State** is rollout's record of what it manages. It holds two things for each environment:

- **Which Roblox ID each label stands for.** Your file says `passes.vip`. Roblox knows that pass as `3001002003`. State is the link between them, and it is how rollout finds most resources on later runs. Config repositories, languages and translations use the label itself as their Roblox name and can be found without a binding; see [Labels](project-file.md#labels).
- **Which upload each local file matches.** For each file property, such as a pass icon, state keeps a hash of the local file and the ID Roblox gave the upload. That is how a plan can tell that you changed `passes/vip.png`, or that someone replaced the icon on Roblox.

State also records a serial number, when it was last written and by which version of rollout. It holds no credentials.

## Where it is kept

By default, state is kept in a Roblox data store in the experience each environment describes. The data store is named `rollout`, with an entry named `state` and a separate entry named `lock`. These names are fixed for now. Each environment uses its own `universe` from `environments`, so each has its own state, and there is nothing to merge between branches. Environments that name the same universe share the same state.

The project file says so with a top-level setting, beside `environments` and `auth`. `rollout init` writes it, with a comment:

```yaml
state: datastore
```

Leaving out `state` means the same thing. To keep state in the project folder instead, set:

```yaml
state: local
```

No other value is accepted. The setting applies to every environment. A file that sets `state` either way is never questioned; one that leaves it out is looked at once more when it already has state in its folder, as [described below](#a-project-that-has-state-in-its-folder).

The backend was checked against Roblox on 2026-12-01, in a sandbox experience: more than a hundred saves, applies started at the same moment, a dead run's lock, a rollback and a restore. The [verification report](../09-verification.md#first-live-writes-on-2026-12-01) has what was run, and no command warns about it any more. Applies started at the same moment were refused by the lock, all but one. A lock cannot recall a request Roblox has already been sent, so run one rollout job at a time for an environment: see [Continuous deployment](continuous-deployment.md). Roblox keeps about one revision of an entry per hour, so `history` and `rollback` reach back by the hour, not by the save.

### What state in a data store needs

With state in a data store, rollout reads and writes state in that universe, and does not read or write `.rollout/state/`. Machines and CI runs using the same project and environment use the same state. Every command that reads state needs `ROLLOUT_API_KEY`, and the key needs read and write on the experience's data stores; a cookie alone is not enough. That is `plan`, `apply`, `import` and `outputs`, and `state show`, `history`, `rollback`, `mv`, `bind`, `unbind` and `unlock`. When the key is missing, or Roblox refuses it for the data store (HTTP 401 or 403), the error says what to do about it. With no key:

```
error: this project keeps its state in a Roblox data store, which needs ROLLOUT_API_KEY. Set it and grant the key read and write on the experience's data stores, or add `state: local` to rollout.yml to keep state in the project folder.
```

When Roblox refuses the key, Roblox's own answer comes first, then:

```
Roblox refused the API key for this project's data store: grant the key read and write on the experience's data stores, or add `state: local` to rollout.yml to keep state in the project folder.
```

`rollout doctor --env production` lists the scopes from the pinned spec, including the data store scopes for a project that keeps state in a data store: `universe-datastores.objects:read`, `:create`, `:update`, `:delete`, `universe-datastores.versions:list` and `:read`, and `universe-datastores.control:create`. The delete permission is for releasing the lock. Roblox asks for `universe-datastores.control:create` when the first save makes the data store, and for `universe-datastores.versions:read` when an earlier version of the state is read. Doctor also reads the state entry with the key, and reports the answer among the credentials, as it reports the key and the cookie:

```
Credentials
  API key: ok - experience 5678901234 is readable
  cookie:  not set
  state:   ok - data store `rollout` in universe 5678901234 is readable; it holds no state yet
```

`it holds no state yet` is not a refusal: a project's first run finds the data store empty. A 401 or 403 makes doctor fail, with the same advice as above (`state:   failed - the API key was refused for data store ... (HTTP 403): grant the key ...`), and with no key it fails the same way and sends nothing. The check is one read. It shows nothing the entry holds, and it does not prove that the key may write: only a write does. Whether the first write to a data store that does not exist needs another permission is still untested; the sandbox's key had every permission. Game scripts can also access this data store; reserve it for rollout and keep secrets out of it.

With `state: local`:

- Do not delete `.rollout/state/`. Without it, rollout no longer knows which IDs your labels stand for. See [If state is lost](#if-state-is-lost).
- If you work on more than one machine, you have to share the folder yourself. Separate copies can disagree about what exists. Keep it in shared storage or version control, and take care that only one person applies at a time. See [what to put in `.gitignore`](#gitignore-with-local-state).
- `state ...` and `outputs` need no credentials and make no network requests, except for `state push` and `state pull`.

The folder is one per environment:

```
.rollout/state/production/
├── state.json         the current state
├── history/           one file per revision
├── lock.json          present while a state change holds the lock
└── state.lock         an empty file the system locks while state is being changed
```

`state.lock` is never deleted, and it is safe to leave it out of version control. The system releases its lock when a process ends, even a killed one, so it never needs clearing. If another rollout process is changing the same folder, a command waits up to ten seconds and then stops, naming the file. A filesystem without file locking (some network shares) is refused with a message that suggests `state: datastore`. A `.guard` file left by an older rollout is no longer used and can be deleted.

### `.gitignore` with local state

`rollout init` adds `.env` and `.rollout/` to `.gitignore` (whichever is missing). What to do with the `.rollout/` line depends on how you work:

- **One person at a desk:** keep the line, so the folder stays out of git, and never delete the folder. Back it up if you cannot afford to lose it (see [If state is lost](#if-state-is-lost)).
- **Continuous deployment, or more than one machine:** commit `.rollout/state/<env>/state.json` and `history/`, and ignore only the lock files and the temporary files a run that was stopped can leave. Replace the `.rollout/` line with these lines (see [Commit the local folder](continuous-deployment.md#commit-the-local-folder)):

```
.rollout/*
!.rollout/state/
.rollout/state/*/lock.json
.rollout/state/*/state.lock
.rollout/state/**/*.tmp
```

With either backend, `plan` reads state without writing it; `import` and `apply` save state when needed. `plan`, `import`, `apply`, `outputs` and `rollout state` print where they found it on standard error:

```
state: data store `rollout` in universe 5678901234
```

or:

```
state: local (<path>)
```

Changing the setting does not copy existing state. Use `push` or `pull` first.

### A project that has state in its folder

Local state used to be the default, so a project made then may leave out `state` and have its state in `.rollout/state/<env>/`. rollout does not move such a project to the data store without asking: the data store would be empty, and the next plan would offer to create everything again, including items Roblox cannot delete. So when `state` is not set in `rollout.yml`, the folder holds state for the environment in use, and the data store holds none for it, a command that reads state stops before it reads anything from Roblox's resources, exits 1, and says:

```
error: This project has state in .rollout/state/production/ and none in its data store. Leaving out `state` in rollout.yml now means the data store.
To keep the state where it is, add `state: local` to rollout.yml.
To move it, run: rollout state push --env production
```

Either answer ends it. Adding `state: local` keeps the project as it was. Running `rollout state push --env production` copies the folder's state to the data store; from then on the data store has state, and nothing more is said. The folder's state is not used after that, and it is not deleted. `state push` and `state pull` copy in their own directions whatever `state` says, so both work while the project is stopped. A folder that has no state for the environment, or a data store that already has state, is not a reason to stop. Only the environment in use is looked at: state for `production` in the folder does not stop a run for `staging`. A state file that is there and cannot be read counts as state, so that it is not walked away from.

## `rollout state push` and `rollout state pull`

To copy the local state to the experience's data store:

```
rollout state push --project my-game --env production
```

After it succeeds, the project uses the data store: leave out `state`, or set `state: datastore`. To copy back to the local folder:

```
rollout state pull --project my-game --env production
```

Then set `state: local`: leaving out `state` now means the data store. `--project` defaults to the current folder; `--env` is required.

These commands always use these directions, whatever `state` currently says, and both need the API key. They copy the current snapshot only, including file bindings. They do not delete anything from the source, copy its history, or change `rollout.yml`.

If the destination already holds state, the command refuses with exit code 1. Read both copies before deciding which to keep. To replace the destination:

```
rollout state push --env production --force
rollout state pull --env production --force
```

`--force` still takes the destination's lock and checks its version when saving. Another writer changing that version makes the copy fail. The copy is a new revision with the destination's next serial number (1 if it was empty), and keeps earlier destination revisions. An empty source is always an error, even with `--force`.

A successful push prints:

```
Copied state for production (serial 1, 3 resources) from local to data store.
```

A pull says `from data store to local`. Both print the two storage locations on standard error.

## `rollout state show`

```
rollout state show --env production
```

```
state for production: serial 7, written 2026-12-01T10:00:00Z by rollout 0.1.0

experience  ->  5678901234
passes.vip  ->  3001002003
    icon: 41ab8c…  ->  987654
places.start  ->  7001002003
    file: 9f2c11…  ->  57
```

Each `label -> ID` line is a binding. The `experience` entry is the universe ID. The indented lines are file bindings: the first six characters of the file's hash, and the ID of the upload. `(thumbnail copy)` after one means the file import saved was a re-rendered thumbnail, not the original.

If there is no state yet, it prints `no state for production yet`.

`--json` prints the state file's own JSON, and `null` if there is none. `--revision <version>` shows an earlier revision instead of the current one (a version from `history`).

## `rollout state history`

```
rollout state history --env production
```

```
0000000007  serial 7  2026-12-01T10:00:00Z  rollout 0.1.0
0000000006  serial 6  2026-11-30T18:22:10Z  rollout 0.1.0
0000000005  serial 5  2026-11-29T09:15:00Z  rollout 0.1.0
```

Newest first. Every `import` writes a revision, and so does an `apply` that changes something (an apply may write several). The first column is the version to give `show --revision` and `rollback`. `--json` prints the same as a JSON list. 

With state in a data store the versions are Roblox's revision IDs, and the list comes from Roblox without each revision's contents, so the serial is shown as `?` and there is no writer; `rollout state show --revision <version>` reads one in full. Roblox also keeps fewer revisions than rollout makes saves. In a live check on 2026-12-01, forty saves in two different hours left two revisions, one for each hour, so history and rollback reach back by the hour, not by the save.

## `rollout state push --from`

```
rollout state push --from .rollout/rollback/production-serial-9.json --env production --yes
```

Writes the state in a file as the new current state, for whichever store the project uses. It shows the difference in bindings first and asks for `--yes`, as `rollback` does; takes the lock; raises the serial; and keeps the state it replaces in `.rollout/rollback/`. A file is a state only if rollout reads it without repairing anything (a whole-number `format` it knows, a `resources` object, and every binding an object with a text `id`); anything else is refused before anything is shown or kept, as `<file> is not a rollout state file: <reason>`, and nothing changes. If another run saves the state after the difference was shown, nothing is replaced: `state for <env> changed after it was shown (someone else saved it). Nothing was replaced; run the command again.` Without `--from`, `push` copies the local state to the data store, as described above.

## `rollout state rollback`

```
rollout state rollback 0000000005 --env production
```

Rollback writes an earlier revision back as a new revision. It shows what would change and asks you to add `--yes`:

```
Roll back state for production to revision 0000000005 (serial 5, written 2026-11-29T09:15:00Z by rollout 0.1.0):

  - passes.new  ->  777
  + passes.old  ->  555
  ~ passes.vip  files differ
  ~ places.start  ->  5 (now 6)

This changes only rollout's record of which Roblox IDs its labels stand for. Nothing on Roblox is changed.
Run again with --yes to roll back.
```

The marks are:

- `+` a binding that comes back;
- `-` a binding that goes away;
- `~ ... (now 6)` a label that will point at a different ID;
- `~ ... files differ` the recorded file hashes differ.

Without `--yes` the command exits 1 and writes nothing. With it:

```
rollout state rollback 0000000005 --env production --yes
```

```
Rolled back. State for production is now version 0000000008 (serial 8).
```

If the revision already matches the current state it says so and does nothing.

Before it writes, rollback saves the state it is about to replace as a file in the project, `.rollout/rollback/<env>-serial-<n>.json`, and says so: `The state this replaces is kept in <path>.` With state in a data store Roblox keeps about one revision an hour, and the rollback's own save could push the revision it replaced out of the history; the file is the way back, with `rollout state push --from <file>`. If another run saves the state after the difference was shown, nothing is replaced, the file just written is removed, and the command fails with `state for <env> changed after it was shown (someone else saved it). Nothing was replaced; run the command again.` Rollback changes state only. It does not undo changes to the managed resources, so use it with care. For kinds whose IDs come from state, a label that rollback removes from state is planned as a create on the next run, unless required fields are missing. Applying that can make a second copy on Roblox. Configs, languages and translations are looked up by their Roblox names instead. Run `rollout plan` after a rollback and read it before you apply.

## `rollout state mv`

For a kind whose IDs come from state, renaming a label in `rollout.yml` is, to rollout, a removal of the old label and a creation of the new one. For a pass, that takes the old one off sale and makes a second. To say that a label was only renamed, move its binding in state:

```
rollout state mv passes.vip passes.founder --env production
```

```
Moved passes.vip to passes.founder in state for production. Rename it in rollout.yml too, or the next plan will offer to create passes.vip again.
```

The binding keeps its Roblox ID and its file bindings. The move is saved as a new revision, under the state lock, and changes nothing on Roblox. Then rename the label in `rollout.yml`, and run `rollout plan`: it should show no create and no removal for it.

- Both addresses must be in the same section: `passes.vip` can move to `passes.founder`, not to `badges.founder`.
- `experience` and the other single resources have no label, so they cannot be moved.
- The old address must be bound in state, and the new one must not be. Each of these is an error that names the address, and nothing is written.
- `--project <dir>` and `--env <name>` work as for the other `state` commands. `--env` is required.
- If someone else holds the lock, the command stops, as `rollback` does.

An address that has a create whose outcome was never recorded cannot be moved, and nothing can be moved onto it: settle it first with `rollout state bind` or `unbind` (with `--force`, or the old ID, for an address that is bound), as the message says.

This is not a way to rename a config repository or a language code. Their labels are Roblox names; moving a binding does not rename anything on Roblox.

## `rollout state bind` and `rollout state unbind`

Some things already exist on Roblox, and some kinds cannot be listed at all: an uploaded asset belongs to its creator, and Roblox offers no dependable list of them. To manage an item that already exists, tell rollout which label stands for it:

```
rollout state bind assets.logo 123456 --env production
rollout state bind assets.logo 777 --force --env production
```

The second form is for a label that is bound to another ID already, or for an ID that another label of the section is bound to: see the end of this section.

```
Bound assets.logo to 123456 in state for production. Add it to rollout.yml, then run rollout plan to see how it differs.
```

From then on rollout manages `assets.logo` without creating it. Add the label to `rollout.yml`, then run `rollout plan`: it reads the item by its ID and shows how it differs from what you wrote.

**A create that was started and never recorded.** Before an apply creates anything, it records in state which items it is about to create. If the run dies between Roblox creating an item and rollout saving its ID, that record stays, and `rollout state show` lists it under pending creates. The next plan will not create the item again; it says:

```
a previous run started creating passes.vip and did not record the outcome. If it exists on Roblox, adopt it with rollout state bind passes.vip <id>; if it does not, clear this with rollout state unbind passes.vip.
```

Look on Roblox, then run the one that fits. If the label is still in `rollout.yml` when you clear the record, the next apply creates the item again: take the label out of the file first when the item is already managed under another label (below). This matters because most of what rollout creates cannot be deleted: a second pass would be there for good. Until you do, a plan that has such an address is not clean: `rollout apply` carries out the rest of its plan and then exits 1 with the last line `1 create(s) started by an earlier run need settling: see above.` (the number is how many addresses wait; with nothing else to do it prints the plan and that line, asks nothing and writes nothing), so a CI job does not report success over it, and `rollout plan --detailed-exitcode` exits 2. A plan without the flag still exits 0. `rollout import` does not settle such a record. While a section has one whose address is bound to nothing, import binds no new item in that section, whatever label the item would have got: the item the create made may be any item Roblox has that state does not bind, and an import that bound it under a label of its own would leave two labels for one item once you settled the record. It adds no label for such an item to `rollout.yml`, downloads none of its files, and says so once for the section among the things it skipped (`passes: no new item imported while passes.vip, a create an earlier run started, is unsettled: the item it made may be among the items left out: 555 ("VIP"). Settle it as rollout plan says, then import again.`; with several records they are named together, and the items left out are listed, the first five and then how many more). An item that state binds already is read as usual, and so is any item in another section. An address that is bound already to the item import found keeps its record too, and import says that the record is still there. A `rollout state rollback` to an older revision can bring back a record that was settled since: clear it the same way. `rollout state show` lists the records under `pending creates`, with the commands that settle one (`--force`, or the old ID again, for an address that is bound).

For an upload (a homepage thumbnail), settling it as that line says makes no second upload: the record keeps the hash of the file the create sent, and `rollout state bind` records that file as the new item's, so the next plan has no change; for a replacement that was started, `rollout state bind <address> <id> --force` also records the old item as `<address>~old=<new ID>`, which the next plan removes once the new item is approved ([Homepage thumbnails](project-file.md#homepage-thumbnails)). `rollout state show` says so under the entry.

**Adopting an item with the file the project names: `--file-is-current`.** For a kind with a file property (a homepage thumbnail's `image`, a pass's `icon`), a label bound by hand has no record of a file, so the first plan sees a file rollout has not uploaded and plans a replacement. Roblox may re-encode an image it is given (it does for a homepage thumbnail), so rollout cannot tell by the bytes which item holds which file, and `rollout import` cannot do it for you. Say so yourself:

```
rollout state bind homepageThumbnails.hero 0f8fad5b-d9cb-469f-a165-70867728950e --file-is-current --env production
```

```
Bound homepageThumbnails.hero to 0f8fad5b-d9cb-469f-a165-70867728950e in state for production. Add it to rollout.yml, then run rollout plan to see how it differs.
Recorded the file the project names now (image: art/hero.png) as 0f8fad5b-d9cb-469f-a165-70867728950e's own, so the next plan has no change for it and uploads nothing. Roblox's identity for it was not read: the next apply reads it from Roblox and records it, and the plan compares it as usual after that.
```

The label must be in `rollout.yml` (with its file) first, and its kind must have a file property; otherwise the command refuses, with the reason, and saves nothing. The label may be bound to that ID already (after `rollout state mv`), and then only its file record is replaced. The record has the file's hash and the identity `unread`, because a bind reads nothing from Roblox. Until an apply has read the item, a plan takes the file as the item's own and says so in a note under the resource (`image: the file is recorded as the item's own, but its identity was never read from Roblox ...`); the first `rollout apply` after it, even when the plan has no change (it asks nothing and changes nothing on Roblox), records the identity Roblox shows, and from then on a change of the file on Roblox is a change in the plan, as for any file. This is so for every kind with a file, and for the file record `rollout state bind` carries over from a started create (above). `rollout state show` lists the identity as `unread` until then.

**A held record of a replacement, and what binding a label back does.** When a replacement keeps the old item as a record (`homepageThumbnails.hero~old=<new ID>`: the new thumbnail is still in review), the record keeps the file record the label had for the old item. `rollout state bind homepageThumbnails.hero <old ID> --force` gives the label the old item back, **puts that file record back**, settles the record, and records the new item as `homepageThumbnails.hero~dropped=<new ID>`, which the next plan removes like any item the project does not have (`rollout state unbind` of that address keeps it on Roblox, unmanaged); the command says each of these. A record made by `rollout state bind <label> <new ID> --force` from a replacement that was started (not finished by an apply) has the file record too, so this works the same for it. Binding the label to `<new ID>` again forgets the `~dropped` record (the command says so), and a plan never removes a record while a label of the project is bound to its ID: it holds it, with a `(held record)` note, and says how to settle it. This settling is for kinds whose replacement waits for the list (homepage thumbnails); for a localization entry, binding a label back to its old entry leaves the `~old` record, and `rollout state unbind <the record>` forgets it, as the plan says. `rollout state unbind <the record>` instead keeps the old item on Roblox, unmanaged, and changes nothing else. The plan says what a held record waits for and which commands settle it ([Homepage thumbnails](project-file.md#homepage-thumbnails)), and a record that waits for a person (its label bound to nothing, or a label bound to the old item) is also a note of `rollout plan --json`, so a deploy job that stops on notes stops.

**Taking a label out of `rollout.yml`, or renaming it, does not make that record go away.** If `vip` is removed or renamed while its create is unsettled, nothing in the project names the record, and the plan lists it under a heading of its own instead:

```
Creates an earlier run started and never recorded:
  passes.vip: a create was started by an earlier run and not settled; its label is no longer in rollout.yml. Settle it. If Roblox has the item and rollout.yml names it under another label now: rollout state bind passes.<that label> <id>, then rollout state unbind passes.vip, in that order. If Roblox has it and the project should not: rollout state bind passes.vip <id>, and the next apply removes it as it removes anything taken out of rollout.yml. If Roblox does not have it: rollout state unbind passes.vip.
```

It counts as the others do (the last line of `rollout apply`, exit 1, and exit 2 for `rollout plan --detailed-exitcode`). And until you settle it, rollout makes no create and no replacement in that section, because a create under the new label may be the very item the record stands for: each is skipped with `not created while passes.vip, a create an earlier run started, is unsettled: it may be this item under another label`, and a replacement's old item is not removed while it is held. An update or a removal in the section goes on, and so does a create in another section. Which command settles it depends on what you find on Roblox:

- **The item is there, and `rollout.yml` names it under another label.** This is the usual case after a rename (`vip` became `vipPass`). Bind the item under the label the project has now, then forget the old one, in this order:

  ```
  rollout state bind passes.vipPass 3001002003 --env production
  rollout state unbind passes.vip --env production
  ```

  The order is what keeps every step safe. After the bind, the item is bound under the new label and the record is still there, so a run between the two commands creates nothing in `passes` (the record keeps the section waiting) and updates `passes.vipPass` like any bound pass. Unbinding first would clear the record while `vipPass` is not yet bound, and a run in between would find a label to create and make a second pass. Binding `passes.vip` to the item instead would make the next apply take that pass off sale (its label is not in the project) and create another for `vipPass`: a second pass, which cannot be deleted.
- **The item is there, and the project should not have it.** `rollout state bind passes.vip 3001002003 --env production`. The label is not in `rollout.yml`, so the next apply removes the item, as it removes anything taken out of the file.
- **Roblox does not have it.** `rollout state unbind passes.vip --env production`. The record is cleared, and nothing on Roblox changes.

Once the record is settled, the next run creates what the project asks for.

**A replacement that was started.** A kind that replaces an item (no built-in kind does now; a patch file can restore one) makes the new item first and removes the old one after. If that stops in between, the address is still bound to the old item, and the new one may exist. The plan says so, and `rollout state bind passes.vip <id>` is refused for an address bound to another ID (see below): adopt the new item with `--force`, or give the address the ID it has to keep the old item and clear the record. `rollout state show` and `rollout state mv` say the same. If the label has also left `rollout.yml`, the plan removes the old item, as it removes anything taken out of the file, and the address is not bound after that run; the plan says to settle the record once that apply has run, not before, because binding the address to another ID while it is still bound to the old item would leave the old item on Roblox, unmanaged, and not removed. After that run the record is like any started create whose label is gone, above. While such a record is unsettled, a replacement in its section waits as a create does.

A config repository, a language and a translation are known by their names, so there is no ID to choose: `bind` accepts only the label itself for them, and refuses anything else with `configs.InExperienceConfig is named by the project: its ID is its label.` For a config, naming it in `rollout.yml` and running `rollout import` does the same and reads its values too.

To forget a label without touching Roblox:

```
rollout state unbind assets.logo --env production
```

```
Forgot assets.logo (was 123456) in state for production. Nothing on Roblox was changed.
```

- The address needs a section and a label, such as `assets.logo`. `experience` and the other single resources cannot be bound or unbound by hand.
- `bind` refuses an address that is bound to another ID, and says what it is bound to and that the item with that ID stays on Roblox, unmanaged, if the binding is replaced: rollout stops managing it and nothing removes it. Pass `--force` to replace the binding; it says `Replaced the binding to <id>: that item is still on Roblox, and rollout no longer manages it.` Running `unbind` first has the same effect on the old item. An address bound to the ID it is given is refused too, as already so, unless a replacement that was started is waiting on it: then binding it to that ID clears the record and keeps the binding, with no `--force`. `bind` also refuses an empty ID.
- `bind` refuses an ID that another address of the same section is bound to, and names that address: two labels for one item mean that taking either out of `rollout.yml` removes the item the other still wants. The message says to move the binding with `rollout state mv <other> <address>`; when the address it was asked to bind has a create that was started and never recorded, it says instead that the record may be that item, which has a label already, and that the record is what to clear, with `rollout state unbind <address>`. **If that label is still in `rollout.yml`, take it out of the file first, and clear the record after that.** The message says so when it sees the label there, and why: with the record cleared and the label still in the project, the next apply creates the item again, and Roblox either answers with the item it already made (a campaign's create carries a key that Roblox honours for a day), which apply refuses to bind under a second label, so that the create fails and the record comes back, or makes another one, which most kinds cannot delete and a campaign spends again. To give the item the label `<address>` instead of `<other>`, take `<address>` out of `rollout.yml`, clear the record with `rollout state unbind <address>`, run `rollout state mv <other> <address>` (which refuses an address that still has a record, so the record goes first), and name the item `<address>` in `rollout.yml` in place of `<other>`. Pass `--force` to bind it all the same; it says `<other> is bound to <id> too: both addresses now stand for one item, so taking either out of rollout.yml removes the item the other still wants.` An ID that only an address of another section is bound to is not in the way: a pass and an asset with the same number are two different items.
- `unbind` refuses an address that is not bound. If the label is still in `rollout.yml`, the next run plans a create for a kind whose ID comes from state, unless required fields are missing. Configs, languages and translations are looked up by their Roblox names instead.
- Both are saved as a new revision under the state lock, and neither changes the managed resources. With local state they make no network requests; with data store state they read and write the state and lock entries. `--project <dir>` and `--env <name>` work as for the other `state` commands. If someone else holds the lock, the command stops, as `rollback` does.

## `rollout state unlock`

While an apply runs, it holds a lock for that environment, so two applies cannot write state at once. The lock expires after ten minutes, and the apply renews it while it runs. A renewal replaces the lock in one step, without leaving a gap for another run to take it. Once it holds the lock, apply reads the stored state again: if someone else has applied since your plan was made, it sends nothing and stops with `state changed after this plan was made (someone else applied). Nothing was sent. Run rollout apply again.` An apply that is going to write anything saves the state once before its first write, so every other plan made from the older state is refused in the same way, even when the apply only changed settings. Two runs started from the same state can therefore never both create the same item. If an apply was killed, the lock can stay behind, and the next apply stops with:

```
error: another apply holds the lock on production (owner rollout-4242-1796119200, expires 2026-12-01T10:10:00Z). If that run is dead, run rollout state unlock --env production --force.
```

```
rollout state unlock --env production
```

- With no lock: `no lock on production`.
- With a lock that expired at least a minute ago, it removes it: `removed expired lock on production (held by ..., expired at ...)`.
- With a lock that has not expired, or that expired less than a minute ago, it refuses and says who holds it, until when (or, once it has run out, `(expired at ...; it can be taken over at ...)`), and to pass `--force` if that run is really dead. Use `--force` only when you are sure no other apply is running; it ignores the minute.
- With a lock record that cannot be read (a crash left it half written, or something else wrote there), it says `the lock record for production is damaged; run rollout state unlock --env production --force` and exits 1; with `--force` it removes the record and says so. Every command that takes the lock says the same of such a record.

A plan, an apply or an import reads the lock before it reads Roblox. While another apply holds it, `rollout apply` and `rollout import` stop before reading anything: `another apply is running on production (owner ..., until ...). Wait for it to finish and run again.`; `rollout plan` goes on and warns once that the plan may be out of date before it is read. The line `Some changes may have been made before this error` is printed only when the run sent a request that was not a GET. `rollout import` writes state, so it takes the lock too, for its writes, and releases it however they end. Once it holds the lock, and before it writes `rollout.yml` or state, it reads the state again: if another job saved it while import was reading Roblox, import writes nothing and exits 1 with `state for production changed while this import was reading Roblox (someone else saved it). Nothing was written; run rollout import again.` (the files it had downloaded are not left in the project). Without that check the import would have written a label for an item the other job had bound under another label, and the next plan would have created that item a second time. The files import downloads are moved into the project only after that check, just before `rollout.yml` is written, and what follows can fail. If `rollout.yml` cannot be written, or is not what import read at the start (an import of another environment in the same folder, or an edit, made while it read Roblox: `rollout.yml changed while this import ran (another import, or an edit). Nothing was written; run rollout import again.`), or if the save of state is refused after the check all the same (another writer that does not take the lock got in between, or Roblox or the data store answered that it did not save), import puts the project back: it removes each file it moved in, puts back each file it replaced (with `--overwrite-files`) from a copy it kept before the move, and gives `rollout.yml` its earlier bytes, so that `Nothing was written` is true. Anything it cannot put back is named with its path, and the copy of a file it replaced is kept in `.rollout/` and named too. If the save fails with no answer (a transport error or a timeout), with a server error, or with a refusal that came after an attempt that may have been carried out, nobody can say whether state was saved, and a state that was saved binds the labels `rollout.yml` and the files now have, so import leaves them and says so: check `rollout state show` for the serial the message names; if it is there, nothing more is needed, and if it is not, remove the files the message names and run import again. Those are the files this import put in the project: import would skip each as a file that is there, and state holds no hash for it, so run again it downloads and records them. The message does not say to pass `--overwrite-files`, which writes over every file import downloads, your own edits of the others included. If the message says that the state stored now is not the one import sent (another writer saved it, and its serial may be the very one this save would have made), the serial says nothing: look at whether the state binds the items import found.

Roblox may carry a save of state out and then answer with a failure, or the answer may be lost. rollout sends the save again, and the retry is refused because the first attempt moved the version. That is not a refusal: import reads the state, and if it is the one it sent, the save was made, import goes on as it does after any save, and prints `note: the save of the state was sent more than once: an attempt of it was carried out although its answer was a failure or never came, and the retry was refused because that attempt had moved the version. The state stored is the one this run sent, so the save was made.` Without that, import would have put `rollout.yml` and the files back and said `Nothing was written` while the state bound what it found, and the next plan would have removed those items from Roblox, a pass taken off sale or a campaign cancelled. `rollout apply` and the `rollout state` commands that save have the same: a save that was made is not reported as lost, and each prints the same note (`rollout apply` on standard error, before its report). The lock is saved the same way, and its renewal and its release are compared the same way: an update of the lock that Roblox carried out and answered with a failure, and whose retry was refused, is read, and when the lock entry holds the record that was sent the renewal, or the release, was made. A renewal used to read as a lost lock then, and the run stopped without releasing, so that its record held the next job off for up to eleven minutes. When the entry cannot be read, or the retries end on the rate limit after an attempt that may have been carried out, nobody can say whether the renewal was made: apply stops before its next write, says `the state lock could not be renewed, and whether the renewal was made is not known, so apply stopped before its next write` (and not that another run may be writing), and releases the lock at its end, which does nothing if the record is no longer its own. A renewal that is refused is still a lost lock, and its lock is left alone.

When the outcome of a save of state is not known in a run of `rollout apply` (it failed after an attempt that may have been carried out and the entry does not show that it was made, or it was carried out and Roblox's answer could not be read), apply goes no further: nothing more is sent or saved, the resources it did not begin are stopped, and the lock is released. The first failure says `Whether the state was saved is not known`, and what to check: `rollout state show` for the serial the message names, or later, means the save was made; anything else means it was not; then run `rollout plan`. Before this, apply went on to the next resource, whose save met the version the run's own first attempt had made and was refused, and said that someone else had saved the state, which was not true.

A lock counts as expired only once the clock of the run that wants it reads at least a minute past its expiry. The runs that compare the time are on different machines, and the holder stops sending by its own clock, so the minute is room for the two to differ. Until then the lock is held, for a takeover, for a plan's look at it and for `unlock` without `--force`, and the message says when it can be taken over. The clocks of the machines that run rollout for one environment must agree to within that minute.

The file `state.lock` in a local state folder must not be deleted, renamed or replaced while a run is going: the system lock is on that file.

## `rollout outputs`

Your game scripts need Roblox IDs, such as a game pass ID to prompt a purchase. `rollout outputs` prints the IDs in state, keyed by label, so you do not copy them by hand.

```
rollout outputs --env production
```

`--env` is required. The command reads state only and writes nothing. With state in a data store, the default, it needs the API key and reads the state entry from Roblox. With `state: local` it needs no credentials and makes no request. All IDs are strings. There are three formats, chosen with `--format`.

`json` (the default):

```json
{
  "experience": "5678901234",
  "passes": {
    "vip": "3001002003"
  },
  "places": {
    "start": "7001002003"
  },
  "products": {
    "fiftyCoins": "4001002003"
  }
}
```

`yaml`:

```yaml
experience: '5678901234'
passes:
  vip: '3001002003'
places:
  start: '7001002003'
products:
  fiftyCoins: '4001002003'
```

`luau`:

```lua
-- Generated by rollout. Do not edit.
return {
	experience = "5678901234",
	passes = {
		vip = "3001002003",
	},
	places = {
		start = "7001002003",
	},
	products = {
		fiftyCoins = "4001002003",
	},
}
```

A label that is not a valid Luau name, such as `double-coins`, is written as `["double-coins"] = ...`.

### Using the Luau module in a game

Write the module into your game's source, then regenerate it whenever IDs change:

```
rollout outputs --env production --format luau > src/shared/Ids.luau
```

Standard output holds only the module. The `state:` line goes to standard error. Add the file to your game as a ModuleScript called `Ids` in `ReplicatedStorage`, then use it:

```lua
local MarketplaceService = game:GetService("MarketplaceService")
local ReplicatedStorage = game:GetService("ReplicatedStorage")

local Ids = require(ReplicatedStorage.Ids)

local function promptVip(player: Player)
	-- IDs are strings. Roblox's API takes numbers.
	MarketplaceService:PromptGamePassPurchase(player, tonumber(Ids.passes.vip) :: number)
end
```

Because the module is generated, do not edit it by hand. Edit `rollout.yml` and run `rollout apply`, then `rollout outputs` again.

## If state is lost

Signs: `rollout plan` shows `+ ... (create)` for resources that already exist on Roblox, because no state says they do.

Do not run `rollout apply` in that condition. It would create a second copy of every resource it can create.

To recover, import again:

```
rollout import --env production
```

Import rebuilds bindings for kinds Roblox can list, and for each config repository `rollout.yml` names. Assets cannot be discovered: restore their bindings from a saved revision or use `state bind` with their known IDs. In a project with one environment, import fills in missing values without replacing existing ones. When the project describes another environment too, it writes live differences into the selected environment's overrides and can replace values there; see [Importing a second environment](project-file.md#importing-a-second-environment). Then run `rollout plan` and review what still differs.

Some things to know:

- **A homepage thumbnail is not matched to a label by the image you uploaded.** Roblox re-encodes an uploaded image: what asset delivery serves for a thumbnail is another file than the one uploaded (a 1024 by 576 palette PNG for a 1920 by 1080 RGB one, seen on the sandbox on 2026-12-04), so `rollout import` downloads a different image from the one you uploaded, and a file you supplied never matches. Import does bind a thumbnail to a label of your project that state does not bind when the label's file holds exactly the bytes Roblox serves for it, and for a thumbnail that is only a file an earlier import downloaded (for example after state was lost, or in a second environment). After state is lost, import binds each thumbnail under a label of its own and says, for each label of yours that names a file and stays unbound, that the next plan **uploads** that file and which commands adopt a thumbnail for it: `rollout state mv` the imported label to yours, then `rollout state bind <label> <ID> --file-is-current`, and take the imported label out of `rollout.yml` ([Homepage thumbnails](project-file.md#homepage-thumbnails)).
- **Labels for ordinary listed kinds are made again from Roblox's names.** rollout does not read those labels in your `rollout.yml` when it rebuilds state; languages and translations keep their exact language codes. If you had renamed a label, such as `vip` to `vipPass`, import binds the live pass to `vip` and adds a `vip` entry to your file, next to your `vipPass`. Keep the label import chose: copy any values you want from `vipPass` into `vip`, then delete `vipPass`. To keep `vipPass` instead, move the binding with `rollout state mv passes.vip passes.vipPass --env production` and remove the extra `vip` entry. Keeping `vipPass` without moving the binding would plan a removal and a create.
- **Records.** Import skips every record state keeps (`~old`, `~refused`, `~dropped`), with a reason, and writes none into `rollout.yml`.
- **Files.** Import does not replace a file that already exists on disk unless you pass `--overwrite-files`. For a label state binds with a file record, when your project names that file at another path than import's own, import leaves the record alone, makes no download for it and says so (with `--overwrite-files` it writes the download to its own path and still records nothing): a download recorded over it made the next plan upload your file again. A file already at the path whose bytes are the ones Roblox serves (import downloads the image to compare, when state has no record of the file) is kept and recorded, as one it wrote, so the next plan has no change for it. For a kind whose item is made from a file (a homepage thumbnail), import first matches each item to a label of your project whose file has the bytes Roblox serves for it, whatever the item's place in Roblox's list, and binds the item to that label with your file recorded; only an item no label's file holds gets a label by the kind's naming rule (`rollout import` into the project that has the labels: [Homepage thumbnails](project-file.md#homepage-thumbnails)). A file whose bytes differ is skipped, the skip says so, and no hash is recorded in state, so the next plan reports `not uploaded by rollout yet` for it. Passing `--overwrite-files` records it, but replaces the local file with the copy from Roblox. Commit or back up your files first: if the import then stops before it is done, it puts the file it replaced back from a copy it kept, but keep your own. This follows from the code and has not been run against Roblox.

**Run import yourself, not from a job.** Import writes in three steps (it moves its files into the project, writes `rollout.yml`, and saves state), and a process that is killed between two of them leaves what the earlier ones did: files that nothing names, or labels in `rollout.yml` whose bindings may not have been saved, which the next plan would create again. Nothing in import makes that safe. It is for a person who reads what it says, and a job does not run it. After an import that was stopped or killed, run `rollout import` again before any `rollout apply`.

If you only lost recent changes, `rollout state history` may still have a revision to roll back to.
