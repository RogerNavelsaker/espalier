use clap::Parser;

#[derive(Parser)]
#[command(name = "espalier", about = "Git-native agentic readiness audit and fleet-sync CLI with libsql index over JSONL/Markdown")]
struct Cli {}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _cli = Cli::parse();
    Ok(())
}
