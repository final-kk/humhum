use crate::protocol::{
    CONTROL_PROTOCOL_VERSION, ControlReply, ControlRequest, InitialPluginState, LoadedPluginInfo,
    StateChunkInfo, Vst3ParamInfo, Vst3PluginDescriptor, WorkerRequest, WorkerResponse,
};
use crate::shm_layout::{
    MAX_VST3_SLOTS, SHM_MAX_BLOCK_SIZE, SHM_PROTOCOL_VERSION, SLOT_STATE_FAULTED, SLOT_STATE_READY,
    ShmMidiEvent, Vst3Block,
};
use crate::win32_shm::{NamedPipeServer, ShmHostRegion, Win32Event};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use thiserror::Error;

static INSTANCE_COUNTER: AtomicU64 = AtomicU64::new(1);

fn configure_worker_stdio(command: &mut Command) {
    // Commercial plugins such as Kontakt 8 emit megabytes of diagnostic stderr lines
    // (e.g. VirtualUnlock warnings) during sample preload. Nulling stdio avoids parent pipe I/O
    // stalls unless HUMHUM_WORKER_STDIO=inherit is explicitly requested for debugging.
    let inherit = std::env::var_os("HUMHUM_WORKER_STDIO")
        .is_some_and(|val| val.eq_ignore_ascii_case("inherit"));
    if !inherit {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
    }
}

fn plugin_load_timeout(is_offline: bool) -> Duration {
    // A fresh offline instance can contend with the playing instance for a sampler's library.
    Duration::from_secs(if is_offline { 120 } else { 45 })
}

fn plugin_state_restore_timeout(is_offline: bool) -> Duration {
    Duration::from_secs(if is_offline { 120 } else { 60 })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PluginLoadTimings {
    pub gate_wait_ms: u64,
    pub heal_lock_ms: u64,
    pub load_plugin_ms: u64,
    pub set_state_ms: u64,
}

#[derive(Debug, Clone)]
pub struct LoadPluginSpec {
    pub slot_idx: u32,
    pub plugin_path: String,
    pub plugin_uid: Option<String>,
    pub class_id: Option<String>,
    pub expected_version: Option<String>,
    pub is_offline: bool,
    pub initial_state: Option<InitialPluginState>,
}

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("VST3 worker binary not found (searched: {0})")]
    WorkerBinaryNotFound(String),
    #[error("failed to spawn VST3 worker: {0}")]
    SpawnFailed(String),
    #[error("VST3 worker handshake failed at {path} ({selection}, control {control_version}, SHM {shm_version}): {cause}")]
    Handshake {
        path: PathBuf,
        selection: &'static str,
        control_version: u32,
        shm_version: u32,
        #[source]
        cause: Box<IpcError>,
    },
    #[error("IPC I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("VST3 Worker did not respond before the {0:?} deadline")]
    Timeout(Duration),
    #[error("IPC serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("VST3 worker error: {0}")]
    Worker(String),
    #[error("unexpected worker response: {0}")]
    Protocol(String),
    #[error("control channel mutex poisoned")]
    Poisoned,
}

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum IpcRtError {
    #[error("VST3 audio bus is unavailable or duplicated")]
    InvalidBus,
    #[error("plugin slot is not ready")]
    SlotNotReady,
    #[error("plugin faulted during processBlock")]
    SlotFaulted,
    #[error("plugin processBlock timed out")]
    Timeout,
    #[error("worker exited")]
    WorkerDead,
    #[error("worker has an outstanding audio block")]
    Busy,
    #[error("too many VST3 automation events in the audio block")]
    AutomationCapacity,
}

pub struct Vst3WorkerProcess {
    shm: ShmHostRegion,
    req_event: Win32Event,
    resp_event: Win32Event,
    pipe: Mutex<NamedPipeServer>,
    child: Mutex<Child>,
    _job: crate::child_process::ChildJob,
    sample_rate: u32,
    worker_pid: u32,
    request_id: AtomicU64,
    rt_fault_count: AtomicU64,
    rt_stall: Mutex<Option<(u64, Instant)>>,
}

enum WorkerLaunch<'a> {
    Normal,
    FileView { from: &'a Path, to: &'a Path },
    EditorFile(&'a Path),
}

