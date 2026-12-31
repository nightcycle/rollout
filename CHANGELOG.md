# Changelog

## 0.12.0 (2026-12-30)

Update with `rokit update nightcycle/rollout`, then `rokit install`. Project files, patch files, credentials and state are unchanged from 0.11.1.

### Changed

- **rollout runs on the [rbx-web](https://github.com/nightcycle/rbx-web-cli) library.** The code that reads Roblox's API document and sends requests moved there, with a command line of its own, `rbx-web`.
- **Commands start faster.** The built-in patches are applied to Roblox's document in place, and the document is no longer copied for each.
- **Roblox's API document is the one of 2026-12-22** (creator-docs `09adc49`; 0.11.1 had the one of 2026-12-05). 221 operations were added and 21 removed, none that rollout uses.
- **`rollout doctor` lists two more scopes for state kept in a data store:** `universe-datastores.control:create` and `universe-datastores.versions:read`. Roblox's document now asks for the first when a save makes the data store, and for the second when an earlier version of the state is read. A key that works today needs neither for ordinary saves.

### Added

- **`rollout api call`** sends forms (`--form name=value`, `--form-file name=path`), and reads every page of a list with `--paginate`.
- **`rollout api describe`** has a `checked:` line: `documented`, `probed` or `verified`, for how far the operation has been run against Roblox.

## 0.11.1 (2026-12-08)

Update with `rokit update nightcycle/rollout`, then `rokit install`. State and project files are unchanged from 0.11.0.

**If you come from 0.10.0 or earlier, read the notes of 0.11.0 first:** `experience.visibility` is read-only since then, and a project file that holds the line is refused. This release makes that upgrade easier to check: run `rollout doctor --offline` after it.

**If a job of yours runs `rollout doctor`:** it now exits 1 when `rollout plan` would refuse the project's values in any environment, also one the job is not for.

### Changed

- **`rollout doctor` judges the project's values, for every environment.** With no request, it runs the check `rollout plan` makes of the project's values before it reads anything. An environment that `plan` would refuse is a failed check, listed under `Project values` with the words `plan` prints, and doctor exits 1, with and without `--offline`. `--json` gains `projectValues` and `warnings`, for a project only.
- **doctor says when an override takes a whole section away,** as a `warning:` line under `Project values`, for every environment. It does not change the exit code.
- **An `overrides:` with nothing under it is no overrides.** 0.11.0 refused it (`expected a map, found null`), and removing a `visibility` line and then the `experience:` above it could leave exactly that. It gets no warning: the environment takes the shared values. Any other value that is not a map is refused as before. The editor schema accepts it too.
- **`rollout import` names the overrides in an error,** as `plan` does (an error about `observe`, for one).

### Fixed

- **An error named the overrides for a line that was elsewhere,** where one label is the start of another (`vip` and `vip.gold`) and the overrides removed the shorter one.
- **An error did not name the overrides** for a key or a label with a dot in it that they set, or for an item of a list they set (`observe[0]`).

### Known limits

- **`rollout import` still does not judge the project's values.** It runs over a `visibility` line and leaves it there; doctor and plan refuse it.
- **doctor judges values, not files or state.** A file that a property names and that is missing, and state that cannot be read, are found by `plan` with no request, and doctor passes them. The error of a missing file does not name the overrides.
- **doctor's `Result:` line names one failed check.** When a credential is refused and an environment's values are too, the line says the first; `Project values` above it lists the second. The exit code is 1 either way.
- **An error can still name the overrides wrongly in odd cases:** a label that ends like a list index (`vip[0]`) where the overrides remove the label without it (`vip`), and a top-level key with a dot in it.
- **The warning of an emptied section is not in `plan --json`,** and a `null` for `observe` under `overrides` gets no warning.

## 0.11.0 (2026-12-08)

Update with `rokit update nightcycle/rollout`, then `rokit install`. State files are unchanged from 0.10.0.

**Breaking: remove the `visibility` line from `experience` in your project file.** Every earlier version of `rollout import` wrote that line. `rollout plan` and `rollout apply` now refuse a project that holds it, under `experience` or under the `overrides.experience` of the environment they run for, before they read any resource. The error says where the line is. It names one place at a time, so run `rollout plan` for each environment until none is refused.

**If that leaves `experience:` with nothing under it in an environment's `overrides`, remove that line too, and `overrides:` itself if it then has nothing under it.** A key with nothing under it is a `null`. A `null` for `experience` there takes the whole experience out of that environment: rollout reads and changes nothing of the experience there. That is what is left of the overrides an earlier import wrote for a second environment that differed only in visibility. `plan`, `apply` and `import` now warn about it each time they run for that environment. An `overrides:` with nothing under it is not a map, and rollout refuses the file: `environments.staging.overrides: expected a map, found null`.

**Why:** Roblox accepts a write of an experience's visibility and does not apply it. On 2026-12-07 the write answered success on a test experience and changed nothing, as Roblox's own document says it would. Until now a project that set `visibility: public` on a private experience got the same change in every plan and an apply that ended ok, and the experience stayed private. Whether an experience is public or private is set in Creator Hub.

### Changed

- **`experience.visibility` is read-only.** rollout still reads it. It no longer writes it, `rollout import` no longer puts it in the project file, and `rollout init`'s template no longer offers it. The reference page and the editor schema say so.
- **`experience.active` is marked as in doubt.** On 2026-12-07 Roblox refused the activate call for a test experience with a 403 (`You are not authorized to configure this universe.`), though the API key had the scope and could manage the experience. Why is not known, and deactivating was not tried. The plan prints this beside a change to `active`, either way.
- **An override that takes a whole section away is said.** When an environment's `overrides` set a section the project has to `null`, or leave its key with nothing under it, `plan`, `apply` and `import` for that environment print a `warning:` line on standard error. Nothing else changes: the section is still left out of that environment, and the exit code is the same.
- **An error about a value set under `overrides` says so:** `experience.genre (under environments.staging.overrides): ...`, where it gave the address alone.
- **The refusal of a read-only property says `remove it from the project`.** It said `rollout.yml` also when the line was in an included file.
- **The line under a plan that has a write in doubt** reads `Some of these writes are in doubt: Roblox may refuse them, or not do what they ask; each says why.` It said the writes had not been tried against Roblox, which was untrue of some.

### Known limits

- **`rollout doctor` and `rollout import` do not look at the line.** doctor says `ok` for a project that plan refuses, and import runs over the line and leaves it there. Run `rollout plan` for each environment after you upgrade.
- **The warning is on standard error only.** `plan --json` does not carry it, `rollout doctor` does not say it, and a run for another environment does not say it. A `null` for `observe` under `overrides` gets no warning.
- **An error can name the overrides wrongly where one label is the start of another.** With labels `vip` and `vip.gold`, and an override that removes `vip`, an error under `vip.gold` says `(under environments.<env>.overrides)` though the line is elsewhere. Only the message is wrong.
- **The other direction was not tried.** The write that changed nothing was private to public. The test experience could not be made public, so a write of public to private has not been run against Roblox; Roblox's document says neither is applied.

## 0.10.0 (2026-12-07)

Update with `rokit update nightcycle/rollout`, then `rokit install`. State and project files are unchanged from 0.9.0.

**An asset file of more than 20,000,000 bytes now goes to Roblox in chunks.** Roblox's guide limits one upload call to 20 MB, and 0.9.0 sent every file in one call. A file of 20,000,001 to 20,971,520 bytes, which may have gone through in one call, goes in chunks now: rollout reads "20 MB" as the smaller of its two meanings.

### Added

- **Chunked asset uploads.** An `asset` file larger than 20,000,000 bytes is sent through Roblox's multipart upload calls, in chunks of up to 16 MiB. Roblox marks these calls EXPERIMENTAL, and the plan says so beside the file, for example `sent in 3 chunks of up to 16777216 bytes (Roblox's multipart upload, EXPERIMENTAL)`.
  - **No credential leaves Roblox's API.** The chunks go to storage addresses that Roblox names. rollout sends them no API key, cookie or other header of its own, sends only to `https` addresses, and follows no redirect. Of a storage address, rollout prints the host and nothing else, in an error or anywhere else.
  - **rollout checks what it sends.** The file must be the one the plan saw, and its bytes are hashed again as they are sent. If the file changes during the upload, rollout aborts the upload and records nothing.
  - **A failed upload is aborted.** If a step fails before Roblox accepts the completion, rollout aborts the upload and records nothing. When the completion's own outcome is not known, it sends no abort, because the upload may be complete; the next plan reads what Roblox holds.
  - **With other changes to the same asset,** rollout examines the file first, then makes the ordinary update, then sends the file. If the file then fails, the error says which properties were already written.
  - **Run against Roblox:** a content update of a Model in two chunks, alone and together with a description change. Each was read back byte for byte. Creating an asset this way has not been run against Roblox.
- **For patch files and definitions: the `chunked` block** on `create` and on an update target says how a large file is sent. A project patch file for the `asset` kind can lower `above` and `chunk-size`, to try the path on a small file or on a slow connection.

### Changed

- **A file is hashed a block at a time.** `rollout plan`, `apply` and `check` no longer read a whole file into memory to hash it.

### Known limits

- **Creating an asset in chunks has not been run against Roblox,** and neither has the built-in 16 MiB chunk: the live runs used chunks of 5 MiB.
- **A chunk has 60 seconds,** as any request has, so a 16 MiB chunk needs an upload speed of about 2.3 Mbit/s. On a slower connection, lower `chunk-size` with a patch file.
- **rollout has no list of storage hosts,** because Roblox documents none. A chunk's bytes go, with no credential, to whatever `https` host Roblox's answer names.
- **An upload whose start answer was lost stays open at Roblox until it expires.** After a 5xx, rollout sends an update's start call again, and a create's start call fails. Either way, it cannot abort an upload whose operation it was never told.
- **A file that changes during the upload is noticed only after every chunk has gone.** The upload is then aborted, so the time spent on it is lost.

## 0.9.0 (2026-12-06)

Update with `rokit update nightcycle/rollout`, then `rokit install`. State and project files are unchanged from 0.8.1. A project that names `assetQuotas` in `observe` is refused by 0.8.1.

**`rollout doctor` now exits 1 when it has checked nothing against Roblox.** This covers three cases:
- no `ROLLOUT_API_KEY`;
- no environment it can choose;
- in CI, a missing secret or a detached checkout with no `--env`.

A CI step that runs doctor should give it `--env`, and the key.

### Added

- **The asset upload quota report** (`assetQuotas`). With `observe: [assetQuotas]` in `rollout.yml`, `rollout plan` and `rollout import` show the upload quotas of the experience's owner. For each quota they show:
  - the asset type and the kind of limit: on uploads, or on distributing to the Creator Store;
  - the capacity and the period, for example `audioRateLimitUpload (AUDIO/RATE_LIMIT_UPLOAD/MONTH): ... capacity: 100, period: month`;
  - the usage and the time it resets, when Roblox gives them.

  The report is read only when the project asks for it, and it changes nothing. It needs the `asset:read` scope, which an asset project already has. It was read live on the sandbox: six quotas, with no warning.
- **A group-owned experience** has no user's quota. The plan says that the report could not be listed and why, and the rest of the plan runs.
- **For patch files and definitions: `strip-prefix`.** A context value can take the text that follows a fixed prefix, for example the owner `users/123` as `123`:

  ```yaml
  context:
    user: { read: universe:/user, strip-prefix: users/ }
  ```

  A kind that is read only on request (`observed`) can now have context values.

### Changed

- **`rollout doctor` without `--env` chooses the environment as `rollout plan` does,** from the git branch.
  - Outside a git repository, or on a detached HEAD, it stops with plan's message and exits 1, `--offline` included.
  - With `--universe`, nothing changes.
- **A doctor that checked nothing against Roblox is no longer ok.** It exits 1, and `--json` gives `"healthy": false`. 0.8.1 ended `Result: ok` and exited 0. The cases:
  - **No `ROLLOUT_API_KEY`, and no `--offline`:** `Result: ROLLOUT_API_KEY is not set, so nothing that needs it was checked against Roblox: set it, or pass --offline.` A cookie that is set is still checked.
  - **No universe**, on a branch that no environment names: `Result: nothing was checked against Roblox: no universe is selected. Pass --env to choose an environment.` With no project and no `--universe`, the line ends `Pass --universe to choose an experience.`
  - **Both:** one result line says so.
- **`rollout doctor --env <name>` in a folder with no `rollout.yml`** stops as `rollout check` does, with `--env requires a project with that environment`, and exits 1, `--offline` included.
- **`rollout init`'s last line names the environment** and ends with the command, so it can be pasted: `Next: set ROLLOUT_API_KEY, then run: rollout doctor --env production`. When init was given a project folder, it also gives `--project <folder>`.

### Fixed

- **A report with no order no longer says "the newest".** The plan says "the first K shown" for a report Roblox gives in no particular order, such as the asset quotas, and keeps "the newest" for the version and revision histories.
- **rollout refuses to send a call whose path parameter is exactly `.` or `..`.** A URL would resolve such a value to another path. The call is not sent, and apply counts it as not made.

### Known limits

- **Apply's own `rollout state bind` advice gives no `--env`.** Examples are an item it could not find, and a binding to check. Add `--env <name>`, and `--project <folder>` if you use one, by hand.
- **In Windows PowerShell 5.1, a printed command fails for a name holding `'`, `"` or `’`.** The command is quoted for POSIX shells and PowerShell 7. A relative `--project` is printed as given, so run the command from the same folder.
- **An additional import believes two empty answers.** When Roblox answers both the read and its confirmation ten seconds later with an empty config, import writes `entries: null` and `conditionalRules: null` for that environment. Later shared changes are then not offered to it. Check the plan after an import that reports far fewer values than you expect.
- **An import whose reads all fail exits 0,** with a warning for each read, unless it cannot read or lock state. With data store state, a wrong universe ID or a key without access stops it with exit 1. With `state: local`, even a first import exits 0 and writes only state. Read the warnings.
- **The asset quota report has been read only with nothing in use.** Roblox left out `usage` and `usageResetTime`, which the report then shows as not set.
- **For a group-owned experience, the quota report warns on every run** that observes it, and suggests `rollout patch new`, though nothing was renamed. Leave `assetQuotas` out of `observe` for a group's experience.
- **Before a quota is first imported, a second limit on one type** (a daily and a monthly one) is numbered (`imageRateLimitUpload2`) in the order Roblox lists them. After import, each label stays with its quota.

