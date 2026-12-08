# Authentication

rollout can use two credentials. Use the first and add the second only if you must.

| Credential | Variable | What it is |
|---|---|---|
| Open Cloud API key | `ROLLOUT_API_KEY` | A key you create for one experience, limited to the scopes you grant. |
| `.ROBLOSECURITY` cookie | `ROBLOSECURITY` | The login cookie of a Roblox account. |

## Where to put them

Put both in a file called `.env` in your project folder:

```
ROLLOUT_API_KEY=<your API key>
ROBLOSECURITY=<your cookie value>
```

- For the cookie, paste the value only, without the `.ROBLOSECURITY=` prefix.
- Surrounding spaces and one pair of quotes are stripped. An empty value counts as not set.
- rollout reads `.env` from the folder you run it in, or a parent folder: the nearest folder that has the file. A variable already set in your shell or your CI settings wins over `.env`, and it does so by its exact name on every system: a name is matched with its case, so on Windows too a `rollout_api_key` in the shell is not `ROLLOUT_API_KEY`. It does not hide the one in `.env`, and it is not read in its place.
- `.env` is for rollout's own variables: the two above, the ones that an `$include` in `rollout.yml` names (see [the project file](project-file.md#the-value-and-the-path)), and the ones that a secret's `{ env: NAME }` names (see [Secrets](project-file.md#secrets)). It is not put into the environment of the process, so a setting that something else reads from the environment, such as `HTTPS_PROXY` for the HTTP client, has to be set in the shell.

Create the API key by following [Roblox's guide](https://create.roblox.com/docs/cloud/auth/api-keys). Run `rollout doctor` to see which scopes your project needs.

## Keeping them out of your repository

- Add `.env` to `.gitignore` before you create it.
- Do not paste a key or cookie into an issue, a log, a test or a commit message.
- Commit a `.env.example` with empty values, so other people know the variable names.
- In continuous integration, set the variables as secrets. See [Continuous deployment](continuous-deployment.md) for a worked example.

rollout's own repository follows the same pattern: `.env` is ignored and `.env.example` is committed.

## Which one is used when

rollout decides for each request, from what Roblox's API document says that operation accepts:

1. If the operation accepts an API key and you set one, the key is sent.
2. Otherwise, if the operation needs no credential, none is sent, even if you have set both.
3. Otherwise, if the operation accepts the cookie, you set one, and the project is not `key-only`, the cookie is sent.
4. Otherwise the request is not sent, and the reason names the missing variable, for example `this operation only accepts a cookie; set ROBLOSECURITY`.

This is tried host by host for an operation that Roblox lists on more than one. So with both set, the cookie is used only where the key cannot be, and for a read the key is refused for (next paragraph). A credential goes only to the host the API document lists for that operation. Downloads from Roblox's content servers are made with no credential at all.

There is one more case. When the key is sent for a read and Roblox refuses it (HTTP 401 or 403), usually because the key lacks a scope, rollout asks again: with no credential if the operation is public, then with the cookie if the operation accepts one, you set one and the project is not `key-only`. This fallback was seen live on 2026-12-01 for localization reads. No API key can have the `universe.localization:read` or `:write` scope Roblox's document asks for: its catalog of key scopes has neither. rollout uses the cookie for those calls. A request carries the key or the cookie, never both. Only reads are asked again. A change that the key is refused for is not tried with the cookie: it stays refused, with the key's reason.

When this happens, rollout says so once for each operation, for example `the API key was refused for GET gameinternationalization/v1/source-language/games/{gameId} (Insufficient scope); read with the cookie instead`. If the second try fails too, the error is the key's, followed by what else was tried. `rollout doctor` does not ask again: it shows the key's own answer.

## What needs a cookie

Properties marked 🍪 in the [coverage tables](../../README.md#what-rollout-implements-today) need the cookie to be imported, read or written. Examples are an experience's `genre`, its `avatar.*` settings, a place's `serverFill` and `reservedSlots`, and localization. A ✅ describes access with a key or no credential; the verification level says whether a round trip was run.

`rollout doctor` shows how this applies to your project. For the project's environment it prints:

- `Needs a cookie (N properties this project sets)`: properties you have written in `rollout.yml` that need a cookie to be read, each with the operation that needs it;
- `Needs a cookie to write (N properties this project sets)`: properties that only a cookie can write.

If nothing in your file needs a cookie it says `nothing this project sets needs a cookie`. Without a project file, it lists every property that needs one.

For a project, doctor also prints a `Project values` section: it judges the values of every environment as `rollout plan` does before its first read, makes no request, and exits 1 when an environment would be refused, whatever the credentials say. It judges the values only: `plan` also stops, with no request, for a file a property names that is missing and for state it cannot read.

Without a cookie, a plan skips a cookie-only property with a reason:

```
? genre: skipped (this operation only accepts a cookie; set ROBLOSECURITY)
```

A change that only a cookie can write, when you have not set one, stays in the plan with a note: `(apply will skip this: this operation only accepts a cookie; set ROBLOSECURITY)`. `apply` does not make that call. It lists the property as `skipped` with the same reason, the resource is not counted as failed, and the exit code is not affected. The other calls for the resource still run. Run `rollout doctor` first to see what needs a cookie.

## `auth: key-only`

```yaml
auth: key-only
```

With this line in `rollout.yml`, rollout never sends the cookie, even when `ROBLOSECURITY` is set. A property that needs one is skipped in the plan with `this operation only accepts a cookie, and the project is set to key-only`. `rollout doctor` exits 1 with `this project needs a cookie, but auth: key-only disables cookie auth.` if your file sets such a property.

Use it to make a project that cannot depend on a cookie by accident, for example in CI. It also turns off the cookie for a read the key is refused for: that read is skipped with the key's reason, as before. Source language, thumbnails, icons, languages, translations and translators are skipped with `auth: key-only`.

## What rollout prints

- Credentials are never printed: not in plans, reports, warnings or error messages. Where a credential would appear, rollout writes `[redacted]`.
- `rollout doctor` checks a credential from the response status alone. It discards the response body, so it never shows the account name or ID the cookie belongs to, even in an error.
- `rollout doctor` sends only GET requests.
- `rollout state` and `rollout outputs` use the data store where state is kept, and need the API key, with read and write on the experience's data stores; inspection and outputs only read it. That is the default, and what `state: datastore` says. With `state: local` they need no credentials and make no requests, except for `state push` and `state pull`, which always need the API key.
- State holds Roblox IDs, file hashes and timestamps. It holds no credential.

What rollout does print is your project's IDs, labels and values, and Roblox's error messages. Read a plan before you paste it into a public issue.

## The cookie is a full login

The cookie is not limited to your experience, as an API key is. Anyone who has it can act as your Roblox account: change its settings, spend its Robux and manage everything it owns. Treat it like your password.

- Prefer the API key wherever it works. Most properties do not need the cookie.
- Set `auth: key-only` in any project that does not need the cookie.
- Keep the cookie on machines you control. Do not put it in shared CI settings unless you must.
- If it leaks, treat it as a leaked password: sign out of Roblox on all devices and change the password.
