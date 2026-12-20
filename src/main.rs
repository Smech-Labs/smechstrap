//! smechstrap: bootstrap a SmechOS root from a list of packages, like debootstrap or pacstrap.
//!
//!     smechstrap [options] <root> <package | @listfile>...
//!
//! It prepares the target root, runs one `spk install` into it (spk does the solving, downloading, checking and
//! installing), then leaves the repository configuration in the new system. The Anaconda netinst of SmechOS uses
//! it as its payload; `--json` passes spk's machine-readable events through.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Default, PartialEq)]
struct Options {
    root: String,
    packages: Vec<String>,
    spk: Option<String>,
    repo_dir: Option<String>,
    repo_files: Vec<String>,
    only_repo: Option<String>,
    /// `id=url` repositories given on the command line (written to a private .repo file)
    repos: Vec<(String, String)>,
    /// GPG key file for the `--repo` repositories; without one they are not signature-checked
    repo_key: Option<String>,
    /// where the .repo files go inside the new system (default etc/yum.repos.d)
    repo_target: Option<String>,
    snapshot: Option<String>,
    snapshot_url: Option<String>,
    snapshot_id: Option<String>,
    snapshot_key: Option<String>,
    enable: Vec<String>,
    disable: Vec<String>,
    dry_run: bool,
    json: bool,
    force: bool,
    no_mounts: bool,
    no_copy_repos: bool,
    no_skeleton: bool,
}