## 0.8.1 (2026-12-06)

Update with `rokit update nightcycle/rollout`, then `rokit install`. State and project files are unchanged from 0.8.0. **If you used 0.8.0's `rollout import --env` for an additional environment, read the second item under Fixed before your next apply.**

### Fixed

- **`rollout import` for a second environment now writes an override that the project loads.**
  - **The problem.** Take a project that sets a config's conditional rules, where that environment's config has none. Import wrote `rules: null` and `rulesOrder: null` into the environment's override, and the next command stopped with "unknown property".
  - **Now.** Import writes one `null` for the group (`conditionalRules: null`), and the next plan has no change. This holds for every group of properties in the definitions, and never for a JSON value: an override that empties `entries` still means a config with no entries.
  - **By hand.** A group left with no properties gets a message that says what to write.
  - **A member from a `$json` file.** Sometimes one member of the group comes from a `$json` file that holds `null`, and Roblox has none of the group's values. Import then leaves the group as it is written, and a note says what to write by hand. Before, it wrote `null` for the other member, and the project no longer loaded.
- **An import for an additional environment no longer drops that environment's overrides.**
  - **The problem.** In 0.8.0 this could happen when the override held `null` on the path of a value that import writes. An example is `conditionalRules: null` in a config whose rules Roblox has. Import dropped the environment's overrides for the whole section, while it said it had added values. The next apply then undid them on Roblox:
    - a config's entries went back to the shared ones;
    - another config in the same section changed too;
    - an environment's `visibility: private` override was lost, so the plan offered to make that environment public.
  - **Now.** Import replaces only that `null`.
  - **If you used 0.8.0's `rollout import --env` for an additional environment,** compare that environment's overrides in `rollout.yml` with what you meant (for example with `git diff`) before your next apply.
