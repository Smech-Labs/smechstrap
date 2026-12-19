# Changelog

## 0.1.0 (2026-12-19)

First release.

- `smechstrap <root> <package | @listfile>...`: prepares the root and runs `spk install` into it.
- `/proc`, `/sys` and `/dev` are bind-mounted for the package scripts in a private mount namespace.
- The `.repo` files and the GPG keys they name are copied into the new system, plus a `resolv.conf` if it has none.
- `--snapshot <date>` bootstraps from a frozen Snappy snapshot alone (signed metadata and packages), and the new
  system stays pinned to it. `--only-repo`, `--repo-dir`, `--repo-file`, `--enablerepo`, `--disablerepo`.
- `--json` (spk's events plus smechstrap's own), `-n/--dry-run`, `--force`, `--no-mounts`, `--no-copy-repos`.
- Needs spk 2.7.1 or newer (`--only-repo`, `--json`).
