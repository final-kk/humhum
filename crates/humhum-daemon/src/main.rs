use clap::{Parser, ValueEnum};
use humhum_api::{DaemonDiscoveryInfo, remove_discovery, write_discovery};
use humhum_daemon::{DaemonConfig, ProjectPreset, start_server_with_progress};
use humhum_schema::startup::{PREFIX, StartupProgress};
use std::io::Read;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliPreset {
    Welcome,
    Demo,
    BluesJazz,
}

#[derive(Debug, Parser)]
#[command(
    name = "humhum-daemon",
    version,
    about = "humhum core audio & control-plane daemon"
)]
struct Cli {
    /// TCP bind address for gRPC server
    #[arg(long, default_value = humhum_api::DEFAULT_DAEMON_ADDR)]
    addr: String,

    /// Optional HTTP/SSE bridge address for Web UI (pass "none" to disable)
    #[arg(long, default_value = "127.0.0.1:47712")]
    http_addr: String,

    /// Run without opening physical audio output device
    #[arg(long)]
    headless: bool,

    /// Initial project directory or project.humhum entry
    #[arg(long)]
    project: Option<PathBuf>,

    /// Built-in preset project when --project is omitted
    #[arg(long, value_enum, default_value_t = CliPreset::Welcome)]
    preset: CliPreset,

    /// Optional directory containing InstrumentProfile .toml files
    #[arg(long)]
    profiles_dir: Option<PathBuf>,

    /// Application root containing the adapter directory
    #[arg(long)]
    app_root: Option<PathBuf>,
    /// Override the daemon configuration directory.
    #[arg(long)]
    config_dir: Option<PathBuf>,
    /// Leave the desktop discovery record unchanged for isolated instances.
    #[arg(long)]
    no_discovery: bool,
    #[arg(long, hide = true)]
    parent_stdin: bool,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "humhum_daemon=info".into()),
        )
        .init();

    let cli = Cli::parse();
    if cli.parent_stdin {
        std::io::stdin().read_exact(&mut [0_u8])?;
    }
    let http_addr = if cli.http_addr.eq_ignore_ascii_case("none") || cli.http_addr.trim().is_empty()
    {
        None
    } else {
        Some(cli.http_addr)
    };
    let preset = match cli.preset {
        CliPreset::Welcome => ProjectPreset::Welcome,
        CliPreset::Demo => ProjectPreset::Demo,
        CliPreset::BluesJazz => ProjectPreset::BluesJazz,
    };

    let paths=humhum_paths::AppPaths::resolve(cli.config_dir.as_deref(),cli.app_root.as_deref())?;
    humhum_paths::ensure_writable(&paths.runtime())?;
    let _instance=humhum_paths::instance_lock(&paths.runtime().join("daemon.lock"))?;
    humhum_paths::cache::before_engine(&paths)?;
    #[cfg(windows)]
    humhum_worker_ipc::init_guard::set_quarantine_dir(paths.runtime().join("plugin-quarantine"))?;
    let report = |event: StartupProgress| {
        if let Ok(json) = serde_json::to_string(&event) {
            eprintln!("{PREFIX}{json}");
        }
    };
    let handle = start_server_with_progress(DaemonConfig {
        addr: cli.addr,
        http_addr,
        headless: cli.headless,
        project_path: cli.project,
        profiles_dir: cli.profiles_dir,
        config_dir: cli.config_dir,
        app_root: cli.app_root,
        preset,
    }, cli.parent_stdin.then_some(&report as &(dyn Fn(StartupProgress) + Sync)))
    .await?;
    let mut parent_exit = if cli.parent_stdin {
        eprintln!("humhum-startup-ready");

        let (sender, receiver) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
            let _ = sender.send(());
        });
        Some(receiver)
    } else {
        None
    };


    let info = DaemonDiscoveryInfo {
        pid: std::process::id(),
        addr: handle.bound_addr.to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        app_root: paths.install.canonicalize()?,
        data_root: paths.data.canonicalize()?,
    };
    if !cli.no_discovery {write_discovery(&paths,&info)?;}

    tracing::info!(
        "humhum-daemon listening on gRPC {} (http: {:?}, audio: {}, headless: {})",
        handle.bound_addr,
        handle.bound_http_addr,
        handle
            .shared
            .audio
            .audio_device_name()
            .unwrap_or_else(|| "Headless".into()),
        handle.shared.audio.is_headless()
    );

    tokio::select! {
        result = tokio::signal::ctrl_c() => result?,
        () = async {
            if let Some(receiver) = parent_exit.as_mut() { let _ = receiver.await; }
            else { std::future::pending::<()>().await; }
        } => {},
    }
    tracing::info!("shutting down humhum-daemon...");
    if !cli.no_discovery {
        remove_discovery(&paths,info.pid)?;
    }
    handle.shutdown().await;
    Ok(())
}
