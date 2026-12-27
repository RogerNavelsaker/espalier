use clap::Parser;

#[derive(Parser)]
#[command(name = "espalier", about = "Git-native specs and plans CLI with libsql index over JSONL/Markdown (inspired by seeds)")]
struct Cli {}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _cli = Cli::parse();
    Ok(())
}
