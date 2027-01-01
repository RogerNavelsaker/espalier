mod features;

use anyhow::{Context, Result, bail};
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use rhizome::{
    index::{self, Source, SourceRecord},
    jsonl,
    lock::{FileLock, LockMode},
    output::{Envelope, ErrorCode, ExitCode, OutputArgs, OutputMode, emit_failure},
    ui::{self, Style},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const INDEX_SCHEMA_VERSION: u32 = 1;

#[derive(Parser)]
#[command(name = "espalier", version, about = "Git-native specs and plans CLI")]
struct Cli {
    #[command(flatten)]
    output: OutputArgs,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Init,
    Doctor,
    MergeDriver {
        base: PathBuf,
        ours: PathBuf,
        theirs: PathBuf,
        path: Option<PathBuf>,
    },
    Capabilities,
    Completions {
        #[arg(value_enum)]
        shell: rhizome::completions::CompletionShell,
    },
    Validate {
        #[arg(long)]
        check_seeds: bool,
    },
    Verify {
        id: String,
        #[arg(long)]
        spec_root: Option<PathBuf>,
        #[arg(long)]
        policy_ref: Option<String>,
        #[arg(long)]
        require_commit: Option<String>,
        #[arg(long)]
        allow_dirty: bool,
        #[arg(long)]
        timeout: Option<u64>,
        #[arg(long)]
        cargo_vendor_dir: Option<PathBuf>,
    },
    Attach {
        id: String,
        target: String,
        #[arg(long, value_enum)]
        role: features::Role,
    },
    Dispatch {
        id: String,
        #[arg(long)]
        embed_context: bool,
    },
    Spec {
        #[command(subcommand)]
        command: SpecCommand,
    },
    Plan {
        #[command(subcommand)]
        command: PlanCommand,
    },
    Event {
        #[command(subcommand)]
        command: EventCommand,
    },
    Audit,
    Ready,
    Search {
        query: String,
    },
    Stats,
    Prime,
    Timeline {
        id: Option<String>,
    },
}

#[derive(Subcommand)]
enum SpecCommand {
    Create {
        id: String,
        #[arg(long)]
        title: String,
        #[arg(long)]
        seed: Option<String>,
        #[arg(long)]
        objective: Option<String>,
        #[arg(long = "constraint")]
        constraints: Vec<String>,
        #[arg(long = "acceptance")]
        acceptance: Vec<String>,
        #[arg(long = "reference")]
        references: Vec<String>,
    },
    Update {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        seed: Option<String>,
        #[arg(long, value_enum)]
        status: Option<Status>,
        #[arg(long)]
        objective: Option<String>,
        #[arg(long)]
        summary: Option<String>,
        #[arg(long = "constraint")]
        constraints: Vec<String>,
        #[arg(long = "acceptance")]
        acceptance: Vec<String>,
        #[arg(long = "reference")]
        references: Vec<String>,
    },
    List {
        #[arg(long, value_enum)]
        status: Option<Status>,
        #[arg(long)]
        seed: Option<String>,
    },
    Show {
        id: String,
    },
    Start {
        id: String,
    },
    Complete {
        id: String,
        #[arg(long)]
        summary: String,
        #[arg(long)]
        force: bool,
    },
    Resume {
        id: String,
    },
}
#[derive(Subcommand)]
enum PlanCommand {
    Create {
        id: String,
        #[arg(long)]
        title: String,
        #[arg(long)]
        seed: Option<String>,
        #[arg(long)]
        spec: Option<String>,
        #[arg(long)]
        summary: Option<String>,
        #[arg(long = "step")]
        steps: Vec<String>,
    },
    Update {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        seed: Option<String>,
        #[arg(long)]
        spec: Option<String>,
        #[arg(long, value_enum)]
        status: Option<Status>,
        #[arg(long)]
        summary: Option<String>,
        #[arg(long = "step")]
        steps: Vec<String>,
    },
    List {
        #[arg(long, value_enum)]
        status: Option<Status>,
        #[arg(long)]
        seed: Option<String>,
        #[arg(long)]
        spec: Option<String>,
    },
    Block {
        id: String,
        #[arg(long)]
        reason: String,
    },
    Show {
        id: String,
    },
    Start {
        id: String,
    },
    Complete {
        id: String,
        #[arg(long)]
        summary: String,
        #[arg(long)]
        force: bool,
    },
    Resume {
        id: String,
    },
}
#[derive(Subcommand)]
enum EventCommand {
    List,
}
#[derive(Subcommand)]
enum ArtifactCommand {
    Create {
        id: String,
        #[arg(long)]
        title: String,
        #[arg(long)]
        seed: Option<String>,
        #[arg(long)]
        spec: Option<String>,
        #[arg(long)]
        objective: Option<String>,
        #[arg(long)]
        summary: Option<String>,
        #[arg(long = "constraint")]
        constraints: Vec<String>,
        #[arg(long = "acceptance")]
        acceptance: Vec<String>,
        #[arg(long = "reference")]
        references: Vec<String>,
        #[arg(long = "step")]
        steps: Vec<String>,
    },
    Update {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        seed: Option<String>,
        #[arg(long)]
        spec: Option<String>,
        #[arg(long, value_enum)]
        status: Option<Status>,
        #[arg(long)]
        objective: Option<String>,
        #[arg(long)]
        summary: Option<String>,
        #[arg(long = "constraint")]
        constraints: Vec<String>,
        #[arg(long = "acceptance")]
        acceptance: Vec<String>,
        #[arg(long = "reference")]
        references: Vec<String>,
        #[arg(long = "step")]
        steps: Vec<String>,
    },
    Show {
        id: String,
    },
    List {
        #[arg(long, value_enum)]
        status: Option<Status>,
        #[arg(long)]
        seed: Option<String>,
        #[arg(long)]
        spec: Option<String>,
    },
    Start {
        id: String,
    },
    Complete {
        id: String,
        #[arg(long)]
        summary: String,
        force: bool,
    },
    Block {
        id: String,
        #[arg(long)]
        reason: String,
    },
    Resume {
        id: String,
    },
}

impl From<SpecCommand> for ArtifactCommand {
    fn from(c: SpecCommand) -> Self {
        match c {
            SpecCommand::Create {
                id,
                title,
                seed,
                objective,
                constraints,
                acceptance,
                references,
            } => Self::Create {
                id,
                title,
                seed,
                objective,
                constraints,
                acceptance,
                references,
                spec: None,
                summary: None,
                steps: vec![],
            },
            SpecCommand::Update {
                id,
                title,
                seed,
                status,
                objective,
                summary,
                constraints,
                acceptance,
                references,
            } => Self::Update {
                id,
                title,
                seed,
                status,
                objective,
                summary,
                constraints,
                acceptance,
                references,
                spec: None,
                steps: vec![],
            },
            SpecCommand::List { status, seed } => Self::List {
                status,
                seed,
                spec: None,
            },
            SpecCommand::Show { id } => Self::Show { id },
            SpecCommand::Start { id } => Self::Start { id },
            SpecCommand::Resume { id } => Self::Resume { id },
            SpecCommand::Complete { id, summary, force } => Self::Complete { id, summary, force },
        }
    }
}
impl From<PlanCommand> for ArtifactCommand {
    fn from(c: PlanCommand) -> Self {
        match c {
            PlanCommand::Create {
                id,
                title,
                seed,
                spec,
                summary,
                steps,
            } => Self::Create {
                id,
                title,
                seed,
                spec,
                summary,
                steps,
                objective: None,
                constraints: vec![],
                acceptance: vec![],
                references: vec![],
            },
            PlanCommand::Update {
                id,
                title,
                seed,
                spec,
                status,
                summary,
                steps,
            } => Self::Update {
                id,
                title,
                seed,
                spec,
                status,
                summary,
                steps,
                objective: None,
                constraints: vec![],
                acceptance: vec![],
                references: vec![],
            },
            PlanCommand::List { status, seed, spec } => Self::List { status, seed, spec },
            PlanCommand::Block { id, reason } => Self::Block { id, reason },
            PlanCommand::Show { id } => Self::Show { id },
            PlanCommand::Start { id } => Self::Start { id },
            PlanCommand::Resume { id } => Self::Resume { id },
            PlanCommand::Complete { id, summary, force } => Self::Complete { id, summary, force },
        }
    }
}
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
enum Status {
    Draft,
    Active,
    Blocked,
    Done,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Spec {
    id: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    seed: Option<String>,
    status: Status,
    created_at: String,
    updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    completed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    completion_summary: Option<String>,
    objective: String,
    constraints: Vec<String>,
    acceptance: Vec<String>,
    references: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Plan {
    id: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    seed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spec: Option<String>,
    status: Status,
    created_at: String,
    updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    completed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    completion_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    block_reason: Option<String>,
    summary: String,
    steps: Vec<String>,
}

#[derive(Clone, Copy)]
enum Kind {
    Spec,
    Plan,
}

struct Store {
    root: PathBuf,
}
impl Store {
    fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    fn dir(&self) -> PathBuf {
        self.root.join(".espalier")
    }
    fn path(&self, kind: Kind, _id: &str) -> PathBuf {
        self.dir().join(match kind {
            Kind::Spec => "specs.jsonl",
            Kind::Plan => "plans.jsonl",
        })
    }
    fn body_path(&self, kind: Kind, id: &str) -> PathBuf {
        self.dir()
            .join("docs")
            .join(match kind {
                Kind::Spec => "specs",
                Kind::Plan => "plans",
            })
            .join(format!("{id}.md"))
    }
    fn existing_body(&self, kind: Kind, id: &str) -> PathBuf {
        let path = self.body_path(kind, id);
        if path.exists() {
            path
        } else {
            self.dir().join("docs").join(format!("{id}.md"))
        }
    }
    fn lock(&self) -> Result<FileLock> {
        Ok(FileLock::acquire(
            self.dir().join("locks").join(".lock"),
            LockMode::Exclusive,
            Duration::from_secs(5),
        )?)
    }
    fn init(&self) -> Result<()> {
        fs::create_dir_all(self.dir().join("locks"))?;
        let _lock = self.lock()?;
        for directory in ["docs/specs", "docs/plans", "templates"] {
            fs::create_dir_all(self.dir().join(directory))?;
        }
        write_if_absent(&self.dir().join("events.jsonl"), "")?;
        write_if_absent(
            &self.dir().join("README.md"),
            "# .espalier\n\nManaged repo-local specs and plans.\n",
        )?;
        write_if_absent(
            &self.dir().join(".gitignore"),
            "*\n!README.md\n!.gitignore\n!specs.jsonl\n!plans.jsonl\n!events.jsonl\n!receipts.jsonl\n!attachments.jsonl\n!docs/\n!docs/**\n!templates/\n!templates/**\n",
        )?;
        let ignore = self.dir().join(".gitignore");
        let mut contents = fs::read_to_string(&ignore)?;
        if !contents.lines().any(|line| line == "!events.jsonl") {
            contents.push_str("\n!events.jsonl\n");
            jsonl::atomic_write(&ignore, contents.as_bytes())?;
        }
        for name in ["receipts.jsonl", "attachments.jsonl"] {
            let entry = format!("!{name}");
            if !contents.lines().any(|line| line == entry) {
                contents.push_str(&format!("\n{entry}\n"));
            }
        }
        jsonl::atomic_write(&ignore, contents.as_bytes())?;
        write_if_absent(&self.path(Kind::Spec, ""), "")?;
        write_if_absent(&self.path(Kind::Plan, ""), "")?;
        Ok(())
    }
    fn read_spec(&self, id: &str) -> Result<Spec> {
        self.read(Kind::Spec, id)
    }
    fn read_plan(&self, id: &str) -> Result<Plan> {
        self.read(Kind::Plan, id)
    }
    fn read<T: for<'de> Deserialize<'de> + Serialize>(&self, kind: Kind, id: &str) -> Result<T> {
        validate_id(id)?;
        let text = fs::read_to_string(self.path(kind, id))?;
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let mut value: serde_json::Value = serde_json::from_str(line)
                .with_context(|| format!("corrupt {} JSONL", kind_name(kind)))?;
            if value["id"] == id {
                let body = fs::read_to_string(self.existing_body(kind, id)).with_context(|| {
                    format!("{} '{}' is missing Markdown body", kind_name(kind), id)
                })?;
                let header = format!("# {}", value["title"].as_str().unwrap_or(id));
                let content = body
                    .split_once('\n')
                    .filter(|(first, _)| *first == header)
                    .map(|(_, rest)| rest)
                    .unwrap_or(&body)
                    .trim()
                    .to_owned();
                value[if matches!(kind, Kind::Spec) {
                    "objective"
                } else {
                    "summary"
                }] = content.into();
                return Ok(serde_json::from_value(value)?);
            }
        }
        bail!("{} '{}' not found", kind_name(kind), id)
    }
    fn write<T: Serialize>(&self, kind: Kind, id: &str, value: &T) -> Result<()> {
        validate_id(id)?;
        fs::create_dir_all(self.body_path(kind, id).parent().unwrap())?;
        let path = self.path(kind, id);
        let mut records = fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(serde_json::from_str::<serde_json::Value>)
            .collect::<std::result::Result<Vec<_>, _>>()?;
        records.retain(|record| record["id"] != id);
        let mut metadata = serde_json::to_value(value)?;
        let body = metadata
            .as_object_mut()
            .unwrap()
            .remove(if matches!(kind, Kind::Spec) {
                "objective"
            } else {
                "summary"
            })
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        records.push(metadata);
        records.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        let lines = records
            .iter()
            .map(serde_json::Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        jsonl::atomic_write(
            self.body_path(kind, id),
            format!(
                "# {}\n\n{}\n",
                serde_json::to_value(value)?["title"].as_str().unwrap_or(id),
                body
            )
            .as_bytes(),
        )?;
        jsonl::atomic_write(path, lines.as_bytes())?;
        let event = serde_json::json!({"timestamp":timestamp(),"kind":kind_name(kind),"id":id,"status":serde_json::to_value(value)?["status"]});
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir().join("events.jsonl"))?;
        writeln!(file, "{event}")?;
        Ok(())
    }
    fn validate(&self) -> Result<Vec<String>> {
        let mut problems = Vec::new();
        let mut expected = std::collections::BTreeSet::new();
        for kind in [Kind::Spec, Kind::Plan] {
            let path = self.path(kind, "");
            if !path.exists() {
                problems.push(format!("missing {}", path.display()));
                continue;
            }
            for line in fs::read_to_string(path)?
                .lines()
                .filter(|line| !line.trim().is_empty())
            {
                let value: serde_json::Value = serde_json::from_str(line)?;
                let id = value["id"].as_str().unwrap_or_default();
                validate_id(id)?;
                expected.insert(self.existing_body(kind, id));
                if !self.existing_body(kind, id).is_file() {
                    problems.push(format!("missing Markdown body for {id}"));
                }
            }
        }
        for sub in ["", "specs", "plans"] {
            let docs = self.dir().join("docs").join(sub);
            if docs.exists() {
                for entry in fs::read_dir(docs)? {
                    let path = entry?.path();
                    if path.extension().is_some_and(|ext| ext == "md") && !expected.contains(&path)
                    {
                        problems.push(format!("orphan Markdown body {}", path.display()));
                    }
                }
            }
        }
        Ok(problems)
    }
    async fn list(
        &self,
        kind: Kind,
        status: Option<Status>,
        seed: Option<&str>,
        spec: Option<&str>,
    ) -> Result<Vec<serde_json::Value>> {
        if !self.dir().exists() {
            bail!(".espalier is not initialized; run `espalier init` first");
        }
        let _lock = self.lock()?;
        let mut records = Vec::new();
        for item_kind in [Kind::Spec, Kind::Plan] {
            let path = self.path(item_kind, "");
            if !path.exists() {
                continue;
            }
            for line in fs::read_to_string(&path)?
                .lines()
                .filter(|line| !line.trim().is_empty())
            {
                let value: serde_json::Value = serde_json::from_str(line)?;
                let id = value["id"].as_str().context("missing id")?;
                let hydrated = match item_kind {
                    Kind::Spec => serde_json::to_value(self.read_spec(id)?)?,
                    Kind::Plan => serde_json::to_value(self.read_plan(id)?)?,
                };
                records.push((item_kind, hydrated));
            }
        }
        let source_records = records
            .iter()
            .map(|(item_kind, value)| {
                Ok(SourceRecord {
                    id: format!(
                        "{}:{}",
                        kind_name(*item_kind),
                        value["id"].as_str().unwrap_or_default()
                    ),
                    content: value.to_string(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let source = self.dir().join("index-source.jsonl");
        jsonl::atomic_write_jsonl(&source, &source_records)?;
        let (database, _) = index::rebuild_if_changed_with_schema_version(
            self.dir().join("index.db"),
            &[Source { path: source }],
            INDEX_SCHEMA_VERSION,
        )
        .await?;
        let connection = database.connect()?;
        let mut rows = connection
            .query("SELECT content FROM records ORDER BY id", ())
            .await?;
        let mut indexed = Vec::new();
        while let Some(row) = rows.next().await? {
            let value: serde_json::Value = serde_json::from_str(&row.get::<String>(0)?)?;
            let matches_kind = match kind {
                Kind::Spec => value.get("objective").is_some(),
                Kind::Plan => value.get("steps").is_some(),
            };
            if !matches_kind
                || status.is_some_and(|s| value["status"] != s.to_string())
                || seed.is_some_and(|s| value["seed"] != s)
                || spec.is_some_and(|s| value["spec"] != s)
            {
                continue;
            }
            indexed.push(value);
        }
        Ok(indexed)
    }
    fn check_transition(
        &self,
        kind: Kind,
        id: &str,
        from: Status,
        to: Status,
        summary: Option<&str>,
    ) -> Result<()> {
        let allowed = from == to
            || match kind {
                Kind::Spec => matches!(
                    (from, to),
                    (Status::Draft, Status::Active) | (Status::Active, Status::Done)
                ),
                Kind::Plan => matches!(
                    (from, to),
                    (Status::Draft, Status::Active | Status::Blocked)
                        | (Status::Active, Status::Blocked | Status::Done)
                        | (Status::Blocked, Status::Active | Status::Done)
                ),
            };
        if !allowed {
            bail!(
                "{} cannot transition from {} to {}",
                kind_name(kind),
                from,
                to
            );
        }
        if to == Status::Done {
            if summary.is_none_or(|s| s.trim().is_empty()) {
                bail!("completing a {} requires --summary", kind_name(kind));
            }
            if matches!(kind, Kind::Spec) {
                for line in fs::read_to_string(self.path(Kind::Plan, ""))?
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                {
                    let plan: serde_json::Value = serde_json::from_str(line)?;
                    if plan["spec"] == id && plan["status"] != "done" {
                        bail!("linked plan '{}' is not done", plan["id"]);
                    }
                }
            }
        }
        Ok(())
    }
    fn events(&self) -> Result<Vec<serde_json::Value>> {
        fs::read_to_string(self.dir().join("events.jsonl"))?
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| Ok(serde_json::from_str(l)?))
            .collect()
    }
    fn transition(
        &self,
        kind: Kind,
        id: &str,
        status: Status,
        summary: Option<String>,
        force: bool,
    ) -> Result<serde_json::Value> {
        let _lock = self.lock()?;
        if status == Status::Done && !force {
            features::guard(self, kind, id)?;
        }
        match kind {
            Kind::Spec => {
                let mut record = self.read_spec(id)?;
                self.check_transition(kind, id, record.status, status, summary.as_deref())?;
                record.status = status;
                record.updated_at = timestamp();
                if status == Status::Done {
                    record.completed_at = Some(record.updated_at.clone());
                    record.completion_summary = summary;
                }
                self.write(kind, id, &record)?;
                Ok(serde_json::to_value(record)?)
            }
            Kind::Plan => {
                let mut record = self.read_plan(id)?;
                self.check_transition(kind, id, record.status, status, summary.as_deref())?;
                if status == Status::Blocked
                    && summary.as_deref().is_none_or(|s| s.trim().is_empty())
                {
                    bail!("blocking a plan requires --reason");
                }
                if status == Status::Blocked {
                    record.block_reason = summary.clone();
                } else {
                    record.block_reason = None;
                }
                record.status = status;
                record.updated_at = timestamp();
                if status == Status::Done {
                    record.completed_at = Some(record.updated_at.clone());
                    record.completion_summary = summary;
                }
                self.write(kind, id, &record)?;
                Ok(serde_json::to_value(record)?)
            }
        }
    }
}
fn validate_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.contains("..")
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("invalid id '{id}': expected a slug");
    }
    Ok(())
}
fn write_if_absent(path: &Path, contents: &str) -> Result<()> {
    if !path.exists() {
        jsonl::atomic_write(path, contents.as_bytes())?;
    }
    Ok(())
}
fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Spec => "spec",
        Kind::Plan => "plan",
    }
}
fn status_name(status: Status) -> &'static str {
    match status {
        Status::Draft => "draft",
        Status::Active => "active",
        Status::Blocked => "blocked",
        Status::Done => "done",
    }
}
impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(status_name(*self))
    }
}
fn timestamp() -> String {
    timestamp_at(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    )
}
fn is_stale(value: &str) -> bool {
    let cutoff = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .saturating_sub(30 * 86400);
    value < timestamp_at(cutoff).as_str()
}
fn timestamp_at(secs: u64) -> String {
    // Stable ISO-8601 UTC timestamp without a host-specific dependency.
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = year + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.000Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let quiet_hint = args.iter().any(|arg| arg == "--quiet");
    let mode = match OutputMode::for_stdout(args.iter()) {
        Ok(mode) => mode,
        Err(error) => {
            let _ = emit_failure(
                OutputMode::for_stdout(std::iter::empty::<&str>()).unwrap_or(OutputMode::Json),
                ErrorCode::Usage,
                error.to_string(),
                quiet_hint,
            );
            return std::process::ExitCode::from(ExitCode::Usage as u8);
        }
    };
    let matches = match Cli::command()
        .mut_arg("robot", |a| a.global(true))
        .mut_arg("quiet", |a| a.global(true))
        .mut_arg("format", |a| a.global(true))
        .try_get_matches()
    {
        Ok(matches) => matches,
        Err(error)
            if matches!(
                error.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            ) =>
        {
            error.print().ok();
            return std::process::ExitCode::SUCCESS;
        }
        Err(error) => {
            let _ = emit_failure(mode, ErrorCode::Usage, error.to_string(), quiet_hint);
            return std::process::ExitCode::from(ExitCode::Usage as u8);
        }
    };
    let cli = match <Cli as clap::FromArgMatches>::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(error) => {
            let _ = emit_failure(mode, ErrorCode::Usage, error.to_string(), quiet_hint);
            return std::process::ExitCode::from(ExitCode::Usage as u8);
        }
    };
    let mode = if cli.output.robot || cli.output.format.is_some() {
        cli.output.resolve()
    } else {
        mode
    };
    let command_name = command_name(&cli.command);
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(error) => {
            eprintln!("failed to get current directory: {error}");
            return std::process::ExitCode::from(ExitCode::General as u8);
        }
    };
    if let Command::MergeDriver {
        base,
        ours,
        theirs,
        path: _,
    } = cli.command
    {
        return run_merge_driver(&base, &ours, &theirs);
    }
    let root = rhizome::StoreRef::discover(&cwd, "espalier", ".espalier")
        .map(|store| store.root)
        .unwrap_or(cwd);
    let store = Store::new(root);
    let result: Result<serde_json::Value> = async {
        match cli.command {
            Command::Init => {
                store.init()?;
                let store_dir = store.dir();
                let repo_root = store_dir.parent().unwrap_or(&store.root);
                configure_git_merge_driver(repo_root)?;
                Ok(serde_json::json!({"root":".","espalierDir":".espalier"}))
            }
            Command::Doctor => {
                let sources = vec![Source {
                    path: store.dir().join("index-source.jsonl"),
                }];
                let report = rhizome::doctor::doctor(store.dir(), store.dir().join("locks/.lock"), store.dir().join("index.db"), &sources, INDEX_SCHEMA_VERSION).await?;
                let store_dir = store.dir();
                let repo_root = store_dir.parent().unwrap_or(&store.root);
                let merge_strategy = check_merge_strategy(repo_root);
                Ok(serde_json::json!({
                    "storeRootExists": report.store_root_exists,
                    "lockWritable": report.lock_writable,
                    "indexFresh": report.index_fresh,
                    "schemaVersion": report.schema_version,
                    "mergeStrategy": merge_strategy,
                }))
            }
            Command::MergeDriver { .. } => unreachable!("handled before store discovery"),
            Command::Capabilities => {
                if !cli.output.quiet {
                    let caps = rhizome::capabilities::from_clap("espalier", &Cli::command());
                    print!("{}", rhizome::capabilities::format_capabilities(&caps, mode)?);
                }
                Ok(serde_json::Value::Null)
            }
            Command::Completions { shell } => {
                if !cli.output.quiet {
                    let mut output = Vec::new();
                    rhizome::completions::generate_completions(&mut Cli::command(), shell, &mut output);
                    print!("{}", String::from_utf8(output)?);
                }
                Ok(serde_json::Value::Null)
            }
            Command::Validate { check_seeds } => { let mut problems = store.validate()?; if check_seeds { problems.extend(features::check_seeds(&store)?); } Ok(serde_json::json!({"valid":problems.is_empty(),"problems":problems})) }
            Command::Verify {
                id,
                spec_root,
                policy_ref,
                require_commit,
                allow_dirty,
                timeout,
                cargo_vendor_dir,
            } => features::verify_with_options(
                &store,
                &id,
                features::VerifyOptions {
                    spec_root,
                    policy_ref,
                    require_commit,
                    allow_dirty,
                    timeout,
                    cargo_vendor_dir,
                },
            ),
            Command::Attach { id, target, role } => features::attach(&store, &id, &target, role),
            Command::Dispatch { id, embed_context } => features::dispatch(&store, &id, embed_context),
            Command::Event { command: EventCommand::List } => { let events = store.events()?; Ok(serde_json::json!({"events": events, "count":events.len()})) }
            Command::Timeline { id } => { let events: Vec<_> = store.events()?.into_iter().filter(|e| id.as_ref().is_none_or(|id| e["id"] == *id)).collect(); Ok(serde_json::json!({"events":events,"count":events.len()})) }
            Command::Audit | Command::Ready | Command::Search { .. } | Command::Stats | Command::Prime => {
                let specs = store.list(Kind::Spec, None, None, None).await?;
                let plans = store.list(Kind::Plan, None, None, None).await?;
                match cli.command {
                    Command::Audit => {
                        let blocked: Vec<_> = plans.iter().filter(|p| p["status"] == "blocked").cloned().collect();
                        let orphaned: Vec<_> = plans.iter().filter(|p| p["spec"].as_str().is_some_and(|id| !specs.iter().any(|s| s["id"] == id))).cloned().collect();
                        let stale: Vec<_> = specs.iter().chain(plans.iter()).filter(|p| p["status"] == "active" && p["updatedAt"].as_str().is_some_and(is_stale)).cloned().collect();
                        Ok(serde_json::json!({"blocked":blocked,"stale":stale,"orphaned":orphaned}))
                    }
                    Command::Ready => { let ready: Vec<_> = plans.into_iter().filter(|p| p["status"] == "draft" || p["status"] == "active").collect(); Ok(serde_json::json!({"plans":ready,"count":ready.len()})) }
                    Command::Search { query } => { let query = query.to_lowercase(); let items: Vec<_> = specs.into_iter().chain(plans).filter(|p| p.to_string().to_lowercase().contains(&query)).collect(); Ok(serde_json::json!({"results":items,"count":items.len()})) }
                    Command::Stats => Ok(serde_json::json!({"specs":specs.len(),"plans":plans.len(),"blocked":plans.iter().filter(|p| p["status"] == "blocked").count(),"done":plans.iter().filter(|p| p["status"] == "done").count()})),
                    Command::Prime => Ok(serde_json::json!({"specs":specs,"plans":plans})),
                    _ => unreachable!(),
                }
            }
            Command::Spec { .. } | Command::Plan { .. } => {
                let command: ArtifactCommand = match cli.command { Command::Spec { command } => command.into(), Command::Plan { command } => command.into(), _ => unreachable!() };
                let is_spec = command_name.starts_with("spec ");
                let kind = if is_spec { Kind::Spec } else { Kind::Plan };
                match command {
                    ArtifactCommand::Create { id, title, seed, spec, objective, summary, constraints, acceptance, references, steps } => {
                        validate_id(&id)?;
                        let _lock = store.lock()?;
                        if let Some(ref linked) = spec && store.read_spec(linked)?.status == Status::Done { bail!("cannot link a new plan to a completed spec"); }
                        if match kind { Kind::Spec => store.read_spec(&id).is_ok(), Kind::Plan => store.read_plan(&id).is_ok() } { bail!("{} '{}' already exists", kind_name(kind), id); }
                        let now = timestamp();
                        let value = match kind {
                            Kind::Spec => serde_json::to_value(Spec { id: id.clone(), title, seed, status: Status::Draft, created_at: now.clone(), updated_at: now, completed_at: None, completion_summary: None, objective: objective.unwrap_or_default(), constraints, acceptance, references })?,
                            Kind::Plan => serde_json::to_value(Plan { id: id.clone(), title, seed, spec, status: Status::Draft, created_at: now.clone(), updated_at: now, completed_at: None, completion_summary: None, block_reason: None, summary: summary.unwrap_or_default(), steps })?,
                        };
                        match kind { Kind::Spec => store.write(kind, &id, &serde_json::from_value::<Spec>(value.clone())?)?, Kind::Plan => store.write(kind, &id, &serde_json::from_value::<Plan>(value.clone())?)? }
                        Ok(serde_json::json!({if is_spec {"spec"} else {"plan"}:value}))
                    }
                    ArtifactCommand::Update { id, title, seed, spec, status, objective, summary, constraints, acceptance, references, steps } => {
                        let _lock = store.lock()?;
                        if status == Some(Status::Done) && (!acceptance.is_empty() || spec.is_some()) { bail!("update acceptance or spec before completing the artifact"); }
                        let value = match kind {
                            Kind::Spec => {
                                if status == Some(Status::Blocked) { bail!("spec status must be draft, active, or done"); }
                                let mut record = store.read_spec(&id)?;
                                if let Some(value) = title { record.title = value; }
                                if seed.is_some() { record.seed = seed; }
                                if let Some(value) = status {
                                    if value == Status::Done && features::has_commands(&store, kind, &id)? { bail!("use complete to finish an artifact with machine-checkable acceptance"); }
                                    store.check_transition(kind, &id, record.status, value, summary.as_deref())?;
                                    record.status = value;
                                    if value == Status::Done { record.completed_at = Some(timestamp()); record.completion_summary = summary.clone(); }
                                }
                                if let Some(value) = objective { record.objective = value; }
                                if !constraints.is_empty() { record.constraints = constraints; }
                                if !acceptance.is_empty() { record.acceptance = acceptance; }
                                if !references.is_empty() { record.references = references; }
                                record.updated_at = timestamp(); store.write(kind, &id, &record)?; serde_json::to_value(record)?
                            }
                            Kind::Plan => {
                                let mut record = store.read_plan(&id)?;
                                if let Some(value) = title { record.title = value; }
                                if seed.is_some() { record.seed = seed; }
                                if let Some(ref linked) = spec {
                                    let linked_spec = store.read_spec(linked)?;
                                    if linked_spec.status == Status::Done && status.unwrap_or(record.status) != Status::Done { bail!("cannot link an unfinished plan to a completed spec"); }
                                }
                                if spec.is_some() { record.spec = spec; }
                                if let Some(value) = status {
                                    if value == Status::Blocked { bail!("use plan block --reason to block a plan"); }
                                    if value == Status::Done && features::has_commands(&store, kind, &id)? { bail!("use complete to finish an artifact with machine-checkable acceptance"); }
                                    store.check_transition(kind, &id, record.status, value, summary.as_deref())?;
                                    record.status = value;
                                    record.block_reason = None;
                                    if value == Status::Done { record.completed_at = Some(timestamp()); record.completion_summary = summary.clone(); }
                                }
                                if let Some(value) = summary { record.summary = value; }
                                if !steps.is_empty() { record.steps = steps; }
                                record.updated_at = timestamp(); store.write(kind, &id, &record)?; serde_json::to_value(record)?
                            }
                        };
                        Ok(serde_json::json!({if is_spec {"spec"} else {"plan"}:value}))
                    }
                    ArtifactCommand::Show { id } => { let value = match kind { Kind::Spec => serde_json::to_value(store.read_spec(&id)?)?, Kind::Plan => serde_json::to_value(store.read_plan(&id)?)? }; Ok(serde_json::json!({if is_spec {"spec"} else {"plan"}:value})) }
                    ArtifactCommand::List { status, seed, spec } => { let records = store.list(kind, status, seed.as_deref(), spec.as_deref()).await?; let key = if is_spec { "specs" } else { "plans" }; Ok(serde_json::json!({key:records,"count":records.len(),"filters":{"status":status,"seed":seed,"spec":spec}})) }
                    ArtifactCommand::Start { id } => { let value = store.transition(kind, &id, Status::Active, None, false)?; Ok(serde_json::json!({if is_spec {"spec"} else {"plan"}:value})) }
                    ArtifactCommand::Complete { id, summary, force } => { let value = store.transition(kind, &id, Status::Done, Some(summary), force)?; Ok(serde_json::json!({if is_spec {"spec"} else {"plan"}:value})) }
                    ArtifactCommand::Block { id, reason } => { if is_spec { bail!("specs cannot be blocked"); } let value = store.transition(kind, &id, Status::Blocked, Some(reason), false)?; Ok(serde_json::json!({"plan":value})) }
                    ArtifactCommand::Resume { id } => { let value = store.transition(kind, &id, Status::Active, None, false)?; Ok(serde_json::json!({if is_spec {"spec"} else {"plan"}:value})) }
                }
            }
        }
    }.await;
    if matches!(command_name, "completions" | "capabilities") && result.is_ok() {
        return std::process::ExitCode::SUCCESS;
    }
    let quiet = cli.output.quiet;
    let machine = matches!(
        mode,
        OutputMode::Json | OutputMode::Robot | OutputMode::Toon
    );
    match result {
        Ok(data) if machine => {
            if !quiet {
                println!(
                    "{}",
                    Envelope::success(data).serialize(mode).unwrap_or_default()
                );
            }
            std::process::ExitCode::SUCCESS
        }
        Ok(data) if command_name == "dispatch" => {
            if !quiet {
                println!("{}", data["brief"].as_str().unwrap_or_default());
            }
            std::process::ExitCode::SUCCESS
        }
        Ok(data) => {
            if !quiet {
                let rows = data
                    .as_object()
                    .map(|object| {
                        object
                            .iter()
                            .map(|(key, value)| {
                                let display = value
                                    .as_str()
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| value.to_string());
                                vec![key.to_owned(), display]
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                println!(
                    "{}\n{}",
                    Style::for_stdout().heading(command_name),
                    ui::table(&["Field", "Value"], &rows)
                );
            }
            std::process::ExitCode::SUCCESS
        }
        Err(error) => {
            let (exit_code, error_code) = classify_error(&error);
            let _ = emit_failure(mode, error_code, format!("{error:#}"), quiet);
            std::process::ExitCode::from(exit_code as u8)
        }
    }
}
fn classify_error(error: &anyhow::Error) -> (ExitCode, ErrorCode) {
    if let Some(verify_error) = error.downcast_ref::<features::VerifyError>() {
        return match verify_error {
            features::VerifyError::Usage(_) => (ExitCode::Usage, ErrorCode::Usage),
            features::VerifyError::NotFound(_) => (ExitCode::NotFound, ErrorCode::NotFound),
            features::VerifyError::Conflict(_) => (ExitCode::Conflict, ErrorCode::Conflict),
            features::VerifyError::CommandFailed(_) => {
                (ExitCode::General, ErrorCode::CommandFailed)
            }
        };
    }
    let message = format!("{error:#}").to_ascii_lowercase();
    if message.contains("requires --spec-root")
        || message.contains("requires --policy-ref")
        || message.contains("cannot be used without --spec-root")
        || message.contains("ticket-bearing spec requires --spec-root")
        || message.contains("invalid timeout")
    {
        (ExitCode::Usage, ErrorCode::Usage)
    } else if message.contains("not found") {
        (ExitCode::NotFound, ErrorCode::NotFound)
    } else if message.contains("already exists")
        || message.contains("invalid transition")
        || message.contains("cannot link")
        || message.contains("cannot be blocked")
        || message.contains("use complete to finish")
        || message.contains("conflict")
    {
        (ExitCode::Conflict, ErrorCode::Conflict)
    } else {
        (ExitCode::General, ErrorCode::CommandFailed)
    }
}
fn command_name(command: &Command) -> &'static str {
    match command {
        Command::Init => "init",
        Command::MergeDriver { .. } => "merge-driver",
        Command::Validate { .. } => "validate",
        Command::Verify { .. } => "verify",
        Command::Attach { .. } => "attach",
        Command::Dispatch { .. } => "dispatch",
        Command::Doctor => "doctor",
        Command::Capabilities => "capabilities",
        Command::Completions { .. } => "completions",
        Command::Event { .. } => "event list",
        Command::Audit => "audit",
        Command::Ready => "ready",
        Command::Search { .. } => "search",
        Command::Stats => "stats",
        Command::Prime => "prime",
        Command::Timeline { .. } => "timeline",
        Command::Spec { command } => match command {
            SpecCommand::Create { .. } => "spec create",
            SpecCommand::Update { .. } => "spec update",
            SpecCommand::Show { .. } => "spec show",
            SpecCommand::List { .. } => "spec list",
            SpecCommand::Start { .. } => "spec start",
            SpecCommand::Complete { .. } => "spec complete",
            SpecCommand::Resume { .. } => "spec resume",
        },
        Command::Plan { command } => match command {
            PlanCommand::Create { .. } => "plan create",
            PlanCommand::Update { .. } => "plan update",
            PlanCommand::Show { .. } => "plan show",
            PlanCommand::List { .. } => "plan list",
            PlanCommand::Start { .. } => "plan start",
            PlanCommand::Complete { .. } => "plan complete",
            PlanCommand::Block { .. } => "plan block",
            PlanCommand::Resume { .. } => "plan resume",
        },
    }
}

fn run_merge_driver(
    base: &std::path::Path,
    ours: &std::path::Path,
    theirs: &std::path::Path,
) -> std::process::ExitCode {
    let read_file = |path: &std::path::Path, label: &str| -> Result<String, String> {
        std::fs::read_to_string(path)
            .map_err(|err| format!("failed to read {label} {}: {err}", path.display()))
    };
    let base_str = match read_file(base, "base") {
        Ok(s) => s,
        Err(msg) => {
            eprintln!("{msg}");
            return std::process::ExitCode::from(ExitCode::Conflict as u8);
        }
    };
    let ours_str = match read_file(ours, "ours") {
        Ok(s) => s,
        Err(msg) => {
            eprintln!("{msg}");
            return std::process::ExitCode::from(ExitCode::Conflict as u8);
        }
    };
    let theirs_str = match read_file(theirs, "theirs") {
        Ok(s) => s,
        Err(msg) => {
            eprintln!("{msg}");
            return std::process::ExitCode::from(ExitCode::Conflict as u8);
        }
    };

    match rhizome::merge::merge_jsonl_3way(&base_str, &ours_str, &theirs_str) {
        Ok(merged) => {
            if let Err(err) = rhizome::jsonl::atomic_write(ours, merged.as_bytes()) {
                eprintln!("failed to write merged output to {}: {err}", ours.display());
                return std::process::ExitCode::from(ExitCode::Conflict as u8);
            }
            std::process::ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{err}");
            std::process::ExitCode::from(ExitCode::Conflict as u8)
        }
    }
}

const ESPALIER_JSONL_ATTR_FILES: &[&str] = &[
    ".espalier/specs.jsonl",
    ".espalier/plans.jsonl",
    ".espalier/receipts.jsonl",
];

fn configure_git_merge_driver(repo_root: &std::path::Path) -> Result<()> {
    let gitattributes_path = repo_root.join(".gitattributes");
    let existing = match std::fs::read_to_string(&gitattributes_path) {
        Ok(s) => s,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err.into()),
    };

    let mut lines: Vec<String> = Vec::new();
    let mut covered = [false; 3];
    for raw_line in existing.lines() {
        let trimmed = raw_line.trim();
        if trimmed == ".espalier/*.jsonl merge=union" {
            continue;
        }
        let mut replaced = false;
        for (idx, file) in ESPALIER_JSONL_ATTR_FILES.iter().enumerate() {
            if let Some(rest) = trimmed.strip_prefix(file)
                && rest.starts_with(char::is_whitespace)
            {
                let attr = rest.trim();
                if attr == "merge=union" || attr == "merge=espalier-jsonl" {
                    lines.push(format!("{file} merge=espalier-jsonl"));
                } else {
                    lines.push(raw_line.to_string());
                }
                covered[idx] = true;
                replaced = true;
                break;
            }
        }
        if !replaced {
            lines.push(raw_line.to_string());
        }
    }
    for (idx, file) in ESPALIER_JSONL_ATTR_FILES.iter().enumerate() {
        if !covered[idx] {
            lines.push(format!("{file} merge=espalier-jsonl"));
        }
    }
    let mut updated = lines.join("\n");
    if !updated.is_empty() {
        updated.push('\n');
    }
    rhizome::jsonl::atomic_write(&gitattributes_path, updated.as_bytes())?;

    let inside_git = std::process::Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .is_ok_and(|out| out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "true");
    if inside_git {
        for (key, value) in [
            ("merge.espalier-jsonl.name", "espalier 3-way JSONL merge driver"),
            ("merge.espalier-jsonl.driver", "espalier merge-driver %O %A %B %P"),
        ] {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(repo_root)
                .args(["config", key, value])
                .status()?;
            if !status.success() {
                anyhow::bail!("git config {key} failed with status {status}");
            }
        }
    }
    Ok(())
}

