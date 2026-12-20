#!/bin/bash
# End-to-end test of smechstrap against a small local RPM repository (rpmbuild + createrepo_c), installing with a
# real spk into a throwaway root. Needs: rpm-build, createrepo_c, sudo without a password, and spk (2.7.1 or newer).
# Usage: tests/e2e.sh <path-to-smechstrap> <path-to-spk>
set -u
STRAP=$(readlink -f "${1:-target/release/smechstrap}")
SPK=$(readlink -f "${2:-$(command -v spk)}")
W=$(mktemp -d /tmp/smechstrap-e2e.XXXXXX)
trap 'sudo -n umount -R "$W"/root*/proc "$W"/root*/sys "$W"/root*/dev 2>/dev/null; sudo -n rm -rf "$W"' EXIT
PASS=0; FAIL=0
ok()  { PASS=$((PASS+1)); echo "  ok   $*"; }
bad() { FAIL=$((FAIL+1)); echo "  FAIL $*"; }
check() { local what=$1; shift; local o; if o=$("$@" 2>&1); then ok "$what"; else bad "$what"; echo "$o" | tail -5 | sed 's/^/         /'; fi; }
refuse() { local what=$1; shift; if "$@" >/dev/null 2>&1; then bad "$what (it was allowed)"; else ok "$what"; fi; }

mkrpm() { # name version [post-lua]
  local top=$W/rpmbuild; mkdir -p "$top"/{SPECS,BUILD,RPMS,SRPMS,SOURCES}
  cat > "$top/SPECS/$1.spec" <<SPEC
Name: $1
Version: $2
Release: 1.smech1
Summary: Test package $1
License: MIT
BuildArch: noarch
${REQ:+Requires: $REQ}
%description
Test package $1.
%install
mkdir -p %{buildroot}/usr/share/$1
echo "$1 $2" > %{buildroot}/usr/share/$1/version
%files
/usr/share/$1/version
${3:+%post -p <lua>}
${3:+$3}
SPEC
  rpmbuild --define "_topdir $top" -bb "$top/SPECS/$1.spec" >/dev/null 2>&1 || { echo "rpmbuild failed for $1"; exit 2; }
  cp "$top"/RPMS/noarch/$1-$2-*.rpm "$R/"
}

echo "== repository"
R=$W/repo/$(uname -m); mkdir -p "$R"
mkrpm base 1.0
REQ=base mkrpm app 1.0 'if posix.stat("/proc/self/stat") then io.open("/usr/share/app/proc-ok","w"):write("1\n") end'
mkrpm extra 1.0
mkrpm extra 2.0
createrepo_c -q "$R"
echo "dummy key" > $W/key.asc
mkdir -p $W/repos.d
cat > $W/repos.d/test.repo <<CONF
[rolling]
name=test rolling
baseurl=file://$W/repo/\$basearch
enabled=1
gpgcheck=0
gpgkey=file://$W/key.asc

[other]
name=test other
baseurl=file://$W/nowhere/\$basearch
enabled=0
gpgcheck=0
CONF
printf '# the base set\nbase\napp   # needs base\n' > $W/pk.list
S() { sudo -n "$STRAP" --spk "$SPK" --repo-dir "$W/repos.d" "$@"; }

echo "== bootstrap"
check "bootstraps a root from a package list file" S $W/root1 @$W/pk.list
check "the packages are installed" rpm --root $W/root1 -q base app
check "the dependency came with it" rpm --root $W/root1 -q base
check "the script ran with /proc mounted in the root" test -f $W/root1/usr/share/app/proc-ok
check "the .repo file is in the new system" test -f $W/root1/etc/yum.repos.d/test.repo
check "and the key file it names" test -f $W/root1/$W/key.asc
check "the skeleton directories exist" bash -c "test -d $W/root1/dev -a -d $W/root1/proc -a -d $W/root1/sys -a -d $W/root1/run"
check "tmp is sticky and world writable" bash -c "[ \$(stat -c %a $W/root1/tmp) = 1777 ]"
check "no mounts are left over" bash -c "! mount | grep -q $W/root1"
check "a later spk run in the new system's root sees its repository" env SPK_ROOT=$W/root1 SPK_REPO_DIR=$W/root1/etc/yum.repos.d "$SPK" -C repo list

