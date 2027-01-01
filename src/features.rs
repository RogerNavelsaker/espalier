use super::*;
use rhizome::verify::{Receipt, VerifyReport};
use std::{
    collections::BTreeSet,
    process::Command,
    time::{Duration, Instant},
};

#[derive(Debug)]
pub(crate) enum VerifyError {
    Usage(String),
    NotFound(String),
    Conflict(String),
    CommandFailed(String),
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = match self {
            Self::Usage(message)
            | Self::NotFound(message)
            | Self::Conflict(message)
            | Self::CommandFailed(message) => message,
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for VerifyError {}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, ValueEnum, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Role {
    Tracks,
    Informs,
    Handoff,
    Delivers,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct Attachment {
    kind: String,
    id: String,
    target: String,
    role: Role,
}

fn records<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Vec<T>> {
    match fs::read_to_string(path) {
        Ok(data) => data
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).map_err(Into::into))
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}
fn save<T: Serialize>(path: &Path, values: &[T]) -> Result<()> {
    let mut data = String::new();
    for value in values {
        data.push_str(&serde_json::to_string(value)?);
        data.push('\n');
    }
    jsonl::atomic_write(path, data.as_bytes())?;
    Ok(())
}
fn ensure_tracked(store: &Store, name: &str) -> Result<()> {
    let path = store.dir().join(".gitignore");
    let mut contents = fs::read_to_string(&path)?;
    let entry = format!("!{name}");
    if !contents.lines().any(|line| line == entry) {
        if !contents.ends_with('\n') {
            contents.push('\n');
        }
        contents.push_str(&entry);
        contents.push('\n');
        jsonl::atomic_write(path, contents.as_bytes())?;
    }
    Ok(())
}
fn resolve(store: &Store, id: &str) -> Result<Kind> {
    validate_id(id)?;
    // Check metadata for existence before reading bodies so corruption is not mistaken for absence.
    let contains = |kind| -> Result<bool> {
        let values: Vec<serde_json::Value> = records(&store.path(kind, ""))?;
        Ok(values.iter().any(|v| v["id"] == id))
    };
    match (contains(Kind::Spec)?, contains(Kind::Plan)?) {
        (true, false) => {
            store.read_spec(id)?;
            Ok(Kind::Spec)
        }
        (false, true) => {
            store.read_plan(id)?;
            Ok(Kind::Plan)
        }
        (true, true) => bail!("ambiguous artifact id '{id}'"),
        _ => bail!("artifact '{id}' not found"),
    }
}
fn spec_for(store: &Store, kind: Kind, id: &str) -> Result<Option<Spec>> {
    match kind {
        Kind::Spec => Ok(Some(store.read_spec(id)?)),
        Kind::Plan => store
            .read_plan(id)?
            .spec
            .map(|id| store.read_spec(&id))
            .transpose(),
    }
}
pub(crate) fn has_commands(store: &Store, kind: Kind, id: &str) -> Result<bool> {
    Ok(!commands(store, kind, id)?.is_empty())
}
fn commands(store: &Store, kind: Kind, id: &str) -> Result<Vec<String>> {
    let mut commands = Vec::new();
    if let Some(spec) = spec_for(store, kind, id)? {
        for entry in spec.acceptance {
            if let Some(command) = entry.strip_prefix("cmd:") {
                let command = command.trim();
                if command.is_empty() {
                    bail!("empty machine-checkable acceptance command");
                }
                commands.push(command.to_owned());
            }
        }
    }
    Ok(commands)
}

fn clean_artifact(mut v: serde_json::Value) -> serde_json::Value {
    if let Some(obj) = v.as_object_mut() {
        for key in [
            "status",
            "createdAt",
            "updatedAt",
            "completedAt",
            "completionSummary",
            "blockReason",
        ] {
            obj.remove(key);
        }
    }
    v
}
fn collect_files(root: &Path, dir: &Path, paths: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let rel = path.strip_prefix(root)?;
        if rel.components().next().is_some_and(|c| {
            matches!(
                c.as_os_str().to_str(),
                Some(".git" | ".espalier" | "target")
            )
        }) {
            continue;
        }
        let ty = entry.file_type()?;
        if ty.is_dir() {
            collect_files(root, &path, paths)?;
        } else if ty.is_file() || ty.is_symlink() {
            paths.push(rel.to_owned());
        }
    }
    Ok(())
}
#[cfg(unix)]
fn git_path(bytes: &[u8]) -> Result<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
}
#[cfg(not(unix))]
fn git_path(bytes: &[u8]) -> Result<PathBuf> {
    Ok(PathBuf::from(std::str::from_utf8(bytes)?))
}
fn hash_part(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    hasher.update(&(bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}
fn snapshot(store: &Store, kind: Kind, id: &str) -> Result<(String, Option<String>)> {
    let git = Command::new("git")
        .args([
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ])
        .current_dir(&store.root)
        .output();
    let mut paths = Vec::new();
    if let Ok(output) = git
        && output.status.success()
    {
        for p in output.stdout.split(|b| *b == 0).filter(|p| !p.is_empty()) {
            let path = git_path(p)?;
            if !path.starts_with(".espalier") {
                paths.push(path);
            }
        }
    } else {
        collect_files(&store.root, &store.root, &mut paths)?;
    }
    paths.sort();
    paths.dedup();
    let mut hasher = blake3::Hasher::new();
    for path in paths {
        let full = store.root.join(&path);
        hash_part(&mut hasher, path.as_os_str().as_encoded_bytes());
        match fs::symlink_metadata(&full) {
            Ok(meta) if meta.file_type().is_symlink() => {
                hasher.update(b"link");
                hash_part(
                    &mut hasher,
                    fs::read_link(full)?.as_os_str().as_encoded_bytes(),
                );
            }
            Ok(meta) if meta.is_file() => {
                hasher.update(b"file");
                hash_part(&mut hasher, &fs::read(full)?);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    hasher.update(&meta.permissions().mode().to_le_bytes());
                }
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                hasher.update(b"deleted");
            }
            Err(e) => return Err(e.into()),
        }
    }
    let artifact = match kind {
        Kind::Spec => serde_json::to_value(store.read_spec(id)?)?,
        Kind::Plan => serde_json::to_value(store.read_plan(id)?)?,
    };
    hasher.update(serde_json::to_string(&clean_artifact(artifact))?.as_bytes());
    if matches!(kind, Kind::Plan)
        && let Some(spec) = spec_for(store, kind, id)?
    {
        hasher.update(
            serde_json::to_string(&clean_artifact(serde_json::to_value(spec)?))?.as_bytes(),
        );
    }
    let commit = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&store.root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
    if let Some(ref commit) = commit {
        hasher.update(commit.as_bytes());
    }
    Ok((hasher.finalize().to_hex().to_string(), commit))
}
fn status(receipt: Option<&Receipt>, hash: &str) -> &'static str {
    match receipt {
        None => "not_run",
        Some(r) if r.content_hash != hash || r.status == "stale" => "stale",
        Some(r) if r.status == "pass" => "pass",
        Some(_) => "fail",
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VerifyMode {
    V1Ungated,
    V1Gated,
    V2Gated,
}

pub(crate) struct VerifyOptions {
    pub spec_root: Option<PathBuf>,
    pub policy_ref: Option<String>,
    pub require_commit: Option<String>,
    pub allow_dirty: bool,
    pub timeout: Option<u64>,
    pub cargo_vendor_dir: Option<PathBuf>,
}

#[derive(Clone)]
struct TicketPolicy {
    schema: u64,
    cwd: PathBuf,
    allow: Vec<Vec<String>>,
    bind_commit: bool,
}

#[derive(Clone)]
struct ValidatedCommand {
    text: String,
    argv: Option<Vec<String>>,
    allowed_by: Option<Vec<String>>,
}

#[derive(Clone)]
struct ValidatedPolicy {
    id: String,
    mode: VerifyMode,
    kind: Kind,
    policy_root: PathBuf,
    target_root: PathBuf,
    policy_ref: String,
    policy_commit: String,
    target_commit: String,
    commit_binding_required: bool,
    allow_dirty: bool,
    target_dirty: bool,
    timeout: Duration,
    ticket: Option<TicketPolicy>,
    cwd: PathBuf,
    cargo_vendor_dir: Option<PathBuf>,
    commands: Vec<ValidatedCommand>,
}

impl ValidatedPolicy {
    fn is_consistent(&self) -> bool {
        !self.policy_commit.is_empty()
            && !self.target_commit.is_empty()
            && self.cwd.is_absolute()
            && self.policy_root.is_absolute()
            && self.target_root.is_absolute()
            && !self.timeout.is_zero()
            && !self.policy_ref.is_empty()
            && self
                .cargo_vendor_dir
                .as_ref()
                .is_none_or(|path| path.is_absolute())
            && (self.allow_dirty || !self.target_dirty)
            && match (&self.mode, &self.ticket) {
                (VerifyMode::V2Gated, Some(ticket)) => {
                    ticket.schema == 2
                        && !ticket.cwd.as_os_str().is_empty()
                        && !ticket.allow.is_empty()
                        && self.commit_binding_required == ticket.bind_commit
                        && self.commands.iter().all(|command| {
                            command.argv.as_ref().is_some_and(|argv| {
                                command.allowed_by.as_ref().is_some_and(|prefix| {
                                    argv.starts_with(prefix) && ticket.allow.contains(prefix)
                                })
                            })
                        })
                }
                (VerifyMode::V1Gated, None) => {
                    self.commit_binding_required
                        && self
                            .commands
                            .iter()
                            .all(|command| command.argv.is_none() && command.allowed_by.is_none())
                }
                _ => false,
            }
            && self.commands.iter().all(|command| !command.text.is_empty())
            && self.commands.iter().enumerate().all(|(index, command)| {
                self.commands[..index]
                    .iter()
                    .all(|previous| previous.text != command.text)
            })
            && matches!(self.kind, Kind::Spec | Kind::Plan)
    }
}

fn verify_git(
    root: &Path,
    args: &[&str],
) -> std::result::Result<std::process::Output, VerifyError> {
    let mut command = Command::new("git");
    command
        .env_clear()
        .env(
            "PATH",
            std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into()),
        )
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env(
            "GIT_ATTR_SOURCE",
            "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
        )
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.untrackedCache=false",
            "-c",
            "core.attributesFile=/dev/null",
            "-c",
            "core.excludesFile=/dev/null",
            "-c",
            "core.fileMode=true",
            "-c",
            "core.sparseCheckout=false",
            "-c",
            "core.autocrlf=false",
            "-c",
            "core.ignoreCase=false",
            "-C",
        ])
        .arg(root)
        .arg("-c")
        .arg(format!("core.worktree={}", root.display()))
        .args(args);
    command.output().map_err(|error| {
        VerifyError::CommandFailed(format!("running git in {}: {error}", root.display()))
    })
}

