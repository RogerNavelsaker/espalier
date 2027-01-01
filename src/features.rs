use super::*;
use rhizome::verify::{Receipt, VerifyReport};
use std::{collections::BTreeSet, process::Command};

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
pub(crate) struct VerifyOptions {
    pub spec_root: Option<PathBuf>,
    pub policy_ref: Option<String>,
    pub require_commit: Option<String>,
    pub allow_dirty: bool,
    pub timeout: Option<u64>,
    pub cargo_vendor_dir: Option<PathBuf>,
}

pub(crate) fn verify_with_options(
    store: &Store,
    id: &str,
    options: VerifyOptions,
) -> Result<serde_json::Value> {
    if options.timeout == Some(0) {
        bail!("invalid timeout: must be greater than zero");
    }
    let target_ticket = [Kind::Spec, Kind::Plan].iter().any(|kind| {
        records::<serde_json::Value>(&store.path(*kind, ""))
            .is_ok_and(|records| records.iter().any(|record| record["ticket"].is_object()))
    });
    let gated_options = options.spec_root.is_some()
        || options.policy_ref.is_some()
        || options.require_commit.is_some()
        || options.allow_dirty
        || options.timeout.is_some()
        || options.cargo_vendor_dir.is_some();
    if options.policy_ref.is_some() && options.spec_root.is_none() {
        bail!("--policy-ref cannot be used without --spec-root");
    }
    if target_ticket && options.spec_root.is_none() {
        bail!("ticket-bearing spec requires --spec-root");
    }
    if gated_options {
        if options.spec_root.is_none() {
            bail!("gated verification requires --spec-root");
        }
        if options.policy_ref.is_none() {
            bail!("gated verification requires --policy-ref");
        }
        bail!("gated verification is unavailable; refusing to run the legacy verifier");
    }
    verify(store, id)
}

pub(crate) fn verify(store: &Store, id: &str) -> Result<serde_json::Value> {
    let _lock = store.lock()?;
    let kind = resolve(store, id)?;
    let cmds = commands(store, kind, id)?;
    let mut new = Vec::new();
    for command in cmds {
        let (hash, commit) = snapshot(store, kind, id)?;
        let result = Command::new("sh")
            .args(["-c", &command])
            .current_dir(&store.root)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .with_context(|| format!("running acceptance command: {command}"))?;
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
        bail!("gated tasks require orca-ops accept / pr-ship --espalier-id, or explicit coordinator --force");
    }

    let receipts: Vec<Receipt> = records(&store.dir().join("receipts.jsonl"))?;
    if receipts
        .iter()
        .any(|r| r.kind == kind_name(kind) && r.id == id && r.schema >= 2)
    {
        bail!("gated tasks require orca-ops accept / pr-ship --espalier-id, or explicit coordinator --force");
    }

    let cmds = commands(store, kind, id)?;
    if cmds.is_empty() {
        return Ok(());
    }
    let (hash, _) = snapshot(store, kind, id)?;
    for command in cmds {
        let receipt = receipts.iter().rev().find(|r| {
            r.schema < 2
                && r.kind == kind_name(kind)
                && r.id == id
                && r.command == command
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