impl Vst3WorkerProcess {
    pub fn scan_file(
        path: String,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<Vec<Vst3PluginDescriptor>, IpcError> {
        let is_ni = crate::is_ni_product_scan_module(&path);
        let _gate = if !crate::has_vst3_moduleinfo_json(Path::new(&path)) {
            let gate = crate::PluginInitGate::acquire(
                &path,
                timeout.max(Duration::from_secs(90)),
                Some(cancel),
            )?;
            if is_ni {
                crate::heal_ni_boost_interprocess_locks();
            }
            Some(gate)
        } else {
            None
        };
        let (executable, _) = select_worker_binary()?;
        let pipe_name = format!(r"\\.\pipe\humhum-vst3-scan-{}", uuid::Uuid::new_v4());
        let mut pipe = NamedPipeServer::create(&pipe_name)?;
        let mut command = Command::new(executable);
        command.arg("--pipe").arg(&pipe_name).arg("--scan-only");
        configure_worker_stdio(&mut command);
        let (mut child, _job) = crate::child_process::spawn_owned(&mut command)
            .map_err(|error| IpcError::SpawnFailed(error.to_string()))?;
        let result = (|| {
            pipe.wait_for_connection(Duration::from_secs(5), Some(cancel))?;
            match exchange_control(
                &mut pipe,
                1,
                &WorkerRequest::ScanPlugins {
                    search_paths: vec![path],
                },
                timeout,
                Some(cancel),
            )? {
                WorkerResponse::ScannedPlugins { plugins } => Ok(plugins),
                response => Err(IpcError::Protocol(format!("{response:?}"))),
            }
        })();
        if result.is_ok() {
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return result;
                }
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        if is_ni {
            crate::heal_ni_boost_interprocess_locks();
        }
        result
    }

    pub fn spawn(sample_rate: u32) -> Result<Self, IpcError> {
        Self::spawn_with_slots(sample_rate, MAX_VST3_SLOTS)
    }

    pub fn spawn_single_slot(sample_rate: u32) -> Result<Self, IpcError> {
        Self::spawn_with_slots(sample_rate, 1)
    }

    pub fn spawn_with_slots(sample_rate: u32, max_slots: usize) -> Result<Self, IpcError> {
        let (executable, selection) = select_worker_binary()?;
        Self::spawn_configured(
            &executable,
            selection,
            sample_rate,
            max_slots,
            WorkerLaunch::Normal,
        )
    }

    pub fn spawn_with_binary(worker_exe: &Path, sample_rate: u32) -> Result<Self, IpcError> {
        let executable = std::path::absolute(worker_exe)?;
        Self::spawn_configured(
            &executable,
            "explicit executable",
            sample_rate,
            MAX_VST3_SLOTS,
            WorkerLaunch::Normal,
        )
    }

    /// Opens a read-only replacement file view inside a newly spawned single-slot Worker.
    pub fn spawn_with_file_view(
        sample_rate: u32,
        from: &Path,
        to: &Path,
    ) -> Result<Self, IpcError> {
        let (executable, selection) = select_worker_binary()?;
        Self::spawn_configured(
            &executable,
            selection,
            sample_rate,
            1,
            WorkerLaunch::FileView { from, to },
        )
    }

    pub fn spawn_with_editor_file(sample_rate: u32, file: &Path) -> Result<Self, IpcError> {
        let (executable, selection) = select_worker_binary()?;
        Self::spawn_configured(
            &executable,
            selection,
            sample_rate,
            1,
            WorkerLaunch::EditorFile(file),
        )
    }

    fn spawn_configured(
        worker_exe: &Path,
        selection: &'static str,
        sample_rate: u32,
        max_slots: usize,
        launch: WorkerLaunch<'_>,
    ) -> Result<Self, IpcError> {
        if !(1..=MAX_VST3_SLOTS).contains(&max_slots) {
            return Err(IpcError::Protocol(format!(
                "invalid SHM max_slots {max_slots} (expected 1..={MAX_VST3_SLOTS})"
            )));
        }
        let seq = INSTANCE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let host_pid = std::process::id();
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let tag = format!("{host_pid}-{seq}-{}", &nonce[..8]);

        let shm_name = format!("Local\\humhum-vst3-shm-{tag}");
        let req_event_name = format!("Local\\humhum-vst3-req-{tag}");
        let resp_event_name = format!("Local\\humhum-vst3-resp-{tag}");
        let pipe_name = format!("\\\\.\\pipe\\humhum-vst3-ctrl-{tag}");

        let shm = ShmHostRegion::create_with_slots(&shm_name, sample_rate, max_slots)?;
        let req_event = Win32Event::create(&req_event_name)?;
        let resp_event = Win32Event::create(&resp_event_name)?;
        let mut pipe = NamedPipeServer::create(&pipe_name)?;

        let mut command = Command::new(worker_exe);
        command.arg("--pipe").arg(&pipe_name);
        configure_worker_stdio(&mut command);
        match launch {
            WorkerLaunch::Normal => {}
            WorkerLaunch::FileView { from, to } => {
                command
                    .arg("--file-view-from")
                    .arg(from)
                    .arg("--file-view-to")
                    .arg(to);
            }
            WorkerLaunch::EditorFile(path) => {
                command.arg("--editor-file").arg(path);
            }
        }
        let (mut child, job) = crate::child_process::spawn_owned(&mut command)
            .map_err(|e| IpcError::SpawnFailed(format!("{} ({selection}): {e}", worker_exe.display())))?;

        let handshake_result = (|| {
            let timeout = Duration::from_secs(10);
            pipe.wait_for_connection(timeout, None)?;
            let request = WorkerRequest::Handshake {
                control_protocol_version: CONTROL_PROTOCOL_VERSION,
                shm_name,
                req_event_name,
                resp_event_name,
                sample_rate,
                max_block_size: SHM_MAX_BLOCK_SIZE as u32,
                max_slots: max_slots as u32,
            };
            let response = exchange_control(&mut pipe, 1, &request, timeout, None)?;
            match response {
                WorkerResponse::HandshakeAck {
                    control_protocol_version: CONTROL_PROTOCOL_VERSION,
                    worker_pid,
                } if shm.verify_magic() => Ok(worker_pid),
                WorkerResponse::HandshakeAck {
                    control_protocol_version,
                    ..
                } if control_protocol_version != CONTROL_PROTOCOL_VERSION => {
                    Err(IpcError::Protocol(format!(
                        "VST3 Worker control protocol version mismatch: expected {CONTROL_PROTOCOL_VERSION}, got {control_protocol_version}"
                    )))
                }
                WorkerResponse::HandshakeAck { .. } => {
                    Err(IpcError::Protocol("SHM magic verification failed".into()))
                }
                other => Err(IpcError::Protocol(format!("{other:?}"))),
            }
        })();
        let worker_pid = match handshake_result {
            Ok(pid) => pid,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(IpcError::Handshake {
                    path: worker_exe.to_owned(), selection,
                    control_version: CONTROL_PROTOCOL_VERSION, shm_version: SHM_PROTOCOL_VERSION,
                    cause: Box::new(error),
                });
            }
        };

        tracing::debug!(path = %worker_exe.display(), selection, worker_pid,
            control_version = CONTROL_PROTOCOL_VERSION, shm_version = SHM_PROTOCOL_VERSION,
            "VST3 worker handshake succeeded");
        Ok(Self {
            shm,
            req_event,
            resp_event,
            pipe: Mutex::new(pipe),
            child: Mutex::new(child),
            _job: job,
            sample_rate,
            worker_pid,
            request_id: AtomicU64::new(2),
            rt_fault_count: AtomicU64::new(0),
            rt_stall: Mutex::new(None),
        })
    }

    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    #[must_use]
    pub fn max_slots(&self) -> usize {
        self.shm.max_slots()
    }

