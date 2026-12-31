# Maypop CLI

[Maypop](https://maypop.ai/) · [Documentation](https://maypop.ai/docs/) · [Explore apps](https://maypop.ai/explore)

Rust command-line client for building and publishing Maypop apps with Git.

> This repository is a source-available copy for installing and reading. It
> does not accept pull requests or issues; see [CONTRIBUTING.md](CONTRIBUTING.md).

## Install

On macOS or Linux:

```sh
curl -fsSL https://maypop.ai/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://maypop.ai/install.ps1 | iex
```

The scripts are [`install.sh`](install.sh) and [`install.ps1`](install.ps1).
They download the latest release for your system, refuse it when its SHA-256
checksum does not match, and install it without administrator rights:
`~/.local/bin` on macOS and Linux, `%LOCALAPPDATA%\Programs\maypop` on Windows.
Run the same command again to update. `MAYPOP_INSTALL_DIR` changes the folder
and `MAYPOP_VERSION` picks a release.

Each `v*` GitHub release contains a prebuilt `maypop` executable and SHA-256
checksum for:

- Linux x86-64 and Arm64.
- macOS Apple Silicon and Intel.
- Windows x86-64.

To install by hand, download the archive for your platform from the
[latest GitHub release](https://github.com/basilica-digital/maypop-cli/releases/latest),
verify the adjacent `.sha256` file, extract it, and place `maypop` (or
`maypop.exe`) somewhere on `PATH`.

For a local build from the monorepo root:

```sh
cd backend
cargo build --locked -p maypop-cli --target-dir ../cli/target
../cli/target/debug/maypop --version
```

The CLI shares `backend/Cargo.lock` and the backend Cargo workspace. The
backend executable is `maypop-backend`, so workspace builds keep it separate
from the CLI's `maypop` executable. Workspace tests and Clippy
include the CLI. Format with `sh fmt.sh` from the CLI directory.

Confirm the installed version:

```sh
maypop --version
```

## Quick start

```sh
maypop auth
mkdir my-app && cd my-app
maypop init
# add files, then use Git normally
git add . && git commit -m "Initial app"
maypop publish
```

Authentication opens the matching Maypop web app, where Clerk handles account
sign-in and the user approves the terminal explicitly. The CLI polls with a
one-time device secret, receives a 90-day Maypop access token, and saves it in
an owner-only profiles file. Active CLI credentials appear in account settings,
where the user can revoke any device immediately.

The main product commands:

- `maypop auth` signs in through the browser.
- `maypop init` creates an unpublished app, initializes the current directory
  as a Git repository when needed, adds the Maypop Git remote as `maypop`
  at `{api}/git/apps/{appId}` (leaving any `origin` alone), and installs a
  repository-local credential helper. It does not read `GIT_SERVER_BASE_URL`
  for that remote. It reuses initial app metadata from an
  existing `maypop.toml`, or creates one with the detected framework adapter.
  It also writes a `.maypop/.gitignore` that keeps `.maypop/local/`, where the Maypop
  SDK keeps its files for one machine, out of Git, leaving the repository's own
  `.gitignore` untouched; `.maypop/kv-policy.json` and `.maypop/publish/` stay committed.
- `maypop publish` checks the access policies, requires a clean worktree, builds the app, pushes a normal
  Git pack of the current `HEAD` to whichever remote points at the app,
  uploads the adapter's static output directly to object storage, and promotes
  that artifact as the app's next immutable version. A remote still on the
  older per-user URL is moved to `{api}/git/apps/{appId}` first. The CLI does
  not push to the older remote.
- `maypop policy check` validates `.maypop/kv-policy.json` and
  `.maypop/drive-policy.json` offline, by the rules a publish applies
  (`policy-manifest/`, which the backend compiles too).
- `maypop migrate` moves that remote onto the app repository and pushes the
  current commit, without publishing a version.
- `maypop info` shows the app connected to the current repository without
  changing it.
- `maypop app apply` explicitly applies the fields in `[app]`, uploading a
  configured thumbnail first when necessary.
- `maypop data` lists and reads an app's KV entries and Drive files, and
  changes one key or file at a time. `kv set`, `kv rm`, `drive put`, and
  `drive rm` print the change and do nothing until `--yes`. `drive put`
  adds a row with that name. `drive rm` removes every live row with that
  exact name.
- `maypop status` reports backend health and the authenticated username/email.
- `maypop ai` generates image, audio, and video files with the authenticated
  account.
- `maypop mcp` connects MCP servers to your account and controls which ones the
  current app can use.
- `maypop profile` lists saved profiles and selects the default.

The credential helper reads the matching profile and only answers for that
account's path on the configured Maypop Git host. It returns nothing for any
other scheme, host or port; with `MAYPOP_TOKEN` and `MAYPOP_URL` set, it answers
only for `MAYPOP_URL`'s origin. The token is not embedded in
the remote URL or `.git/config`. Use `maypop publish` for release pushes. It
pushes a normal Git pack to the app repository.

## Build adapters

The generated configuration records app metadata and selects a framework
adapter:

```toml
[app]
name = "My app"
description = "What this app does"
visibility = "private"
link_access = "request"
allow_remixing = true
content_rating = "general"
tags = []
# thumbnail = "assets/thumbnail.png"

[build]
framework = "vite"
```

Edit `[app]`, then run `maypop app apply` to apply it. Omitted fields are
left unchanged on Maypop. Supported reach values are `private`, `unlisted`, or
`public` for `visibility`, and `request`, `view`, or `use` for `link_access`.
The optional thumbnail must be an image inside the repository. Set
`content_rating` to `general` or `mature` for the intended audience. Publishing
also sends the rating (or `general` if omitted), but does not update other app
metadata. The rating is applied before the version is published, so it may
change even if the subsequent publish fails. `maypop info` shows the rating in
force, which may differ from the declaration when Maypop has reviewed the app.
If the server does not yet support content ratings, the CLI warns; apply or
publish again after support is available to send the declaration.

When this file exists before `maypop init`, its name, description, and
visibility seed the new remote app. Explicit `--name`, `--description`, and
`--visibility` arguments override the corresponding configured values. Without
either source, the name defaults to the directory and visibility to `private`.

Vite and Rsbuild run the package manager's `build` script and upload `dist/`
with SPA document fallback. Next.js runs the same script and uploads its `out/`
static export with route-file resolution. Next projects must set
`output: "export"` in `next.config`. A project can override any adapter default:

```toml
[build]
framework = "next"
command = ["pnpm", "run", "build"]
output = "web-output"
entry = "index.html"
```

Supported framework values are `auto`, `vite`, `next`, `rsbuild`, and `static`.
`auto` detects dependencies from `package.json`. Package-manager detection uses
the `packageManager` field first, then the lockfile. The backend validates the
complete manifest and confirms that the declared entry was uploaded before the
bundle can back a version; build bytes upload directly rather than passing
through the API process as an archive.

## Profiles

Each profile stores its own API URL, access token, expiry, and account. Create
the profiles you need by naming them during authentication:

```sh
maypop --profile local --url http://localhost:3000 auth
maypop --profile dev --url https://api.dev.maypop.ai auth
maypop --profile prod --url https://api.app.maypop.ai auth
```

The first profile becomes the default. List profiles and change the default
with:

```sh
maypop profile list
maypop profile set-default prod
```

Pass `--profile dev`, or set `MAYPOP_PROFILE=dev`, to override the default for
one command. `MAYPOP_URL` and `MAYPOP_TOKEN` remain one-process overrides.
Repositories keep their API URL in local Git configuration, so `publish`,
`info`, and `app apply` automatically find a profile for that URL even when a
different profile is the default. An explicit `--profile` must match the
repository's API URL.

Token overrides (`--token` or `MAYPOP_TOKEN`) are sent only to the default API
origin or an origin with a saved profile. To use a token with another server,
also pass `--api-url <URL>` (an alias for `--url`) on that command. The URL must
match the server the command uses; `MAYPOP_URL` alone does not grant this
exception. Origins include the scheme and port as well as the host.

Connected repositories must have a UUID in Git config `maypop.app-id`.
Commands reject invalid IDs before building app request paths.

The production API is used when the initial `default` profile is created with
plain `maypop auth`.

## AI media generation

Use the account selected by `maypop auth` to generate media from any directory;
these commands do not need an initialized app or mint an app session:

```sh
maypop ai image \
  --prompt "A full-bleed paper-cut garden, warm neutral palette, no text" \
  --output Images/hero.png \
  --size 2048x1536

maypop ai audio --kind sfx --duration 2 \
  --prompt "Warm two-note completion chime" \
  --output Audio/done.mp3

maypop ai video \
  --prompt "Slow dolly through a paper garden at sunrise, leaves moving in the breeze" \
  --output Video/intro.mp4 \
  --duration 8 \
  --ratio 16:9 \
  --generate-audio
```

Image generation supports `--tier lite|smart|pro` and a resolution preset or
`WIDTHxHEIGHT` `--size`. `lite` is the default and suits most art; use `smart`
for a key image and `pro` for a hero image or detailed text. Audio output must end in `.mp3` or `.wav`; its format
defaults to that extension. `--kind` (or `--type`) is `speech` by default, `sfx` for a sound effect or
`music` for a full `.mp3` track. Only `sfx` takes `--duration` (0.5–30 seconds) and `--loop` (`.mp3`). Video generation supports `--model fast|quality`,
4–30 seconds, `480p` or `720p`, and the documented aspect-ratio choices. Fast
video is limited to 15 seconds. Run each subcommand with `--help` for the exact
options.

Every invocation can consume AI credits. The CLI sends one generation request
and never automatically retries it. Existing files are preserved unless
`--force` is passed, and parent directories are created automatically.

## MCP servers

Connect a custom HTTPS MCP server to the account selected by `maypop auth`.
Authentication headers are read from environment variables so their values do
not appear in shell history:

```sh
export SEARCH_MCP_AUTH="Bearer ..."
maypop mcp connect search https://mcp.example.com \
  --header-env Authorization=SEARCH_MCP_AUTH
maypop mcp list
```

Connections belong to your account. Apps get access only after you explicitly
link a connection from inside a repository initialized by `maypop init`:

```sh
maypop mcp link search
maypop mcp linked
maypop mcp unlink search
```

IDs can be used anywhere a connection name is accepted. A name must be unique
when used as a selector. `maypop mcp disconnect search` removes the account
connection and all of its app links. Use `--json` with `list` or `linked` for
machine-readable output.

Read the server's live tool descriptions and JSON input schemas before calling
one:

```sh
maypop mcp tools search
maypop mcp tools search --json
maypop mcp call search web_search \
  --arguments '{"query":"Maypop SDK"}'
```

`maypop mcp docs` is an alias for `maypop mcp tools`. By default these commands
test the personal connection directly. Add `--app` from an initialized app
repository to exercise the app-linked route and its permissions instead:

```sh
maypop mcp tools search --app --json
maypop mcp call search web_search --app \
  --arguments '{"query":"Maypop SDK"}'
```

Tool calls print the raw MCP result as formatted JSON, including `content`,
`structuredContent`, and `isError` when the server provides them. This makes the
commands suitable for both manual diagnosis and agent-driven verification. The
command exits unsuccessfully when the MCP result reports `isError: true`.

OAuth and managed provider connections still start in Maypop account settings;
once connected there, they appear in `maypop mcp list` and can be linked with
the CLI. The SDK's connected mode can use every linked MCP server. Hybrid mode
can opt into the same real servers with `"mcp"` in `.maypop/dev.json`'s
`remoteCapabilities`.

## App data

`maypop data` reads and changes KV entries and Drive files for an app you own
or administer. Run it in the app's repository, or pass `--app <id>`. `--json`
prints the response for another program.

```sh
maypop data kv ls --prefix notes/ --limit 20
maypop data kv get theme
maypop data kv set theme '{"color":"green"}'
maypop data kv set config @config.json --yes
maypop data kv rm theme --yes
maypop data drive ls --prefix images/
maypop data drive get images/hero.png -o hero.png
maypop data drive put hero.png images/hero.png --yes
maypop data drive rm images/hero.png --yes
```

`kv set` takes a JSON value, or `@file` containing JSON. `drive put` uploads
the local file, confirms it, and adds a Drive row for that confirmed upload.
The name defaults to the file's name. Putting a name that already exists adds
another row. The earlier rows stay, still count toward storage, and still
show in `drive ls`. `drive get` returns the newest.

`kv ls` and `drive ls` print one page. Pass `--cursor` from the previous page
to continue. A write or delete names one key or one file. There is no prefix
delete and no bulk delete. Without `--yes`, the command prints the old value
and the new value, or `new entry`, or how many Drive rows with that name
would be removed, and leaves the app unchanged.

A 403 means this account is not the app's owner or an app admin, or the
credential is one a Studio sandbox holds. Sandbox credentials can read and
cannot write. `drive put --yes` asks the server before it uploads, and stops
when that credential is read-only. A type or size rule, the storage quota, or
a conflict can still reject the filing after the upload is confirmed. The
error then names that upload's cid. The bytes stay in your uploads and are
not filed.

A 404 from a list means this account cannot see the app. A write checks that
before it calls a missing key or file new. A 404 on one key or file means
that entry is absent. `drive rm` removes every live row with that exact name,
and the dry run says how many.

`maypop init` sets the `maypop` remote to `{api}/git/apps/{appId}`. It does
not read `GIT_SERVER_BASE_URL`. That setting is only how an older per-user
remote is recognized so it can be moved. A new local app publishes through
the API's `/git/apps` proxy.

Use `--no-browser` to print the approval URL without opening it. Set
`MAYPOP_CONFIG_DIR` to move the profiles file.

Internal diagnostics and administrative operations are excluded from normal
builds. Maintainers can compile them explicitly with:

```sh
cargo install --locked --path . --features admin
```

## Version and changelog

Versions follow SemVer. Each `v*` tag builds the release archives
(`.github/workflows/release.yml`).

## License

Licensed under the [Apache License 2.0](LICENSE).

## Import an app reference

Run `maypop reference import <app-id>` from the app you are building, or add `--path <app-directory>`. The command prints the imported source directory under `.maypop/local/references/`. It reads the app's live release, requires access and source-sharing permission, and leaves your app identity and Git remote intact. It imports files without running the source or installing its dependencies. Copy only the code and assets you need into your app; the reference directory is ignored by Git and excluded from publishing.

Studio supplies an authorized source snapshot to the same importer with `--stdin`; the sandbox does not receive a credential that reaches the source app.

## Server functions

Declare up to 16 functions in `maypop.toml`. Names use 1–64 ASCII letters,
digits, underscores or hyphens. Source and schema paths start at the repository root.

```toml
[functions.score]
source = "functions/score.ts"
access = "signed_in"
elevated = false
input_schema = { type = "object", required = ["points"] }
```

Install `esbuild` for TypeScript or JavaScript. For local WebAssembly components
install Node and `@bytecodealliance/jco-transpile`. The CLI looks for packages
under `MAYPOP_FUNCTIONS_TOOLCHAIN_DIR` or in the project, and can use esbuild on PATH.

Run `maypop dev` to build functions and start the project's dev script.
After edits, run `maypop functions build` to refresh the sandbox, then
`maypop functions invoke score --local --port 5173 --input '{"points":3}'`.
Omit `--local` and `--port` to invoke the live function. Access defaults to
`none`. Use `signed_in` to accept members and signed-in visitors of a public app;
`member` refuses those visitors. Functions enforce the caller's KV policy by
default (`elevated = false`);
set `elevated = true` to bypass the KV policy (deploying, staging, or publishing
an elevated function requires app admin access).

`maypop publish` stages the declared set and activates it with the app version.
Omit the functions section to keep live functions or use an empty `[functions]`
to clear them. `maypop functions deploy` replaces the live set immediately.
Use `maypop functions list` and `maypop functions status <execution-id>` to
inspect calls. Editors and admins can read `maypop functions logs [name|execution-id]`
and `maypop functions stats [--function name] [--user uuid] [--days n]`.