fn usage() {
    println!(
        "smechstrap {VERSION}: bootstrap a SmechOS root from a list of packages

Usage: smechstrap [options] <root> <package | @listfile>...

  <root>               the directory to build the system in (created; must be empty unless --force)
  <package>            a package name, name-version or name-version-release, as spk install takes it
  @listfile            a file with one package per line (blank lines and # comments are ignored)

Options:
  --list <file>        the same as @file
  --repo-dir <dir>     directory of .repo files to use (default /etc/yum.repos.d)
  --repo-file <file>   use this .repo file (repeatable); replaces --repo-dir
  --repo <id>=<url>    a repository given inline (repeatable): baseurl <url>; replaces --repo-dir
  --repo-key <file>    GPG key file for the --repo repositories (without it they are not signature-checked)
  --repo-target <dir>  where the repository files go inside the new system (default etc/yum.repos.d)
  --only-repo <id>     solve against this repository alone
  --snapshot <label>   bootstrap from a frozen snapshot repository, and nothing else; needs --snapshot-url and
                       --snapshot-key. The label is a name made of letters, digits, '.', '_' and '-'
  --snapshot-url <url> base URL of the snapshots: the repository is <url>/<label>/$basearch
                       (or $SMECHSTRAP_SNAPSHOT_URL), signed metadata and packages
  --snapshot-id <id>   repository id of the snapshot (default snapshot)
  --snapshot-key <f>   the GPG key file of the snapshot (or $SMECHSTRAP_SNAPSHOT_KEY)
  --enablerepo <id>    enable a repository for this run (comma-separated ids)
  --disablerepo <id>   disable a repository for this run (* means all)
  --spk <path>         the spk binary (default: $SMECHSTRAP_SPK, else spk from PATH)
  --config <file>      options from a file (default: $SMECHSTRAP_CONFIG, else /etc/smechstrap.conf if it exists)
  -n, --dry-run        show what would be installed, change nothing (the root is not created)
  --json               machine-readable output: spk's JSON lines, with smechstrap's own events
  --force              allow a root that is not empty
  --no-skeleton        do not create the base directories in the root (it is already prepared)
  --no-mounts          do not mount /proc, /sys and /dev in the root for the package scripts
  --no-copy-repos      leave the repository configuration out of the new system
  -h, --help, --version

A package list may be read from standard input with @-. The config file has one option per line, as `name = value`
or `name` alone for a flag (the same names as above, without the dashes); command-line options come after it.
The new system gets the .repo files and the GPG keys they name, so spk works in it right away. If /proc, /sys or
/dev cannot be mounted in the root, smechstrap warns and goes on.
Needs root (rpm installs into the root with chroot)."
    );
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut o = Options::default();
    let mut positional: Vec<String> = Vec::new();
    let mut i = 0;
    let value = |i: &mut usize, flag: &str| -> Result<String, String> {
        *i += 1;
        args.get(*i).cloned().ok_or(format!("{flag} needs a value"))
    };
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "-n" | "--dry-run" => o.dry_run = true,
            "--json" => o.json = true,
            "--force" => o.force = true,
            "--no-mounts" => o.no_mounts = true,
            "--no-copy-repos" => o.no_copy_repos = true,
            "--no-skeleton" => o.no_skeleton = true,
            "--config" => {
                // already applied by main() before parsing; accepted here so it is not an unknown option
                value(&mut i, a)?;
            }
            "--spk" => o.spk = Some(value(&mut i, a)?),
            "--repo-dir" => o.repo_dir = Some(value(&mut i, a)?),
            "--repo-file" => o.repo_files.push(value(&mut i, a)?),
            "--repo" => o.repos.push(parse_inline_repo(&value(&mut i, a)?)?),
            "--repo-key" => o.repo_key = Some(value(&mut i, a)?),
            "--repo-target" => o.repo_target = Some(value(&mut i, a)?),
            "--only-repo" => o.only_repo = Some(value(&mut i, a)?),
            "--snapshot" => o.snapshot = Some(value(&mut i, a)?),
            "--snapshot-url" => o.snapshot_url = Some(value(&mut i, a)?),
            "--snapshot-id" => o.snapshot_id = Some(value(&mut i, a)?),
            "--snapshot-key" => o.snapshot_key = Some(value(&mut i, a)?),
            _ if a.starts_with("--config=") => {}
            _ if a.starts_with("--repo=") => o.repos.push(parse_inline_repo(&a[7..])?),
            _ if a.starts_with("--repo-key=") => o.repo_key = Some(a[11..].to_string()),
            _ if a.starts_with("--repo-target=") => o.repo_target = Some(a[14..].to_string()),
            _ if a.starts_with("--snapshot-url=") => o.snapshot_url = Some(a[15..].to_string()),
            _ if a.starts_with("--snapshot-id=") => o.snapshot_id = Some(a[14..].to_string()),
            "--enablerepo" => o.enable.push(value(&mut i, a)?),
            "--disablerepo" => o.disable.push(value(&mut i, a)?),
            "--list" => positional.push(format!("@{}", value(&mut i, a)?)),
            _ if a.starts_with("--only-repo=") => o.only_repo = Some(a[12..].to_string()),
            _ if a.starts_with("--snapshot=") => o.snapshot = Some(a[11..].to_string()),
            _ if a.starts_with("--snapshot-key=") => o.snapshot_key = Some(a[15..].to_string()),
            _ if a.starts_with("--enablerepo=") => o.enable.push(a[13..].to_string()),
            _ if a.starts_with("--disablerepo=") => o.disable.push(a[14..].to_string()),
            _ if a.starts_with("--repo-dir=") => o.repo_dir = Some(a[11..].to_string()),
            _ if a.starts_with("--repo-file=") => o.repo_files.push(a[12..].to_string()),
            _ if a.starts_with("--spk=") => o.spk = Some(a[6..].to_string()),
            _ if a.starts_with("-") && a != "-" => {
                return Err(format!("unknown option '{a}'. Try: smechstrap --help"))
            }
            _ => positional.push(a.to_string()),
        }
        i += 1;
    }
    if positional.is_empty() {
        return Err("no root given. Usage: smechstrap [options] <root> <package>...".to_string());
    }
    o.root = positional.remove(0);
    for p in positional {
        match p.strip_prefix('@') {
            Some(file) => o.packages.extend(read_list(file)?),
            None => o.packages.push(p),
        }
    }
    if o.packages.is_empty() {
        return Err("no packages given. Name them, or use @listfile".to_string());
    }
    let sources = usize::from(o.repo_dir.is_some())
        + usize::from(!o.repo_files.is_empty())
        + usize::from(!o.repos.is_empty());
    if sources > 1 {
        return Err("use only one of --repo-dir, --repo-file and --repo".to_string());
    }
    if o.repo_key.is_some() && o.repos.is_empty() {
        return Err("--repo-key goes with --repo".to_string());
    }
    if let Some(label) = &o.snapshot {
        if !valid_snapshot_label(label) {
            return Err(format!(
                "'{label}' is not a snapshot name (letters, digits, '.', '_' and '-'; it must start with a letter or digit)"
            ));
        }
        if sources > 0 || o.only_repo.is_some() {
            return Err("--snapshot brings its own repository; do not combine it with --repo-dir, --repo-file, --repo or --only-repo".to_string());
        }
        let id = o.snapshot_id.clone().unwrap_or_else(|| "snapshot".to_string());
        if !valid_repo_id(&id) {
            return Err(format!("'{id}' is not a valid repository id"));
        }
        o.only_repo = Some(id);
    } else if o.snapshot_url.is_some() || o.snapshot_id.is_some() || o.snapshot_key.is_some() {
        return Err("--snapshot-url, --snapshot-id and --snapshot-key go with --snapshot".to_string());
    }
    Ok(o)
}

