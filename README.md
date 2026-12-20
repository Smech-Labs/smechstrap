# smechstrap

Bootstrap a SmechOS root from a list of packages, like `debootstrap` or `pacstrap`. It prepares the target root, runs
one [`spk install`](https://github.com/Smech-Labs/spk) into it (spk solves, downloads, checks signatures and installs),
and leaves the repository configuration in the new system, so spk works there at once. SmechOS's Anaconda netinst uses it
as its payload.

```sh
sudo smechstrap /mnt/sysroot @base.list kate plasma-nm      # packages, and lists with @file
sudo smechstrap --only-repo=snappy /mnt/sysroot @base.list  # from a snapshot repository alone
smechstrap -n /mnt/sysroot @base.list                       # what would be installed; nothing is created
sudo smechstrap --json /mnt/sysroot @base.list              # machine-readable progress (for installers)
```

What it does, in order:

1. checks the root (absent or empty; `--force` allows a non-empty one) and the package list;
2. creates the skeleton (`dev proc sys run tmp var/lib/rpm ...`) and an empty RPM database;
3. runs `spk install` with `SPK_ROOT=<root>`; `/proc`, `/sys` and `/dev` are bind-mounted into the root for the packages'
   scripts, inside a private mount namespace, so nothing is left mounted afterwards;
4. copies the `.repo` files and the GPG key files they name into the new system, and a `resolv.conf` if it has none.

`--json` prints spk's JSON lines unchanged, between smechstrap's own `{"event":"strap","phase":...}` events and, on
failure, `{"event":"error",...}`.

Repositories are standard `.repo` files (`--repo-dir`, default `/etc/yum.repos.d`, or `--repo-file`); smechstrap never
reads or writes any other repository configuration. Needs root, `spk` 2.7.1 or newer (`--only-repo`, `--json`) and `rpm`.

## Any host, any repository

Nothing about a particular distribution is built in. Name the repositories on the command line, in a config file, or in
`.repo` files:

```sh
sudo smechstrap --repo main=https://example.org/repo/\$basearch --repo-key /path/key.asc /mnt/sysroot @base.list
sudo smechstrap --snapshot 20261219 --snapshot-url https://example.org/snapshots --snapshot-key /path/key.asc /mnt/sysroot @base.list
printf "bash\ncoreutils\n" | sudo smechstrap /mnt/sysroot @-      # a list on standard input
```

`--config FILE` (default `/etc/smechstrap.conf` if it exists, or `$SMECHSTRAP_CONFIG`) holds options, one per line as
`name = value` (a flag is just `name`); the command line comes after it and wins. `--repo-target` chooses where the
repository files go in the new system, `--no-skeleton` leaves a prepared root alone, and a failed `/proc`, `/sys` or
`/dev` mount is a warning, not an error. `--repo` repositories are not signature-checked unless `--repo-key` is given.

## Build and test

```sh
cargo build --release
cargo test
tests/e2e.sh target/release/smechstrap /path/to/spk     # needs rpm-build, createrepo_c and sudo without a password
```

MIT license. Part of [SmechOS](https://smechlabs.org/).
