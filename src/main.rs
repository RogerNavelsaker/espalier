use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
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
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Parser)]
#[command(name = "espalier", about = "Git-native specs and plans CLI")]
struct Cli {
    #[arg(long, global = true, conflicts_with_all = ["json", "format"])]
    robot: bool,
    #[arg(long, global = true, conflicts_with = "format")]
    json: bool,
    #[arg(long, global = true, value_name = "MODE")]
    format: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Init,
    Create {
        title: String,
        #[arg(long, value_enum)]
        kind: Kind,
        #[arg(long)]
        seed: Option<String>,
        #[arg(long)]
        body: Option<String>,
    },
    List {
        #[arg(long, value_enum)]
        kind: Option<Kind>,
        #[arg(long, value_enum)]
        status: Option<Status>,
    },
    Show {
        id: String,
    },
    Approve {
        id: String,
    },
    Archive {
        id: String,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Spec,
    Plan,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
enum Status {
    Draft,
    Approved,
    Archived,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Record {
    id: String,
    title: String,
    kind: Kind,
    status: Status,
    seed: Option<String>,
    created_at: String,
    updated_at: String,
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

    fn metadata(&self) -> PathBuf {
        self.dir().join("specs.jsonl")
    }

    fn docs(&self) -> PathBuf {
        self.dir().join("docs")
    }

    fn db(&self) -> PathBuf {
        self.dir().join("index.db")
    }

    fn lock(&self) -> Result<FileLock> {
        Ok(FileLock::acquire(
            self.dir().join(".lock"),
            LockMode::Exclusive,
            Duration::from_secs(5),
        )?)
    }

    fn init(&self) -> Result<()> {
        fs::create_dir_all(self.docs())?;
        if !self.metadata().exists() {
            jsonl::atomic_write_jsonl::<Record>(&self.metadata(), &[])?;
        }
        let ignore = self.root.join(".gitignore");
        let current = fs::read_to_string(&ignore).unwrap_or_default();
        if !current
            .lines()
            .any(|line| line.trim() == ".espalier/index.db*")
        {
            let mut updated = current;
            if !updated.is_empty() && !updated.ends_with('\n') {
                updated.push('\n');
            }
            updated.push_str(".espalier/index.db*\n");
            jsonl::atomic_write(&ignore, updated.as_bytes())?;
        }
        Ok(())
    }

    fn read_all(&self) -> Result<Vec<Record>> {
        if !self.metadata().exists() {
            bail!(".espalier is not initialized; run `espalier init` first");
        }
        let mut reader = jsonl::open_jsonl(self.metadata())?;
        let mut records = Vec::new();
        while let Some(record) = reader.read_next()? {
            records.push(record);
        }
        Ok(records)
    }

    fn write_all(&self, records: &[Record]) -> Result<()> {
        jsonl::atomic_write_jsonl(self.metadata(), records)?;
        Ok(())
    }

    fn create(
        &self,
        title: String,
        kind: Kind,
        seed: Option<String>,
        body: String,
    ) -> Result<Record> {
        let _lock = self.lock()?;
        let mut records = self.read_all()?;
        let now = timestamp();
        let id = format!(
            "{}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            std::process::id()
        );
        let record = Record {
            id: id.clone(),
            title,
            kind,
            status: Status::Draft,
            seed,
            created_at: now.clone(),
            updated_at: now,
        };
        fs::create_dir_all(self.docs())?;
        jsonl::atomic_write(self.docs().join(format!("{id}.md")), body.as_bytes())?;
        records.push(record.clone());
        self.write_all(&records)?;
        Ok(record)
    }

    fn update_status(&self, id: &str, status: Status) -> Result<Record> {
        let _lock = self.lock()?;
        let mut records = self.read_all()?;
        let record = records
            .iter_mut()
            .find(|r| r.id == id)
            .context("item not found")?;
        record.status = status;
        record.updated_at = timestamp();
        let updated = record.clone();
        self.write_all(&records)?;
        Ok(updated)
    }

    async fn list(&self, kind: Option<Kind>, status: Option<Status>) -> Result<Vec<Record>> {
        let _lock = self.lock()?;
        let records = self.read_all()?;
        let source_records: Vec<_> = records
            .iter()
            .map(|record| {
                Ok(SourceRecord {
                    id: record.id.clone(),
                    content: serde_json::to_string(record)?,
                })
            })
            .collect::<Result<_>>()?;
        let source = self
            .dir()
            .join(format!("index-source-{}.jsonl", std::process::id()));
        jsonl::atomic_write_jsonl(&source, &source_records)?;
        let database = index::rebuild(
            self.db(),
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
        let mut result = Vec::new();
        while let Some(row) = rows.next().await? {
            let record: Record = serde_json::from_str(&row.get::<String>(0)?)?;
            if kind.is_none_or(|value| record.kind == value)
                && status.is_none_or(|value| record.status == value)
            {
                result.push(record);
            }
        }
        Ok(result)
    }

    async fn show(&self, id: &str) -> Result<(Record, String)> {
        let records = self.read_all()?;
        let record = records
            .into_iter()
            .find(|record| record.id == id)
            .context("item not found")?;
        let body = fs::read_to_string(self.docs().join(format!("{id}.md")))?;
        Ok((record, body))
    }
}

fn timestamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{seconds}")
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let output_mode = match OutputMode::for_stdout(std::env::args().skip(1)) {
        Ok(mode) => mode,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(ExitCode::Usage as i32);
        }
    };
    let store = Store::new(".");
    let result: Result<serde_json::Value> = async {
        match cli.command {
            Command::Init => {
                store.init()?;
                Ok(serde_json::json!({"initialized": true}))
            }
            Command::Create {
                title,
                kind,
                seed,
                body,
            } => {
                let record = store.create(title, kind, seed, body.unwrap_or_default())?;
                Ok(serde_json::to_value(record)?)
            }
            Command::List { kind, status } => {
                Ok(serde_json::to_value(store.list(kind, status).await?)?)
            }
            Command::Show { id } => {
                let (record, body) = store.show(&id).await?;
                Ok(serde_json::json!({"record": record, "body": body}))
            }
            Command::Approve { id } => Ok(serde_json::to_value(
                store.update_status(&id, Status::Approved)?,
            )?),
            Command::Archive { id } => Ok(serde_json::to_value(
                store.update_status(&id, Status::Archived)?,
            )?),
        }
    }
    .await;
    if matches!(output_mode, OutputMode::Json | OutputMode::Robot) {
        let envelope = match result {
            Ok(data) => Envelope::success(data),
            Err(error) => {
                Envelope::<serde_json::Value>::failure("command_failed", format!("{error:#}"))
            }
        };
        println!("{}", envelope.to_json().unwrap_or_else(|_| "{}".into()));
    } else if let Err(error) = result {
        eprintln!(
            "{}",
            ui::diagnostic(
                DiagnosticLevel::Error,
                &format!("{error:#}"),
                Style::for_stdout()
            )
        );
        std::process::exit(ExitCode::General as i32);
    } else if let Ok(data) = result {
        if let Some(items) = data.as_array() {
            let rows = items
                .iter()
                .map(|item| {
                    vec![
                        item["id"].as_str().unwrap_or_default().to_owned(),
                        item["kind"].as_str().unwrap_or_default().to_owned(),
                        item["status"].as_str().unwrap_or_default().to_owned(),
                        item["title"].as_str().unwrap_or_default().to_owned(),
                    ]
                })
                .collect::<Vec<_>>();
            println!("{}", ui::table(&["ID", "KIND", "STATUS", "TITLE"], &rows));
        } else {
            let rendered = serde_json::to_string_pretty(&data).unwrap_or_default();
            println!("{}", ui::sections(&[("Result", &[("Data", &rendered)])]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(label: &str) -> Store {
        let root = std::env::temp_dir().join(format!("espalier-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Store::new(root)
    }

    #[tokio::test]
    async fn lifecycle_and_index_rebuild() {
        let store = temp_store("lifecycle");
        store.init().unwrap();
        assert!(store.metadata().exists());
        assert!(
            fs::read_to_string(store.root.join(".gitignore"))
                .unwrap()
                .contains(".espalier/index.db*")
        );
        let record = store
            .create("A spec".into(), Kind::Spec, None, "Body text".into())
            .unwrap();
        assert_eq!(
            fs::read_to_string(store.docs().join(format!("{}.md", record.id))).unwrap(),
            "Body text"
        );
        assert_eq!(store.show(&record.id).await.unwrap().1, "Body text");
        let listed = store
            .list(Some(Kind::Spec), Some(Status::Draft))
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert!(store.db().exists());
        store.update_status(&record.id, Status::Approved).unwrap();
        assert_eq!(
            store
                .list(None, Some(Status::Approved))
                .await
                .unwrap()
                .len(),
            1
        );
        store.update_status(&record.id, Status::Archived).unwrap();
        assert_eq!(
            store
                .list(None, Some(Status::Archived))
                .await
                .unwrap()
                .len(),
            1
        );
        let _ = fs::remove_dir_all(store.root);
    }
}