/// A snapshot is named by a label: letters, digits, '.', '_' and '-', starting with a letter or digit
/// (a date like 20261219 is the usual one). No path separators, so it cannot leave the snapshot directory.
fn valid_snapshot_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 64
        && label.starts_with(|c: char| c.is_ascii_alphanumeric())
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
}

/// A repository id as it appears in a .repo file: no whitespace, brackets or slashes.
fn valid_repo_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-' || b == b':')
}

/// `id=url` as given to --repo.
fn parse_inline_repo(text: &str) -> Result<(String, String), String> {
    let (id, url) = text
        .split_once('=')
        .ok_or(format!("--repo needs id=url, got '{text}'"))?;
    if !valid_repo_id(id) {
        return Err(format!("'{id}' is not a valid repository id"));
    }
    if url.is_empty() || url.contains(char::is_whitespace) || url.contains('\n') {
        return Err(format!("'{url}' is not a usable repository URL"));
    }
    Ok((id.to_string(), url.to_string()))
}

/// The .repo file for the --repo repositories. With a key they are signature-checked; without one they are not.
fn inline_repo_file(repos: &[(String, String)], key: Option<&str>) -> String {
    let mut t = String::new();
    for (id, url) in repos {
        t.push_str(&format!("[{id}]\nname={id}\nbaseurl={url}\nenabled=1\n"));
        match key {
            Some(k) => t.push_str(&format!("gpgcheck=1\ngpgkey=file://{k}\n")),
            None => t.push_str("gpgcheck=0\n"),
        }
        t.push('\n');
    }
    t
}

/// The .repo file of a snapshot: signed metadata and signed packages, one repository, and the key to check them.
fn snapshot_repo(id: &str, base_url: &str, label: &str, key: &str) -> String {
    format!(
        "[{id}]\nname=Snapshot {label}\nbaseurl={}/{label}/$basearch\nenabled=1\ngpgcheck=1\nrepo_gpgcheck=1\ngpgkey=file://{key}\n",
        base_url.trim_end_matches('/')
    )
}

/// The options of a config file as command-line arguments: `name = value` becomes `--name=value`, a bare `name`
/// becomes `--name`. Blank lines and `#` comments are skipped.
fn config_to_args(text: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let (key, value) = match line.split_once(|c: char| c == '=' || c.is_whitespace()) {
            Some((k, v)) => (k.trim(), v.trim().trim_start_matches('=').trim()),
            None => (line, ""),
        };
        if key.is_empty() || key.starts_with('-') || !key.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') {
            return Err(format!("config line {}: '{key}' is not an option name", n + 1));
        }
        if matches!(key, "config" | "help" | "version") {
            return Err(format!("config line {}: '{key}' cannot be set in a config file", n + 1));
        }
        out.push(if value.is_empty() {
            format!("--{key}")
        } else {
            format!("--{key}={value}")
        });
    }
    Ok(out)
}

/// The config file named by --config, $SMECHSTRAP_CONFIG, or /etc/smechstrap.conf if it exists.
fn load_config(args: &[String]) -> Result<Vec<String>, String> {
    let mut path: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--config" {
            path = args.get(i + 1).cloned();
            if path.is_none() {
                return Err("--config needs a value".to_string());
            }
            i += 1;
        } else if let Some(p) = args[i].strip_prefix("--config=") {
            path = Some(p.to_string());
        }
        i += 1;
    }
    let explicit = path.is_some() || std::env::var("SMECHSTRAP_CONFIG").is_ok();
    let path = path
        .or_else(|| std::env::var("SMECHSTRAP_CONFIG").ok())
        .unwrap_or_else(|| "/etc/smechstrap.conf".to_string());
    match std::fs::read_to_string(&path) {
        Ok(text) => config_to_args(&text),
        Err(e) if !explicit && e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("cannot read the config file {path}: {e}")),
    }
}

