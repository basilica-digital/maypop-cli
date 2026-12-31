# Changelog

All notable changes to the Maypop CLI are documented here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project uses [Semantic Versioning](https://semver.org/).

## 0.11.0 - 2026-12-31

### Added

- Install or update the CLI with one command: `curl -fsSL https://maypop.ai/install.sh | sh` on macOS and Linux, or `irm https://maypop.ai/install.ps1 | iex` in PowerShell on Windows.
- Releases include a build for Linux on Arm64.

### Changed

- `maypop auth` works on every Maypop plan, including Free.

### Fixed

- Plan-limit errors now print a full, clickable billing URL when the CLI targets a local Maypop server, and `maypop publish` prints the local link to the app.

## 0.10.0 - 2026-12-31

### Added

- `maypop ai audio` takes `--kind sfx`, `music` or `speech` (the default), plus `--duration` and `--loop` for sound effects.
- `maypop policy check` validates `.maypop/kv-policy.json` and `.maypop/drive-policy.json` offline, and `maypop publish` now stops on an invalid one before it builds or uploads anything.

### Changed

- `maypop` now sends its version number with each request, so Maypop can tell which CLI versions people use.
- `maypop ai image --tier` now takes `lite` (the default), `smart` or `pro`; `fast` and `quality` still work as other names for `lite` and `pro`.
- When Maypop refuses a command, `maypop` now prints the server's own message, with an upgrade link when there is one, instead of raw JSON or a fixed Pro plan message.

### Fixed

- `maypop publish` and `maypop migrate` now retry the Git push for up to 15 seconds when Maypop's Git server is briefly unavailable, instead of failing at once.

## 0.9.0 - 2026-12-28

### Added

- `maypop app apply` now sends `orientation` from `maypop.toml`: `portrait`, `landscape` or `both`.
- `maypop.toml` accepts `access = "signed_in"` for server functions that any signed-in visitor may call.

### Changed

- The package homepage and README link to the Maypop site and documentation.
- `maypop init` now starts public apps at `link_access = "use"` and creates the app with the `link_access` set in `maypop.toml`.
- A storage-full refusal now points at Settings → Usage.

### Fixed

- `maypop auth --no-browser` now prints a link that includes the code, so the approval page opens the request.
- When two profiles use the same server, the CLI now uses the newest sign-in instead of the first name in the alphabet.
- Publishing a static app now skips top-level `functions/` and project metadata files instead of uploading them as client assets, and includes the HTTP method and route path on non-JSON API errors.
- `maypop status` now says why the server refused a sign-in, for example a missing Pro plan or new terms to accept, instead of always `token expired or revoked`.

## 0.8.1 - 2026-12-22

### Fixed

- A storage-full refusal now prints the server's sentence instead of the raw error body.

## 0.8.0 - 2026-12-17

### Added

- Declare supported languages and language neutrality in `maypop.toml` and send them with `maypop app apply`.
- Declare a template app with `remix_only = true` under `[app]` in `maypop.toml`; `maypop app apply` sends it and refuses it alongside `allow_remixing = false`.

### Changed

- In admin builds, `maypop explore` lists public apps newest first and uses semantic search for text queries.

### Fixed

- Harden Git commands during `maypop publish` so repository-local hooks, monitors, submodules, and credential helpers cannot run unexpectedly.
- `maypop publish` leaves an app's existing content rating unchanged when `maypop.toml` does not declare `content_rating`.

## 0.7.3 - 2026-12-04

### Fixed

- `maypop info` and `maypop app apply` print `(untitled)` for an app without a name instead of a blank name.

## 0.7.2 - 2026-11-26

### Fixed

- Help output names `MAYPOP_TOKEN` without printing its value, so pasted help text cannot leak a token.

## 0.7.1 - 2026-11-17

### Fixed

- Reject invalid app IDs in Git configuration and prevent token overrides from being sent to an unrecognized API origin unless that URL is explicitly passed on the command line. The Git credential helper answers only for the origin of the API it is configured for (`MAYPOP_URL` with `MAYPOP_TOKEN`, otherwise the saved login).

## 0.7.0 - 2026-11-12

### Added

- Declare `content_rating = "general"` or `"mature"` in `maypop.toml`. App apply and publish send the rating, and `maypop info` shows the rating in force.

## 0.6.0 - 2026-11-09

### Added

- `maypop data` lists, reads, writes, and deletes one app's KV entries and Drive files. Writes and deletes print the change and wait for `--yes`. `drive put` adds a row with that name, and `drive rm` removes every live row with that exact name. The preview says how many.
- `maypop migrate` moves a checkout onto the app repository at `/git/apps/{app}` and pushes the current commit, without publishing a version.

### Changed

- `maypop publish` pushes through whichever remote points at the app, matched
  by URL, so `origin` can stay on GitHub or GitLab. It no longer sets the
  branch's upstream, so publishing leaves the remote a branch tracks alone.
  The push is a normal Git pack. A remote still on the older per-user URL is
  moved to `/git/apps/{app}` first.
- `maypop init` adds the Maypop remote as `maypop` at `/git/apps/{app}` and leaves `origin` alone.

### Fixed

- `maypop auth` stops when the account's plan refuses CLI access instead of
  waiting for approval, and plan errors link to the billing page.

## 0.5.2 - 2026-10-05

### Added

- `maypop publish` accepts the app Git remote (`/git/apps/{app}`) used by Studio as well as the per-user remote, without rewriting one into the other.

## 0.5.1 - 2026-10-01

### Fixed

- Errors print their full cause, so a rejected `maypop publish` shows the Git server's reason instead of only `Git push failed`.
- Importing an app reference keeps Git repositories clean so references do not block Studio publishing.

## 0.5.0 - 2026-10-01

### Added

- Add `maypop reference import` to import released app source into local reference directories.
- `maypop publish` now prints the URL where the published app can be opened.

## 0.4.0 - 2026-09-29

### Changed

- `maypop init` writes a `.maypop/.gitignore` so `.maypop/local/`, where the Maypop SDK keeps its files for one machine, is never committed, without touching your `.gitignore`; `.maypop/kv-policy.json` and `.maypop/publish/` stay committed.

## 0.3.1 - 2026-09-22

### Fixed

- Push publication commits without delta compression or thin packs for compatibility with the Maypop Git server.

## 0.3.0 - 2026-09-22

### Added

- Generate image, audio, and video files with the authenticated account through `maypop ai`.

## 0.2.0 - 2026-09-22

### Added

- Connect MCP servers to an account and control which servers an app can use.
- Inspect live MCP tool documentation and invoke tools from the CLI.

## 0.1.2 - 2026-09-21

### Fixed

- Reuse app metadata from an existing `maypop.toml` during initialization.

## 0.1.1 - 2026-09-21

### Fixed

- Publish bundles through Google-hosted endpoints without failing with HTTP 411.

## 0.1.0 - 2026-09-21

### Added

- Authenticate Maypop accounts through a browser device flow.
- Initialize Git-backed Maypop applications and detect their build adapters.
- Apply app metadata from `maypop.toml`.
- Build and publish immutable app versions.
- Manage credentials for multiple Maypop profiles and environments.