echo "== refusals"
refuse "a root that is not empty is refused" S $W/root1 extra
check "--force allows it" S --force $W/root1 extra
check "the newest version came" rpm --root $W/root1 -q extra-2.0
refuse "an unknown package fails" S $W/root2 nonexistent
refuse "no packages is an error" S $W/root3
refuse "an unknown option is an error" S --nope $W/root3 base
refuse "an unreadable list is an error" S $W/root3 @/nonexistent/list

echo "== options"
check "--only-repo" S --only-repo=rolling $W/root4 base
check "installs by name-version" S $W/root5 extra-1.0
check "extra is 1.0" rpm --root $W/root5 -q extra-1.0
check "--no-copy-repos leaves the repositories out" S --no-copy-repos $W/root6 base
check "no .repo file there" bash -c "! test -f $W/root6/etc/yum.repos.d/test.repo"
check "--no-mounts works for scripts that do not need /proc" S --no-mounts $W/root7 base

echo "== dry run and json"
check "--dry-run installs nothing" S -n $W/root8 base app
check "and does not create the root" bash -c "! test -e $W/root8"
check "--json passes events through" bash -c "sudo -n '$STRAP' --spk '$SPK' --repo-dir '$W/repos.d' --json $W/root9 base | grep -q '\"phase\":\"done\"'"
check "spk's own events are in the stream" bash -c "sudo -n '$STRAP' --spk '$SPK' --repo-dir '$W/repos.d' --json -n $W/root9b base | grep -q '\"event\":\"plan\"'"
check "a failure is a JSON error" bash -c "sudo -n '$STRAP' --spk '$SPK' --repo-dir '$W/repos.d' --json $W/root10 | grep -q '\"event\":\"error\"'; true"

echo "== snapshot (signed metadata and packages, bootstrap from a date)"
export GNUPGHOME=$W/gnupg; mkdir -p "$GNUPGHOME"; chmod 700 "$GNUPGHOME"
if gpg --batch --pinentry-mode loopback --passphrase "" --quick-generate-key "Strap Test <test@example.invalid>" rsa2048 sign never >/dev/null 2>&1; then
  gpg --armor --export > $W/snapkey.asc
  SR=$W/snappy/20261219/$(uname -m); mkdir -p $SR
  cp $R/base-1.0-*.rpm $R/extra-1.0-*.rpm $SR/
  rpmsign --define "_gpg_name Strap Test" --define "_gpg_path $GNUPGHOME" --addsign $SR/*.rpm >/dev/null 2>&1
  createrepo_c -q $SR
  gpg --batch --yes --detach-sign --armor -o $SR/repodata/repomd.xml.asc $SR/repodata/repomd.xml
  SS() { sudo -n env SMECHSTRAP_SNAPSHOT_URL=file://$W/snappy "$STRAP" --spk "$SPK" --snapshot-key $W/snapkey.asc "$@"; }
  check "bootstraps from a snapshot date" SS --snapshot 20261219 $W/rootS base extra
  check "the snapshot packages are installed" rpm --root $W/rootS -q base extra-1.0
  check "the new system keeps the snapshot repository (pinned to that date)" grep -q "snappy/20261219" $W/rootS/etc/yum.repos.d/snapshot.repo
  refuse "a package the snapshot lacks is refused (no other repository is used)" SS --snapshot 20261219 $W/rootS2 app
  refuse "a date that does not exist is refused" SS --snapshot 20200101 $W/rootS3 base
  refuse "a bad date is refused" SS --snapshot rolling $W/rootS4 base
  refuse "a missing key is refused" sudo -n env SMECHSTRAP_SNAPSHOT_URL=file://$W/snappy "$STRAP" --spk "$SPK" --snapshot-key /nonexistent --snapshot 20261219 $W/rootS5 base
  # a snapshot whose metadata is signed by someone else must be refused
  gpg --batch --pinentry-mode loopback --passphrase "" --quick-generate-key "Other <other@example.invalid>" rsa2048 sign never >/dev/null 2>&1
  gpg --armor --export "other@example.invalid" > $W/otherkey.asc
  refuse "a snapshot signed with another key is refused" sudo -n env SMECHSTRAP_SNAPSHOT_URL=file://$W/snappy "$STRAP" --spk "$SPK" --snapshot-key $W/otherkey.asc --snapshot 20261219 $W/rootS6 base
else
  echo "  (no gpg key could be made: snapshot checks skipped)"
fi

echo
echo "passed: $PASS, failed: $FAIL"
[ $FAIL -eq 0 ]
