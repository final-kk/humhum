use humhum_api::{
    DEFAULT_DAEMON_ADDR, HumhumClient,
    discovery::{configured_daemon_addr, read_discovery},
};
use humhum_worker_ipc::child_process::{ChildJob, spawn_owned};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use humhum_schema::startup::{PREFIX, StartupProgress};
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonStatus {
    pub connected: bool,
    pub addr: String,
    pub version: String,
    pub pid: u32,
    pub audio_device: String,
    pub headless: bool,
    pub sample_rate: u32,
    pub buffer_frames: u32,
    pub spawned_by_desktop: bool,
    pub error: Option<String>,
    pub starting: bool,
    pub startup: Option<StartupProgress>,
    pub elapsed_seconds: u64,
    pub skipped_plugins: Vec<String>,
    pub restart_available: bool,
}

impl Default for DaemonStatus {
    fn default() -> Self {
        Self {
            connected: false,
            addr: DEFAULT_DAEMON_ADDR.to_string(),
            version: String::new(),
            pid: 0,
            audio_device: String::new(),
            headless: false,
            sample_rate: 48_000,
            buffer_frames: 0,
            spawned_by_desktop: false,
            error: None,
            starting: false,
            startup: None,
            elapsed_seconds: 0,
            skipped_plugins: Vec::new(),
            restart_available: false,
        }
    }
}

pub struct DaemonSupervisor {
    pending:Arc<crate::instance::Pending>,
    headless:bool,
    pub paths: humhum_paths::AppPaths,
    connect_lock: tokio::sync::Mutex<()>,
    state: Mutex<SupervisorState>,
}

#[derive(Default)]
struct SupervisorState {
    closing: bool,
    terminal_error: Option<String>,
    owned: Option<OwnedDaemon>,
}

#[derive(Default)]
struct StartupLog {
    progress: Option<StartupProgress>,
    last_error: Option<String>,
    ready: bool,
}

struct OwnedDaemon {
    paths:humhum_paths::AppPaths,
    started: Instant,
    log: Arc<Mutex<StartupLog>>,
    child: Child,
    _job: ChildJob,
    addr: String,
}

impl Drop for OwnedDaemon {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(2);
        while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        if let Err(e)=humhum_api::remove_discovery(&self.paths,self.child.id()){eprintln!("{e}")}
    }
}

