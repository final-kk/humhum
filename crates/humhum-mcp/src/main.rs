use clap::Parser;
use humhum_api::{HumhumClient, discovery::configured_daemon_addr, read_discovery, verify_daemon};
use humhum_mcp::server::{Mode, serve};
use tokio::io::BufReader;

#[derive(Debug, Parser)]
#[command(
    name = "humhum-mcp",
    version,
    about = "Thin MCP stdio gateway forwarding to humhum-daemon"
)]
struct Cli {
    /// Override daemon gRPC address (defaults to HUMHUM_DAEMON_ADDR / discovery)
    #[arg(long)]
    addr: Option<String>,
    #[arg(long)]
    config_dir: Option<std::path::PathBuf>,
    /// Authorize this stdio client to receive rendered vocal waveform bytes
    #[arg(long)]
    allow_vocal_audio: bool,
    /// Let this stdio client receive up to eight seconds of a project, take or comp as stereo PCM.
    #[arg(long)]
    allow_project_audio: bool,
    /// Expose a compact TypeScript API or individual tools.
    #[arg(long, value_enum, default_value_t = Mode::Tools)]
    mode: Mode,
    /// Absolute agent-readers directory for an unbundled deployment.
    #[arg(long)]
    script_runtime: Option<std::path::PathBuf>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // MCP uses stdout exclusively for JSON-RPC frames; log diagnostics to stderr.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "humhum_mcp=warn".into()),
        )
        .init();

    let cli = Cli::parse();
    let addr = if let Some(addr) = cli.addr.or_else(configured_daemon_addr) {
        addr
    } else {
        let paths = humhum_paths::AppPaths::resolve(cli.config_dir.as_deref(), None)?;
        let record = read_discovery(&paths)?.ok_or("没有找到当前配置目录对应的运行中引擎")?;
        let info = HumhumClient::connect(&record.addr)
            .await?
            .get_daemon_info()
            .await?;
        verify_daemon(&paths, &info, record.pid)?;
        record.addr
    };

    let stdin = BufReader::new(tokio::io::stdin());
    let stdout = tokio::io::stdout();
    serve(
        stdin,
        stdout,
        addr,
        cli.allow_vocal_audio,
        cli.allow_project_audio,
        cli.mode,
        cli.script_runtime,
    )
    .await?;
    Ok(())
}
