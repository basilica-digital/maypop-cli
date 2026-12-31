# Maypop CLI

Rules for `cli/`. The root `AGENTS.md` still applies; commands, profiles and
the version are in [`README.md`](README.md).

- **The CLI is a client of the backend API.** A backend change to an
  endpoint the CLI calls updates `cli/` in the same MR.
- **Output is an interface.** Scripts and agents read `--json` output and
  exit codes: add fields, never rename or drop one.
- **A credential never reaches output.** Tokens stay out of help text,
  errors, logs and `--json`; `tests/integration/help.rs` guards the help text.
- **The crate is public.** It ships as a release binary and is published to
  GitHub: no internal hosts, services or tickets in code, comments or config.