fn git_text(root: &Path, args: &[&str]) -> std::result::Result<String, VerifyError> {
    let output = verify_git(root, args)?;
    if !output.status.success() {
        return Err(VerifyError::Conflict(format!(
            "git {} failed in {}: {}",
            args.join(" "),
            root.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    String::from_utf8(output.stdout)
        .map(|value| value.trim().to_owned())
        .map_err(|error| VerifyError::CommandFailed(format!("git output was not UTF-8: {error}")))
}

fn git_common_dir(root: &Path) -> std::result::Result<PathBuf, VerifyError> {
    let value = git_text(root, &["rev-parse", "--git-common-dir"])?;
    let path = PathBuf::from(value);
    let path = if path.is_absolute() {
        path
    } else {
        root.join(path)
    };
    fs::canonicalize(&path).map_err(|error| {
        VerifyError::CommandFailed(format!("canonicalizing git common directory: {error}"))
    })
}

fn worktree_dirty(root: &Path) -> std::result::Result<Vec<String>, VerifyError> {
    let tracked = verify_git(root, &["ls-files", "-v"])?;
    if !tracked.status.success() {
        return Err(VerifyError::CommandFailed(format!(
            "git ls-files -v failed: {}",
            String::from_utf8_lossy(&tracked.stderr).trim()
        )));
    }
    if String::from_utf8_lossy(&tracked.stdout)
        .lines()
        .any(|line| !line.starts_with("H "))
    {
        return Err(VerifyError::Conflict(
            "git index contains skip-worktree or assume-unchanged entries".into(),
        ));
    }
    let output = git_text(
        root,
        &[
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignored=matching",
        ],
    )?;
    let ignored_store_files = [
        ".seeds/lock",
        ".mulch/.lock",
        ".truffle/write.lock",
        ".mycelium/index.lock",
        ".canopy/write.lock",
        ".scion/.lock",
        ".espalier/locks/.lock",
        ".seeds/index.db",
        ".seeds/index.db-wal",
        ".seeds/index.db-shm",
        ".seeds/index.db.lock",
        ".mulch/index.db",
        ".mulch/index.db-wal",
        ".mulch/index.db-shm",
        ".mulch/index.db.lock",
        ".truffle/index.db",
        ".truffle/index.db-wal",
        ".truffle/index.db-shm",
        ".truffle/index.db.lock",
        ".mycelium/index.db",
        ".mycelium/index.db-wal",
        ".mycelium/index.db-shm",
        ".mycelium/index.db.lock",
        ".canopy/index.db",
        ".canopy/index.db-wal",
        ".canopy/index.db-shm",
        ".canopy/index.db.lock",
        ".espalier/index.db",
        ".espalier/index.db-wal",
        ".espalier/index.db-shm",
        ".espalier/index.db.lock",
        ".scion/index.db",
        ".scion/index.db-wal",
        ".scion/index.db-shm",
        ".scion/index.db.lock",
        ".seeds/index.db.source.jsonl",
    ];
    Ok(output
        .lines()
        .filter(|line| {
            let path = line.get(3..).unwrap_or_default();
            let status = line.get(..2).unwrap_or_default();
            if status != "??" && status != "!!" {
                return path != ".espalier/receipts.jsonl";
            }
            if path == ".espalier" || path.starts_with(".espalier/") {
                return false;
            }
            !(status == "!!" && ignored_store_files.contains(&path))
        })
        .map(str::to_owned)
        .collect())
}

fn preflight_git_hygiene(root: &Path) -> std::result::Result<(), VerifyError> {
    let dot_git = root.join(".git");
    let dot_git_metadata = fs::symlink_metadata(&dot_git).map_err(|error| {
        VerifyError::Conflict(format!(
            "cannot safely inspect repository metadata: {error}"
        ))
    })?;
    if dot_git_metadata.file_type().is_symlink() {
        return Err(VerifyError::Conflict(
            "unsafe symlinked .git metadata".into(),
        ));
    }
    let git_dir = if dot_git_metadata.is_dir() {
        dot_git
    } else {
        let pointer = fs::read_to_string(&dot_git).map_err(|error| {
            VerifyError::Conflict(format!(
                "cannot safely inspect repository metadata: {error}"
            ))
        })?;
        let value = pointer
            .strip_prefix("gitdir: ")
            .ok_or_else(|| {
                VerifyError::Conflict(
                    "unsupported .git indirection; repository hygiene unknown".into(),
                )
            })?
            .trim();
        let path = PathBuf::from(value);
        if path.is_absolute() {
            path
        } else {
            root.join(path)
        }
    };
    let git_dir = fs::canonicalize(&git_dir).map_err(|error| {
        VerifyError::Conflict(format!("cannot safely inspect git directory: {error}"))
    })?;
    let common_dir = match fs::read_to_string(git_dir.join("commondir")) {
        Ok(value) => {
            let path = PathBuf::from(value.trim());
            if path.is_absolute() {
                path
            } else {
                git_dir.join(path)
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => git_dir.clone(),
        Err(error) => {
            return Err(VerifyError::Conflict(format!(
                "cannot safely inspect git common directory: {error}"
            )));
        }
    };
    let common_dir = fs::canonicalize(common_dir).map_err(|error| {
        VerifyError::Conflict(format!(
            "cannot safely inspect git common directory: {error}"
        ))
    })?;
    let info_dir = common_dir.join("info");
    match fs::symlink_metadata(&info_dir) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            return Err(VerifyError::Conflict("unsafe git info directory".into()));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(VerifyError::Conflict(format!(
                "cannot inspect git info directory: {error}"
            )));
        }
        _ => {}
    }
    for name in ["config", "info/attributes", "info/exclude"] {
        let path = common_dir.join(name);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(VerifyError::Conflict(format!(
                    "cannot inspect {name}: {error}"
                )));
            }
        };
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(VerifyError::Conflict(format!(
                "unsafe git metadata file {name}"
            )));
        }
        if name == "config" {
            let config_keys = inspect_git_config_keys(root, &path)?;
            if let Some(key) = config_keys
                .iter()
                .find(|key| prohibited_git_config_key(key))
            {
                return Err(VerifyError::Conflict(format!(
                    "unsafe git config key {key}; remove includes, filters, external commands, or repository overrides"
                )));
            }
        } else if fs::read_to_string(&path)
            .map_err(|error| VerifyError::Conflict(format!("cannot inspect {name}: {error}")))?
            .lines()
            .any(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        {
            return Err(VerifyError::Conflict(format!(
                "unsafe non-empty git metadata file {name}"
            )));
        }
    }
    Ok(())
}

fn inspect_git_config_keys(
    root: &Path,
    config_path: &Path,
) -> std::result::Result<Vec<String>, VerifyError> {
    let mut command = Command::new("git");
    command
        .env_clear()
        .env(
            "PATH",
            std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into()),
        )
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "config",
            "--no-includes",
            "--null",
            "--name-only",
            "--list",
            "--file",
        ])
        .arg(config_path);
    let output = command.output().map_err(|error| {
        VerifyError::CommandFailed(format!(
            "inspecting git config in {} failed: {error}",
            root.display()
        ))
    })?;
    if !output.status.success() {
        return Err(VerifyError::CommandFailed(format!(
            "invalid or unreadable git config in {}: {}",
            root.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|key| !key.is_empty())
        .map(|key| {
            std::str::from_utf8(key)
                .map(str::to_ascii_lowercase)
                .map_err(|error| {
                    VerifyError::CommandFailed(format!("git config key is not UTF-8: {error}"))
                })
        })
        .collect()
}

fn prohibited_git_config_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    key.starts_with("include.")
        || key.starts_with("includeif.")
        || key.starts_with("filter.")
        || [".textconv", ".external", ".command"]
            .iter()
            .any(|suffix| key.starts_with("diff.") && key.ends_with(suffix))
        || (key.starts_with("merge.") && key.ends_with(".driver"))
        || matches!(
            key.as_str(),
            "core.alternaterefscommand"
                | "core.sshcommand"
                | "core.gitproxy"
                | "extensions.worktreeconfig"
        )
        || (key.starts_with("url.") && key.ends_with(".insteadof"))
}

fn validate_cargo_argv(argv: &[String], context: &str) -> std::result::Result<(), VerifyError> {
    if argv.is_empty() || argv.iter().any(String::is_empty) {
        return Err(VerifyError::Usage(format!("empty argument in {context}")));
    }
    if argv[0].contains('/') || argv[0].contains('\\') {
        return Err(VerifyError::Usage(format!(
            "{context} executable must be a bare command name"
        )));
    }
    if argv[0] == "cargo" {
        if argv.len() < 2
            || !["test", "check", "clippy", "doc", "bench"].contains(&argv[1].as_str())
        {
            return Err(VerifyError::Usage(format!(
                "{context} cargo entry requires an approved explicit subcommand"
            )));
        }
        if argv[1].starts_with('+') {
            return Err(VerifyError::Usage(format!(
                "{context} cargo toolchain selectors are not allowed"
            )));
        }
        for arg in &argv[1..] {
            if arg.starts_with("-C")
                || arg.starts_with("-Z")
                || [
                    "--lockfile-path",
                    "--config",
                    "--manifest-path",
                    "--target-dir",
                    "--artifact-dir",
                    "--open",
                ]
                .iter()
                .any(|option| arg == option || arg.starts_with(&format!("{option}=")))
            {
                return Err(VerifyError::Usage(format!(
                    "{context} cargo option '{arg}' is not allowed"
                )));
            }
        }
    }
    Ok(())
}

fn parse_v2_command(command: &str) -> std::result::Result<Vec<String>, VerifyError> {
    let mut argv = Vec::new();
    let mut token = String::new();
    let mut quote = None;
    let mut started = false;
    for ch in command.chars() {
        if let Some(active) = quote {
            if ch == active {
                quote = None;
            } else if ch == '\\' {
                return Err(VerifyError::Usage(
                    "backslash escapes are not allowed in schema-2 commands".into(),
                ));
            } else {
                token.push(ch);
            }
            continue;
        }
        if ch == '\\' {
            return Err(VerifyError::Usage(
                "backslashes are not allowed in schema-2 commands".into(),
            ));
        }
        if ch == '\n' || ch == '\r' {
            return Err(VerifyError::Usage(
                "newlines are not allowed in schema-2 commands".into(),
            ));
        }
        if ch == '\'' || ch == '"' {
            quote = Some(ch);
            started = true;
            continue;
        }
        if ch.is_ascii_whitespace() {
            if started {
                if token.is_empty() {
                    return Err(VerifyError::Usage(
                        "empty arguments are not allowed in schema-2 commands".into(),
                    ));
                }
                argv.push(std::mem::take(&mut token));
                started = false;
            }
            continue;
        }
        if ";|&$`<>(){}*~#".contains(ch) {
            return Err(VerifyError::Usage(format!(
                "shell metacharacter '{ch}' is not allowed in schema-2 commands"
            )));
        }
        token.push(ch);
        started = true;
    }
    if quote.is_some() {
        return Err(VerifyError::Usage(
            "unclosed quote in schema-2 command".into(),
        ));
    }
    if started {
        if token.is_empty() {
            return Err(VerifyError::Usage(
                "empty arguments are not allowed in schema-2 commands".into(),
            ));
        }
        argv.push(token);
    }
    if argv.is_empty() {
        return Err(VerifyError::Usage(
            "empty schema-2 acceptance command".into(),
        ));
    }
    validate_cargo_argv(&argv, "command")?;
    Ok(argv)
}

fn validate_policy_cwd(target_root: &Path, cwd: &str) -> std::result::Result<PathBuf, VerifyError> {
    let relative = Path::new(cwd);
    if relative.is_absolute()
        || cwd.chars().any(char::is_control)
        || relative.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(VerifyError::Usage(
            "ticket cwd must be a relative path inside the target worktree".into(),
        ));
    }
    let mut path = target_root.to_path_buf();
    for component in relative.components() {
        if let std::path::Component::Normal(name) = component {
            path.push(name);
            let metadata = fs::symlink_metadata(&path).map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    VerifyError::NotFound(format!("ticket cwd '{}' does not exist", path.display()))
                } else {
                    VerifyError::CommandFailed(format!("checking ticket cwd: {error}"))
                }
            })?;
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(VerifyError::Usage(format!(
                    "ticket cwd component '{}' must be a real directory",
                    path.display()
                )));
            }
        }
    }
    let canonical = fs::canonicalize(&path).map_err(|error| {
        VerifyError::CommandFailed(format!("canonicalizing ticket cwd: {error}"))
    })?;
    if !canonical.starts_with(target_root) {
        return Err(VerifyError::Usage(
            "ticket cwd escapes the target worktree".into(),
        ));
    }
    let mut ancestor = canonical.as_path();
    loop {
        for name in [
            ".cargo/config",
            ".cargo/config.toml",
            "rust-toolchain",
            "rust-toolchain.toml",
        ] {
            if ancestor.join(name).exists() {
                return Err(VerifyError::Conflict(format!(
                    "gated target ancestor contains {name}"
                )));
            }
        }
        if ancestor == target_root {
            break;
        }
        ancestor = ancestor.parent().ok_or_else(|| {
            VerifyError::Usage("ticket cwd is outside the target worktree".into())
        })?;
    }
    Ok(canonical)
}

