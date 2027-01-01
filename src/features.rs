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
        let contents = fs::read_to_string(&path)
            .map_err(|error| VerifyError::Conflict(format!("cannot inspect {name}: {error}")))?;
        if name == "config" {
            let lower = contents.to_ascii_lowercase();
            let forbidden = [
                "include",
                "filter.",
                "external",
                "textconv",
                "driver",
                "alternaterefscommand",
                "sshcommand",
                "gitproxy",
                "insteadof",
                "worktreeconfig",
            ];
            if forbidden
                .iter()
                .any(|key| lower.contains(&key.to_ascii_lowercase()))
            {
                return Err(VerifyError::Conflict("unsafe git config; remove includes, filters, external commands, or repository overrides".into()));
            }
        } else if contents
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

fn validate_trusted_policy(
    target_store: &Store,
    id: &str,
    spec_root: &Path,
    policy_ref: &str,
    require_commit: Option<&str>,
) -> std::result::Result<VerifyMode, VerifyError> {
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
    if !([
        "refs/remotes/origin/main",
        "refs/remotes/origin/master",
        "refs/remotes/upstream/main",
        "refs/remotes/upstream/master",
    ]
    .contains(&policy_ref))
        && !(policy_ref.len() == 40 && policy_ref.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err(VerifyError::Usage(
            "--policy-ref must be a full trusted remote ref or 40-character commit SHA".into(),
        ));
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
    if policy_commit.len() != 40 || !policy_commit.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(VerifyError::Conflict(
            "policy ref did not resolve to a SHA-1 commit".into(),
        ));
    }
    if !git_text(&policy_root, &["rev-parse", "HEAD"])?.eq(&policy_commit) {
        return Err(VerifyError::Conflict(format!(
            "spec-root HEAD != {policy_ref}; update the trusted policy checkout before verify"
        )));
    }
    let policy_status = git_text(
        &policy_root,
        &["status", "--porcelain", "--untracked-files=all"],
    )?;
    if !policy_status.is_empty() {
        return Err(VerifyError::Conflict(
            "trusted policy checkout is not clean".into(),
        ));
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

    if let Some(required) = require_commit {
        if required.len() != 40 || !required.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(VerifyError::Usage(
                "--require-commit must be a 40-character SHA-1 commit".into(),
            ));
        }
        let target_commit = git_text(&target_root, &["rev-parse", "HEAD"])?;
        if target_commit != required {
            return Err(VerifyError::Conflict(format!(
                "target HEAD {target_commit} does not match --require-commit {required}"
            )));
        }
    }

    let mut matching = Vec::new();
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
            if record["id"] == id {
                matching.push(record);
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
    let (mode, commit_binding_required) = if let Some(ticket) = matching[0].get("ticket") {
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
        (
            VerifyMode::V2Gated,
            ticket
                .get("bind_commit")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
        )
    } else {
        (VerifyMode::V1Gated, true)
    };
    if commit_binding_required && require_commit.is_none() {
        return Err(VerifyError::Conflict(
            "gated verification requires --require-commit".into(),
        ));
    }
    Ok(mode)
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
    let mode = if gated_options {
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
        validate_trusted_policy(
            store,
            id,
            spec_root,
            policy_ref,
            options.require_commit.as_deref(),
        )?
    } else {
        VerifyMode::V1Ungated
    };
    match mode {
        VerifyMode::V1Ungated => match options.timeout {
            Some(timeout) => {
                verify_with_timeout(store, id, Some(Duration::from_secs(timeout)), true)
            }
            None => verify(store, id),
        },
        VerifyMode::V1Gated | VerifyMode::V2Gated => Err(VerifyError::CommandFailed(format!(
            "{mode:?} command execution is disabled in this pass"
        ))
        .into()),
    }
}

pub(crate) fn verify(store: &Store, id: &str) -> Result<serde_json::Value> {
    verify_with_timeout(store, id, None, true)
}

fn verify_with_timeout(
    store: &Store,
    id: &str,
    timeout: Option<Duration>,
    inspect_ungated_ticket: bool,
) -> Result<serde_json::Value> {
    let _lock = store.lock()?;
    if inspect_ungated_ticket {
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