- **A `rollout.yml` whose lines end in a carriage return alone** keeps its schema line through `rollout import`, and is written so that it loads. The same holds when the schema line ends at U+0085, U+2028 or U+2029, which the YAML reader also takes as line breaks.
- **The way-out command for a refused file change can be pasted as printed.** The environment's name and the project folder are quoted when they need it, and `--project` is given when the run had one. A name that starts with `-` is joined to its flag (`--env=-x`), so that the command is not refused.
- **Import's count of values added** counts a group's `null` once, not once more for each member it stands for.

### Changed

- **The pinned OpenAPI document is creator-docs `1527460`** (it was `92a1139`). The spec watcher proposed it in pull request 16. What changed for the operations rollout uses:
  - The localization operations no longer list OAuth 2, which rollout does not use. Two built-in patch files no longer add it back.
  - These operations' scope, `universe.localization:read`, is now marked first-party OAuth only. rollout still asks an API key for such a scope (`docs/11-decisions.md`).
  - The event read has a new optional parameter.

  The pin by itself changes nothing that rollout sends or reads. The last three items below come from reading it.
- **The getting-started guide follows a new user's first run.** It now:
  - shows `rollout init`, and the way to local state;
  - lists the scopes a first import needs;
  - gives `--env` with every command;
  - says what a first import does without the cookie, and what a clean plan prints;
  - says which files under `.rollout/` to commit for continuous deployment.
- **A language's `automaticTranslationAllowed` is read with the cookie.** Roblox's document lists that read for an API key only, but no key can be given its scope, and the read answered with the cookie (seen live on 2026-12-05). A new built-in patch file gives the read the cookie. So the value is no longer unknown when the cookie is set, and `rollout doctor` no longer lists `universe.localization:read`.
- **`experience.visibility` is marked in doubt.** The new document says that the universe update accepts `visibility` but does not apply it, and marks the field read-only. A plan that changes it says so. This has not been tested against Roblox.
- **`rollout doctor` asks an asset project for `asset:write` only, as before.** The new document also lists `universe-places:write` and `universe:publish` on the asset update, as scopes "accepted instead of" `asset:write`. A new built-in patch file keeps the asset update to `asset:write`, so doctor does not ask for the two others.

### Known limits