fn validate_vendor_dir(
    vendor: &Path,
    target_root: &Path,
    policy_root: &Path,
) -> std::result::Result<PathBuf, VerifyError> {
    if vendor.to_string_lossy().chars().any(char::is_control) {
        return Err(VerifyError::Usage(
            "--cargo-vendor-dir must not contain control characters".into(),
        ));
    }
    let absolute = if vendor.is_absolute() {
        vendor.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| VerifyError::Usage(format!("cannot resolve vendor path: {error}")))?
            .join(vendor)
    };
    if absolute
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(VerifyError::Usage(
            "--cargo-vendor-dir must not contain parent-directory components".into(),
        ));
    }
    let mut cursor = PathBuf::new();
    for component in absolute.components() {
        cursor.push(component.as_os_str());
        let metadata = fs::symlink_metadata(&cursor)
            .map_err(|error| VerifyError::Usage(format!("invalid --cargo-vendor-dir: {error}")))?;
        if metadata.file_type().is_symlink() {
            return Err(VerifyError::Usage(
                "--cargo-vendor-dir must not contain symlink components".into(),
            ));
        }
    }
    let canonical = fs::canonicalize(&absolute)
        .map_err(|error| VerifyError::Usage(format!("invalid --cargo-vendor-dir: {error}")))?;
    if !canonical.is_dir() {
        return Err(VerifyError::Usage(
            "--cargo-vendor-dir must name a directory".into(),
        ));
    }
    for root in [target_root, policy_root] {
        if canonical == root || canonical.starts_with(root) || root.starts_with(&canonical) {
            return Err(VerifyError::Usage(
                "--cargo-vendor-dir must be disjoint from target and policy repositories".into(),
            ));
        }
    }
    Ok(canonical)
}

fn approved_ticket_executable(name: &str) -> bool {
    ["cargo", "true", "false", "echo", "test"].contains(&name)
}

fn parse_ticket_policy(
    ticket: &serde_json::Value,
) -> std::result::Result<(String, Vec<Vec<String>>, bool), VerifyError> {
    let cwd = match ticket.get("cwd") {
        None => ".",
        Some(value) => value
            .as_str()
            .ok_or_else(|| VerifyError::Usage("ticket cwd must be a string".into()))?,
    };
    let raw_allow = ticket
        .get("allow")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| VerifyError::Usage("ticket allow must be an array".into()))?;
    if raw_allow.is_empty() {
        return Err(VerifyError::Usage("ticket allow must not be empty".into()));
    }
    let mut allow = Vec::with_capacity(raw_allow.len());
    for item in raw_allow {
        let values = item
            .as_array()
            .ok_or_else(|| VerifyError::Usage("ticket allow entries must be argv arrays".into()))?;
        let argv = values
            .iter()
            .map(|value| {
                value.as_str().map(str::to_owned).ok_or_else(|| {
                    VerifyError::Usage("ticket allow argv values must be strings".into())
                })
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        validate_cargo_argv(&argv, "ticket allow entry")?;
        if !approved_ticket_executable(&argv[0]) {
            return Err(VerifyError::Usage(format!(
                "ticket allow executable '{}' is not approved",
                argv[0]
            )));
        }
        allow.push(argv);
    }
    let bind_commit = match ticket.get("bind_commit") {
        None => true,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| VerifyError::Usage("ticket bind_commit must be boolean".into()))?,
    };
    Ok((cwd.to_owned(), allow, bind_commit))
}