/// The packages of a list file: one per line, `#` starts a comment, blank lines are skipped.
fn read_list(path: &str) -> Result<Vec<String>, String> {
    let text = if path == "-" {
        use std::io::Read;
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .map_err(|e| format!("cannot read the package list from standard input: {e}"))?;
        s
    } else {
        std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read the package list {path}: {e}"))?
    };
    Ok(parse_list(&text))
}

fn parse_list(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .flat_map(|l| l.split_whitespace().map(str::to_string).collect::<Vec<_>>())
        .collect()
}

/// A root may be absent, or an empty directory (a `lost+found` from a fresh file system does not count).
fn check_root(root: &Path, force: bool) -> Result<(), String> {
    if !root.exists() {
        return Ok(());
    }
    if !root.is_dir() {
        return Err(format!("{} exists and is not a directory", root.display()));
    }
    if force {
        return Ok(());
    }
    let rd = std::fs::read_dir(root).map_err(|e| format!("cannot read {}: {e}", root.display()))?;
    let others: Vec<String> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != "lost+found")
        .collect();
    if others.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{} is not empty ({} entries); use --force to install into it anyway",
            root.display(),
            others.len()
        ))
    }
}

/// The directories the packages' scripts expect to find before the first package is installed.
const SKELETON: [&str; 8] = [
    "dev",
    "proc",
    "sys",
    "run",
    "tmp",
    "etc/yum.repos.d",
    "var/lib/rpm",
    "var/cache",
];

fn make_skeleton(root: &Path) -> Result<(), String> {
    for d in SKELETON {
        std::fs::create_dir_all(root.join(d))
            .map_err(|e| format!("cannot create {}/{d}: {e}", root.display()))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(root.join("tmp"), std::fs::Permissions::from_mode(0o1777));
    }
    Ok(())
}

/// The `.repo` files to use: the named files, or every `*.repo` of the directory.
fn repo_files(opts: &Options) -> Result<Vec<PathBuf>, String> {
    if !opts.repo_files.is_empty() {
        return Ok(opts.repo_files.iter().map(PathBuf::from).collect());
    }
    let dir = opts
        .repo_dir
        .clone()
        .unwrap_or_else(|| "/etc/yum.repos.d".to_string());
    let rd = std::fs::read_dir(&dir)
        .map_err(|e| format!("cannot read the repository directory {dir}: {e}"))?;
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map_or(false, |x| x == "repo"))
        .collect();
    files.sort();
    if files.is_empty() {
        return Err(format!(
            "no .repo files in {dir}. Use --repo-dir or --repo-file"
        ));
    }
    Ok(files)
}

/// Paths named by `gpgkey=file:///...` lines (whitespace or comma separated).
fn gpg_key_paths(repo_text: &str) -> Vec<String> {
    let mut out = BTreeSet::new();
    for line in repo_text.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("gpgkey") {
            let v = v.trim_start().strip_prefix('=').unwrap_or("");
            for item in v.split(|c: char| c.is_whitespace() || c == ',') {
                if let Some(p) = item.strip_prefix("file://") {
                    if p.starts_with('/') {
                        out.insert(p.to_string());
                    }
                }
            }
        }
    }
    out.into_iter().collect()
}

/// The directory spk reads `.repo` files from: the user's directory, or a private one holding the named files.
fn spk_repo_dir(opts: &Options, files: &[PathBuf], scratch: &Path) -> Result<PathBuf, String> {
    if opts.repo_files.is_empty() {
        return Ok(PathBuf::from(
            opts.repo_dir
                .clone()
                .unwrap_or_else(|| "/etc/yum.repos.d".to_string()),
        ));
    }
    let dir = scratch.join("repos.d");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for f in files {
        let name = f
            .file_name()
            .ok_or(format!("bad .repo path {}", f.display()))?;
        std::fs::copy(f, dir.join(name))
            .map_err(|e| format!("cannot read {}: {e}", f.display()))?;
    }
    Ok(dir)
}

/// The spk command line for the install.
fn spk_args(opts: &Options) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    if opts.json {
        a.push("--json".into());
    }
    a.push(if opts.dry_run {
        "-n".into()
    } else {
        "-y".into()
    });
    if let Some(r) = &opts.only_repo {
        a.push(format!("--only-repo={r}"));
    }
    for e in &opts.enable {
        a.push(format!("--enablerepo={e}"));
    }
    for d in &opts.disable {
        a.push(format!("--disablerepo={d}"));
    }
    a.push("install".into());
    a.extend(opts.packages.iter().cloned());
    a
}

