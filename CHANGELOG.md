# Changelog

## 0.2.0 (2026-12-20)

Setup-agnostic: nothing about SmechOS is built in any more.

- `--repo id=url` (repeatable) and `--repo-key`: repositories given inline.
- `--snapshot <label>` now takes any plain name (letters, digits, `.`, `_`, `-`), and needs `--snapshot-url` and
  `--snapshot-key` (or `$SMECHSTRAP_SNAPSHOT_URL` / `$SMECHSTRAP_SNAPSHOT_KEY`); `--snapshot-id` names the repository
  (default `snapshot`). **Breaking:** the old built-in URL, key path and the `snappy` id are gone.
- `--config FILE` (default `/etc/smechstrap.conf` or `$SMECHSTRAP_CONFIG`): options from a file.
- `@-` reads the package list from standard input.
- `--repo-target <dir>`: where the repository files go in the new system.
- `--no-skeleton`: leave a prepared root as it is.
- A failed mount of `/proc`, `/sys` or `/dev` is a warning, not an error.

## 0.1.0 (2026-12-19)

First release.

- `smechstrap <root> <package | @listfile>...`: prepares the root and runs `spk install` into it.
- `/proc`, `/sys` and `/dev` are bind-mounted for the package scripts in a private mount namespace.
- The `.repo` files and the GPG keys they name are copied into the new system, plus a `resolv.conf` if it has none.
- `--snapshot <date>` bootstraps from a frozen Snappy snapshot alone (signed metadata and packages), and the new
  system stays pinned to it. `--only-repo`, `--repo-dir`, `--repo-file`, `--enablerepo`, `--disablerepo`.
- `--json` (spk's events plus smechstrap's own), `-n/--dry-run`, `--force`, `--no-mounts`, `--no-copy-repos`.
- Needs spk 2.7.1 or newer (`--only-repo`, `--json`).