fn check_merge_strategy(repo_root: &std::path::Path) -> serde_json::Value {
    let inside_git = std::process::Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .is_ok_and(|out| out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "true");
    if !inside_git {
        return serde_json::json!({
            "inGitRepo": false,
            "gitattributesConfigured": false,
            "driverRegistered": false,
        });
    }

    let attr_out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["check-attr", "merge", "--"])
        .args(ESPALIER_JSONL_ATTR_FILES)
        .output();
    let mut attributes = serde_json::Map::new();
    let mut all_configured = true;
    if let Ok(out) = attr_out
        && out.status.success()
    {
        let stdout = String::from_utf8_lossy(&out.stdout);
        for line in stdout.lines() {
            if let Some((path, rest)) = line.split_once(": merge: ") {
                let val = rest.trim();
                if val != "espalier-jsonl" {
                    all_configured = false;
                }
                attributes.insert(path.trim().to_string(), serde_json::Value::String(val.to_string()));
            }
        }
    } else {
        all_configured = false;
    }
    if attributes.len() < ESPALIER_JSONL_ATTR_FILES.len() {
        all_configured = false;
    }

    let driver = std::process::Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["config", "--get", "merge.espalier-jsonl.driver"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string());
    let driver_registered = driver
        .as_deref()
        .is_some_and(|d| d == "espalier merge-driver %O %A %B %P");

    serde_json::json!({
        "inGitRepo": true,
        "gitattributesConfigured": all_configured,
        "driverRegistered": driver_registered,
        "driver": driver,
        "attributes": attributes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn lifecycle_and_turso_index_rebuild() {
        let tempdir = tempfile::tempdir_in(".").unwrap();
        let store = Store::new(tempdir.path());
        store.init().unwrap();
        let record = Spec {
            id: "test-spec".into(),
            title: "Test spec".into(),
            seed: None,
            status: Status::Draft,
            created_at: timestamp(),
            updated_at: timestamp(),
            completed_at: None,
            completion_summary: None,
            objective: "Do work".into(),
            constraints: vec![],
            acceptance: vec!["It works".into()],
            references: vec![],
        };
        store.write(Kind::Spec, &record.id, &record).unwrap();
        assert_eq!(
            store
                .list(Kind::Spec, None, None, None)
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(store.dir().join("index.db").exists());
        store
            .transition(Kind::Spec, "test-spec", Status::Active, None, false)
            .unwrap();
        let completed = store
            .transition(
                Kind::Spec,
                "test-spec",
                Status::Done,
                Some("Done".into()),
                false,
            )
            .unwrap();
        assert_eq!(completed["status"], "done");
    }
}
