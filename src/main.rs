use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use rhizome::{
    index::{self, Source, SourceRecord},
    jsonl,
    lock::{FileLock, LockMode},
    output::{ExitCode, OutputMode},
    ui::{self, DiagnosticLevel, Style},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Parser)]
#[command(name = "espalier", about = "Git-native specs and plans CLI")]
struct Cli {
    #[arg(long, global = true, conflicts_with = "json")]
    robot: bool,
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Init,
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
        self.root.join(".trellis")
    }
    fn path(&self, kind: Kind, id: &str) -> PathBuf {
        self.dir()
            .join(match kind {
                Kind::Spec => "specs",
                Kind::Plan => "plans",
            })
            .join(format!("{id}.yaml"))
    }
    fn lock(&self) -> Result<FileLock> {
        Ok(FileLock::acquire(
            self.dir().join("locks").join(".lock"),
            LockMode::Exclusive,
            Duration::from_secs(5),
        )?)
    }
    fn init(&self) -> Result<()> {
        for directory in ["specs", "plans", "templates", "locks"] {
            fs::create_dir_all(self.dir().join(directory))?;
        }
        write_if_absent(&self.dir().join("events.jsonl"), "")?;
        write_if_absent(
            &self.dir().join("README.md"),
            "# .trellis\n\nManaged repo-local specs, plans, and handoff artifacts for Trellis.\n",
        )?;
        write_if_absent(
            &self.dir().join(".gitignore"),
            "*\n!README.md\n!.gitignore\n!events.jsonl\n!specs/\n!specs/**\n!plans/\n!plans/**\n!templates/\n!templates/**\n",
        )?;
        Ok(())
    }
    fn read_spec(&self, id: &str) -> Result<Spec> {
        self.read(Kind::Spec, id)
    }
    fn read_plan(&self, id: &str) -> Result<Plan> {
        self.read(Kind::Plan, id)
    }
    fn read<T: for<'de> Deserialize<'de>>(&self, kind: Kind, id: &str) -> Result<T> {
        let path = self.path(kind, id);
        let text = fs::read_to_string(&path)
            .with_context(|| format!("{} '{}' not found", kind_name(kind), id))?;
        serde_yaml::from_str(&text)
            .with_context(|| format!("corrupt {} '{}': invalid YAML schema", kind_name(kind), id))
    }
    fn write<T: Serialize>(&self, kind: Kind, id: &str, value: &T) -> Result<()> {
        fs::create_dir_all(self.path(kind, id).parent().unwrap())?;
        let yaml = serde_yaml::to_string(value)?;
        jsonl::atomic_write(self.path(kind, id), yaml.as_bytes())?;
        Ok(())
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
            .with_context(|| ".trellis is not initialized; run `espalier init` first".to_owned())?
            .filter_map(std::result::Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "yaml"))
            .collect::<Vec<_>>();
        files.sort();
        let mut records = Vec::new();
        for path in files {
            let id = path.file_stem().unwrap().to_string_lossy();
            let value: serde_json::Value = match kind {
                Kind::Spec => serde_json::to_value(self.read_spec(&id)?)?,
                Kind::Plan => serde_json::to_value(self.read_plan(&id)?)?,
            };
            if status.is_some_and(|s| value["status"] != s.to_string())
                || seed.is_some_and(|s| value["seed"] != s)
                || spec.is_some_and(|s| value["spec"] != s)
            {
                continue;
            }
            records.push(value);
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
        let database = index::rebuild(
            self.dir().join("index.db"),
            &[Source {
                path: source.clone(),
            }],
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
    let command_name = command_name(&cli.command);
    let store = Store::new(".");
    let result: Result<serde_json::Value> = async {
        match cli.command {
            Command::Init => { store.init()?; Ok(serde_json::json!({"root":".","trellisDir":".trellis"})) }
            Command::Spec { command } | Command::Plan { command } => {
                let is_spec = command_name.starts_with("spec ");
                let kind = if is_spec { Kind::Spec } else { Kind::Plan };
                match command {
                    ArtifactCommand::Create { id, title, seed, spec, objective, summary, constraints, acceptance, references, steps } => {
                        let _lock = store.lock()?;
                        let path = store.path(kind, &id);
                        if path.exists() { bail!("{} '{}' already exists", kind_name(kind), id); }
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
    let machine = cli.json || cli.robot || matches!(mode, OutputMode::Json | OutputMode::Robot);
    match result {
        Ok(data) if machine => {
            let mut object = serde_json::Map::new();
            object.insert("success".into(), true.into());
            object.insert("command".into(), command_name.into());
            object.extend(data.as_object().cloned().unwrap_or_default());
            println!("{}", serde_json::Value::Object(object));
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
        Err(error) if machine => println!(
            "{}",
            serde_json::json!({"success":false,"command":command_name,"error":format!("{error:#}")})
        ),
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
    #[test]
    fn trellis_fixture_records_round_trip() {
        for (path, kind) in [
            ("tests/fixtures/specs/auth-refresh.yaml", Kind::Spec),
            ("tests/fixtures/specs/minimal-draft.yaml", Kind::Spec),
            ("tests/fixtures/plans/auth-refresh-v1.yaml", Kind::Plan),
            ("tests/fixtures/plans/standalone-draft.yaml", Kind::Plan),
        ] {
            let text = fs::read_to_string(path).unwrap();
            let value =
                match kind {
                    Kind::Spec => serde_yaml::from_str::<Spec>(&text)
                        .map(|x| serde_yaml::to_string(&x).unwrap()),
                    Kind::Plan => serde_yaml::from_str::<Plan>(&text)
                        .map(|x| serde_yaml::to_string(&x).unwrap()),
                }
                .unwrap();
            match kind {
                Kind::Spec => {
                    let a: Spec = serde_yaml::from_str(&text).unwrap();
                    let b: Spec = serde_yaml::from_str(&value).unwrap();
                    assert_eq!(a, b);
                }
                Kind::Plan => {
                    let a: Plan = serde_yaml::from_str(&text).unwrap();
                    let b: Plan = serde_yaml::from_str(&value).unwrap();
                    assert_eq!(a, b);
                }
            }
        }
    }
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