- **Apply's own `rollout state bind` advice gives no `--env`.** Examples are an item it could not find, and a binding to check. Add `--env <name>`, and `--project <folder>` if you use one, by hand.
- **In Windows PowerShell 5.1, a printed command fails for a name holding `'`, `"` or `’`.** The command is quoted for POSIX shells and PowerShell 7. A relative `--project` is printed as given, so run the command from the same folder.
- **An additional import believes two empty answers.** When Roblox answers both the read and its confirmation ten seconds later with an empty config, import writes `entries: null` and `conditionalRules: null` for that environment. Later shared changes are then not offered to it. Check the plan after an import that reports far fewer values than you expect.
- **`rollout doctor` without `--env` checks nothing where it cannot tell the environment,** for example outside a git repository. It prints `not run - no universe selected` and still ends with `Result: ok`. Give it `--env`.
- **An import whose reads all fail exits 0,** with a warning for each read, unless it cannot read or lock state. With data store state, a wrong universe ID or a key without access stops it with exit 1. With `state: local`, even a first import exits 0 and writes only state. Read the warnings.

## 0.8.0 (2026-12-05)

Update with `rokit update nightcycle/rollout`, then `rokit install`. State is unchanged from 0.7.0. A project that uses the new top-level `observe` key is refused by 0.7.0.

### Added

- **Editor support for `rollout.yml`.** Each release's tag carries a JSON Schema of the project file, made from the built-in definitions, in `schema/`. With Red Hat's YAML extension for VS Code (`redhat.vscode-yaml`), one first line links a project to it:

  ```yaml
  # yaml-language-server: $schema=https://raw.githubusercontent.com/nightcycle/rollout/v0.8.0/schema/rollout.schema.json
  ```

  The editor then gives:
  - completion for the sections, properties and allowed values;
  - hover text, with the 🍪 mark on a property that needs the cookie;
  - warnings for an unknown section, a misspelled property, a value of the wrong type or outside the allowed names, and a read-only property.

  How to use it:
  - `rollout init` writes the line, with its own version. `rollout import` keeps it at the top of the file it rewrites, and starts a new `rollout.yml` with it.
  - An existing project takes the line by hand.
  - A project with patch files writes its own schema with `rollout schema --out rollout.schema.json`.
  - Fragment files have schemas of their own (`pass.schema.json` for `*.pass.yml`, `passes.schema.json` for `*.passes.yml`).

  The schema is for the editor only: `rollout plan` still checks every loading rule. See "Editor support" in the guide's project-file page.
- **A JSON value in a file of its own: `$json`.** Any property that holds a JSON document can take its whole value from a `.json` file: a config's `entries` or `conditionalRules.rules`, a dashboard's `document`, an experiment's variants.

  ```yaml
  configs:
    InExperienceConfig:
      entries: { $json: configs/in-experience.json }
  dashboards:
    overview:
      document: { $json: dashboards/overview.json }   # as exported from Creator Hub
  ```

  The path works as an `$include` path does:
  - it is relative to the file that names it;
  - it may name the same variables;
  - it may be written in `rollout.yml`, in a fragment, or in an environment's `overrides`.

  The file is read when the project is loaded, so every command sees the value as if it were written inline, and nothing is compared or sent differently. What the file holds is taken as it is: a `$json` inside it is data. A key written twice in one object of the file is refused, as it is when written inline. `rollout import` never writes into the file, and leaves the `$json` map as written. Run on the sandbox: a config's entries and rules from files planned with no changes, and an environment's override that takes the entries from a file planned exactly the file's change.
- **Reports read only when the project asks for them: `observe`.** Three new read-only kinds are read by plan and import only when the project names them in a top-level `observe` list, which an environment may override:
  - `autoGeneratedLogRules`, the log rules Roblox generated;
  - `ignoredLogRules`, the log rules the creator ignored;
  - `videoThumbnails`, the experience's video thumbnails.

  ```yaml
  observe: [videoThumbnails, autoGeneratedLogRules, ignoredLogRules]
  ```

  Unasked, they are not read or shown, and import lets go of what an earlier import bound for them.
- **The automatic-translation quota and eligibility**, read-only. On the experience: `translationQuota.monthly` and `translationQuota.bank` (`remaining`, `capacity`, and the monthly `previousRefresh` and `nextRefresh`), and `translationEligibility` (`allowed`, `switchesEnabled`). On a language: `automaticTranslationAllowed`. The experience's values need the cookie (🍪). Without it they are unknown, and nothing else is affected.
- Definition format: `content-types` (the file extensions a property accepts, and the content type each is sent as), `refused-when` (a write Roblox refuses while another property of the item has some values, refused by the plan with the reason and its source), and `observed.on-request`.

### Changed

- **The plan refuses writes Roblox refuses**, before anything is sent:
  - `state: archived` for a Model. Roblox answers that a Model "is not an archivable asset type".
  - A new file for an asset that is not a Model or a Place. Roblox changes the content of a Model or a Place in place, but not of a decal, an image, audio, a mesh or a video. To upload a new file you changed, give the asset a new label, and archive the old one where its type allows. The refusal of a bound asset also gives the way out for a file you did not change, for example after `rollout import` or `rollout state bind`: `rollout state bind --env <name> <address> <id> --file-is-current` records it, and nothing is uploaded.
- **An asset file's extension is checked when the plan would upload it.** The accepted extensions are those of Roblox's assets guide, `.fbx`, `.gltf`, `.glb`, `.rbxm`, `.rbxmx`, `.mp3`, `.ogg`, `.wav`, `.flac`, `.png`, `.jpeg`, `.jpg`, `.bmp`, `.tga`, `.mp4` and `.mov`, and also `.rbxl` and `.rbxlx`. Each is sent with the content type the guide gives, and a new or changed file with any other extension is refused. A file the plan does not upload is not judged, such as the `file.bin` that `rollout import` names an asset's download. Six extensions are sent with types other than 0.7.0's: `.rbxm` and `.rbxmx` are now `model/x-rbxm`, `.gltf` is `model/gltf+json`, `.glb` is `model/gltf-binary`, `.tga` is `image/tga` and `.mov` is `video/mov`. Of these, only `.rbxmx` has been run on Roblox. Other kinds send their files as before.
- **A list is read as whole only when the membership of every row is known.**
  - A row with no ID is left uncounted only when a filter positively leaves it out.
  - A list with any other such row is not whole: a bound item it does not show is "could not tell" in the plan, never a create or a removal.
- The quota's `previousRefresh` is read as text. Roblox sends `0001-01-01T00:00:00`, with no zone, where no refresh has happened; a patch file that ships with rollout records it.
- Loading refuses a definition or patch file that gives a kind with `blocked-by` either of these: an update target that the blocked property does not write to, or a removal that is a call. No config write can then go around the guard.

