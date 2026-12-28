use anyhow::{Context, Result, bail};
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use rhizome::{
    index::{self, Source, SourceRecord},
    jsonl,
    lock::{FileLock, LockMode},
    output::{Envelope, ExitCode, OutputMode},
    ui::{self, DiagnosticLevel, Style},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const INDEX_SCHEMA_VERSION: u32 = 1;

#[derive(Parser)]
#[command(name = "espalier", about = "Git-native specs and plans CLI")]
struct Cli {
    #[arg(long, global = true, conflicts_with = "json")]
    robot: bool,
    #[arg(long, global = true)]
    json: bool,
    #[arg(long, global = true, value_parser = ["human", "json", "robot", "toon"])]
    format: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Init,
    Doctor,
    Completions {
        shell: String,
    },
    Validate,
    Spec {
        #[command(subcommand)]
        command: ArtifactCommand,
    },
    Plan {
        #[command(subcommand)]
        command: ArtifactCommand,
    },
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
        self.dir().join(match kind { Kind::Spec => "specs.jsonl", Kind::Plan => "plans.jsonl" })
    }
    fn body_path(&self, id: &str) -> PathBuf {
        self.dir().join("docs").join(format!("{id}.md"))
    }
    fn lock(&self) -> Result<FileLock> {
        Ok(FileLock::acquire(
            self.dir().join("locks").join(".lock"),
            LockMode::Exclusive,
            Duration::from_secs(5),
        )?)
    }
    fn init(&self) -> Result<()> {
        for directory in ["docs", "templates", "locks"] {
            fs::create_dir_all(self.dir().join(directory))?;
        }
        write_if_absent(&self.dir().join("events.jsonl"), "")?;
        write_if_absent(
            &self.dir().join("README.md"),
            "# .espalier\n\nManaged repo-local specs and plans.\n",
        )?;
        write_if_absent(
            &self.dir().join(".gitignore"),
            "*\n!README.md\n!.gitignore\n!specs.jsonl\n!plans.jsonl\n!docs/\n!docs/**\n!templates/\n!templates/**\n",
        )?;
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
        let text = fs::read_to_string(self.path(kind, id))?;
        for line in text.lines() {
            let mut value: serde_json::Value = serde_json::from_str(line).with_context(|| format!("corrupt {} JSONL", kind_name(kind)))?;
            if value["id"] == id {
                let body = fs::read_to_string(self.body_path(id)).with_context(|| format!("{} '{}' is missing Markdown body", kind_name(kind), id))?;
                let content = body.lines().skip(1).collect::<Vec<_>>().join("\n").trim().to_owned();
                value[if matches!(kind, Kind::Spec) { "objective" } else { "summary" }] = content.into();
                return Ok(serde_json::from_value(value)?);
            }
        }
        bail!("{} '{}' not found", kind_name(kind), id)
    }
    fn write<T: Serialize>(&self, kind: Kind, id: &str, value: &T) -> Result<()> {
        fs::create_dir_all(self.dir().join("docs"))?;
        let path = self.path(kind, id);
        let mut records = fs::read_to_string(&path).unwrap_or_default().lines().filter(|line| !line.trim().is_empty()).map(serde_json::from_str::<serde_json::Value>).collect::<std::result::Result<Vec<_>, _>>()?;
        records.retain(|record| record["id"] != id);
        let mut metadata = serde_json::to_value(value)?;
        let body = metadata.as_object_mut().unwrap().remove(if matches!(kind, Kind::Spec) { "objective" } else { "summary" }).and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
        records.push(metadata);
        records.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        let lines = records.iter().map(serde_json::Value::to_string).collect::<Vec<_>>().join("\n") + "\n";
        jsonl::atomic_write(path, lines.as_bytes())?;
        jsonl::atomic_write(self.body_path(id), format!("# {}\n\n{}\n", serde_json::to_value(value)?["title"].as_str().unwrap_or(id), body).as_bytes())?;
        Ok(())
    }
    fn validate(&self) -> Result<Vec<String>> {
        let mut problems = Vec::new();
        let mut expected = std::collections::BTreeSet::new();
        for kind in [Kind::Spec, Kind::Plan] {
            let path = self.path(kind, "");
            if !path.exists() { problems.push(format!("missing {}", path.display())); continue; }
            for line in fs::read_to_string(path)?.lines().filter(|line| !line.trim().is_empty()) {
                let value: serde_json::Value = serde_json::from_str(line)?;
                let id = value["id"].as_str().unwrap_or_default();
                expected.insert(format!("{id}.md"));
                if !self.body_path(id).is_file() { problems.push(format!("missing Markdown body for {id}")); }
            }
        }
        let docs = self.dir().join("docs");
        if docs.exists() { for entry in fs::read_dir(docs)? { let path = entry?.path(); if path.extension().is_some_and(|ext| ext == "md") && !expected.contains(&path.file_name().unwrap().to_string_lossy().to_string()) { problems.push(format!("orphan Markdown body {}", path.display())); } } }
        Ok(problems)
    }
    async fn list(
        &self,
        kind: Kind,
        status: Option<Status>,
        seed: Option<&str>,
        spec: Option<&str>,
    ) -> Result<Vec<serde_json::Value>> {
        let dir = self.path(kind, "").parent().unwrap().to_path_buf();
        let mut files = fs::read_dir(dir)
            .with_context(|| ".espalier is not initialized; run `espalier init` first".to_owned())?
            .filter_map(std::result::Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
            .collect::<Vec<_>>();
        files.sort();
        let mut records = Vec::new();
        for path in files.into_iter().filter(|path| *path == self.path(kind, "")) {
          for line in fs::read_to_string(path)?.lines().filter(|line| !line.trim().is_empty()) {
            let value: serde_json::Value = serde_json::from_str(line)?;
            if status.is_some_and(|s| value["status"] != s.to_string())
                || seed.is_some_and(|s| value["seed"] != s)
                || spec.is_some_and(|s| value["spec"] != s)
            {
                continue;
            }
            records.push(value);
          }
        }
        let source_records = records
            .iter()
            .map(|value| {
                Ok(SourceRecord {
                    id: value["id"].as_str().unwrap_or_default().into(),
                    content: value.to_string(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let source = self
            .dir()
            .join(format!("index-source-{}.jsonl", std::process::id()));
        jsonl::atomic_write_jsonl(&source, &source_records)?;
        let (database, _) = index::rebuild_if_changed_with_schema_version(
            self.dir().join("index.db"),
            &[Source {
                path: source.clone(),
            }],
            INDEX_SCHEMA_VERSION,
        )
        .await?;
        let _ = fs::remove_file(source);
        let connection = database.connect()?;
        let mut rows = connection
            .query("SELECT content FROM records ORDER BY id", ())
            .await?;
        let mut indexed = Vec::new();
        while let Some(row) = rows.next().await? {
            indexed.push(serde_json::from_str(&row.get::<String>(0)?)?);
        }
        Ok(indexed)
    }
    fn transition(
        &self,
        kind: Kind,
        id: &str,
        status: Status,
        summary: Option<String>,
    ) -> Result<serde_json::Value> {
        let _lock = self.lock()?;
        match kind {
            Kind::Spec => {
                let mut record = self.read_spec(id)?;
                if !matches!(
                    (record.status, status),
                    (Status::Draft, Status::Active) | (Status::Active, Status::Done)
                ) && record.status != status
                {
                    bail!(
                        "spec cannot transition from {} to {}",
                        status_name(record.status),
                        status_name(status)
                    );
                }
                if status == Status::Done && summary.as_deref().is_none_or(|s| s.trim().is_empty())
                {
                    bail!("completing a spec requires --summary");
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
            Kind::Plan => {
                let mut record = self.read_plan(id)?;
                if !matches!(
                    (record.status, status),
                    (Status::Draft, Status::Active | Status::Blocked)
                        | (Status::Active, Status::Blocked | Status::Done)
                        | (Status::Blocked, Status::Active | Status::Done)
                ) && record.status != status
                {
                    bail!(
                        "plan cannot transition from {} to {}",
                        status_name(record.status),
                        status_name(status)
                    );
                }
                if status == Status::Done && summary.as_deref().is_none_or(|s| s.trim().is_empty())
                {
                    bail!("completing a plan requires --summary");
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
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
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
async fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let mode = match OutputMode::for_stdout(args.iter()) {
        Ok(mode) => mode,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(ExitCode::Usage as i32);
        }
    };
    let cli = Cli::parse();
    let mode = match cli.format.as_deref() {
        Some("toon") => OutputMode::Toon,
        Some("json") => OutputMode::Json,
        Some("robot") => OutputMode::Robot,
        Some("human") => OutputMode::Human,
        _ => mode,
    };
    let command_name = command_name(&cli.command);
    let cwd = std::env::current_dir().unwrap_or_else(|error| {
        eprintln!("failed to get current directory: {error}");
        std::process::exit(ExitCode::General as i32);
    });
    let root = rhizome::StoreRef::discover(&cwd, "espalier", ".espalier")
        .map(|store| store.root)
        .unwrap_or(cwd);
    let store = Store::new(root);
    let result: Result<serde_json::Value> = async {
        match cli.command {
            Command::Init => { store.init()?; Ok(serde_json::json!({"root":".","espalierDir":".espalier"})) }
            Command::Doctor => {
                let sources = ["specs.jsonl", "plans.jsonl"].into_iter().map(|name| Source { path: store.dir().join(name) }).collect::<Vec<_>>();
                let report = rhizome::doctor::doctor(store.dir(), store.dir().join("locks/.lock"), store.dir().join("index.db"), &sources, INDEX_SCHEMA_VERSION).await?;
                Ok(serde_json::json!({"storeRootExists":report.store_root_exists,"lockWritable":report.lock_writable,"indexFresh":report.index_fresh,"schemaVersion":report.schema_version}))
            }
            Command::Completions { shell } => {
                let shell = match shell.as_str() {
                    "bash" => rhizome::completions::CompletionShell::Bash,
                    "zsh" => rhizome::completions::CompletionShell::Zsh,
                    "fish" => rhizome::completions::CompletionShell::Fish,
                    "nushell" => rhizome::completions::CompletionShell::Nushell,
                    "powershell" => rhizome::completions::CompletionShell::PowerShell,
                    _ => bail!("unsupported shell '{shell}'; expected bash, zsh, fish, nushell, or powershell"),
                };
                let mut output = Vec::new();
                rhizome::completions::generate_completions(&mut Cli::command(), shell, &mut output);
                Ok(serde_json::json!({"script": String::from_utf8(output)?}))
            }
            Command::Validate => { let problems = store.validate()?; Ok(serde_json::json!({"valid":problems.is_empty(),"problems":problems})) }
            Command::Spec { command } | Command::Plan { command } => {
                let is_spec = command_name.starts_with("spec ");
                let kind = if is_spec { Kind::Spec } else { Kind::Plan };
                match command {
                    ArtifactCommand::Create { id, title, seed, spec, objective, summary, constraints, acceptance, references, steps } => {
                        let _lock = store.lock()?;
                        if match kind { Kind::Spec => store.read_spec(&id).is_ok(), Kind::Plan => store.read_plan(&id).is_ok() } { bail!("{} '{}' already exists", kind_name(kind), id); }
                        let now = timestamp();
                        let value = match kind {
                            Kind::Spec => serde_json::to_value(Spec { id: id.clone(), title, seed, status: Status::Draft, created_at: now.clone(), updated_at: now, completed_at: None, completion_summary: None, objective: objective.unwrap_or_default(), constraints, acceptance, references })?,
                            Kind::Plan => serde_json::to_value(Plan { id: id.clone(), title, seed, spec, status: Status::Draft, created_at: now.clone(), updated_at: now, completed_at: None, completion_summary: None, summary: summary.unwrap_or_default(), steps })?,
                        };
                        match kind { Kind::Spec => store.write(kind, &id, &serde_json::from_value::<Spec>(value.clone())?)?, Kind::Plan => store.write(kind, &id, &serde_json::from_value::<Plan>(value.clone())?)? }
                        Ok(serde_json::json!({if is_spec {"spec"} else {"plan"}:value}))
                    }
                    ArtifactCommand::Update { id, title, seed, spec, status, objective, summary, constraints, acceptance, references, steps } => {
                        let _lock = store.lock()?;
                        let value = match kind {
                            Kind::Spec => {
                                if status == Some(Status::Blocked) { bail!("spec status must be draft, active, or done"); }
                                let mut record = store.read_spec(&id)?;
                                if let Some(value) = title { record.title = value; }
                                if seed.is_some() { record.seed = seed; }
                                if let Some(value) = status { record.status = value; }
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
                                if spec.is_some() { record.spec = spec; }
                                if let Some(value) = status { record.status = value; }
                                if let Some(value) = summary { record.summary = value; }
                                if !steps.is_empty() { record.steps = steps; }
                                record.updated_at = timestamp(); store.write(kind, &id, &record)?; serde_json::to_value(record)?
                            }
                        };
                        Ok(serde_json::json!({if is_spec {"spec"} else {"plan"}:value}))
                    }
                    ArtifactCommand::Show { id } => { let value = match kind { Kind::Spec => serde_json::to_value(store.read_spec(&id)?)?, Kind::Plan => serde_json::to_value(store.read_plan(&id)?)? }; Ok(serde_json::json!({if is_spec {"spec"} else {"plan"}:value})) }
                    ArtifactCommand::List { status, seed, spec } => { let records = store.list(kind, status, seed.as_deref(), spec.as_deref()).await?; let key = if is_spec { "specs" } else { "plans" }; Ok(serde_json::json!({key:records,"count":records.len(),"filters":{"status":status,"seed":seed,"spec":spec}})) }
                    ArtifactCommand::Start { id } => { let value = store.transition(kind, &id, Status::Active, None)?; Ok(serde_json::json!({if is_spec {"spec"} else {"plan"}:value})) }
                    ArtifactCommand::Complete { id, summary } => { let value = store.transition(kind, &id, Status::Done, Some(summary))?; Ok(serde_json::json!({if is_spec {"spec"} else {"plan"}:value})) }
                    ArtifactCommand::Block { id, reason } => { if is_spec { bail!("specs cannot be blocked"); } let value = store.transition(kind, &id, Status::Blocked, Some(reason))?; Ok(serde_json::json!({"plan":value})) }
                    ArtifactCommand::Resume { id } => { let value = store.transition(kind, &id, Status::Active, None)?; Ok(serde_json::json!({if is_spec {"spec"} else {"plan"}:value})) }
                }
            }
        }
    }.await;
    let machine = cli.json || cli.robot || matches!(mode, OutputMode::Json | OutputMode::Robot | OutputMode::Toon);
    match result {
        Ok(data) if machine => {
            let mut object = serde_json::Map::new();
            object.insert("success".into(), true.into());
            object.insert("command".into(), command_name.into());
            object.extend(data.as_object().cloned().unwrap_or_default());
            let value = serde_json::Value::Object(object);
            if mode == OutputMode::Toon {
                println!("{}", Envelope::success(value).to_toon().unwrap_or_default());
            } else {
                println!("{value}");
            }
        }
        Ok(data) => println!(
            "{}",
            ui::sections(&[(
                "Result",
                &[(
                    "Data",
                    &serde_json::to_string_pretty(&data).unwrap_or_default()
                )]
            )])
        ),
        Err(error) if machine => {
            let value = serde_json::json!({"success":false,"command":command_name,"error":format!("{error:#}")});
            if mode == OutputMode::Toon {
                println!("{}", Envelope::<serde_json::Value>::failure("command_failed", format!("{error:#}")).to_toon().unwrap_or_default());
            } else {
                println!("{value}");
            }
        },
        Err(error) => {
            eprintln!(
                "{}",
                ui::diagnostic(
                    DiagnosticLevel::Error,
                    &format!("{error:#}"),
                    Style::for_stdout()
                )
            );
            std::process::exit(ExitCode::General as i32);
        }
    }
}
fn command_name(command: &Command) -> &'static str {
    match command {
        Command::Init => "init",
        Command::Validate => "validate",
        Command::Doctor => "doctor",
        Command::Completions { .. } => "completions",
        Command::Spec { command } => match command {
            ArtifactCommand::Create { .. } => "spec create",
            ArtifactCommand::Update { .. } => "spec update",
            ArtifactCommand::Show { .. } => "spec show",
            ArtifactCommand::List { .. } => "spec list",
            ArtifactCommand::Start { .. } => "spec start",
            ArtifactCommand::Complete { .. } => "spec complete",
            ArtifactCommand::Block { .. } => "spec block",
            ArtifactCommand::Resume { .. } => "spec resume",
        },
        Command::Plan { command } => match command {
            ArtifactCommand::Create { .. } => "plan create",
            ArtifactCommand::Update { .. } => "plan update",
            ArtifactCommand::Show { .. } => "plan show",
            ArtifactCommand::List { .. } => "plan list",
            ArtifactCommand::Start { .. } => "plan start",
            ArtifactCommand::Complete { .. } => "plan complete",
            ArtifactCommand::Block { .. } => "plan block",
            ArtifactCommand::Resume { .. } => "plan resume",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn lifecycle_and_turso_index_rebuild() {
        let root =
            std::env::temp_dir().join(format!("espalier-{}-{}", std::process::id(), timestamp()));
        let store = Store::new(&root);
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
            .transition(Kind::Spec, "test-spec", Status::Active, None)
            .unwrap();
        let completed = store
            .transition(Kind::Spec, "test-spec", Status::Done, Some("Done".into()))
            .unwrap();
        assert_eq!(completed["status"], "done");
        let _ = fs::remove_dir_all(root);
    }
}