    #[must_use]
    pub fn worker_pid(&self) -> u32 {
        self.worker_pid
    }

    #[must_use]
    pub fn rt_fault_count(&self) -> u64 {
        self.rt_fault_count.load(Ordering::Relaxed)
    }

    pub fn reset_rt_fault_count(&self) {
        self.rt_fault_count.store(0, Ordering::Relaxed);
    }

    #[must_use]
    pub fn requires_rt_recovery(&self) -> bool {
        if !self.is_alive() {
            return true;
        }
        let slot = &self.shm.slots()[0];
        let state = slot.slot_state.load(Ordering::Acquire);
        if state == SLOT_STATE_FAULTED {
            return true;
        }
        let Ok(mut stall) = self.rt_stall.lock() else { return false };
        let request = slot.req_seq.load(Ordering::Acquire);
        if state != SLOT_STATE_READY || request == slot.resp_seq.load(Ordering::Acquire) {
            *stall = None;
            return false;
        }
        // A slow plug-in may miss deadlines while still completing successive audio blocks.
        if let Some((previous, observed)) = *stall
            && previous == request
        {
            return observed.elapsed() >= Duration::from_millis(750);
        }
        *stall = Some((request, Instant::now()));
        false
    }

    #[must_use]
    pub fn is_alive(&self) -> bool {
        let Ok(mut child) = self.child.lock() else {
            return false;
        };
        let alive = matches!(child.try_wait(), Ok(None));
        if !alive {
            self.shm.header().shutdown_flag.store(1, Ordering::Release);
        }
        alive
    }