### Fixed

- **A Model's `.rbxmx` file is sent as `model/x-rbxm`.** 0.7.0 sent it as `application/xml`, which Roblox refuses for a Model ("Creating Model from a application/xml file is not supported yet"). Run on Roblox through rollout: the update made a new version that holds the file's bytes, and the next plan had no changes.

### Upgrading

- **Patch files.** Most load as before. Two kinds are refused by the new load checks; the error names the place.
  - A patch that gives a kind with `blocked-by` (configs) an update target the blocked property does not write to, or a removal that is a call. Such a patch could have sent a config write around the guard.
  - A patch to the asset kind that conflicts with its new `refused-when`: one that makes `state` read-only, one that retypes `type`, or one that drops `model` from `type`'s values. Change `refused-when` in the same patch.

### Known limits

- **Asset rollback and config restore are not built** (`docs/16`). Roblox approves a new upload of the same bytes at once, as it does a rollback, so a rollback would gain nothing over an upload. To go back on a config, revert the project and apply.
- **A Model cannot be archived.** Leaving it out of the project forgets it, and it stays on Roblox.
- **`--publish` guards only the `places` section.** An asset of type Place under `assets` has its changed file sent, and with `published: true` the new version is published by `rollout apply` without the flag. Use the `places` section for a place you want behind the flag. A Place-type asset's update has not been run on Roblox.
- **Content changes have been run on Roblox only for a Model's `.rbxmx`.**
- **The schema has not been tried in VS Code itself.** A JSON Schema validator checked it against 54 projects, but how the extension words a warning is not known.
- **No item of the three observed kinds has been read live.** On the sandbox each list was empty.
- **`rollout import` for a second environment can write an override that does not load.** Where the project sets a config's conditional rules and that environment's config has none, the import writes `rules: null` and `rulesOrder: null` into the environment's override, and the next command stops with "unknown property". Nothing is sent. Edit the override by hand: give `conditionalRules.rules` and `conditionalRules.rulesOrder` the values you want, or take `conditionalRules` out to use the shared ones. 0.7.0 does the same; a fix is next.
- **A `rollout.yml` whose lines end in a carriage return alone**, with no line feed, is written back by `rollout import` with its old content in front of the new, and the next command refuses it. Save the file with LF or CRLF line ends before an import. A fix is next.

## 0.7.0 (2026-12-05)

Update with `rokit update nightcycle/rollout`, then `rokit install`. State is unchanged from 0.6.0, and the two can share it: 0.6.0 reports an experiment that is scheduled, running or finished and never writes or discards it. 0.6.0 does not keep a completed experiment's winner, though, so do not go back to it once an experiment has been completed.

### Added