fn validate_trusted_policy(
    target_store: &Store,
    id: &str,
    spec_root: &Path,
    policy_ref: &str,
    require_commit: Option<&str>,
    cargo_vendor_dir: Option<&Path>,
    allow_dirty: bool,
    timeout: Duration,
) -> std::result::Result<ValidatedPolicy, VerifyError> {
    if !cfg!(target_os = "linux") {
        return Err(VerifyError::Usage("linux-only gated verification".into()));
    }
    let target_root = fs::canonicalize(&target_store.root)
        .map_err(|error| VerifyError::Usage(format!("invalid target root: {error}")))?;
    let policy_root = fs::canonicalize(spec_root)
        .map_err(|error| VerifyError::Usage(format!("invalid --spec-root: {error}")))?;
    if policy_root == target_root
        || policy_root.starts_with(&target_root)
        || target_root.starts_with(&policy_root)
    {
        return Err(VerifyError::Usage(
            "--spec-root and target worktree must be separate, non-nested repositories".into(),
        ));
    }

    preflight_git_hygiene(&target_root)?;
    preflight_git_hygiene(&policy_root)?;

    let target_changes = worktree_dirty(&target_root)?;
    let target_dirty = !target_changes.is_empty();
    if target_dirty && !allow_dirty {
        return Err(VerifyError::Conflict(format!(
            "target worktree is not clean: {}",
            target_changes.join(", ")
        )));
    }

    let git_version = git_text(&policy_root, &["--version"])?;
    let version = git_version
        .split_whitespace()
        .nth(2)
        .and_then(|value| {
            value
                .split('.')
                .take(2)
                .map(str::parse::<u32>)
                .collect::<std::result::Result<Vec<_>, _>>()
                .ok()
        })
        .filter(|parts| parts.len() == 2)
        .ok_or_else(|| VerifyError::CommandFailed(format!("could not parse {git_version}")))?;
    if version[0] < 2 || (version[0] == 2 && version[1] < 40) {
        return Err(VerifyError::CommandFailed(
            "gated verification requires git 2.40 or newer".into(),
        ));
    }
    let target_git_root = git_text(&target_root, &["rev-parse", "--show-toplevel"])?;
    let policy_git_root = git_text(&policy_root, &["rev-parse", "--show-toplevel"])?;
    if fs::canonicalize(target_git_root).ok().as_deref() != Some(target_root.as_path())
        || fs::canonicalize(policy_git_root).ok().as_deref() != Some(policy_root.as_path())
    {
        return Err(VerifyError::Usage(
            "target and policy paths must be git worktree roots".into(),
        ));
    }
    if git_text(&policy_root, &["rev-parse", "--show-object-format"])? != "sha1"
        || git_text(&target_root, &["rev-parse", "--show-object-format"])? != "sha1"
    {
        return Err(VerifyError::Usage(
            "only SHA-1 git repositories are supported".into(),
        ));
    }
    if git_common_dir(&target_root)? == git_common_dir(&policy_root)? {
        return Err(VerifyError::Usage(
            "target and policy repositories must have distinct git common directories".into(),
        ));
    }
    let policy_ref_is_commit = policy_ref.len() == 40
        && policy_ref
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    let policy_ref_is_hex =
        policy_ref.len() == 40 && policy_ref.bytes().all(|byte| byte.is_ascii_hexdigit());
    if policy_ref_is_hex && !policy_ref_is_commit {
        return Err(VerifyError::Usage(
            "--policy-ref commit IDs must use lowercase hexadecimal".into(),
        ));
    }
    if !policy_ref_is_commit {
        if !policy_ref.starts_with("refs/remotes/")
            || policy_ref.starts_with('-')
            || !verify_git(&policy_root, &["check-ref-format", policy_ref])?
                .status
                .success()
        {
            return Err(VerifyError::Usage(
                "--policy-ref must be a full refs/remotes/ ref or lowercase 40-character commit SHA".into(),
            ));
        }
        let symbolic = git_text(
            &policy_root,
            &[
                "rev-parse",
                "--symbolic-full-name",
                "--verify",
                "--end-of-options",
                policy_ref,
            ],
        )?;
        if !symbolic.starts_with("refs/remotes/") || symbolic != policy_ref {
            return Err(VerifyError::Usage(
                "--policy-ref must resolve to the exact full remote-tracking ref".into(),
            ));
        }
    }
    let policy_commit = git_text(
        &policy_root,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{policy_ref}^{{commit}}"),
        ],
    )?;
    if policy_commit.len() != 40
        || !policy_commit
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(VerifyError::Conflict(
            "policy ref did not resolve to a SHA-1 commit".into(),
        ));
    }
    if !git_text(&policy_root, &["rev-parse", "HEAD"])?.eq(&policy_commit) {
        return Err(VerifyError::Conflict(format!(
            "spec-root HEAD != {policy_ref}; update the trusted policy checkout before verify"
        )));
    }
    let policy_changes = worktree_dirty(&policy_root)?;
    if !policy_changes.is_empty() {
        return Err(VerifyError::Conflict(format!(
            "trusted policy checkout is not clean: {}",
            policy_changes.join(", ")
        )));
    }
    let refs = git_text(
        &policy_root,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "refs/remotes/origin",
            "refs/remotes/upstream",
        ],
    )?;
    let trusted_refs = [
        "refs/remotes/origin/main",
        "refs/remotes/origin/master",
        "refs/remotes/upstream/main",
        "refs/remotes/upstream/master",
    ];
    let mut reachable = false;
    for reference in trusted_refs
        .iter()
        .filter(|reference| refs.lines().any(|line| line == **reference))
    {
        let output = verify_git(
            &policy_root,
            &["merge-base", "--is-ancestor", &policy_commit, reference],
        )?;
        match output.status.code() {
            Some(0) => {
                reachable = true;
                break;
            }
            Some(1) => {}
            _ => {
                return Err(VerifyError::CommandFailed(format!(
                    "checking policy ancestry against {reference} failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
        }
    }
    if !reachable {
        return Err(VerifyError::Conflict(format!(
            "policy_ref {policy_ref} ({policy_commit}) is not reachable from a trusted remote mainline ref"
        )));
    }

    let target_commit = git_text(&target_root, &["rev-parse", "HEAD"])?;
    if target_commit.len() != 40
        || !target_commit
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(VerifyError::Conflict(
            "target HEAD did not resolve to a lowercase SHA-1 commit".into(),
        ));
    }
    if let Some(required) = require_commit {
        if required.len() != 40
            || !required
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(VerifyError::Usage(
                "--require-commit must be a lowercase 40-character SHA-1 commit".into(),
            ));
        }
        if target_commit != required {
            return Err(VerifyError::Conflict(format!(
                "target HEAD {target_commit} does not match --require-commit {required}"
            )));
        }
    }

    let mut matching = Vec::new();
    let mut policy_specs = Vec::new();
    for path in [".espalier/specs.jsonl", ".espalier/plans.jsonl"] {
        let output = verify_git(&policy_root, &["show", &format!("{policy_commit}:{path}")])?;
        if !output.status.success() {
            let listing = verify_git(&policy_root, &["ls-tree", &policy_commit, "--", path])?;
            if !listing.status.success() {
                return Err(VerifyError::CommandFailed(format!(
                    "checking committed policy file {path} failed"
                )));
            }
            if !listing.stdout.is_empty() {
                return Err(VerifyError::CommandFailed(format!(
                    "reading committed policy file {path} failed"
                )));
            }
            continue;
        }
        let contents = String::from_utf8(output.stdout).map_err(|error| {
            VerifyError::Usage(format!("policy file {path} is not UTF-8: {error}"))
        })?;
        for line in contents.lines().filter(|line| !line.trim().is_empty()) {
            let record: serde_json::Value = serde_json::from_str(line).map_err(|error| {
                VerifyError::Usage(format!("malformed committed policy file {path}: {error}"))
            })?;
            let kind = if path.ends_with("specs.jsonl") {
                policy_specs.push(record.clone());
                Kind::Spec
            } else {
                Kind::Plan
            };
            if record["id"] == id {
                matching.push((kind, record));
            }
        }
    }
    if matching.is_empty() {
        return Err(VerifyError::NotFound(format!(
            "artifact '{id}' not found in policy commit {policy_commit}"
        )));
    }
    if matching.len() > 1 {
        return Err(VerifyError::Conflict(format!(
            "ambiguous artifact id '{id}' in policy commit {policy_commit}"
        )));
    }
    let (kind, artifact) = matching.remove(0);
    let linked_spec = if matches!(kind, Kind::Plan) {
        artifact
            .get("spec")
            .and_then(serde_json::Value::as_str)
            .and_then(|spec_id| policy_specs.iter().find(|spec| spec["id"] == spec_id))
    } else {
        None
    };
    let ticket_value = artifact
        .get("ticket")
        .or_else(|| linked_spec.and_then(|spec| spec.get("ticket")));
    let (mode, ticket, commit_binding_required) = if let Some(ticket) = ticket_value {
        if !ticket.is_object() {
            return Err(VerifyError::Usage(
                "malformed policy ticket metadata".into(),
            ));
        }
        let schema = ticket.get("schema").and_then(serde_json::Value::as_u64);
        if schema != Some(2) {
            return Err(VerifyError::Usage(
                "unsupported ticket schema; use schema 2".into(),
            ));
        }
        let (cwd_text, allow, bind_commit) = parse_ticket_policy(ticket)?;
        (
            VerifyMode::V2Gated,
            Some((cwd_text, allow, bind_commit)),
            bind_commit,
        )
    } else {
        (VerifyMode::V1Gated, None, true)
    };
    if commit_binding_required && require_commit.is_none() {
        return Err(VerifyError::Conflict(
            "gated verification requires --require-commit".into(),
        ));
    }
    let command_source = if matches!(kind, Kind::Spec) {
        Some(&artifact)
    } else {
        linked_spec
    };
    let mut command_texts: Vec<String> = Vec::new();
    if let Some(spec) = command_source
        && let Some(acceptance) = spec.get("acceptance")
    {
        let acceptance = acceptance
            .as_array()
            .ok_or_else(|| VerifyError::Usage("policy acceptance must be an array".into()))?;
        for item in acceptance {
            let line = item.as_str().ok_or_else(|| {
                VerifyError::Usage("policy acceptance entries must be strings".into())
            })?;
            if let Some(command) = line.strip_prefix("cmd:") {
                let command = command.trim();
                if command.is_empty() {
                    return Err(VerifyError::Usage(
                        "empty machine-checkable acceptance command".into(),
                    ));
                }
                if !command_texts.iter().any(|existing| existing == command) {
                    command_texts.push(command.to_owned());
                }
            }
        }
    }
    let (cwd, ticket, cargo_vendor_dir, commands) =
        if let Some((cwd_text, allow, bind_commit)) = ticket {
            let cwd = validate_policy_cwd(&target_root, &cwd_text)?;
            let mut commands = Vec::with_capacity(command_texts.len());
            let mut has_cargo = false;
            for text in command_texts {
                let argv = parse_v2_command(&text)?;
                let allowed_by = allow
                    .iter()
                    .find(|prefix| argv.starts_with(prefix.as_slice()))
                    .ok_or_else(|| {
                        VerifyError::Usage(format!(
                            "acceptance command '{}' is not allowed by ticket.allow",
                            text
                        ))
                    })?
                    .clone();
                has_cargo |= argv[0] == "cargo";
                commands.push(ValidatedCommand {
                    text,
                    argv: Some(argv),
                    allowed_by: Some(allowed_by),
                });
            }
            if has_cargo && cargo_vendor_dir.is_none() {
                return Err(VerifyError::Usage(
                    "v2-gated cargo execution requires --cargo-vendor-dir".into(),
                ));
            }
            let cargo_vendor_dir = cargo_vendor_dir
                .map(|vendor| validate_vendor_dir(vendor, &target_root, &policy_root))
                .transpose()?;
            let ticket = TicketPolicy {
                schema: 2,
                cwd: cwd.clone(),
                allow,
                bind_commit,
            };
            (cwd, Some(ticket), cargo_vendor_dir, commands)
        } else {
            let cwd = validate_policy_cwd(&target_root, ".")?;
            let cargo_vendor_dir = cargo_vendor_dir
                .map(|vendor| validate_vendor_dir(vendor, &target_root, &policy_root))
                .transpose()?;
            let commands = command_texts
                .into_iter()
                .map(|text| ValidatedCommand {
                    text,
                    argv: None,
                    allowed_by: None,
                })
                .collect();
            (cwd, None, cargo_vendor_dir, commands)
        };
    let result = ValidatedPolicy {
        mode,
        kind,
        id: id.to_owned(),
        policy_root,
        target_root,
        policy_ref: policy_ref.to_owned(),
        policy_commit,
        target_commit,
        commit_binding_required,
        allow_dirty,
        target_dirty,
        timeout,
        ticket,
        cwd,
        cargo_vendor_dir,
        commands,
    };
    if !result.is_consistent() {
        return Err(VerifyError::CommandFailed(
            "internal validated policy invariant failed".into(),
        ));
    }
    Ok(result)
}

#[cfg(unix)]
struct TargetDescriptors {
    _root: std::os::fd::OwnedFd,
    espalier: std::os::fd::OwnedFd,
    locks: std::os::fd::OwnedFd,
}

#[cfg(unix)]
fn open_directory_at(
    parent: std::os::fd::BorrowedFd<'_>,
    name: &str,
    create: bool,
) -> std::result::Result<std::os::fd::OwnedFd, VerifyError> {
    use std::os::fd::{AsRawFd, FromRawFd};
    let c_name = std::ffi::CString::new(name)
        .map_err(|error| VerifyError::Usage(format!("invalid store directory name: {error}")))?;
    let mut fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            c_name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 && create && std::io::Error::last_os_error().kind() == std::io::ErrorKind::NotFound {
        if unsafe { libc::mkdirat(parent.as_raw_fd(), c_name.as_ptr(), 0o755) } < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(VerifyError::CommandFailed(format!(
                    "creating descriptor-anchored store directory: {error}"
                )));
            }
        }
        fd = unsafe {
            libc::openat(
                parent.as_raw_fd(),
                c_name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
    }
    if fd < 0 {
        let error = std::io::Error::last_os_error();
        return Err(
            if matches!(
                error.raw_os_error(),
                Some(libc::ELOOP) | Some(libc::ENOTDIR)
            ) {
                VerifyError::Conflict(format!(
                    "unsafe symlink or non-directory in target store: {error}"
                ))
            } else {
                VerifyError::CommandFailed(format!("opening target store directory: {error}"))
            },
        );
    }
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}

#[cfg(unix)]
fn open_target_descriptors(root: &Path) -> std::result::Result<TargetDescriptors, VerifyError> {
    use std::os::fd::{AsFd, AsRawFd, FromRawFd};
    let path = std::ffi::CString::new(root.as_os_str().as_encoded_bytes())
        .map_err(|error| VerifyError::Usage(format!("invalid target path: {error}")))?;
    let fd = unsafe {
        libc::open(
            path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(VerifyError::Conflict(format!(
            "opening canonical target root failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    let root_fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
    let mut opened = unsafe { std::mem::zeroed::<libc::stat>() };
    if unsafe { libc::fstat(root_fd.as_raw_fd(), &mut opened) } < 0 {
        return Err(VerifyError::CommandFailed(format!(
            "checking opened target root failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    let metadata = fs::metadata(root).map_err(|error| {
        VerifyError::CommandFailed(format!("checking target root metadata: {error}"))
    })?;
    use std::os::unix::fs::MetadataExt;
    if opened.st_dev != metadata.dev() || opened.st_ino != metadata.ino() {
        return Err(VerifyError::Conflict(
            "canonical target root changed while opening its descriptor".into(),
        ));
    }
    let espalier = open_directory_at(root_fd.as_fd(), ".espalier", true)?;
    let locks = open_directory_at(espalier.as_fd(), "locks", true)?;
    Ok(TargetDescriptors {
        _root: root_fd,
        espalier,
        locks,
    })
}

#[cfg(unix)]
fn check_target_root_identity(
    descriptors: &TargetDescriptors,
    root: &Path,
) -> std::result::Result<(), VerifyError> {
    use std::os::fd::{AsFd, AsRawFd};
    use std::os::unix::fs::MetadataExt;
    let mut opened = unsafe { std::mem::zeroed::<libc::stat>() };
    if unsafe { libc::fstat(descriptors._root.as_raw_fd(), &mut opened) } < 0 {
        return Err(VerifyError::CommandFailed(format!(
            "checking pinned target root descriptor failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    let current = fs::metadata(root).map_err(|error| {
        VerifyError::Conflict(format!("rechecking target root failed: {error}"))
    })?;
    if opened.st_dev != current.dev() || opened.st_ino != current.ino() {
        return Err(VerifyError::Conflict(
            "target root changed after its descriptor was opened".into(),
        ));
    }
    let current_store = open_directory_at(descriptors._root.as_fd(), ".espalier", false)?;
    let current_locks = open_directory_at(current_store.as_fd(), "locks", false)?;
    for (name, expected, actual) in [
        (
            ".espalier",
            descriptors.espalier.as_raw_fd(),
            current_store.as_raw_fd(),
        ),
        (
            ".espalier/locks",
            descriptors.locks.as_raw_fd(),
            current_locks.as_raw_fd(),
        ),
    ] {
        let mut expected_stat = unsafe { std::mem::zeroed::<libc::stat>() };
        let mut actual_stat = unsafe { std::mem::zeroed::<libc::stat>() };
        if unsafe { libc::fstat(expected, &mut expected_stat) } < 0
            || unsafe { libc::fstat(actual, &mut actual_stat) } < 0
        {
            return Err(VerifyError::CommandFailed(format!(
                "checking pinned {name} descriptor failed: {}",
                std::io::Error::last_os_error()
            )));
        }
        if expected_stat.st_dev != actual_stat.st_dev || expected_stat.st_ino != actual_stat.st_ino
        {
            return Err(VerifyError::Conflict(format!(
                "target {name} directory changed after its descriptor was opened"
            )));
        }
    }
    Ok(())
}

fn check_gated_repository_hygiene(
    target_root: &Path,
    policy_root: &Path,
) -> std::result::Result<(), VerifyError> {
    preflight_git_hygiene(target_root)?;
    preflight_git_hygiene(policy_root)?;
    let policy_changes = worktree_dirty(policy_root)?;
    if !policy_changes.is_empty() {
        return Err(VerifyError::Conflict(format!(
            "trusted policy checkout is not clean: {}",
            policy_changes.join(", ")
        )));
    }
    Ok(())
}

#[cfg(unix)]
fn read_receipts_at(
    dir: std::os::fd::BorrowedFd<'_>,
) -> std::result::Result<Vec<Receipt>, VerifyError> {
    use std::os::fd::{AsRawFd, FromRawFd};
    let name = std::ffi::CString::new("receipts.jsonl").unwrap();
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        let error = std::io::Error::last_os_error();
        if error.kind() == std::io::ErrorKind::NotFound {
            return Ok(Vec::new());
        }
        if error.raw_os_error() == Some(libc::ELOOP) {
            return Err(VerifyError::Conflict(
                "target receipts.jsonl is a symlink".into(),
            ));
        }
        return Err(VerifyError::CommandFailed(format!(
            "opening target receipts failed: {error}"
        )));
    }
    let mut file = unsafe { fs::File::from_raw_fd(fd) };
    let metadata = file.metadata().map_err(|error| {
        VerifyError::CommandFailed(format!("checking target receipts: {error}"))
    })?;
    if !metadata.is_file() {
        return Err(VerifyError::Conflict(
            "target receipts.jsonl is not a regular file".into(),
        ));
    }
    let mut text = String::new();
    use std::io::Read;
    file.read_to_string(&mut text)
        .map_err(|error| VerifyError::CommandFailed(format!("reading target receipts: {error}")))?;
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str(line).map_err(|error| {
                VerifyError::CommandFailed(format!("malformed target receipt: {error}"))
            })
        })
        .collect()
}

#[cfg(unix)]
fn write_receipts_at(
    dir: std::os::fd::BorrowedFd<'_>,
    receipts: &[Receipt],
) -> std::result::Result<(), VerifyError> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);
    let mut data = String::new();
    for receipt in receipts {
        data.push_str(&serde_json::to_string(receipt).map_err(|error| {
            VerifyError::CommandFailed(format!("serializing receipt: {error}"))
        })?);
        data.push('\n');
    }
    let temp = format!(
        ".receipts-{}-{}.tmp",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    );
    let temp_c = std::ffi::CString::new(temp.as_bytes()).unwrap();
    let dest_c = std::ffi::CString::new("receipts.jsonl").unwrap();
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            temp_c.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o644,
        )
    };
    if fd < 0 {
        return Err(VerifyError::CommandFailed(format!(
            "creating temporary receipt file failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    let mut file = unsafe { fs::File::from_raw_fd(fd) };
    use std::io::Write;
    if let Err(error) = file
        .write_all(data.as_bytes())
        .and_then(|_| file.sync_all())
    {
        unsafe {
            libc::unlinkat(dir.as_raw_fd(), temp_c.as_ptr(), 0);
        }
        return Err(VerifyError::CommandFailed(format!(
            "writing temporary receipt file failed: {error}"
        )));
    }
    drop(file);
    if unsafe {
        libc::renameat(
            dir.as_raw_fd(),
            temp_c.as_ptr(),
            dir.as_raw_fd(),
            dest_c.as_ptr(),
        )
    } < 0
    {
        unsafe {
            libc::unlinkat(dir.as_raw_fd(), temp_c.as_ptr(), 0);
        }
        return Err(VerifyError::CommandFailed(format!(
            "installing target receipt file failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    if unsafe { libc::fsync(dir.as_raw_fd()) } < 0 {
        return Err(VerifyError::CommandFailed(format!(
            "syncing receipt directory failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    Ok(())
}

fn policy_file_at_commit(
    policy_root: &Path,
    commit: &str,
    path: &str,
) -> std::result::Result<Vec<u8>, VerifyError> {
    let output = verify_git(policy_root, &["show", &format!("{commit}:{path}")])?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let listing = verify_git(policy_root, &["ls-tree", commit, "--", path])?;
    if !listing.status.success() {
        return Err(VerifyError::CommandFailed(format!(
            "checking committed policy file {path} failed"
        )));
    }
    if listing.stdout.is_empty() {
        return Ok(Vec::new());
    }
    Err(VerifyError::CommandFailed(format!(
        "reading committed policy file {path} failed"
    )))
}

fn snapshot_target_gated(
    policy_root: &Path,
    policy_commit: &str,
    target_store: &Store,
) -> std::result::Result<(String, String, String), VerifyError> {
    let spec_data = policy_file_at_commit(policy_root, policy_commit, ".espalier/specs.jsonl")?;
    let plan_data = policy_file_at_commit(policy_root, policy_commit, ".espalier/plans.jsonl")?;
    let mut policy_hasher = blake3::Hasher::new();
    hash_part(&mut policy_hasher, &spec_data);
    hash_part(&mut policy_hasher, &plan_data);
    let policy_hash = policy_hasher.finalize().to_hex().to_string();

    let output = verify_git(
        &target_store.root,
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ],
    )?;
    if !output.status.success() {
        return Err(VerifyError::CommandFailed(format!(
            "listing target files failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let mut paths = Vec::new();
    for bytes in output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
    {
        let path = git_path(bytes).map_err(|error| {
            VerifyError::CommandFailed(format!("decoding tracked path failed: {error}"))
        })?;
        if path
            .components()
            .next()
            .is_some_and(|component| component.as_os_str() == std::ffi::OsStr::new(".espalier"))
        {
            continue;
        }
        paths.push(path);
    }
    paths.sort();
    paths.dedup();
    let mut hasher = blake3::Hasher::new();
    for path in paths {
        let full = target_store.root.join(&path);
        match fs::symlink_metadata(&full) {
            Ok(metadata) if metadata.file_type().is_symlink() => continue,
            Ok(metadata) if metadata.is_file() => {
                hash_part(&mut hasher, path.as_os_str().as_encoded_bytes());
                hash_part(
                    &mut hasher,
                    &fs::read(&full).map_err(|error| {
                        VerifyError::CommandFailed(format!("reading target file failed: {error}"))
                    })?,
                );
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    hasher.update(&metadata.permissions().mode().to_le_bytes());
                }
            }
            Ok(_) => hash_part(&mut hasher, path.as_os_str().as_encoded_bytes()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                hash_part(&mut hasher, path.as_os_str().as_encoded_bytes());
                hasher.update(b"deleted");
            }
            Err(error) => {
                return Err(VerifyError::CommandFailed(format!(
                    "checking target file failed: {error}"
                )));
            }
        }
    }
    hasher.update(policy_hash.as_bytes());
    let commit = git_text(&target_store.root, &["rev-parse", "HEAD"])?;
    hasher.update(commit.as_bytes());
    Ok((hasher.finalize().to_hex().to_string(), commit, policy_hash))
}

struct GatedTempDir(PathBuf);

impl Drop for GatedTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn make_gated_tempdir() -> std::result::Result<GatedTempDir, VerifyError> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_DIR: AtomicU64 = AtomicU64::new(1);
    for _ in 0..128 {
        let path = std::env::temp_dir().join(format!(
            "espalier-verify-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&path) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).map_err(
                        |error| {
                            VerifyError::CommandFailed(format!(
                                "setting verifier temporary directory permissions: {error}"
                            ))
                        },
                    )?;
                }
                return Ok(GatedTempDir(path));
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(VerifyError::CommandFailed(format!(
                    "creating verifier temporary directory: {error}"
                )));
            }
        }
    }
    Err(VerifyError::CommandFailed(
        "could not allocate a unique verifier temporary directory".into(),
    ))
}

fn sanitized_path(target_root: &Path) -> String {
    let parent = std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into());
    let entries = std::env::split_paths(&parent)
        .filter(|entry| entry.is_absolute())
        .filter_map(|entry| fs::canonicalize(&entry).ok())
        .filter(|entry| !entry.starts_with(target_root))
        .collect::<Vec<_>>();
    std::env::join_paths(entries)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "/usr/bin:/bin".into())
}

fn create_child_environment(
    temp: &Path,
    policy: &ValidatedPolicy,
) -> std::result::Result<Vec<(String, String)>, VerifyError> {
    let home = temp.join("home");
    let cache = temp.join("cache");
    let state = temp.join("state");
    let config = temp.join("config");
    let cargo_home = temp.join("cargo-home");
    let cargo_target = temp.join("cargo-target");
    let tmp = temp.join("tmp");
    for path in [
        &home,
        &cache,
        &state,
        &config,
        &cargo_home,
        &cargo_target,
        &tmp,
    ] {
        fs::create_dir(path).map_err(|error| {
            VerifyError::CommandFailed(format!("creating isolated command directory: {error}"))
        })?;
    }
    let mut values = vec![
        ("PATH".to_owned(), sanitized_path(&policy.target_root)),
        ("HOME".to_owned(), home.display().to_string()),
        ("XDG_CACHE_HOME".to_owned(), cache.display().to_string()),
        ("XDG_STATE_HOME".to_owned(), state.display().to_string()),
        ("XDG_CONFIG_HOME".to_owned(), config.display().to_string()),
        ("TMPDIR".to_owned(), tmp.display().to_string()),
        ("CARGO_HOME".to_owned(), cargo_home.display().to_string()),
        (
            "CARGO_TARGET_DIR".to_owned(),
            cargo_target.display().to_string(),
        ),
        ("CARGO_NET_OFFLINE".to_owned(), "true".to_owned()),
        ("GIT_CONFIG_GLOBAL".to_owned(), "/dev/null".to_owned()),
        ("GIT_CONFIG_NOSYSTEM".to_owned(), "1".to_owned()),
        ("GIT_ATTR_NOSYSTEM".to_owned(), "1".to_owned()),
        ("GIT_NO_REPLACE_OBJECTS".to_owned(), "1".to_owned()),
        (
            "GIT_ATTR_SOURCE".to_owned(),
            "4b825dc642cb6eb9a060e54bf8d69288fbee4904".to_owned(),
        ),
    ];
    for name in ["LANG", "LC_ALL"] {
        if let Ok(value) = std::env::var(name)
            && !value.chars().any(char::is_control)
        {
            values.push((name.to_owned(), value));
        }
    }
    let rustup = std::env::var_os("RUSTUP_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".rustup")))
        .filter(|path| path.is_absolute() && path.is_dir());
    if let Some(rustup) = rustup {
        values.push(("RUSTUP_HOME".into(), rustup.display().to_string()));
    }
    if let Some(vendor) = &policy.cargo_vendor_dir {
        let vendor = vendor.to_str().ok_or_else(|| {
            VerifyError::Usage("vendor path must be valid UTF-8 for cargo configuration".into())
        })?;
        if vendor.chars().any(char::is_control) {
            return Err(VerifyError::Usage(
                "vendor path must not contain control characters".into(),
            ));
        }
        let escaped = vendor.replace('\\', "\\\\").replace('"', "\\\"");
        let config_path = cargo_home.join("config.toml");
        fs::write(
            config_path,
            format!(
                "[source.crates-io]\nreplace-with = \"vendored-sources\"\n[source.vendored-sources]\ndirectory = \"{escaped}\"\n"
            ),
        )
        .map_err(|error| {
            VerifyError::CommandFailed(format!("writing temporary cargo vendor config: {error}"))
        })?;
    }
    Ok(values)
}

struct CommandResult {
    exit_code: Option<i32>,
    passed: bool,
    stdout_sha256: Option<String>,
    stderr_sha256: Option<String>,
}

#[cfg(target_os = "linux")]
fn open_command_cwd(
    descriptors: &TargetDescriptors,
    policy: &ValidatedPolicy,
) -> std::result::Result<std::os::fd::OwnedFd, VerifyError> {
    use std::os::fd::{AsRawFd, FromRawFd};
    let relative = policy
        .cwd
        .strip_prefix(&policy.target_root)
        .map_err(|_| VerifyError::Conflict("validated command cwd escaped target root".into()))?;
    let mut current = unsafe {
        let fd = libc::fcntl(descriptors._root.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3);
        if fd < 0 {
            return Err(VerifyError::CommandFailed(format!(
                "duplicating target directory descriptor: {}",
                std::io::Error::last_os_error()
            )));
        }
        std::os::fd::OwnedFd::from_raw_fd(fd)
    };
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            if matches!(component, std::path::Component::CurDir) {
                continue;
            }
            return Err(VerifyError::Conflict(
                "validated command cwd contains an unsafe path component".into(),
            ));
        };
        let name = std::ffi::CString::new(name.as_encoded_bytes()).map_err(|error| {
            VerifyError::Usage(format!("invalid command cwd component: {error}"))
        })?;
        let fd = unsafe {
            libc::openat(
                current.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(VerifyError::Conflict(format!(
                "opening descriptor-anchored command cwd failed: {}",
                std::io::Error::last_os_error()
            )));
        }
        current = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
    }
    Ok(current)
}

fn hash_pipe<R: std::io::Read>(mut reader: R) -> std::io::Result<String> {
    let mut digest = rhizome::hash::Sha256Stream::new();
    let mut buffer = [0u8; 8192];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    Ok(digest.finish())
}

#[cfg(target_os = "linux")]
fn execute_gated_command(
    command: &ValidatedCommand,
    policy: &ValidatedPolicy,
    cwd_fd: std::os::fd::BorrowedFd<'_>,
    env: &[(String, String)],
) -> std::result::Result<CommandResult, VerifyError> {
    use std::{
        io,
        os::{fd::AsRawFd, unix::process::CommandExt},
        process::{Command, Stdio},
        sync::mpsc,
        thread,
    };
    let mut child_command = if let Some(argv) = &command.argv {
        let mut child_command = Command::new(&argv[0]);
        child_command.args(&argv[1..]);
        child_command
    } else {
        let mut shell = Command::new("sh");
        shell.args(["-c", &command.text]);
        shell
    };
    child_command
        .env_clear()
        .envs(env.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let raw_cwd_fd = cwd_fd.as_raw_fd();
    // SAFETY: setsid and fchdir are async-signal-safe and use an already-open directory fd.
    unsafe {
        child_command.pre_exec(move || {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::fchdir(raw_cwd_fd) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = child_command.spawn().map_err(|error| {
        VerifyError::CommandFailed(format!("starting acceptance command: {error}"))
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        VerifyError::CommandFailed("acceptance stdout pipe was not created".into())
    })?;
    let stderr = child.stderr.take().ok_or_else(|| {
        VerifyError::CommandFailed("acceptance stderr pipe was not created".into())
    })?;
    let (stdout_tx, stdout_rx) = mpsc::channel();
    let (stderr_tx, stderr_rx) = mpsc::channel();
    let stdout_drain = thread::Builder::new()
        .name("espalier-verify-stdout".into())
        .spawn(move || {
            let _ = stdout_tx.send(hash_pipe(stdout));
        });
    let stdout_drain = match stdout_drain {
        Ok(handle) => handle,
        Err(error) => {
            unsafe {
                libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
            }
            let _ = child.wait();
            return Err(VerifyError::CommandFailed(format!(
                "starting stdout drain: {error}"
            )));
        }
    };
    let stderr_drain = thread::Builder::new()
        .name("espalier-verify-stderr".into())
        .spawn(move || {
            let _ = stderr_tx.send(hash_pipe(stderr));
        });
    let stderr_drain = match stderr_drain {
        Ok(handle) => handle,
        Err(error) => {
            unsafe {
                libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
            }
            let _ = child.wait();
            let _ = stdout_drain.join();
            return Err(VerifyError::CommandFailed(format!(
                "starting stderr drain: {error}"
            )));
        }
    };

    let pid = child.id() as libc::pid_t;
    let start = Instant::now();
    let mut delay = Duration::from_millis(50);
    let mut timed_out = false;
    let mut unexpected_reap = false;
    loop {
        let mut info = unsafe { std::mem::zeroed::<libc::siginfo_t>() };
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if result < 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            if error.raw_os_error() == Some(libc::ECHILD) {
                unexpected_reap = true;
                break;
            }
            unsafe {
                libc::killpg(pid, libc::SIGKILL);
            }
            let _ = child.wait();
            return Err(VerifyError::CommandFailed(format!(
                "waitid failed: {error}"
            )));
        }
        if unsafe { info.si_pid() } != 0 {
            unsafe {
                libc::killpg(pid, libc::SIGKILL);
            }
            break;
        }
        if start.elapsed() >= policy.timeout {
            timed_out = true;
            unsafe {
                libc::killpg(pid, libc::SIGKILL);
            }
            break;
        }
        thread::sleep(delay);
        delay = (delay * 2).min(Duration::from_millis(500));
    }
    let status = child.wait().map_err(|error| {
        VerifyError::CommandFailed(format!("reaping acceptance command failed: {error}"))
    })?;
    let stdout_sha256 = stdout_rx
        .recv_timeout(Duration::from_secs(2))
        .map_err(|error| {
            VerifyError::CommandFailed(format!("collecting stdout digest failed: {error}"))
        })?
        .map_err(|error| {
            VerifyError::CommandFailed(format!("hashing acceptance stdout failed: {error}"))
        })?;
    let stderr_sha256 = stderr_rx
        .recv_timeout(Duration::from_secs(2))
        .map_err(|error| {
            VerifyError::CommandFailed(format!("collecting stderr digest failed: {error}"))
        })?
        .map_err(|error| {
            VerifyError::CommandFailed(format!("hashing acceptance stderr failed: {error}"))
        })?;
    stdout_drain
        .join()
        .map_err(|_| VerifyError::CommandFailed("stdout digest worker panicked".into()))?;
    stderr_drain
        .join()
        .map_err(|_| VerifyError::CommandFailed("stderr digest worker panicked".into()))?;
    Ok(CommandResult {
        exit_code: if timed_out || unexpected_reap {
            None
        } else {
            status.code()
        },
        passed: !timed_out && !unexpected_reap && status.success(),
        stdout_sha256: Some(stdout_sha256),
        stderr_sha256: Some(stderr_sha256),
    })
}

#[cfg(target_os = "linux")]
fn verify_gated(
    store: &Store,
    policy: ValidatedPolicy,
) -> std::result::Result<serde_json::Value, VerifyError> {
    use std::os::fd::AsFd;
    if !policy.is_consistent() {
        return Err(VerifyError::CommandFailed(
            "validated policy changed before execution".into(),
        ));
    }
    if policy.commands.is_empty() {
        return Err(VerifyError::Conflict(
            "gated verification did not run any acceptance commands".into(),
        ));
    }
    let policy_lock = FileLock::acquire_nofollow(
        policy.policy_root.join(".espalier/locks"),
        ".lock",
        LockMode::Shared,
        rhizome::lock::DEFAULT_LOCK_TIMEOUT,
    )
    .map_err(|error| {
        VerifyError::Conflict(format!("acquiring policy store lock failed: {error}"))
    })?;
    let checked = validate_trusted_policy(
        store,
        &policy.id,
        &policy.policy_root,
        &policy.policy_ref,
        Some(&policy.target_commit),
        policy.cargo_vendor_dir.as_deref(),
        true,
        policy.timeout,
    )?;
    if checked.policy_commit != policy.policy_commit || checked.mode != policy.mode {
        return Err(VerifyError::Conflict(
            "validated policy changed before command execution".into(),
        ));
    }
    drop(policy_lock);
    let descriptors = open_target_descriptors(&policy.target_root)?;
    let target_lock = FileLock::acquire_at_fd(
        descriptors.locks.as_fd(),
        ".lock",
        LockMode::Exclusive,
        rhizome::lock::DEFAULT_LOCK_TIMEOUT,
    )
    .map_err(|error| {
        VerifyError::Conflict(format!("acquiring target store lock failed: {error}"))
    })?;
    check_target_root_identity(&descriptors, &policy.target_root)?;
    check_gated_repository_hygiene(&policy.target_root, &policy.policy_root)?;
    let target_commit = git_text(&policy.target_root, &["rev-parse", "HEAD"])?;
    if target_commit != policy.target_commit {
        return Err(VerifyError::Conflict(
            "target commit changed after policy validation".into(),
        ));
    }
    let initial_dirty = worktree_dirty(&policy.target_root)?;
    if !initial_dirty.is_empty() && !policy.allow_dirty {
        return Err(VerifyError::Conflict(format!(
            "target worktree is not clean: {}",
            initial_dirty.join(", ")
        )));
    }
    check_target_root_identity(&descriptors, &policy.target_root)?;
    let (initial_hash, initial_snapshot_commit, initial_policy_hash) =
        snapshot_target_gated(&policy.policy_root, &policy.policy_commit, store)?;
    if initial_snapshot_commit != policy.target_commit {
        return Err(VerifyError::Conflict(
            "target commit changed before command execution".into(),
        ));
    }
    drop(target_lock);

    let temp = make_gated_tempdir()?;
    let env = create_child_environment(&temp.0, &policy)?;
    let cwd_fd = open_command_cwd(&descriptors, &policy)?;
    let mut fresh = Vec::with_capacity(policy.commands.len());
    let mut final_clean;
    let mut post_execution_error = None;
    for (index, command) in policy.commands.iter().enumerate() {
        let result = match execute_gated_command(command, &policy, cwd_fd.as_fd(), &env) {
            Ok(result) => result,
            Err(error) => {
                post_execution_error = Some(error);
                fresh.push(Receipt {
                    kind: kind_name(policy.kind).into(),
                    id: policy.id.clone(),
                    command: command.text.clone(),
                    exit_code: None,
                    timestamp: timestamp(),
                    commit: Some(policy.target_commit.clone()),
                    content_hash: initial_hash.clone(),
                    status: "fail".into(),
                    schema: 2,
                    cwd: Some(policy.cwd.display().to_string()),
                    stdout_sha256: None,
                    stderr_sha256: None,
                    allowed_by: command.allowed_by.clone(),
                    working_tree_clean: None,
                    policy_commit: Some(policy.policy_commit.clone()),
                });
                for remaining in &policy.commands[index + 1..] {
                    fresh.push(Receipt {
                        kind: kind_name(policy.kind).into(),
                        id: policy.id.clone(),
                        command: remaining.text.clone(),
                        exit_code: None,
                        timestamp: timestamp(),
                        commit: Some(policy.target_commit.clone()),
                        content_hash: initial_hash.clone(),
                        status: "not_run".into(),
                        schema: 2,
                        cwd: Some(policy.cwd.display().to_string()),
                        stdout_sha256: None,
                        stderr_sha256: None,
                        allowed_by: remaining.allowed_by.clone(),
                        working_tree_clean: None,
                        policy_commit: Some(policy.policy_commit.clone()),
                    });
                }
                break;
            }
        };
        let safe_to_inspect = check_target_root_identity(&descriptors, &policy.target_root)
            .and_then(|_| check_gated_repository_hygiene(&policy.target_root, &policy.policy_root));
        let (after_hash, after_commit, after_policy_hash, clean) = match safe_to_inspect {
            Err(error) => {
                post_execution_error.get_or_insert(error);
                (initial_hash.clone(), String::new(), String::new(), false)
            }
            Ok(()) => {
                let snapshot = match snapshot_target_gated(
                    &policy.policy_root,
                    &policy.policy_commit,
                    store,
                ) {
                    Ok(snapshot) => snapshot,
                    Err(error) => {
                        post_execution_error.get_or_insert(error);
                        (initial_hash.clone(), String::new(), String::new())
                    }
                };
                let clean = match worktree_dirty(&policy.target_root) {
                    Ok(changes) => Some(changes.is_empty()),
                    Err(error) => {
                        post_execution_error.get_or_insert(error);
                        None
                    }
                };
                (snapshot.0, snapshot.1, snapshot.2, clean.unwrap_or(false))
            }
        };
        final_clean = clean;
        let stale = after_hash != initial_hash
            || after_commit != policy.target_commit
            || after_policy_hash != initial_policy_hash;
        fresh.push(Receipt {
            kind: kind_name(policy.kind).into(),
            id: policy.id.clone(),
            command: command.text.clone(),
            exit_code: result.exit_code,
            timestamp: timestamp(),
            commit: Some(policy.target_commit.clone()),
            content_hash: initial_hash.clone(),
            status: if stale {
                "stale"
            } else if result.passed {
                "pass"
            } else {
                "fail"
            }
            .into(),
            schema: 2,
            cwd: Some(policy.cwd.display().to_string()),
            stdout_sha256: result.stdout_sha256,
            stderr_sha256: result.stderr_sha256,
            allowed_by: command.allowed_by.clone(),
            working_tree_clean: Some(final_clean),
            policy_commit: Some(policy.policy_commit.clone()),
        });
        if post_execution_error.is_some() {
            for remaining in &policy.commands[index + 1..] {
                fresh.push(Receipt {
                    kind: kind_name(policy.kind).into(),
                    id: policy.id.clone(),
                    command: remaining.text.clone(),
                    exit_code: None,
                    timestamp: timestamp(),
                    commit: Some(policy.target_commit.clone()),
                    content_hash: initial_hash.clone(),
                    status: "not_run".into(),
                    schema: 2,
                    cwd: Some(policy.cwd.display().to_string()),
                    stdout_sha256: None,
                    stderr_sha256: None,
                    allowed_by: remaining.allowed_by.clone(),
                    working_tree_clean: None,
                    policy_commit: Some(policy.policy_commit.clone()),
                });
            }
            break;
        }
    }
    let policy_valid = match check_target_root_identity(&descriptors, &policy.target_root)
        .and_then(|_| check_gated_repository_hygiene(&policy.target_root, &policy.policy_root))
    {
        Err(error) => {
            post_execution_error.get_or_insert(error);
            false
        }
        Ok(()) => match FileLock::acquire_nofollow(
            policy.policy_root.join(".espalier/locks"),
            ".lock",
            LockMode::Shared,
            rhizome::lock::DEFAULT_LOCK_TIMEOUT,
        ) {
            Err(error) => {
                post_execution_error.get_or_insert(VerifyError::Conflict(format!(
                    "reacquiring policy store lock failed: {error}"
                )));
                false
            }
            Ok(_policy_lock) => match validate_trusted_policy(
                store,
                &policy.id,
                &policy.policy_root,
                &policy.policy_ref,
                Some(&policy.target_commit),
                policy.cargo_vendor_dir.as_deref(),
                true,
                policy.timeout,
            ) {
                Err(error) => {
                    post_execution_error.get_or_insert(error);
                    false
                }
                Ok(checked) => {
                    checked.policy_commit == policy.policy_commit && checked.mode == policy.mode
                }
            },
        },
    };
    let _target_lock = FileLock::acquire_at_fd(
        descriptors.locks.as_fd(),
        ".lock",
        LockMode::Exclusive,
        rhizome::lock::DEFAULT_LOCK_TIMEOUT,
    )
    .map_err(|error| {
        VerifyError::Conflict(format!("reacquiring target store lock failed: {error}"))
    })?;
    let final_state = check_target_root_identity(&descriptors, &policy.target_root)
        .and_then(|_| check_gated_repository_hygiene(&policy.target_root, &policy.policy_root));
    let (final_hash, final_commit, final_policy_hash, final_dirty) = match final_state {
        Err(error) => {
            post_execution_error.get_or_insert(error);
            (None, None, None, None)
        }
        Ok(()) => {
            let snapshot =
                match snapshot_target_gated(&policy.policy_root, &policy.policy_commit, store) {
                    Ok(snapshot) => Some(snapshot),
                    Err(error) => {
                        post_execution_error.get_or_insert(error);
                        None
                    }
                };
            let dirty = match worktree_dirty(&policy.target_root) {
                Ok(changes) => Some(changes),
                Err(error) => {
                    post_execution_error.get_or_insert(error);
                    None
                }
            };
            match snapshot {
                Some((hash, commit, policy_hash)) => {
                    (Some(hash), Some(commit), Some(policy_hash), dirty)
                }
                None => (None, None, None, dirty),
            }
        }
    };
    let is_fresh = final_commit.as_deref() == Some(policy.target_commit.as_str())
        && final_policy_hash.as_deref() == Some(initial_policy_hash.as_str())
        && final_hash.as_deref() == Some(initial_hash.as_str())
        && final_dirty.as_ref() == Some(&initial_dirty)
        && policy_valid;
    final_clean = final_dirty.as_ref().is_some_and(Vec::is_empty);
    for receipt in &mut fresh {
        receipt.working_tree_clean = Some(final_clean);
        if !is_fresh || final_hash.as_deref() != Some(receipt.content_hash.as_str()) {
            receipt.status = "stale".into();
        }
    }
    if let Some(error) = &post_execution_error {
        let status = if matches!(error, VerifyError::Conflict(_) | VerifyError::NotFound(_)) {
            "stale"
        } else {
            "fail"
        };
        for receipt in &mut fresh {
            if receipt.status == "pass" {
                receipt.status = status.into();
            }
        }
    }
    let mut all = read_receipts_at(descriptors.espalier.as_fd())?;
    all.retain(|receipt| {
        receipt.kind != kind_name(policy.kind)
            || receipt.id != policy.id
            || !fresh.iter().any(|new| new.command == receipt.command)
    });
    all.extend(fresh.iter().cloned());
    write_receipts_at(descriptors.espalier.as_fd(), &all)?;
    if let Some(error) = post_execution_error {
        return Err(error);
    }
    if !is_fresh || fresh.iter().any(|receipt| receipt.status == "stale") {
        return Err(VerifyError::Conflict(
            "gated verification results are stale or target state changed during execution".into(),
        ));
    }
    if !policy.allow_dirty && !final_clean {
        return Err(VerifyError::Conflict(
            "target worktree is dirty after gated verification".into(),
        ));
    }
    if fresh.iter().any(|receipt| receipt.status != "pass") {
        return Err(VerifyError::CommandFailed(
            "one or more gated acceptance commands failed; receipts were persisted".into(),
        ));
    }
    serde_json::to_value(VerifyReport {
        id: policy.id,
        kind: kind_name(policy.kind).into(),
        status: "pass".into(),
        receipts: fresh,
    })
    .map_err(|error| {
        VerifyError::CommandFailed(format!("serializing verify report failed: {error}"))
    })
}

pub(crate) fn verify_with_options(
    store: &Store,
    id: &str,
    options: VerifyOptions,
) -> Result<serde_json::Value> {
    if options.timeout == Some(0) {
        return Err(VerifyError::Usage("invalid timeout: must be greater than zero".into()).into());
    }
    let gated_options = options.spec_root.is_some()
        || options.policy_ref.is_some()
        || options.require_commit.is_some()
        || options.allow_dirty
        || options.cargo_vendor_dir.is_some();
    if options.policy_ref.is_some() && options.spec_root.is_none() {
        return Err(
            VerifyError::Usage("--policy-ref cannot be used without --spec-root".into()).into(),
        );
    }
    let policy = if gated_options {
        let Some(spec_root) = options.spec_root.as_deref() else {
            return Err(
                VerifyError::Usage("gated verification requires --spec-root".into()).into(),
            );
        };
        let Some(policy_ref) = options.policy_ref.as_deref() else {
            return Err(
                VerifyError::Usage("gated verification requires --policy-ref".into()).into(),
            );
        };
        Some(validate_trusted_policy(
            store,
            id,
            spec_root,
            policy_ref,
            options.require_commit.as_deref(),
            options.cargo_vendor_dir.as_deref(),
            options.allow_dirty,
            Duration::from_secs(options.timeout.unwrap_or(600)),
        )?)
    } else {
        None
    };
    let mode = policy
        .as_ref()
        .map(|validated| validated.mode)
        .unwrap_or(VerifyMode::V1Ungated);
    match mode {
        VerifyMode::V1Ungated => match options.timeout {
            Some(timeout) => verify_with_timeout(store, id, Some(Duration::from_secs(timeout))),
            None => verify(store, id),
        },
        VerifyMode::V1Gated | VerifyMode::V2Gated => {
            #[cfg(target_os = "linux")]
            {
                verify_gated(store, policy.expect("gated mode has validated policy"))
                    .map_err(Into::into)
            }
            #[cfg(not(target_os = "linux"))]
            {
                Err(VerifyError::Usage("linux-only gated verification".into()).into())
            }
        }
    }
}

pub(crate) fn verify(store: &Store, id: &str) -> Result<serde_json::Value> {
    verify_with_timeout(store, id, None)
}

fn verify_with_timeout(
    store: &Store,
    id: &str,
    timeout: Option<Duration>,
) -> Result<serde_json::Value> {
    let _lock = store.lock()?;
    {
        for kind in [Kind::Spec, Kind::Plan] {
            let values: Vec<serde_json::Value> =
                records(&store.path(kind, "")).map_err(|error| {
                    VerifyError::CommandFailed(format!("reading target metadata: {error}"))
                })?;
            if values.iter().any(|record| record.get("ticket").is_some()) {
                if values.iter().any(|record| {
                    record
                        .get("ticket")
                        .is_some_and(|ticket| !ticket.is_object())
                }) {
                    return Err(
                        VerifyError::Usage("malformed target ticket metadata".into()).into(),
                    );
                }
                return Err(
                    VerifyError::Usage("ticket-bearing spec requires --spec-root".into()).into(),
                );
            }
        }
    }
    let kind = resolve(store, id)?;
    let cmds = commands(store, kind, id)?;
    let mut new = Vec::new();
    for command in cmds {
        let (hash, commit) = snapshot(store, kind, id)?;
        let mut command_process = Command::new("sh");
        command_process
            .args(["-c", &command])
            .current_dir(&store.root)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command_process.process_group(0);
        }
        let mut child = command_process
            .spawn()
            .with_context(|| format!("running acceptance command: {command}"))?;
        let result = if let Some(timeout) = timeout {
            let start = Instant::now();
            loop {
                if let Some(status) = child.try_wait()? {
                    break status;
                }
                if start.elapsed() >= timeout {
                    #[cfg(unix)]
                    unsafe {
                        libc::kill(-(child.id() as i32), libc::SIGKILL);
                    }
                    #[cfg(not(unix))]
                    let _ = child.kill();
                    break child.wait()?;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        } else {
            child.wait()?
        };
        let (after, _) = snapshot(store, kind, id)?;
        new.push(Receipt {
            kind: kind_name(kind).into(),
            id: id.into(),
            command,
            exit_code: result.code(),
            timestamp: timestamp(),
            commit,
            content_hash: hash.clone(),
            status: if after != hash {
                "stale"
            } else if result.success() {
                "pass"
            } else {
                "fail"
            }
            .into(),
            schema: 1,
            cwd: None,
            stdout_sha256: None,
            stderr_sha256: None,
            allowed_by: None,
            working_tree_clean: None,
            policy_commit: None,
        });
    }
    let (after, _) = snapshot(store, kind, id)?;
    for r in &mut new {
        if r.content_hash != after {
            r.status = "stale".into();
        }
    }
    ensure_tracked(store, "receipts.jsonl")?;
    let path = store.dir().join("receipts.jsonl");
    let existing: Vec<Receipt> = records(&path)?;
    let mut all = existing;
    all.retain(|r| r.kind != kind_name(kind) || r.id != id || r.schema >= 2);
    all.extend(new.iter().cloned());
    save(&path, &all)?;
    let report = VerifyReport {
        id: id.into(),
        kind: kind_name(kind).into(),
        status: if new.is_empty() {
            "not_run"
        } else if new.iter().any(|r| status(Some(r), &after) == "stale") {
            "stale"
        } else if new.iter().any(|r| r.status == "fail") {
            "fail"
        } else {
            "pass"
        }
        .into(),
        receipts: new,
    };
    Ok(serde_json::to_value(report)?)
}
pub(crate) fn guard(store: &Store, kind: Kind, id: &str) -> Result<()> {
    let artifact_records: Vec<serde_json::Value> = records(&store.path(kind, ""))?;
    if artifact_records
        .iter()
        .any(|record| record["id"] == id && record["ticket"]["schema"].as_u64().unwrap_or(1) >= 2)
    {
        bail!(
            "gated tasks require orca-ops accept / pr-ship --espalier-id, or explicit coordinator --force"
        );
    }

    let receipts: Vec<Receipt> = records(&store.dir().join("receipts.jsonl"))?;
    if receipts
        .iter()
        .any(|r| r.kind == kind_name(kind) && r.id == id && r.schema >= 2)
    {
        bail!(
            "gated tasks require orca-ops accept / pr-ship --espalier-id, or explicit coordinator --force"
        );
    }

    let cmds = commands(store, kind, id)?;
    if cmds.is_empty() {
        return Ok(());
    }
    let (hash, _) = snapshot(store, kind, id)?;
    for command in cmds {
        let receipt = receipts.iter().rev().find(|r| {
            r.schema < 2 && r.kind == kind_name(kind) && r.id == id && r.command == command
        });
        let state = status(receipt, &hash);
        if state != "pass" {
            bail!("acceptance command '{command}' is {state}; run verify or use --force");
        }
    }
    Ok(())
}

pub(crate) fn attach(
    store: &Store,
    id: &str,
    target: &str,
    role: Role,
) -> Result<serde_json::Value> {
    let (tool, target_id) = target.split_once(':').context("target must be tool:id")?;
    if !matches!(tool, "seeds" | "mulch" | "scion" | "gh_pr")
        || target_id.is_empty()
        || target_id.chars().any(char::is_whitespace)
    {
        bail!("invalid attachment target '{target}'");
    }
    let _lock = store.lock()?;
    let kind = resolve(store, id)?;
    ensure_tracked(store, "attachments.jsonl")?;
    let path = store.dir().join("attachments.jsonl");
    let mut links: Vec<Attachment> = records(&path)?;
    let link = Attachment {
        kind: kind_name(kind).into(),
        id: id.into(),
        target: target.into(),
        role,
    };
    if !links.contains(&link) {
        links.push(link.clone());
        save(&path, &links)?;
    }
    Ok(serde_json::json!({"attachment":link}))
}

#[cfg(test)]
mod verify_policy_tests {
    use super::*;

    #[test]
    fn git_config_hygiene_matches_keys_not_values_or_substrings() {
        for key in [
            "include.path",
            "includeif.gitdir:/tmp/worktree.path",
            "filter.clean.process",
            "diff.local.textconv",
            "diff.local.external",
            "diff.local.command",
            "merge.local.driver",
            "core.alternaterefscommand",
            "core.sshcommand",
            "core.gitproxy",
            "extensions.worktreeconfig",
            "url.https://example.invalid/.insteadof",
        ] {
            assert!(prohibited_git_config_key(key), "missed {key}");
        }
        for key in [
            "user.name",
            "remote.origin.url",
            "branch.main.merge",
            "diff.local.tool",
            "merge.local.name",
            "core.filemode",
        ] {
            assert!(!prohibited_git_config_key(key), "rejected {key}");
        }
    }

    #[test]
    fn git_config_hygiene_parses_local_file_without_includes() {
        let repo = tempfile::tempdir().unwrap();
        assert!(
            Command::new("git")
                .args(["init", "-q"])
                .current_dir(repo.path())
                .status()
                .unwrap()
                .success()
        );
        let config_path = repo.path().join(".git/config");
        let original = fs::read_to_string(&config_path).unwrap();

        fs::write(
            &config_path,
            format!(
                "{original}\n[user]\nname = include filter. external textconv driver sshCommand insteadOf\n[remote \"description\"]\nurl = https://example.invalid/filter./driver/sshCommand/insteadOf\n"
            ),
        )
        .unwrap();
        assert!(preflight_git_hygiene(repo.path()).is_ok());

        fs::write(
            &config_path,
            format!("{original}\n[include]\npath = /path/that/must/not/be/read\n"),
        )
        .unwrap();
        assert!(matches!(
            preflight_git_hygiene(repo.path()),
            Err(VerifyError::Conflict(message)) if message.contains("unsafe git config key include.path")
        ));

        fs::write(&config_path, format!("{original}\n[]\n")).unwrap();
        assert!(matches!(
            preflight_git_hygiene(repo.path()),
            Err(VerifyError::CommandFailed(message)) if message.contains("invalid or unreadable git config")
        ));
    }

    #[test]
    fn schema_two_parser_is_shell_free_and_preserves_quoted_arguments() {
        assert_eq!(
            parse_v2_command("echo 'two words'").unwrap(),
            vec!["echo", "two words"]
        );
        for command in [
            "echo ok; true",
            "echo > file",
            "echo\\unsafe",
            "echo 'unfinished",
        ] {
            assert!(parse_v2_command(command).is_err(), "accepted {command:?}");
        }
    }

    #[test]
    fn cargo_policy_rejects_unsafe_flags_and_unapproved_tools() {
        for command in [
            "cargo",
            "cargo +stable test",
            "cargo test --config=x",
            "cargo test -C/worktree",
            "cargo test -Zfoo",
        ] {
            assert!(parse_v2_command(command).is_err(), "accepted {command:?}");
        }
        let unsafe_allow = serde_json::json!({"allow": [["sh", "-c"]]});
        assert!(parse_ticket_policy(&unsafe_allow).is_err());
        let invalid_vendor_argv = vec!["cargo".to_owned(), "test".to_owned(), "--open".to_owned()];
        assert!(validate_cargo_argv(&invalid_vendor_argv, "test").is_err());
        let defaults = serde_json::json!({"allow": [["true"]]});
        let (cwd, allow, bind_commit) = parse_ticket_policy(&defaults).unwrap();
        assert_eq!(cwd, ".");
        assert_eq!(allow, vec![vec!["true"]]);
        assert!(bind_commit);
    }

    #[test]
    fn policy_paths_are_contained_and_vendor_roots_are_disjoint() {
        let target = tempfile::tempdir().unwrap();
        let policy = tempfile::tempdir().unwrap();
        let vendor = tempfile::tempdir().unwrap();
        std::fs::create_dir(target.path().join("project")).unwrap();
        let target_root = std::fs::canonicalize(target.path()).unwrap();
        assert_eq!(
            validate_policy_cwd(&target_root, "project").unwrap(),
            target_root.join("project")
        );
        assert!(validate_policy_cwd(&target_root, "../outside").is_err());
        assert!(matches!(
            validate_policy_cwd(&target_root, "missing"),
            Err(VerifyError::NotFound(_))
        ));
        assert!(validate_vendor_dir(vendor.path(), &target_root, policy.path()).is_ok());
        assert!(validate_vendor_dir(target.path(), &target_root, policy.path()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn descriptor_store_opening_and_receipt_reads_reject_symlinks() {
        use std::{os::fd::AsFd, os::unix::fs::symlink};

        let parent = tempfile::tempdir().unwrap();
        let target = parent.path().join("target");
        let outside = parent.path().join("outside");
        fs::create_dir(&target).unwrap();
        fs::create_dir(&outside).unwrap();
        symlink(&outside, target.join(".espalier")).unwrap();
        let rejected = open_target_descriptors(&target).err().unwrap();
        assert!(matches!(rejected, VerifyError::Conflict(_)));
        assert!(!outside.join("locks").exists());

        fs::remove_file(target.join(".espalier")).unwrap();
        fs::create_dir(target.join(".espalier")).unwrap();
        fs::create_dir(target.join(".espalier/locks")).unwrap();
        symlink(&outside, target.join("cwd-link")).unwrap();
        let descriptors = open_target_descriptors(&target).unwrap();
        let rejected = open_directory_at(descriptors._root.as_fd(), "cwd-link", false)
            .err()
            .unwrap();
        assert!(matches!(rejected, VerifyError::Conflict(_)));

        fs::rename(target.join(".espalier"), target.join(".espalier-original")).unwrap();
        fs::create_dir(target.join(".espalier")).unwrap();
        fs::create_dir(target.join(".espalier/locks")).unwrap();
        let rejected = check_target_root_identity(&descriptors, &target)
            .err()
            .unwrap();
        assert!(matches!(rejected, VerifyError::Conflict(_)));
        let descriptors = open_target_descriptors(&target).unwrap();

        let lock_sentinel = outside.join("lock");
        fs::write(&lock_sentinel, "external lock sentinel\n").unwrap();
        symlink(&lock_sentinel, target.join(".espalier/locks/.lock")).unwrap();
        let rejected = FileLock::acquire_at_fd(
            descriptors.locks.as_fd(),
            ".lock",
            LockMode::Exclusive,
            Duration::from_millis(10),
        )
        .err()
        .unwrap();
        assert!(rejected.to_string().contains("symlink"));
        assert_eq!(
            fs::read_to_string(&lock_sentinel).unwrap(),
            "external lock sentinel\n"
        );
        fs::remove_file(target.join(".espalier/locks/.lock")).unwrap();

        let sentinel = outside.join("receipts.jsonl");
        fs::write(&sentinel, "external sentinel\n").unwrap();
        symlink(&sentinel, target.join(".espalier/receipts.jsonl")).unwrap();
        let rejected = read_receipts_at(descriptors.espalier.as_fd())
            .err()
            .unwrap();
        assert!(matches!(rejected, VerifyError::Conflict(_)));
        assert_eq!(fs::read_to_string(sentinel).unwrap(), "external sentinel\n");
    }

    #[test]
    fn output_digest_reader_errors_are_not_replaced_with_empty_hashes() {
        struct BrokenReader;
        impl std::io::Read for BrokenReader {
            fn read(&mut self, _buffer: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("fixture read failure"))
            }
        }

        assert!(hash_pipe(BrokenReader).is_err());
    }
}
pub(crate) fn check_seeds(store: &Store) -> Result<Vec<String>> {
    let path = store.root.join(".seeds/issues.jsonl");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let issues: Vec<serde_json::Value> = records(&path).context("reading seeds issues")?;
    let ids: BTreeSet<_> = issues.iter().filter_map(|v| v["id"].as_str()).collect();
    let links: Vec<Attachment> = records(&store.dir().join("attachments.jsonl"))?;
    Ok(links
        .iter()
        .filter_map(|link| {
            link.target
                .strip_prefix("seeds:")
                .filter(|id| !ids.contains(id))
                .map(|_| {
                    format!(
                        "{} {} references missing {}",
                        link.kind, link.id, link.target
                    )
                })
        })
        .collect())
}
fn context_record(store: &Store, target: &str) -> Result<serde_json::Value> {
    let (tool, id) = target.split_once(':').context("invalid context target")?;
    let mut paths = Vec::new();
    if tool == "scion" {
        paths.push(store.root.join(".scion/handoffs.jsonl"));
    }
    if tool == "mulch" {
        let dir = store.root.join(".mulch/expertise");
        if dir.is_dir() {
            for entry in fs::read_dir(dir)? {
                let path = entry?.path();
                if path.extension().is_some_and(|x| x == "jsonl") {
                    paths.push(path);
                }
            }
        }
    }
    paths.sort();
    let mut found = None;
    for path in paths {
        for value in records::<serde_json::Value>(&path)? {
            if value["id"] == id {
                found = Some(value);
            }
        }
    }
    found.with_context(|| format!("context '{target}' not found"))
}
pub(crate) fn dispatch(store: &Store, id: &str, embed: bool) -> Result<serde_json::Value> {
    let kind = resolve(store, id)?;
    let spec = spec_for(store, kind, id)?;
    let plan = if matches!(kind, Kind::Plan) {
        Some(store.read_plan(id)?)
    } else {
        None
    };
    let goal = plan
        .as_ref()
        .map(|p| p.summary.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| spec.as_ref().map(|s| s.objective.as_str()))
        .unwrap_or("");
    let steps = plan.as_ref().map(|p| p.steps.clone()).unwrap_or_default();
    let acceptance = spec
        .as_ref()
        .map(|s| {
            s.acceptance
                .iter()
                .filter(|s| s.starts_with("cmd:"))
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let constraints = spec
        .as_ref()
        .map(|s| s.constraints.clone())
        .unwrap_or_default();
    let links: Vec<Attachment> = records(&store.dir().join("attachments.jsonl"))?;
    let relevant = links
        .iter()
        .filter(|l| {
            (l.kind == kind_name(kind) && l.id == id)
                || spec
                    .as_ref()
                    .is_some_and(|s| l.kind == "spec" && l.id == s.id)
        })
        .collect::<Vec<_>>();
    let mut context_text = String::new();
    if embed {
        for link in relevant {
            if link.target.starts_with("mulch:") || link.target.starts_with("scion:") {
                let context = context_record(store, &link.target)?;
                context_text.push_str(&format!(
                    "\n\nContext ({}, {}):\n```json\n{}\n```",
                    link.target,
                    serde_json::to_value(link.role)?.as_str().unwrap_or(""),
                    serde_json::to_string_pretty(&context)?
                ));
            }
        }
    }
    let brief = format!(
        "# Goal\n\n{goal}{context_text}\n\n# Steps\n\n{}\n\n# Machine-Checkable Acceptance\n\n{}\n\n# Red Lines\n\n{}",
        bullets(&steps),
        bullets(&acceptance),
        bullets(&constraints)
    );
    Ok(serde_json::json!({"id":id,"brief":brief}))
}
fn bullets(items: &[String]) -> String {
    if items.is_empty() {
        "- None specified".into()
    } else {
        items
            .iter()
            .map(|s| format!("- {s}"))
            .collect::<Vec<_>>()
            .join("\n")
    }
}