impl DaemonSupervisor {
    pub fn new(paths:humhum_paths::AppPaths,pending:Arc<crate::instance::Pending>,headless:bool)->Self{
        Self{paths,pending,headless,connect_lock:Default::default(),state:Default::default()}
    }
    pub async fn connect(&self) -> Result<(HumhumClient, DaemonStatus), String> {
        let _gate = self.connect_lock.lock().await;
        let owned = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| "daemon supervisor unavailable")?;
            if state.closing {
                return Err("desktop is shutting down".into());
            }
            if let Some(error) = &state.terminal_error { return Err(error.clone()); }
            if let Some(daemon) = state.owned.as_mut()
                && let Some(exit) = daemon.child.try_wait().map_err(|e| e.to_string())?
            {
                let log = daemon.log.lock().map_err(|_| "startup log unavailable")?;
                let detail = log.last_error.clone().unwrap_or_else(|| format!("引擎退出 ({exit})"));
                let ready = log.ready;
                drop(log);
                state.owned = None;
                if !ready {
                    state.terminal_error = Some(detail.clone());
                    return Err(detail);
                }
            }
            state.owned.as_ref().map(|daemon| (daemon.addr.clone(), daemon.child.id(), Arc::clone(&daemon.log)))
        };
        if let Some((addr, pid, log)) = owned {
            if !log.lock().map_err(|_| "startup log unavailable")?.ready {
                // A slow start owns its child until exit.
                if let Ok(Ok(connection)) = tokio::time::timeout(Duration::from_millis(200), probe_owned(&self.paths,&addr, pid)).await {
                    if let Ok(mut log) = log.lock() { log.ready = true; }
                    return Ok(connection);
                }
                return Err("工程正在恢复".into());
            }
            return probe_owned(&self.paths,&addr, pid).await;
        }
        if let Some(addr) = configured_daemon_addr() {
            let (client, info) = try_probe(&addr).await?;
            humhum_api::verify_daemon(&self.paths,&info,info.pid).map_err(|e|e.to_string())?;
            return Ok((client, status(info, false)));
        }

        let app_root=self.paths.install.canonicalize().map_err(|e|e.to_string())?;
        if let Some(record)=read_discovery(&self.paths).map_err(|e|e.to_string())?
            && let Ok((client,info))=try_probe(&record.addr).await
            && info.pid==record.pid
        {
            humhum_api::verify_daemon(&self.paths,&info,record.pid).map_err(|e|e.to_string())?;
            return Ok((client,status(info,false)));
        }

        let exe = find_daemon_executable().ok_or("humhum-daemon executable not found")?;
        let listener = TcpListener::bind(DEFAULT_DAEMON_ADDR)
            .or_else(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
            .map_err(|error| error.to_string())?;
        let addr = listener
            .local_addr()
            .map_err(|error| error.to_string())?
            .to_string();
        let http_addr = if TcpListener::bind("127.0.0.1:47712").is_ok() {
            "127.0.0.1:47712"
        } else {
            "127.0.0.1:0"
        };
        {
            let mut state = self
                .state
                .lock()
                .map_err(|_| "daemon supervisor unavailable")?;
            if state.closing {
                return Err("desktop is shutting down".into());
            }
            let mut command = Command::new(&exe);
            if self.headless{command.arg("--headless");}
            if let Some(path)=self.pending.take_arrangement()?{command.arg("--project").arg(path);}
            if self.paths.mode==humhum_paths::Location::Explicit{command.arg("--config-dir").arg(&self.paths.data);}
            command
                .args(["--addr", &addr, "--http-addr", http_addr, "--parent-stdin"])
                .arg("--app-root")
                .arg(&app_root)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                command.creation_flags(0x0800_0000);
            }
            drop(listener);
            let (mut child, job) = spawn_owned(&mut command)
                .map_err(|error| format!("could not start {}: {error}", exe.display()))?;
            let stderr = child.stderr.take().ok_or("missing startup diagnostic pipe")?;
            let log = Arc::new(Mutex::new(StartupLog::default()));
            let output = Arc::clone(&log);
            std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    let Ok(mut log) = output.lock() else { break; };
                    if line == "humhum-startup-ready" {
                        log.ready = true;
                        log.progress = None;
                    } else if let Some(event) = line.strip_prefix(PREFIX)
                        .and_then(|json| serde_json::from_str::<StartupProgress>(json).ok()) {
                        log.progress = Some(event);
                    } else if !line.is_empty() {
                        log.last_error = Some(line.chars().take(1024).collect());
                    }
                }
            });
            let mut daemon = OwnedDaemon {
                paths:self.paths.clone(),
                started: Instant::now(),
                log,
                child,
                _job: job,
                addr: addr.clone(),
            };
            daemon
                .child
                .stdin
                .as_mut()
                .ok_or("daemon lifetime pipe missing")?
                .write_all(&[1])
                .map_err(|error| error.to_string())?;
            state.owned = Some(daemon);
        }
        Err("正在启动音频引擎".into())
    }

    pub fn offline_status(&self, error: String) -> DaemonStatus {
        let mut status = DaemonStatus { error: Some(error), ..Default::default() };
        if let Ok(state) = self.state.lock() {
            status.restart_available = state.terminal_error.is_some();
            if let Some(owned) = &state.owned
                && let Ok(log) = owned.log.lock()
            {
                status.pid = owned.child.id();
                status.spawned_by_desktop = true;
                status.starting = true;
                status.startup = log.progress.clone();
                status.elapsed_seconds = owned.started.elapsed().as_secs();
            }
        }
        status
    }

    pub fn restart(&self) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|_| "daemon supervisor unavailable")?;
        state.terminal_error.take().map(|_| ()).ok_or_else(|| "引擎状态已变化".into())
    }

    pub fn shutdown(&self) {
        let daemon = self.state.lock().ok().and_then(|mut state| {
            state.closing = true;
            state.owned.take()
        });
        drop(daemon);
    }
}

fn status(info: humhum_api::pb::DaemonInfo, owned: bool) -> DaemonStatus {
    DaemonStatus {
        connected: true,
        addr: info.addr,
        version: info.version,
        pid: info.pid,
        audio_device: info.audio_device,
        headless: info.headless,
        sample_rate: info.sample_rate,
        buffer_frames: info.buffer_frames,
        spawned_by_desktop: owned,
        skipped_plugins: info.skipped_plugins,
        ..Default::default()
    }
}

async fn probe_owned(paths:&humhum_paths::AppPaths,addr: &str, pid: u32) -> Result<(HumhumClient, DaemonStatus), String> {
    let (client, info) = try_probe(addr).await?;
    humhum_api::verify_daemon(paths,&info,pid).map_err(|e|e.to_string())?;
    Ok((client, status(info, true)))
}

async fn try_probe(addr: &str) -> Result<(HumhumClient, humhum_api::pb::DaemonInfo), String> {
    let mut client = HumhumClient::connect(addr)
        .await
        .map_err(|e| e.to_string())?;
    let info = client.get_daemon_info().await.map_err(|e| e.to_string())?;
    Ok((client, info))
}

fn find_daemon_executable() -> Option<PathBuf> {
    let bin_name = if cfg!(target_os = "windows") {
        "humhum-daemon.exe"
    } else {
        "humhum-daemon"
    };

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(bin_name);
        if sibling.is_file() {
            return Some(sibling);
        }
    }

    None
}