- **Starting, scheduling and completing an experiment** from the project. An experiment's `state` says where it should be (`draft`, `scheduled`, `running`, `completed`), and `completeWith` names the variant to roll out by its label:

  ```yaml
  experiments:
    greeting:
      name: rolloutTestA
      state: completed               # draft (the default), scheduled, running or completed
      completeWith: friendly         # the label of the variant to roll out
      # …the rest as in 0.6.0
  configs:
    InExperienceConfig:
      entries:
        rolloutTest: Hi there!       # the winner's value: the project agrees with what the completion publishes
  ```

  Each move waits for its operation; only the moves Roblox allows are sent, from a state at rest, and anything else is held with a note. A start, a schedule and a completion act on players, and the plan says so. There is no flag on `apply` for them (decided 2026-12-04): a move is made when the project asks for it. A completion rolls the winner's value out to the config; **a completion the project's configs would undo is held**. See [Experiments](docs/guide/project-file.md#experiments).
- **Configs while an experiment runs.** Roblox refuses a config overwrite while a running experiment uses a key of the repository, so rollout changes such a config in part (`PATCH …/draft`) and holds a change to a key a running experiment uses until it ends. A completion goes before the config in the same apply. rollout publishes only its own change: it checks the draft before and after its `PATCH`, and holds when someone else's draft is pending.
- **A winner is kept.** After an experiment rollout manages is completed (in the project or in the Creator Hub), a config change that would put another value over the winner's is a held write, and so is taking the experiment out of the project while the project's configs would undo it; the example deploy job stops on both. To keep the winner, give the config its value; to change the key later, take the experiment out first. A winner is counted only where the published config holds a variant's value at its key, also while another experiment runs on the same key, and a project that leaves a config's `entries` out never undoes one. Completing a second experiment on the key is judged against the value that completion publishes, so it can go in the same change that takes the first one out.
- **Taking a finished experiment out of the project waits until its configs are judged.** The forget is made only once rollout has read every config the experiment could have published to; if a read fails, or answers 404 where the experiment may hold a winner, the forget is held and the run exits 1.
- **One guard before every config write.** Just before any write that carries a config's entries, rollout reads the config again and sends no key that a running experiment uses, that a kept winner holds, or that a completion in the same run published, with any other value than Roblox's; if Roblox cannot be read, or a completion of this run is not yet seen, the config waits for the next run. The guard surveys the experiments first and reads the config last: every value the call takes from Roblox rather than from the project must equal that last read, or the call waits for the next run ("changed on Roblox after rollout read it"). A change a person publishes while rollout waits on a retry is not overwritten.
- Definition format: `starts-as`, `after-changes`, `wait.unknown-when`, `moves-on`, `forget-when`, `held-when-changed`, `translate`, `input-for`, `optional`, `blocked-by` (with `kept` and `draft`), `then.nothing-to-publish` with its `reset`, `names-in`, `members-need` and `version-at`. See `docs/13-resource-definitions.md`.

### Changed

- **A value a config overwrite carries is read twice, just before the call** (every repository). A config is written whole, so what the project leaves out (the rules beside the entries, or the entries beside the rules) is sent as Roblox has it; in 0.6.0 that came from the plan's read. The two reads must now agree. An empty answer where the plan read members holds the item, and an empty value is read once more ten seconds later before it is sent. A read whose `configVersion` is lower than one already seen, or missing after one was seen, is unreadable. Roblox once answered a config read with an empty config (2026-12-04); in 0.6.0 such an answer at the plan's read could take a config's rules away.
- **A change held at apply fails the run**, for every kind. When apply's reads just before a call hold a change the plan offered (a config write, a start, a completion, a discard, a forget), the summary counts it as `held`, `apply.succeeded` is false and the run exits 1 with "run rollout apply again". The deploy job goes red instead of ending green with the change not made.
- **A config that reads empty is read again ten seconds later**, at every read, and the later answer is used; so is an experiment list or an experiment that answers with nothing. A config's 404 is believed only when its list of published revisions agrees (a repository never published answers 404 there too), at the plan and again just before a create. A kept winner's key missing from a read is read again ten seconds later, and the change is held if it is still missing or if the config changed in the meantime; an overwrite never takes a kept winner's key away unless the project leaves it out.
- A read retried after a 429 with no `Retry-After` waits 5, 10 and 20 seconds (it was 0.5, 1 and 2); a write keeps the short waits. Roblox's config read limit was met live at about 100 reads a minute.
- A config's `entries` read as `null` are the empty map.
- A patch file that ships with rollout narrows the config repositories to the six Roblox allows (`InExperienceConfig`, `DataStoresConfig`, `RecommendationServicesConfig`, `ExtendedServicesConfig`, `LeaderboardsConfig`, `JourneysConfig`); the other three in the spec answer 400 "not allowed".
- An entry the project names as `null` is the same as one it leaves out: an overwrite takes it away, and a partial update sends `null`.
- A rule with no tokens is not sent (Roblox drops it and keeps its name in `rulesOrder`), and a name in `rulesOrder` with no rule behind it is left out of the comparison on both sides. A patch file that ships with rollout corrects the spec's description of such a rule.
- A move whose operation Roblox reports as a system error is of unknown outcome (seen live to take effect): the next plan reads what happened.
- The command runs on a thread with a 16 MB stack.

### Known limits

- Whether `rules: {}` clears real conditional rules has not been run on Roblox; a real rule's tokens have not been tried live.
- Roblox's experiment read names no winner: a winner is inferred as a non-baseline variant's value that the published config holds at its key, so a value set by hand that equals one is kept the same way.
- A completion of unknown outcome, and an experiment list longer than one page, are tested offline only.
- A config write that carries an empty value (a config with no rules, managed for its entries) takes ten seconds longer.
- What rollout cannot catch is said in numbers in `docs/13-resource-definitions.md` ("Not covered"): for example, eight empty answers in a row over at least 40 seconds to take a carried value away.
- Other kinds written whole (custom signals, dashboards, player and server attributes, scoring configurations) still carry what the project leaves out from the plan's read.
- Matchmaking experiments and the targeting rule have not been run on Roblox.
- A change a person publishes in the instant between rollout's last read of a config and its write is overwritten: Roblox's write takes no precondition on the published version.
- An entry a person adds after the plan, to a project that manages a config's `entries`, is removed by the overwrite without the plan having shown it.
- One wrong 404 while a draft experiment is discarded forgets it with a warning and leaves the draft on Roblox.

## 0.6.0 (2026-12-04)

Update with `rokit update nightcycle/rollout`, then `rokit install`. State is unchanged from 0.5.0, and the two can share it: 0.5.0 leaves the new experiment bindings alone.

### Added

- **Draft experiments** (`experiments`): an experiment in the project is created, updated and discarded as a draft.

  ```yaml
  configs:
    InExperienceConfig:
      entries:
        rolloutTest: Hello           # an experiment's config key must be published first

  experiments:
    greeting:
      name: rolloutTestA             # a letter first; letters, digits, _ and . only
      exposurePercent: 20
      durationSeconds: 1209600       # 14 to 60 days
      productType: inGameConfigs
      universeGoalMetric: day1Retention
      inGameConfigVariants:
        - variantMeta: { label: control, isBaseline: true, weight: 50 }
          configEntry: { key: rolloutTest }          # the control has no entryValue
        - variantMeta: { label: friendly, isBaseline: false, weight: 50 }
          configEntry: { key: rolloutTest, entryValue: Hi there! }
  ```

  **rollout writes only a draft that is at rest.** An update or discard of an experiment that is scheduled, running, completed or cancelled, or whose start is still in flight, is held, and the hold is a note in the plan, so the example deploy job stops on it; a started experiment the project leaves as it is is no change. An experiment discarded outside rollout is said to be gone. A name or duration Roblox would refuse stops the plan before anything is sent. Creates, updates, a refused create, discards and a discard made outside rollout were run on the sandbox. See [Experiments](docs/guide/project-file.md#experiments).
- Definition format: `wait` on a removal; `only-when`, which holds every write of an item unless values read from Roblox allow it; `gone-when`; `check`, a rule a value must meet, judged at plan time; and, on a `json` property, `unset-is` and `assigned` for the empty values and the members Roblox fills in. See `docs/13-resource-definitions.md`.

### Changed

- **A create whose operation Roblox says failed leaves no mark** (every kind whose create waits for an operation that can say it failed: assets and experiments): the next plan offers it again, where it used to hold it until `rollout state unbind`.
- A patch file that ships with rollout takes `EXPERIMENT_STATE_DELETED` out of the experiment list's `stateFilters`, which Roblox refuses.

### Known limits

- **Starting, scheduling and completing an experiment are not built**: do them in the Creator Hub. What a started experiment reads back with comes from Roblox's document, not from a run.
- The targeting rule and the matchmaking variants have not been run on Roblox.
- Roblox also refuses a baseline variant with a value and a config key that is not published; rollout says so in the plan but does not check them, so Roblox's own message is the one you see.

## 0.5.0 (2026-12-04)

Update with `rokit update nightcycle/rollout`, then `rokit install`. State is unchanged from 0.4.0, and 0.4.0 and 0.5.0 can share it: 0.4.0 leaves the new history bindings alone.

### Added

- **An asset's history.** `rollout plan` lists, under "Observed", the newest five versions of each asset state binds, with whether each is published, when it was made, its moderation and who made it, and how many there are in all. `rollout import` binds those five in state (`assetVersions.<label>`), so `rollout outputs` lists them; they are never written to `rollout.yml`, and rollout never writes to a version. See [An asset's history](docs/guide/project-file.md#an-assets-history).
- **A config's history.** The same for each config's published revisions: version, time, publisher, message and deployment result, labelled by repository and version (`inExperienceConfig3`). Rollback and restore are not built. See [A config's history](docs/guide/project-file.md#a-configs-history).
- Definition format: a kind that is only observed (`observed`, with `show`, `sort`, `pages` and `newest-first`), a list made once for each item of the parent (`list.scope.of-parent`), a list that is one page (`list.page: { size }`), a list that pages by offset and proves its end against a total (`list.page: { offset, size, total }`), and a label made of several fields. See `docs/13-resource-definitions.md`.

### Changed

- **A list read only in part never makes a create.** When a list ends without proving it is whole (a full single page, an offset list short of its total), the plan holds the create of an item it does not show ("could not tell whether … exists") instead of creating it again.
- A patch file that ships with rollout takes `Skip` out of the config revision list: Roblox applies it within the first page, so it cannot page.

### Known limits

- **Every `rollout plan` reads every history**: one call for each config and up to three for each asset, on lists Roblox limits to 100 calls a minute. There is no way yet to leave them out.
- An asset's history reads at most 150 versions; past that the plan says "at least 150", and import leaves that asset's bindings as they are, because Roblox does not document the order of the list. A config's history reads one page of 100, newest first.
- Both ran on the sandbox with reads only, on an asset with one version and a config with three revisions: a longer history has not been seen.

## 0.4.0 (2026-12-04)

Update with `rokit update nightcycle/rollout`, then `rokit install`.

### Before you update

- **State moves to format 2.** This version reads state written by 0.3.0 and writes format 2, which 0.3.0 refuses ("state format 2 is newer than supported format 1") instead of misreading it. Once anyone applies with 0.4.0, everyone who shares that state (a data store, or a committed `.rollout` folder, and the CI job) needs 0.4.0 too, and going back to 0.3.0 with the same state is not possible.
- **Homepage thumbnails are named by your own labels now, not Roblox's IDs.** A 0.3.0 project's thumbnails, imported under their IDs, are still no change; an ID label written by hand and bound to nothing is held ("Roblox requires files") until you import again. **Taking a thumbnail's label out of `rollout.yml` now deletes the thumbnail on Roblox**, where 0.3.0 only forgot it.

### Added

- **Homepage-thumbnail uploads** (`homepageThumbnails`): an image in the project becomes a homepage thumbnail of the experience.

  ```yaml
  homepageThumbnails:
    hero:
      image: art/hero.png
  ```

  rollout uploads the file, waits for Roblox to finish it, and records it from Roblox's answer. A changed file is a replacement: the new thumbnail is uploaded, and **the old one is removed only once Roblox's moderation has approved the new one**; until then it is kept as a record, which a later plan removes. A new image Roblox rejects keeps the old one, and the plan says so in a note. Taking the label out removes the thumbnail, with a warning if the active personalization configuration shows it. Uploads, replacements held for review, imports and removals were run on the sandbox. See [Homepage thumbnails](docs/guide/project-file.md#homepage-thumbnails).
- **`rollout state bind <label> <ID> --file-is-current`** adopts an item with the file the project names, so the next plan uploads nothing; the first apply after it reads Roblox's identity for the file. See [`rollout state bind`](docs/guide/state.md#rollout-state-bind-and-rollout-state-unbind).
- Definition format: a wait that ends when a map in the poll's answer has the operation (`wait.finished-in`, with `$only`), a removal whose answer says whether it was made (`remove.confirmed-by`), a replacement that waits for the list and for approval (`replace-after-listed`, `approved-when`), a warning under a removal (`remove.warn-when`), and a file property for a form field that takes several files. See `docs/13-resource-definitions.md`.

### Changed

- **`rollout import` leaves a file record alone** when state already holds one for a label and the project names the file at its own path (every kind with files): it used to record its own download over it, and the next plan uploaded the file again.
- Import says which labels of yours that name a file stayed unbound, and what the next plan does about them; it holds a section while a create there was started and not settled.
- A record a replacement keeps is never removed while a label is bound to its item, and a record that needs a person is a note in the plan (`rollout plan --json`, `notes`).

### Known limits

- **Roblox re-encodes an uploaded image**, so after state is lost `rollout import` cannot tell which thumbnail holds which of your images: it names them itself and says how to adopt each with `--file-is-current`. Read the plan before applying after an import, or the plan uploads your images again.
- Not yet run on Roblox: an image moderation rejects, a removal Roblox answers without removing, deleting a thumbnail the active configuration shows, and an upload Roblox never finishes. Moderation of the plain test images took seconds; a real image may wait longer, and the old thumbnail stays until it is approved.
- An unattended deploy job over homepage thumbnails should stop on a plan that has a note, as the example deploy job in [Continuous deployment](docs/guide/continuous-deployment.md) does.

## 0.3.0 (2026-12-03)

Update with `rokit update nightcycle/rollout`, then `rokit install`.

### Before you update

- **A label may not hold `~`** any more: rollout keeps it for its own records. A project with such a label is refused, with its location; rename it with `rollout state mv <section>.<old> <section>.<new> --env <name>` as well as in the file, or the next plan removes the old item and makes a new one.

### Added

- **Localization table entries** (`localizationEntries`): the text a game shows and its translations, from `rollout.yml`:

  ```yaml
  localizationEntries:
    playButton:
      table: "<the table's ID>"
      key: Menu.Play
      source: Play
      translations: { es: Jugar, fr: Jouer, de: null }   # null takes a translation away
  ```

  Each entry names its table by ID; the guide says how to find an experience's table with a documented call (Roblox does not let a table be made any other way today: its call answers `503 Feature is disabled`). A locale the project leaves out is kept as Roblox has it. A translation's locale must be one of the experience's languages (`languages.<locale>`); when Roblox refuses one, the entry is still made and the translation reported. Made, changed, translated and removed against Roblox on 2026-12-03: every property is `verified`. See [Localization table entries](docs/guide/project-file.md#localization-table-entries).
- Definition format: an ID made of escaped pieces (`id: pieces`), a list made for each value the project names (`list.scope`), a merged map Roblox keeps as a list (`as-list`, with `delete-in`), a call whose reported failures the confirming read judges (`judged-by-read`), and a `uuid` property type. See `docs/13-resource-definitions.md`.

### Changed

- **Projects with several environments are safer.** A second environment's import matches a shared label exactly first and never guesses; a custom signal is never created in, changed in or removed from a scoring configuration that environment's experience does not list; a localization table that two environments name is held in both, whatever their order. Give each environment its own `scoringConfiguration` and `table` as overrides.
- **Replacements of entries are careful.** The old entry is removed only once the table lists the new one as its own row, and is kept, as a record of its own, while the new entry still lacks what Roblox refused.

### Known limits

- A localization entry whose key differs only in case from another is held until it is known how Roblox compares keys.
- An unattended job for a project with several environments, or split into files, should stop on a plan that has a note (`rollout plan --json`, `notes`), as the example deploy job in [Continuous deployment](docs/guide/continuous-deployment.md) does.

## 0.2.0 (2026-12-03)

Update with `rokit update nightcycle/rollout`, then `rokit install` (or `rokit add nightcycle/rollout` in a new project).

### Added

- **Project fragments.** A project can be split into files, as Rojo's project and model files are, so that a place's settings sit next to its map:

  ```yaml
  # rollout.yml
  places:
    start:
      $include: "maps/${MAP}/map.place.yml"
  badges:
    $include: { path: "badges/*/*.badge.yml", optional: true }
  ```

  A fragment's name says what it holds: `<name>.<kind>.yml` is one resource (`forest.place.yml`), `<name>.<section>.yml` a map of labels (`shop.passes.yml`). Paths can name environment variables, with a default (`${MAP:-forest}`), and use `*` and `?`; a file a glob finds under a section is labelled by its name. Paths inside a fragment are relative to its own folder. An include that finds nothing stops the plan, so a fragment that goes missing never reads as its resources being taken out; `optional: true` allows it, and the plan says so every time (a job that runs unattended should stop on a plan with a note). Every name in a path is matched with its case on every system, and an optional include that misses a name only by its case, at any level of its path, stops the plan, as does a variable whose value has white space at an end, a control character, or a format character nobody can see. `rollout import` writes only `rollout.yml`, and warns of each label it adds beside an include whose path names a variable, and of each override it writes for a resource whose file a variable chose. The example deploy job in [Continuous deployment](docs/guide/continuous-deployment.md) stops on a plan that has a note. See [Splitting the project into files](docs/guide/project-file.md#splitting-the-project-into-files), and its warnings about renaming a fragment and emptying one.

### Changed

- **Removals run last, children first.** An apply makes every create, update and replacement before it removes anything, and removes in the reverse order, so a scoring configuration and its custom signals, or a player attribute and the signals that use it, go in one apply. The plan lists its changes in that order.
- **A custom signal that already exists is not created again.** When Roblox lists a signal of that configuration and name with no label bound to it, or another label holds it, the plan skips the create and says how to adopt it (`rollout state bind`), instead of sending a create Roblox refuses.
- A bound item of a list that Roblox returned incomplete is reported as unknown, not as gone.
- Environment variables, credentials included, are looked up by their exact name on Windows too, as on macOS and Linux. rollout reads `.env` itself and no longer puts it into the process environment: a variable set in the shell still wins over `.env`, but a setting another library reads from the environment, such as `HTTPS_PROXY`, now belongs in the shell.
- `rollout state show`, `history`, `unlock`, `rollback`, `push` and `pull` no longer read the project's fragments, so a project whose includes do not resolve can still be unlocked.
- The pinned copy of Roblox's API document moved to creator-docs `92a1139`.

## 0.1.0 (2026-12-02)

The first release. rollout is early: read the status note at the top of the [README](README.md) before you point it at an experience that matters.

Install it with [Rokit](https://github.com/rojo-rbx/rokit), in a project that has a `rokit.toml`:

```
rokit add nightcycle/rollout
```

Builds are for Windows (x64), macOS (Intel and Apple silicon) and Linux (x64 and Arm64). `SHA256SUMS` lists the SHA-256 of each download.

### What it does

- You describe an experience in `rollout.yml`. `rollout plan` shows how Roblox differs from it and changes nothing; `rollout apply` shows the plan, asks, and makes Roblox match. `rollout import` writes a project, and its state, from an experience that already exists.
- 32 kinds of resource and 264 properties: the experience and its places, passes, products, badges, notification strings, events, matchmaking, analytics alerts, assets, configs, localization, plugins, thumbnails, ads and Creator Store products. The [coverage table](README.md#what-rollout-implements-today) says, for each property, whether rollout can import, read and write it, whether that needs a `.ROBLOSECURITY` cookie (🍪), and how far it has been proven. 69 properties have made a full round trip against Roblox (`verified`).
- State, the record of which Roblox ID each label stands for, is kept in a data store inside the experience by default, under a lock, so CI needs no bucket. `state: local` keeps it in the project folder. `rollout state` shows, binds, moves, rolls back and unlocks it, and `rollout outputs` gives the IDs to game code, as JSON, YAML or a Luau module.
- Roblox's API document is read at run time. A field Roblox renames or removes is skipped with a warning, not a crash, and a project can patch an endpoint itself (`rollout patch new`) without waiting for a release.
- A property is written only if rollout can read it back, and every write is read again and confirmed.
- Anything that can spend Robux or ad credit is held unless `rollout apply` is given the flag that allows it: `--allow-purchases`, `--allow-spending`. Place files are published only with `--publish`.
- `rollout doctor` lists the API key scopes a project needs and checks the credentials; `rollout check` compares the definitions with what Roblox returns, sending GET requests only.

### Known limits

- **Run one rollout job at a time for each environment.** Fifteen independent reviews of the write engine have found faults, and each was fixed in the rounds that followed. From the eighth on, they judged `plan` and `apply` fit to run unattended only with state in a data store and one job at a time; `rollout import` is for a person to run. [Verification](docs/09-verification.md) gives each judgement and its conditions.
- Roblox refuses three writes through its documented calls: the experience's icon, and the order, captions and deletion of its thumbnails in the experience's own language.
- Some writes are **in doubt**: the coverage table marks each one and says why, and `rollout plan` says so under any change that would make one.
- Not written to Roblox yet: ad campaigns and creatives (no ad account), translator groups and roles and group events (no group), analytics alerts and log rules (the test experience is not enrolled), homepage thumbnails and personalizations (read only), dashboards and Creator Store products. The coverage table gives each property's proof.
- Removals run parents first, so removing a scoring configuration with its signals, or a player attribute with the signals that use it, can take a second `rollout apply`.
- A project that bound custom signals before this release must bind them again; see the guide's matchmaking section.

Start with the [user guide](docs/guide/README.md).