    pub fn kill(&self) {
        self.shm.header().shutdown_flag.store(1, Ordering::Release);
        self.req_event.signal();
        self.resp_event.signal();
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn send_control(
        &self,
        req: &WorkerRequest,
        timeout: Duration,
    ) -> Result<WorkerResponse, IpcError> {
        let mut pipe = self.pipe.lock().map_err(|_| IpcError::Poisoned)?;
        let request_id = self.request_id.fetch_add(1, Ordering::Relaxed);
        let exchange = exchange_control(&mut pipe, request_id, req, timeout, None);
        if matches!(
            exchange,
            Err(IpcError::Io(_)
                | IpcError::Serde(_)
                | IpcError::Protocol(_)
                | IpcError::Timeout(_))
        ) {
            // A component may still be executing a timed-out mutation inside the sandbox.
            self.kill();
        }
        exchange
    }

    pub fn ping(&self) -> Result<(), IpcError> {
        match self.send_control(&WorkerRequest::Ping, Duration::from_secs(5))? {
            WorkerResponse::Ok => Ok(()),
            other => Err(IpcError::Protocol(format!("{other:?}"))),
        }
    }

    pub fn scan_plugins(
        &self,
        search_paths: Vec<String>,
    ) -> Result<Vec<Vst3PluginDescriptor>, IpcError> {
        match self.send_control(
            &WorkerRequest::ScanPlugins { search_paths },
            Duration::from_secs(90),
        )? {
            WorkerResponse::ScannedPlugins { plugins } => Ok(plugins),
            other => Err(IpcError::Protocol(format!("{other:?}"))),
        }
    }

    pub fn load_plugin(
        &self,
        slot_idx: u32,
        plugin_path: String,
        plugin_uid: Option<String>,
        is_offline: bool,
    ) -> Result<LoadedPluginInfo, IpcError> {
        self.load_plugin_with_class_id(slot_idx, plugin_path, plugin_uid, None, is_offline)
    }

    pub fn load_plugin_with_class_id(
        &self,
        slot_idx: u32,
        plugin_path: String,
        plugin_uid: Option<String>,
        class_id: Option<String>,
        is_offline: bool,
    ) -> Result<LoadedPluginInfo, IpcError> {
        self.load_plugin_with_state(LoadPluginSpec {
            slot_idx,
            plugin_path,
            plugin_uid,
            class_id,
            expected_version: None,
            is_offline,
            initial_state: None,
        })
        .map(|(info, _)| info)
    }

    pub fn load_plugin_with_state(
        &self,
        spec: LoadPluginSpec,
    ) -> Result<(LoadedPluginInfo, PluginLoadTimings), IpcError> {
        let is_ni = crate::is_ni_product_scan_module(&spec.plugin_path);
        let gate_started = Instant::now();
        let mut gate = Some(crate::PluginInitGate::acquire(
            &spec.plugin_path,
            Duration::from_secs(180),
            None,
        )?);
        let gate_wait_ms = gate_started.elapsed().as_millis() as u64;

        let request = WorkerRequest::LoadPlugin {
            slot_idx: spec.slot_idx,
            plugin_path: spec.plugin_path,
            plugin_uid: spec.plugin_uid,
            class_id: spec.class_id,
            expected_version: spec.expected_version,
            is_offline: spec.is_offline,
            initial_state: spec.initial_state,
        };
        let load_timeout = plugin_load_timeout(spec.is_offline);
        let state_timeout = plugin_state_restore_timeout(spec.is_offline);

        let exchange = {
            let mut pipe = self.pipe.lock().map_err(|_| IpcError::Poisoned)?;
            let request_id = self.request_id.fetch_add(1, Ordering::Relaxed);
            exchange_load_plugin(
                &mut pipe,
                request_id,
                &request,
                load_timeout,
                state_timeout,
                &mut gate,
            )
        };
        drop(gate);

        if matches!(
            exchange,
            Err(IpcError::Io(_)
                | IpcError::Serde(_)
                | IpcError::Protocol(_)
                | IpcError::Timeout(_))
        ) {
            self.kill();
        }

        match exchange {
            Ok(info) => {
                let timings = PluginLoadTimings {
                    gate_wait_ms,
                    heal_lock_ms: 0,
                    load_plugin_ms: info.worker_load_ms,
                    set_state_ms: info.worker_set_state_ms,
                };
                Ok((info, timings))
            }
            Err(IpcError::Timeout(deadline)) => {
                if is_ni {
                    let report = crate::heal_ni_boost_interprocess_locks();
                    if let Some(detail) = report.format_blocked_diagnostics() {
                        return Err(IpcError::Worker(format!(
                            "VST3 Worker did not respond before the {deadline:?} deadline ({detail})"
                        )));
                    }
                }
                Err(IpcError::Timeout(deadline))
            }
            Err(error) => Err(error),
        }
    }

    pub fn unload_plugin(&self, slot_idx: u32) -> Result<(), IpcError> {
        let res = self.send_control(
            &WorkerRequest::UnloadPlugin { slot_idx },
            Duration::from_secs(10),
        );
        self.shm.set_slot_empty(slot_idx as usize);
        match res? {
            WorkerResponse::Ok => Ok(()),
            other => Err(IpcError::Protocol(format!("{other:?}"))),
        }
    }

    pub fn list_programs(&self) -> Result<Vec<crate::Vst3Program>, IpcError> {
        match self.send_control(
            &WorkerRequest::ListPrograms { slot_idx: 0 },
            Duration::from_secs(15),
        )? {
            WorkerResponse::Programs { programs } => Ok(programs),
            other => Err(IpcError::Protocol(format!("{other:?}"))),
        }
    }

    pub fn prepare_instrument_to_file(
        &self,
        selection: crate::StandardInstrumentSelection,
        output_file_path: &Path,
    ) -> Result<StateChunkInfo, IpcError> {
        match self.send_control(
            &WorkerRequest::PrepareInstrument {
                slot_idx: 0,
                selection,
                output_file_path: output_file_path.to_string_lossy().into_owned(),
            },
            Duration::from_secs(30),
        )? {
            WorkerResponse::StateChunk(info) => Ok(info),
            other => Err(IpcError::Protocol(format!("{other:?}"))),
        }
    }

    pub fn get_state_chunk_to_file(
        &self,
        slot_idx: u32,
        output_file_path: &Path,
    ) -> Result<StateChunkInfo, IpcError> {
        self.read_plugin_state_to_file(slot_idx, output_file_path, false)
    }

    pub fn get_vst3_preset_to_file(
        &self,
        slot_idx: u32,
        output_file_path: &Path,
    ) -> Result<StateChunkInfo, IpcError> {
        self.read_plugin_state_to_file(slot_idx, output_file_path, true)
    }

    fn read_plugin_state_to_file(
        &self,
        slot_idx: u32,
        output_file_path: &Path,
        vst3_preset: bool,
    ) -> Result<StateChunkInfo, IpcError> {
        match self.send_control(
            &WorkerRequest::GetStateChunk {
                slot_idx,
                output_file_path: output_file_path.to_string_lossy().into_owned(),
                vst3_preset,
            },
            Duration::from_secs(15),
        )? {
            WorkerResponse::StateChunk(info) => Ok(info),
            other => Err(IpcError::Protocol(format!("{other:?}"))),
        }
    }

    pub fn set_state_file(
        &self,
        slot_idx: u32,
        state_file_path: &Path,
    ) -> Result<StateChunkInfo, IpcError> {
        self.restore_state_file(slot_idx, state_file_path, false, false)
    }

    pub fn set_state_file_checked(
        &self,
        slot_idx: u32,
        state_file_path: &Path,
    ) -> Result<StateChunkInfo, IpcError> {
        self.restore_state_file(slot_idx, state_file_path, true, false)
    }

    pub fn set_vst3_preset_file(
        &self,
        slot_idx: u32,
        state_file_path: &Path,
    ) -> Result<StateChunkInfo, IpcError> {
        self.restore_state_file(slot_idx, state_file_path, true, true)
    }

    fn restore_state_file(
        &self,
        slot_idx: u32,
        state_file_path: &Path,
        strict: bool,
        vst3_preset: bool,
    ) -> Result<StateChunkInfo, IpcError> {
        match self.send_control(
            &WorkerRequest::SetStateChunk {
                slot_idx,
                state_file_path: state_file_path.to_string_lossy().into_owned(),
                strict,
                vst3_preset,
            },
            Duration::from_secs(30),
        )? {
            WorkerResponse::StateChunk(info) => Ok(info),
            other => Err(IpcError::Protocol(format!("{other:?}"))),
        }
    }

    pub fn list_parameters(&self, slot_idx: u32) -> Result<Vec<Vst3ParamInfo>, IpcError> {
        let mut params = Vec::new();
        loop {
            let (page, total) = self.query_parameters(slot_idx, None, None, params.len())?;
            if page.is_empty() && params.len() < total {
                return Err(IpcError::Protocol("parameter page ended before the reported total".into()));
            }
            params.extend(page);
            if params.len() >= total {
                return Ok(params);
            }
        }
    }

    pub fn get_parameter(
        &self,
        slot_idx: u32,
        param_index: u32,
    ) -> Result<Vst3ParamInfo, IpcError> {
        self.query_parameters(slot_idx, Some(param_index), None, 0)?.0
            .into_iter()
            .find(|param| param.index == param_index)
            .ok_or_else(|| {
                IpcError::Protocol(format!("parameter {param_index} was missing from readback"))
            })
    }

    pub fn find_parameter(&self, slot_idx: u32, param_id: u32) -> Result<Option<Vst3ParamInfo>, IpcError> {
        Ok(self.query_parameters(slot_idx, None, Some(param_id), 0)?.0.into_iter()
            .find(|parameter| parameter.param_id == Some(param_id)))
    }

    fn query_parameters(
        &self,
        slot_idx: u32,
        param_index: Option<u32>,
        param_id: Option<u32>,
        offset: usize,
    ) -> Result<(Vec<Vst3ParamInfo>, usize), IpcError> {
        match self.send_control(
            &WorkerRequest::ListParameters {
                slot_idx,
                param_index,
                param_id,
                offset,
            },
            Duration::from_secs(10),
        )? {
            WorkerResponse::Parameters { params, total } => Ok((params, total)),
            other => Err(IpcError::Protocol(format!("{other:?}"))),
        }
    }

    pub fn set_parameter(
        &self,
        slot_idx: u32,
        param_index: u32,
        normalized_value: f32,
    ) -> Result<(), IpcError> {
        match self.send_control(
            &WorkerRequest::SetParameter {
                slot_idx,
                param_index,
                normalized_value,
            },
            Duration::from_secs(5),
        )? {
            WorkerResponse::Ok => Ok(()),
            other => Err(IpcError::Protocol(format!("{other:?}"))),
        }
    }

    pub fn open_editor(&self, slot_idx: u32, title: String) -> Result<(), IpcError> {
        match self.send_control(
            &WorkerRequest::OpenEditor { slot_idx, title },
            Duration::from_secs(15),
        )? {
            WorkerResponse::Ok => Ok(()),
            other => Err(IpcError::Protocol(format!("{other:?}"))),
        }
    }

    pub fn close_editor(&self, slot_idx: u32) -> Result<(), IpcError> {
        match self.send_control(
            &WorkerRequest::CloseEditor { slot_idx },
            Duration::from_secs(10),
        )? {
            WorkerResponse::Ok => Ok(()),
            other => Err(IpcError::Protocol(format!("{other:?}"))),
        }
    }

    pub fn deliver_editor_file(&self) -> Result<(), IpcError> {
        let request = WorkerRequest::DeliverEditorFile { slot_idx: 0 };
        match self.send_control(&request, Duration::from_secs(20))? {
            WorkerResponse::Ok => Ok(()),
            other => Err(IpcError::Protocol(format!("{other:?}"))),
        }
    }

    pub fn reset_plugin(&self, slot_idx: u32) -> Result<(), IpcError> {
        match self.send_control(
            &WorkerRequest::ResetPlugin { slot_idx },
            Duration::from_secs(10),
        )? {
            WorkerResponse::Ok => Ok(()),
            other => Err(IpcError::Protocol(format!("{other:?}"))),
        }
    }

    pub fn shutdown(&self) {
        if !self.is_alive() {
            return;
        }
        if let Ok(mut pipe) = self.pipe.lock() {
            let request_id = self.request_id.fetch_add(1, Ordering::Relaxed);
            let _ = exchange_control(
                &mut pipe,
                request_id,
                &WorkerRequest::Shutdown,
                Duration::from_secs(5),
                None,
            );
        }
        self.shm.header().shutdown_flag.store(1, Ordering::Release);
        self.req_event.signal();
        if let Ok(mut child) = self.child.lock() {
            let deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < deadline {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    #[must_use]
    pub fn slot_latency_samples(&self, slot_idx: usize) -> u32 {
        self.shm.slot_latency(slot_idx)
    }

    #[must_use]
    pub fn slot_state(&self, slot_idx: usize) -> u32 {
        self.shm.slot_state(slot_idx)
    }

    /// Submits an audio block and wakes the child if it is waiting.
    ///
    /// # Safety
    /// One host thread must own the audio exchange for this process through collection.
    pub unsafe fn submit_audio(&self, slot_idx: usize, block: Vst3Block<'_>) -> Result<u64, IpcRtError> {
        unsafe { self.shm.submit_audio(slot_idx, block, &self.req_event) }
    }

    /// Collects a submitted block if its exact sequence has completed.
    ///
    /// # Safety
    /// Only the host audio thread that submitted the request may collect it.
    pub unsafe fn poll_audio(&self, slot_idx: usize, seq: u64, left: &mut [f32], right: &mut [f32]) -> Result<Option<u32>, IpcRtError> {
        let result = unsafe { self.shm.poll_audio(slot_idx, seq, left, right) };
        if result == Err(IpcRtError::SlotFaulted) {
            self.rt_fault_count.fetch_add(1, Ordering::Relaxed);
        }
        result
    }

    /// # Safety
    /// Called by the sole audio owner after collecting a successful block and before submitting its successor.
    pub unsafe fn read_aux_output(&self, slot_idx: usize, bus: u16, left: &mut [f32], right: &mut [f32]) -> Result<(), IpcRtError> {
        unsafe { self.shm.read_aux_output(slot_idx, bus, left, right) }
    }

    /// Synchronous audio exchange for offline rendering and diagnostics.
    ///
    /// # Safety
    /// Only one audio execution thread may invoke this method concurrently on a given `Vst3WorkerProcess`.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn process_slot_rt(
        &self,
        slot_idx: usize,
        frames: usize,
        midi: &[ShmMidiEvent],
        in_l: &[f32],
        in_r: &[f32],
        out_l: &mut [f32],
        out_r: &mut [f32],
        flags: u32,
        bpm: f64,
        playhead_sample: i64,
        playhead_beat: f64,
        timeout_ms: u32,
    ) -> Result<u32, IpcRtError> {
        unsafe { self.process_audio_block(slot_idx,
            Vst3Block { auxiliary_inputs: &[], output_mask: 0, frames, midi, parameters: &[], left: in_l, right: in_r, flags, bpm, playhead_sample, playhead_beat },
            out_l, out_r, timeout_ms) }
    }

    /// # Safety
    /// Only one host audio thread may use this process at a time.
    pub unsafe fn process_audio_block(&self, slot_idx: usize, block: Vst3Block<'_>,
        out_l: &mut [f32], out_r: &mut [f32], timeout_ms: u32) -> Result<u32, IpcRtError> {
        let res = unsafe {
            self.shm.process_slot_rt(
                slot_idx,
                block,
                out_l,
                out_r,
                &self.req_event,
                &self.resp_event,
                timeout_ms,
            )
        };
        if matches!(res, Err(IpcRtError::SlotFaulted | IpcRtError::Timeout | IpcRtError::Busy)) {
            self.rt_fault_count.fetch_add(1, Ordering::Relaxed);
        }
        res
    }
}

fn exchange_load_plugin<G>(
    pipe: &mut NamedPipeServer,
    request_id: u64,
    request: &WorkerRequest,
    load_timeout: Duration,
    state_timeout: Duration,
    init_gate: &mut Option<G>,
) -> Result<LoadedPluginInfo, IpcError> {
    let started = Instant::now();
    let map_io_err = |budget: Duration| {
        move |error: std::io::Error| match error.kind() {
            std::io::ErrorKind::TimedOut => IpcError::Timeout(budget),
            _ => IpcError::Io(error),
        }
    };
    let line = serde_json::to_string(&ControlRequest {
        request_id,
        request,
    })?;
    pipe.write_line(
        &line,
        load_timeout.saturating_sub(started.elapsed()),
        None,
    )
    .map_err(map_io_err(load_timeout))?;

    let first_line = pipe
        .read_line(load_timeout.saturating_sub(started.elapsed()), None)
        .map_err(map_io_err(load_timeout))?;
    let first_reply: ControlReply = serde_json::from_str(&first_line)?;
    if first_reply.request_id != request_id {
        return Err(IpcError::Protocol(format!(
            "expected request {request_id}, received {}",
            first_reply.request_id,
        )));
    }

    match first_reply.response {
        WorkerResponse::ModuleInitialized => {
            // Release the cross-process init gate immediately so sibling workers can
            // instantiate DLLs while this worker restores large sampler state chunks.
            let _ = init_gate.take();
            let final_line = pipe
                .read_line(state_timeout, None)
                .map_err(map_io_err(state_timeout))?;
            let final_reply: ControlReply = serde_json::from_str(&final_line)?;
            if final_reply.request_id != request_id {
                return Err(IpcError::Protocol(format!(
                    "expected request {request_id}, received {}",
                    final_reply.request_id,
                )));
            }
            match final_reply.response {
                WorkerResponse::LoadedPlugin(info) => Ok(info),
                WorkerResponse::Error { message } => Err(IpcError::Worker(message)),
                other => Err(IpcError::Protocol(format!("{other:?}"))),
            }
        }
        WorkerResponse::LoadedPlugin(info) => Ok(info),
        WorkerResponse::Error { message } => Err(IpcError::Worker(message)),
        other => Err(IpcError::Protocol(format!("{other:?}"))),
    }
}

fn exchange_control(
    pipe: &mut NamedPipeServer,
    request_id: u64,
    request: &WorkerRequest,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<WorkerResponse, IpcError> {
    let started = Instant::now();
    let io_error = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::TimedOut => IpcError::Timeout(timeout),
        _ => IpcError::Io(error),
    };
    let line = serde_json::to_string(&ControlRequest {
        request_id,
        request,
    })?;
    pipe.write_line(&line, timeout.saturating_sub(started.elapsed()), cancel)
        .map_err(io_error)?;
    let line = pipe
        .read_line(timeout.saturating_sub(started.elapsed()), cancel)
        .map_err(io_error)?;
    let reply: ControlReply = serde_json::from_str(&line)?;
    if reply.request_id != request_id {
        return Err(IpcError::Protocol(format!(
            "expected request {request_id}, received {}",
            reply.request_id,
        )));
    }
    match reply.response {
        WorkerResponse::Error { message } => Err(IpcError::Worker(message)),
        response => Ok(response),
    }
}

impl Drop for Vst3WorkerProcess {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn select_worker_binary() -> Result<(PathBuf, &'static str), IpcError> {
    let mut searched = Vec::new();
    if let Some(env_path) = std::env::var_os("HUMHUM_VST3_WORKER_BIN") {
        let executable = std::path::absolute(&env_path).map_err(|error|
            IpcError::WorkerBinaryNotFound(format!("HUMHUM_VST3_WORKER_BIN={env_path:?}: {error}")))?;
        if executable.is_file() {
            return Ok((executable, "HUMHUM_VST3_WORKER_BIN"));
        }
        return Err(IpcError::WorkerBinaryNotFound(format!("HUMHUM_VST3_WORKER_BIN={}", executable.display())));
    }

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("vst3-juce-worker.exe");
        searched.push(sibling.display().to_string());
        if sibling.is_file() {
            return Ok((sibling, "beside host executable"));
        }
    }
    #[cfg(debug_assertions)]
    if let Some(workspace) = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2) {
        for rel in [
            "workers/vst3-juce-worker/build/vst3-juce-worker_artefacts/Release/vst3-juce-worker.exe",
            "workers/vst3-juce-worker/build/Release/vst3-juce-worker.exe",
            "workers/vst3-juce-worker/build/vst3-juce-worker_artefacts/Debug/vst3-juce-worker.exe",
        ] {
            let p = workspace.join(rel);
            searched.push(p.display().to_string());
            if p.is_file() {
                return Ok((p,"workspace build"));
            }
        }
    }

    Err(IpcError::WorkerBinaryNotFound(searched.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "uses a real named pipe and a 47-second cold plugin load"]
    fn offline_cold_plugin_load_can_finish_beyond_the_live_load_deadline() {
        use std::io::{BufRead, BufReader, Write};
        let path = format!(r"\\.\pipe\humhum-cold-plugin-{}", uuid::Uuid::new_v4());
        let mut pipe = NamedPipeServer::create(&path).unwrap();
        let worker = std::thread::spawn(move || {
            let mut connection = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)
                .unwrap();
            let mut line = String::new();
            BufReader::new(&connection).read_line(&mut line).unwrap();
            let call: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(call["op"], "load_plugin");
            assert_eq!(call["is_offline"], true);
            std::thread::sleep(Duration::from_secs(47));
            let info = LoadedPluginInfo {
                slot_idx: 0,
                class_id: "delayed".into(),
                version: "1".into(),
                latency_samples: 0,
                num_inputs: 0,
                num_outputs: 2,
                accepts_midi: true,
                produces_midi: false,
                scoped_file_reads: 0,
                buses: Default::default(),
                worker_load_ms: 47_000,
                worker_set_state_ms: 0,
            };
            let mut reply = serde_json::to_value(WorkerResponse::LoadedPlugin(info)).unwrap();
            reply["request_id"] = call["request_id"].clone();
            writeln!(connection, "{reply}").unwrap();
        });
        pipe.wait_for_connection(Duration::from_secs(5), None).unwrap();
        assert_eq!(plugin_load_timeout(false), Duration::from_secs(45));
        let started = Instant::now();
        let request = WorkerRequest::LoadPlugin {
            slot_idx: 0,
            plugin_path: "delayed.vst3".into(),
            plugin_uid: None,
            class_id: None,
            expected_version: None,
            is_offline: true,
            initial_state: None,
        };
        let result = exchange_control(&mut pipe, 13, &request, plugin_load_timeout(true), None)
            .unwrap();
        assert!(matches!(result, WorkerResponse::LoadedPlugin(_)));
        assert!(started.elapsed() > plugin_load_timeout(false));
        worker.join().unwrap();
    }

    #[test]
    fn worker_process_handshake_ping_scan_and_shutdown() {
        let proc = Vst3WorkerProcess::spawn(48_000).expect("spawn vst3-juce-worker");
        assert!(proc.is_alive());
        assert!(proc.worker_pid() > 0);
        proc.ping().expect("ping worker");
        let empty_scan = proc
            .scan_plugins(vec!["d:\\nonexistent_vst3_dir_xyz".to_string()])
            .expect("scan nonexistent dir cleanly");
        assert!(empty_scan.is_empty());
        proc.shutdown();
    }

    #[test]
    fn single_slot_worker_enforces_one_slot_limit() {
        let proc = Vst3WorkerProcess::spawn_single_slot(48_000).expect("spawn single-slot worker");
        assert_eq!(proc.max_slots(), 1);
        let out_of_bounds = proc.unload_plugin(1).expect_err("slot 1 must be rejected");
        assert!(
            out_of_bounds.to_string().contains("slot_idx out of bounds"),
            "unexpected error: {out_of_bounds}"
        );
        proc.shutdown();
    }

    #[test]
    fn module_initialized_frame_releases_init_gate_before_state_restore_completes() {
        use std::io::{BufRead, BufReader, Write};
        use std::sync::mpsc;

        let path = format!(r"\\.\pipe\humhum-early-gate-{}", uuid::Uuid::new_v4());
        let mut pipe = NamedPipeServer::create(&path).unwrap();
        let (ack_tx, ack_rx) = mpsc::channel::<()>();
        let (finish_tx, finish_rx) = mpsc::channel::<()>();

        let worker = std::thread::spawn(move || {
            let mut connection = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)
                .unwrap();
            let mut line = String::new();
            BufReader::new(&connection).read_line(&mut line).unwrap();
            let call: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(call["op"], "load_plugin");
            let req_id = call["request_id"].clone();

            let mut init_frame = serde_json::to_value(WorkerResponse::ModuleInitialized).unwrap();
            init_frame["request_id"] = req_id.clone();
            writeln!(connection, "{init_frame}").unwrap();
            connection.flush().unwrap();

            // Block final reply until the host proves its init_gate Drop has already fired.
            finish_rx.recv_timeout(Duration::from_secs(3)).unwrap();

            let info = LoadedPluginInfo {
                slot_idx: 0,
                class_id: "0123456789ABCDEF0123456789ABCDEF".into(),
                version: "1.0.0".into(),
                latency_samples: 64,
                num_inputs: 0,
                num_outputs: 2,
                accepts_midi: true,
                produces_midi: false,
                scoped_file_reads: 0,
                buses: Default::default(),
                worker_load_ms: 12,
                worker_set_state_ms: 340,
            };
            let mut reply = serde_json::to_value(WorkerResponse::LoadedPlugin(info)).unwrap();
            reply["request_id"] = req_id;
            writeln!(connection, "{reply}").unwrap();
        });

        struct DropNotifier(mpsc::Sender<()>);
        impl Drop for DropNotifier {
            fn drop(&mut self) {
                let _ = self.0.send(());
            }
        }

        let verifier = std::thread::spawn(move || {
            ack_rx
                .recv_timeout(Duration::from_secs(3))
                .expect("init gate must drop upon ModuleInitialized before final reply");
            finish_tx.send(()).unwrap();
        });

        pipe.wait_for_connection(Duration::from_secs(5), None).unwrap();
        let mut gate = Some(DropNotifier(ack_tx));
        let req = WorkerRequest::LoadPlugin {
            slot_idx: 0,
            plugin_path: "Kontakt 8.vst3".into(),
            plugin_uid: None,
            class_id: Some("0123456789ABCDEF0123456789ABCDEF".into()),
            expected_version: None,
            is_offline: false,
            initial_state: Some(InitialPluginState {
                state_file_path: "blobs/deadbeef.bin".into(),
                strict: false,
                vst3_preset: false,
            }),
        };
        let loaded = exchange_load_plugin(
            &mut pipe,
            7,
            &req,
            Duration::from_secs(5),
            Duration::from_secs(5),
            &mut gate,
        )
        .unwrap();
        assert!(gate.is_none());
        assert_eq!(loaded.worker_load_ms, 12);
        assert_eq!(loaded.worker_set_state_ms, 340);
        verifier.join().unwrap();
        worker.join().unwrap();
    }
}