fn emit(opts: &Options, event: &str, extra: &str) {
    if opts.json {
        println!("{{\"event\":\"strap\",\"phase\":\"{event}\"{extra}}}");
    } else {
        match event {
            "prepare" => println!("smechstrap: preparing {}", extra_root(extra)),
            "install" => println!("smechstrap: installing {} package(s)", extra_count(extra)),
            "finish" => println!("smechstrap: finishing"),
            "done" => println!("smechstrap: done"),
            _ => {}
        }
    }
}

fn extra_root(extra: &str) -> String {
    extra
        .split("\"root\":\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap_or("")
        .to_string()
}

fn extra_count(extra: &str) -> String {
    extra
        .split("\"packages\":")
        .nth(1)
        .map(|s| s.trim_end_matches('}').to_string())
        .unwrap_or_default()
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn is_root() -> bool {
    extern "C" {
        fn geteuid() -> u32;
    }
    unsafe { geteuid() == 0 }
}

/// Run spk, with /proc, /sys and /dev of the host mounted into the root for the package scripts. The mounts
/// are made in a private mount namespace (`unshare -m`), so they vanish with the process and cannot leak.
fn run_spk(opts: &Options, root: &Path, repo_dir: &Path, spk: &str) -> Result<i32, String> {
    let args = spk_args(opts);
    let mut cmd;
    if opts.no_mounts || opts.dry_run || !is_root() {
        cmd = Command::new(spk);
        cmd.args(&args);
    } else {
        cmd = Command::new("unshare");
        cmd.args(["--mount", "--propagation", "private", "--", "sh", "-c"]);
        cmd.arg("r=$1; shift; for d in proc sys dev; do mount --rbind \"/$d\" \"$r/$d\" || echo \"smechstrap: warning: cannot mount /$d in the root; package scripts may fail\" >&2; done; exec \"$@\"");
        cmd.arg("smechstrap").arg(root).arg(spk).args(&args);
    }
    cmd.env("SPK_ROOT", root).env("SPK_REPO_DIR", repo_dir);
    // (the mount loop above warns and goes on when a mount fails; the install then runs without it)
    let status = cmd
        .status()
        .map_err(|e| format!("cannot run spk ({spk}): {e}"))?;
    Ok(status.code().unwrap_or(1))
}

/// Leave the repositories in the new system: the .repo files, and the key files they name.
fn copy_repos(root: &Path, files: &[PathBuf], target: &str) -> Result<(), String> {
    let dest = root.join(target.trim_start_matches('/'));
    std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    for f in files {
        let name = f.file_name().ok_or("bad .repo path")?;
        std::fs::copy(f, dest.join(name))
            .map_err(|e| format!("cannot copy {}: {e}", f.display()))?;
        let text = std::fs::read_to_string(f).unwrap_or_default();
        for key in gpg_key_paths(&text) {
            let target = root.join(key.trim_start_matches('/'));
            if target.exists() || !Path::new(&key).exists() {
                continue;
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::copy(&key, &target).map_err(|e| format!("cannot copy the key {key}: {e}"))?;
        }
    }
    Ok(())
}

/// A name server for the first boot when the installed system did not bring a resolv.conf.
fn copy_resolv_conf(root: &Path) {
    let target = root.join("etc/resolv.conf");
    if target.exists() || target.symlink_metadata().is_ok() {
        return;
    }
    let _ = std::fs::copy("/etc/resolv.conf", target);
}

fn run(opts: Options) -> Result<i32, String> {
    let root = PathBuf::from(&opts.root);
    check_root(&root, opts.force)?;
    let mut opts = opts;
    let scratch = std::env::temp_dir().join(format!("smechstrap-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).map_err(|e| e.to_string())?;
    let files = match opts.snapshot.clone() {
        Some(label) => {
            // nothing is assumed about the distribution: the URL and the key must be given
            let key = opts
                .snapshot_key
                .clone()
                .or_else(|| std::env::var("SMECHSTRAP_SNAPSHOT_KEY").ok());
            let base = opts
                .snapshot_url
                .clone()
                .or_else(|| std::env::var("SMECHSTRAP_SNAPSHOT_URL").ok());
            let (Some(key), Some(base)) = (key, base) else {
                let _ = std::fs::remove_dir_all(&scratch);
                return Err("--snapshot needs --snapshot-url and --snapshot-key (or $SMECHSTRAP_SNAPSHOT_URL and $SMECHSTRAP_SNAPSHOT_KEY)".to_string());
            };
            if !Path::new(&key).is_file() {
                let _ = std::fs::remove_dir_all(&scratch);
                return Err(format!("the snapshot key {key} does not exist"));
            }
            let id = opts.only_repo.clone().unwrap_or_else(|| "snapshot".to_string());
            let file = scratch.join("snapshot.repo");
            std::fs::write(&file, snapshot_repo(&id, &base, &label, &key))
                .map_err(|e| e.to_string())?;
            opts.repo_files = vec![file.to_string_lossy().into_owned()];
            vec![file]
        }
        None if !opts.repos.is_empty() => {
            if let Some(k) = &opts.repo_key {
                if !Path::new(k).is_file() {
                    let _ = std::fs::remove_dir_all(&scratch);
                    return Err(format!("the repository key {k} does not exist"));
                }
            } else if !opts.json {
                eprintln!("smechstrap: warning: --repo without --repo-key: the packages are not signature-checked");
            }
            let file = scratch.join("inline.repo");
            std::fs::write(&file, inline_repo_file(&opts.repos, opts.repo_key.as_deref()))
                .map_err(|e| e.to_string())?;
            opts.repo_files = vec![file.to_string_lossy().into_owned()];
            vec![file]
        }
        None => match repo_files(&opts) {
            Ok(f) => f,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&scratch);
                return Err(e);
            }
        },
    };
    let spk = opts
        .spk
        .clone()
        .or_else(|| std::env::var("SMECHSTRAP_SPK").ok())
        .unwrap_or_else(|| "spk".to_string());
    let result = (|| -> Result<i32, String> {
        let repo_dir = spk_repo_dir(&opts, &files, &scratch)?;
        if !opts.dry_run && !is_root() {
            return Err(
                "smechstrap needs root: rpm installs into the root with chroot (use sudo)"
                    .to_string(),
            );
        }
        let root_abs = if root.exists() {
            root.canonicalize().map_err(|e| e.to_string())?
        } else {
            std::path::absolute(&root).map_err(|e| e.to_string())?
        };
        emit(
            &opts,
            "prepare",
            &format!(",\"root\":{}", json_str(&root_abs.to_string_lossy())),
        );
        if !opts.dry_run {
            if !opts.no_skeleton {
                make_skeleton(&root_abs)?;
            }
            // an empty RPM database, so the first solve sees a system with nothing installed
            let _ = Command::new("rpm")
                .arg("--root")
                .arg(&root_abs)
                .arg("--initdb")
                .status();
        } else if !root_abs.exists() {
            // spk wants a root to read the (empty) database from
            std::fs::create_dir_all(scratch.join("dryroot")).map_err(|e| e.to_string())?;
        }
        let spk_root = if opts.dry_run && !root_abs.exists() {
            scratch.join("dryroot")
        } else {
            root_abs.clone()
        };
        emit(
            &opts,
            "install",
            &format!(",\"packages\":{}", opts.packages.len()),
        );
        let code = run_spk(&opts, &spk_root, &repo_dir, &spk)?;
        if code != 0 {
            return Ok(code);
        }
        if !opts.dry_run {
            emit(&opts, "finish", "");
            if !opts.no_copy_repos {
                let target = opts.repo_target.as_deref().unwrap_or("etc/yum.repos.d");
                copy_repos(&root_abs, &files, target)?;
            }
            copy_resolv_conf(&root_abs);
        }
        emit(&opts, "done", "");
        Ok(0)
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        usage();
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--version") {
        println!("smechstrap {VERSION}");
        return ExitCode::SUCCESS;
    }
    let json = args.iter().any(|a| a == "--json");
    // options from the config file come first, so the command line overrides them
    let result = load_config(&args)
        .map(|mut c| {
            c.extend(args.iter().cloned());
            c
        })
        .and_then(|all| parse_args(&all))
        .and_then(run);
    match result {
        Ok(0) => ExitCode::SUCCESS,
        Ok(code) => {
            if json {
                println!("{{\"event\":\"strap\",\"phase\":\"failed\",\"code\":{code}}}");
            }
            eprintln!("smechstrap: spk failed (exit {code}); the root is left as it is");
            ExitCode::from(code.clamp(1, 255) as u8)
        }
        Err(e) => {
            if json {
                println!("{{\"event\":\"error\",\"message\":{}}}", json_str(&e));
            }
            eprintln!("smechstrap: {e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parses_root_and_packages() {
        let o = parse_args(&args("/mnt/sys kate plasma-nm --only-repo=snappy -n")).unwrap();
        assert_eq!(o.root, "/mnt/sys");
        assert_eq!(o.packages, vec!["kate", "plasma-nm"]);
        assert_eq!(o.only_repo.as_deref(), Some("snappy"));
        assert!(o.dry_run);
    }

    #[test]
    fn options_may_come_before_the_root() {
        let o = parse_args(&args("--json --enablerepo rolling-testing /mnt kate")).unwrap();
        assert_eq!(o.root, "/mnt");
        assert_eq!(o.enable, vec!["rolling-testing"]);
        assert!(o.json);
    }

    #[test]
    fn no_packages_or_no_root_is_an_error() {
        assert!(parse_args(&args("/mnt")).is_err());
        assert!(parse_args(&args("")).is_err());
        assert!(parse_args(&args("--force")).is_err());
    }

    #[test]
    fn unknown_option_is_an_error() {
        assert!(parse_args(&args("--nope /mnt kate"))
            .unwrap_err()
            .contains("unknown option"));
    }

    #[test]
    fn a_missing_value_is_an_error() {
        assert!(parse_args(&args("/mnt kate --only-repo")).is_err());
    }

    #[test]
    fn repo_dir_and_repo_file_exclude_each_other() {
        assert!(parse_args(&args("--repo-dir /a --repo-file /b.repo /mnt kate")).is_err());
    }

    #[test]
    fn list_files_drop_comments_and_blank_lines() {
        let l = parse_list("# base\nbash\n\ncoreutils  # the GNU ones\nfoo bar\n   \n");
        assert_eq!(l, vec!["bash", "coreutils", "foo", "bar"]);
    }

    #[test]
    fn at_file_expands_in_place() {
        let dir = std::env::temp_dir().join(format!("smechstrap-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("pk.list");
        std::fs::write(&f, "a\nb\n").unwrap();
        let o = parse_args(&[
            "/mnt".into(),
            "first".into(),
            format!("@{}", f.display()),
            "last".into(),
        ])
        .unwrap();
        assert_eq!(o.packages, vec!["first", "a", "b", "last"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn spk_gets_the_right_arguments() {
        let o = parse_args(&args(
            "--json --only-repo snappy --disablerepo * /mnt kate bash",
        ))
        .unwrap();
        assert_eq!(
            spk_args(&o),
            vec![
                "--json",
                "-y",
                "--only-repo=snappy",
                "--disablerepo=*",
                "install",
                "kate",
                "bash"
            ]
        );
        let o = parse_args(&args("-n /mnt kate")).unwrap();
        assert_eq!(spk_args(&o), vec!["-n", "install", "kate"]);
    }

    #[test]
    fn root_checks() {
        let dir = std::env::temp_dir().join(format!("smechstrap-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(check_root(&dir, false).is_ok(), "an absent root is fine");
        std::fs::create_dir_all(dir.join("lost+found")).unwrap();
        assert!(check_root(&dir, false).is_ok(), "lost+found does not count");
        std::fs::write(dir.join("x"), "").unwrap();
        assert!(check_root(&dir, false).unwrap_err().contains("not empty"));
        assert!(check_root(&dir, true).is_ok(), "--force allows it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn skeleton_is_created() {
        let dir = std::env::temp_dir().join(format!("smechstrap-skel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        make_skeleton(&dir).unwrap();
        for d in SKELETON {
            assert!(dir.join(d).is_dir(), "{d}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gpg_key_paths_are_found() {
        let t = "[a]\ngpgkey=file:///etc/pki/rpm-gpg/KEY-1\n[b]\ngpgkey = file:///x/k2 https://example.invalid/k3, file:///x/k4\n# gpgkey=file:///no\n";
        assert_eq!(
            gpg_key_paths(t),
            vec!["/etc/pki/rpm-gpg/KEY-1", "/x/k2", "/x/k4"]
        );
    }

    #[test]
    fn snapshot_labels_are_plain_names() {
        assert!(valid_snapshot_label("20261219"));
        assert!(valid_snapshot_label("2026-12-19"));
        assert!(valid_snapshot_label("stable.1_a"));
        assert!(!valid_snapshot_label("../../etc"));
        assert!(!valid_snapshot_label("a/b"));
        assert!(!valid_snapshot_label(".hidden"));
        assert!(!valid_snapshot_label("-x"));
        assert!(!valid_snapshot_label(""));
        assert!(!valid_snapshot_label(&"a".repeat(65)));
    }

    #[test]
    fn snapshot_selects_its_own_repository_alone() {
        let o = parse_args(&args("--snapshot 20261219 /mnt kate")).unwrap();
        assert_eq!(o.only_repo.as_deref(), Some("snapshot"));
        assert!(spk_args(&o).contains(&"--only-repo=snapshot".to_string()));
        let o = parse_args(&args("--snapshot 20261219 --snapshot-id snap /mnt kate")).unwrap();
        assert_eq!(o.only_repo.as_deref(), Some("snap"));
        assert!(parse_args(&args("--snapshot ../x /mnt kate")).is_err());
        assert!(parse_args(&args("--snapshot 20261219 --repo-dir /x /mnt kate")).is_err());
        assert!(parse_args(&args("--snapshot 20261219 --repo a=http://x /mnt kate")).is_err());
        assert!(parse_args(&args("--snapshot 20261219 --only-repo rolling /mnt kate")).is_err());
        assert!(parse_args(&args("--snapshot-url http://x /mnt kate")).is_err());
    }

    #[test]
    fn the_snapshot_repo_file_is_signed_and_named() {
        let t = snapshot_repo("snap", "https://example.invalid/s/", "20261219", "/k.asc");
        assert!(t.starts_with("[snap]\n"));
        assert!(t.contains("baseurl=https://example.invalid/s/20261219/$basearch\n"));
        assert!(t.contains("gpgcheck=1\nrepo_gpgcheck=1\n"));
        assert!(t.contains("gpgkey=file:///k.asc\n"));
        assert_eq!(gpg_key_paths(&t), vec!["/k.asc"]);
    }

    #[test]
    fn inline_repos() {
        assert_eq!(
            parse_inline_repo("main=https://example.invalid/r/$basearch").unwrap(),
            ("main".to_string(), "https://example.invalid/r/$basearch".to_string())
        );
        assert!(parse_inline_repo("noequals").is_err());
        assert!(parse_inline_repo("bad id=http://x").is_err());
        assert!(parse_inline_repo("a=").is_err());
        assert!(parse_inline_repo("a=http://x y").is_err());
        let o = parse_args(&args("--repo a=http://x/a --repo=b=http://x/b --repo-key /k /mnt kate")).unwrap();
        assert_eq!(o.repos.len(), 2);
        assert!(parse_args(&args("--repo a=http://x --repo-dir /d /mnt kate")).is_err());
        assert!(parse_args(&args("--repo-key /k /mnt kate")).is_err());
        let t = inline_repo_file(&o.repos, Some("/k"));
        assert!(t.contains("[a]\nname=a\nbaseurl=http://x/a\nenabled=1\ngpgcheck=1\ngpgkey=file:///k\n"));
        let t = inline_repo_file(&o.repos, None);
        assert!(t.contains("gpgcheck=0\n") && !t.contains("gpgkey"));
    }

    #[test]
    fn config_files_become_options() {
        let a = config_to_args("# a config\njson\nrepo-target = etc/dnf.repos\nrepo=main=http://x/m  # inline\n\nsnapshot-id snap\n").unwrap();
        assert_eq!(
            a,
            vec!["--json", "--repo-target=etc/dnf.repos", "--repo=main=http://x/m", "--snapshot-id=snap"]
        );
        assert!(config_to_args("--json").is_err());
        assert!(config_to_args("Bad = 1").is_err());
        assert!(config_to_args("config = /x").is_err());
        // config options first, command line after: the command line wins for single values
        let mut all = config_to_args("only-repo = a").unwrap();
        all.extend(args("--only-repo b /mnt kate"));
        assert_eq!(parse_args(&all).unwrap().only_repo.as_deref(), Some("b"));
    }

    #[test]
    fn new_flags() {
        let o = parse_args(&args("--no-skeleton --repo-target etc/x.d /mnt kate")).unwrap();
        assert!(o.no_skeleton);
        assert_eq!(o.repo_target.as_deref(), Some("etc/x.d"));
        let o = parse_args(&args("--config /nonexistent /mnt kate")).unwrap();
        assert_eq!(o.root, "/mnt");
    }

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(json_str("a\"b\\c\nd"), "\"a\\\"b\\\\c\\nd\"");
    }
}
