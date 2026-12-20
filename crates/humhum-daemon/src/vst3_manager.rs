use humhum_audio::{RealtimeVst3Dispatcher, RealtimeVst3Slot, VST3_REALTIME_FRAMES, Vst3AudioBridge};
use humhum_compiler::Vst3CompileContext;
use humhum_schema::{
    ClipContent, DspKind, OutputTarget, PluginHydrationStatus, PluginInstanceId, ProjectState,
    SoundSource, TrackId, TrackKind, Vst3ParamInfo, Vst3PluginConfig, Vst3PluginDescriptor,
};
use humhum_schema::routing::{AudioRoute, Vst3Buses};
use humhum_schema::automation::AutomationTarget;
use humhum_schema::diagnostics::TrackIssue;
use humhum_state::BlobStore;
use humhum_worker_ipc::{
    InitialPluginState, LoadPluginSpec, MAX_VST3_SLOTS, PluginLoadTimings,
    StandardInstrumentSelection, Vst3Program, Vst3WorkerProcess,
};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::Duration;

mod project_open;

#[derive(Clone)]
pub(crate) struct RtInstance {
    config: Arc<Vst3PluginConfig>,
    process: Arc<Vst3WorkerProcess>,
    audio: Arc<RealtimeVst3Slot>,
    latency_samples: u32,
    buses: Vst3Buses,
    parameter_steps: Option<Arc<HashMap<u32, u32>>>,
}

impl RtInstance {
    pub(crate) fn capture_verification_state(&self, path: &Path) -> Result<(), String> {
        let info = self
            .process
            .get_state_chunk_to_file(0, path)
            .map_err(|e| e.to_string())?;
        if info.byte_len == 0 || info.byte_len > 16 * 1024 * 1024 {
            return Err("invalid restored plug-in state size".into());
        }
        Ok(())
    }

    fn matches(&self, config: &Vst3PluginConfig, sample_rate: u32) -> bool {
        self.process.sample_rate() == sample_rate
            && self.config.plugin_path == config.plugin_path
            && self.config.plugin_id == config.plugin_id
            && config
                .class_id
                .as_ref()
                .is_none_or(|id| self.config.class_id.as_ref() == Some(id))
            && self.config.state_blob == config.state_blob
    }

    pub(crate) fn latency_samples(&self) -> u32 {
        self.latency_samples
    }

    fn refresh_metadata(&mut self, automated: bool) -> Result<(), String> {
        if self.process.is_alive() && !self.process.requires_rt_recovery() {
            self.latency_samples = self.process.slot_latency_samples(0);
            if automated && self.parameter_steps.is_none() {
                self.parameter_steps = Some(Arc::new(parameter_steps(&self.process, 0)?));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Vst3OpenOptions {
    pub progressive: bool,
    pub lazy_dormant: bool,
}

impl Default for Vst3OpenOptions {
    fn default() -> Self {
        Self {
            progressive: true,
            lazy_dormant: true,
        }
    }
}

#[derive(Default)]
pub(crate) struct PreparedRt {
    pub context: Vst3CompileContext,
    instances: Vec<RtInstance>,
    failures: PublishedFailures,
    loading: Vec<Arc<Vst3PluginConfig>>,
    dormant: Vec<Arc<Vst3PluginConfig>>,
    pub hydration_status: Option<PluginHydrationStatus>,
    pub spawn_hydration_generation: Option<u64>,
}

#[derive(Clone)]
struct PluginLoadFailure {
    config: Arc<Vst3PluginConfig>,
    message: String,
}

#[derive(Default)]
struct PublishedFailures {
    project_id: Option<uuid::Uuid>,
    plugins: Vec<PluginLoadFailure>,
}

#[derive(Default)]
struct PendingProjectPlugins {
    project_id: Option<uuid::Uuid>,
    generation: u64,
    loading: Vec<Arc<Vst3PluginConfig>>,
    dormant: Vec<Arc<Vst3PluginConfig>>,
    queue: VecDeque<(usize, Vst3PluginConfig)>,
    batch_completed: usize,
    batch_total: usize,
    active_runner: bool,
    next_slot_order: usize,
    needs_plan_refresh: bool,
}

impl PendingProjectPlugins {
    fn hydration_status(&self) -> Option<PluginHydrationStatus> {
        (!self.loading.is_empty() && self.batch_total > 0).then(|| PluginHydrationStatus {
            completed: self.batch_completed.min(self.batch_total),
            total: self.batch_total,
            active_plugin: self.loading.first().map(|cfg| cfg.plugin_name.clone()),
        })
    }
}

impl PreparedRt {
    fn with_deferred(
        project_id: uuid::Uuid,
        instances: Vec<RtInstance>,
        plugins: Vec<PluginLoadFailure>,
        loading: Vec<Arc<Vst3PluginConfig>>,
        dormant: Vec<Arc<Vst3PluginConfig>>,
        hydration_status: Option<PluginHydrationStatus>,
        spawn_hydration_generation: Option<u64>,
    ) -> Self {
        let skipped = plugins.iter().map(|failure| failure.config.instance_id).collect();
        let deferred = loading
            .iter()
            .chain(&dormant)
            .map(|cfg| cfg.instance_id)
            .collect();
        let mut context = Vst3CompileContext {
            skipped,
            deferred,
            ..Default::default()
        };
        for (slot, instance) in instances.iter().enumerate() {
            let id = instance.config.instance_id;
            if let Some(parameters) = &instance.parameter_steps {
                context.automation_parameters.insert(id, (**parameters).clone());
            }
            context.buses.insert(id, instance.buses.clone());
            context.slots.insert(id, (slot, instance.latency_samples.saturating_add(VST3_REALTIME_FRAMES as u32)));
        }
        Self {
            context,
            instances,
            failures: PublishedFailures { project_id: Some(project_id), plugins },
            loading,
            dormant,
            hydration_status,
            spawn_hydration_generation,
        }
    }

    pub(crate) fn track_issues(&self, project: &ProjectState) -> Vec<TrackIssue> {
        let mut issues: Vec<TrackIssue> = self
            .failures
            .plugins
            .iter()
            .map(|failure| TrackIssue {
                track_id: plugin_track_owner(project, failure.config.instance_id)
                    .map(|track| track.id),
                code: "vst3_load_failed".into(),
                label: failure.config.plugin_name.clone(),
                message: failure.message.clone(),
            })
            .collect();
        issues.extend(self.loading.iter().map(|cfg| TrackIssue {
            track_id: plugin_track_owner(project, cfg.instance_id).map(|track| track.id),
            code: "vst3_loading".into(),
            label: cfg.plugin_name.clone(),
            message: "正在后台热装配插件与音色，就绪后自动接入播放…".into(),
        }));
        issues.extend(self.dormant.iter().map(|cfg| TrackIssue {
            track_id: plugin_track_owner(project, cfg.instance_id).map(|track| track.id),
            code: "vst3_dormant".into(),
            label: cfg.plugin_name.clone(),
            message: "静音或无片段轨道已休眠省内存；取消静音、写入音符、录音武装或打开插件界面时自动唤醒。".into(),
        }));
        issues
    }

    pub(crate) fn bridge(&self) -> Option<Arc<Vst3AudioBridge>> {
        (!self.instances.is_empty()).then(|| {
            Arc::new(Vst3AudioBridge::with_isolated_slots(
                self.instances
                    .iter()
                    .map(|instance| Arc::clone(&instance.audio))
                    .collect(),
            ))
        })
    }
}

pub(super) struct InstanceStartTimings {
    pub spawn_ms: u64,
    pub load: PluginLoadTimings,
}

fn is_standard_preset_file(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut header = [0_u8; 4];
    file.read_exact(&mut header).is_ok() && header == *b"VST3"
}

fn initial_state_for_config(
    config: &Vst3PluginConfig,
    blobs: &BlobStore,
    staging_dir: &Path,
    force_strict_hosted: bool,
) -> Result<Option<InitialPluginState>, String> {
    let Some(hash) = &config.state_blob else {
        return Ok(None);
    };
    let path = blobs
        .resolve_file_path(hash, staging_dir)
        .map_err(|error| format!("failed to locate VST3 state blob for '{}': {error}", config.plugin_name))?;
    let is_preset = !force_strict_hosted && is_standard_preset_file(&path);
    Ok(Some(InitialPluginState {
        state_file_path: path.to_string_lossy().into_owned(),
        strict: force_strict_hosted || is_preset,
        vst3_preset: is_preset,
    }))
}

fn load_plugin_timed(
    process: &Vst3WorkerProcess,
    slot: u32,
    config: &Vst3PluginConfig,
    blobs: &BlobStore,
    staging_dir: &Path,
    offline: bool,
) -> Result<(String, u32, Vst3Buses, PluginLoadTimings), String> {
    let initial_state = initial_state_for_config(config, blobs, staging_dir, false)?;
    let has_state = initial_state.is_some();
    let (loaded, timings) = process
        .load_plugin_with_state(LoadPluginSpec {
            slot_idx: slot,
            plugin_path: config.plugin_path.clone(),
            plugin_uid: (!config.plugin_id.is_empty()).then(|| config.plugin_id.clone()),
            class_id: config.class_id.clone(),
            expected_version: None,
            is_offline: offline,
            initial_state,
        })
        .map_err(|error| {
            let msg = error.to_string();
            if has_state && (msg.contains("state") || msg.contains("preset")) {
                format!("failed to restore VST3 '{}': {error}", config.plugin_name)
            } else {
                format!("failed to load VST3 '{}': {error}", config.plugin_name)
            }
        })?;
    Ok((
        loaded.class_id,
        loaded.latency_samples,
        loaded.buses,
        timings,
    ))
}

fn load_plugin(
    process: &Vst3WorkerProcess,
    slot: u32,
    config: &Vst3PluginConfig,
    blobs: &BlobStore,
    staging_dir: &Path,
    offline: bool,
) -> Result<(String, u32, Vst3Buses), String> {
    load_plugin_timed(process, slot, config, blobs, staging_dir, offline)
        .map(|(class_id, latency, buses, _)| (class_id, latency, buses))
}

pub(crate) fn validate_interchange_plugin(
    config: &Vst3PluginConfig,
    blobs: &BlobStore,
    scratch: &Path,
) -> Result<u32, String> {
    let staging = humhum_paths::scratch(scratch).map_err(|error| error.to_string())?;
    let process = Vst3WorkerProcess::spawn_single_slot(48_000).map_err(|error| error.to_string())?;
    load_plugin(&process, 0, config, blobs, staging.path(), true).map(|(_, latency, _)| latency)
}

pub(crate) fn interchange_preset(
    config: &Vst3PluginConfig,
    blobs: &BlobStore,
    sample_rate: u32,
    scratch:&Path,
) -> Result<(String, Option<Vec<u8>>), String> {
    if let Some(class_id) = &config.class_id {
        if let Some(hash) = &config.state_blob {
            let bytes = blobs.get(hash).map_err(|error| error.to_string())?;
            if bytes.starts_with(b"VST3") {
                return Ok((class_id.clone(), Some(bytes.to_vec())));
            }
        }
        if config.plugin_path.is_empty() {
            return Ok((class_id.clone(), None));
        }
    }
    let staging = humhum_paths::scratch(scratch).map_err(|error| error.to_string())?;
    let process = Vst3WorkerProcess::spawn_single_slot(sample_rate).map_err(|error| error.to_string())?;
    let (class_id, _, _) = load_plugin(&process, 0, config, blobs, staging.path(), true)?;
    let out_path = staging.path().join("preset.bin");
    process
        .get_vst3_preset_to_file(0, &out_path)
        .map_err(|error| error.to_string())?;
    let bytes = std::fs::read(&out_path).map_err(|error| error.to_string())?;
    Ok((class_id, Some(bytes)))
}

// Only short agent measurements may omit idle MIDI presets. Never infer silence
// from clip bounds: performance timing, constraints and keyswitches change them.
pub(crate) fn idle_preview_sources(
    project: &ProjectState, profiles: &HashMap<String, humhum_schema::InstrumentProfile>,
    range: humhum_schema::BeatRange,
) -> Result<HashSet<PluginInstanceId>, String> {
    let automated = automated_instances(project);
    let mut candidates = HashMap::new();
    for track in &project.tracks {
        if let SoundSource::ExternalVst3(config) = &track.source
            && config.is_instrument && config.instrument_selection.is_some()
            && config.reported_latency_samples == 0 && !config.installation_id.is_empty()
            && !project.fully_frozen(track) && !automated.contains(&config.instance_id)
            && !project.audio_routes.iter().any(|r| r.instance_id() == Some(config.instance_id))
        {
            candidates.insert(track.id, config.instance_id);
        }
    }
    if candidates.is_empty() { return Ok(HashSet::new()); }
    let tempo = humhum_compiler::CompiledTempoMap::build(project.global.sample_rate, &project.global.tempo_map)
        .map_err(|e| e.to_string())?;
    let start = tempo.beat_to_sample(range.start_beat);
    let end = tempo.beat_to_sample(range.end_beat).saturating_add(u64::from(project.global.sample_rate));
    let notes = humhum_music::constraints::resolve_track_notes(project);
    let schedules = humhum_compiler::lowering::lower_midi_schedules(project, &tempo, profiles, &notes);
    Ok(schedules.iter().filter(|s| !s.events.iter().any(|e| (start..end).contains(&e.sample_offset)))
        .filter_map(|s| candidates.get(&s.track_id).copied()).collect())
}

fn automated_instances(project: &ProjectState) -> HashSet<PluginInstanceId> {
    project.automation.iter().filter_map(|lane| match lane.target {
        AutomationTarget::Vst3Parameter { instance_id, .. } => Some(instance_id),
        _ => None,
    }).collect()
}

fn parameter_steps(process: &Vst3WorkerProcess, slot: u32) -> Result<HashMap<u32, u32>, String> {
    let parameters = process.list_parameters(slot).map_err(|error| error.to_string())?;
    Ok(parameters.into_iter().filter(|param| param.is_automatable)
        .filter_map(|param| param.param_id.map(|id| (id, param.step_count))).collect())
}

pub(crate) fn vst3_installation_id(path: &Path, class_id: &str) -> Option<String> {
    let canonical = path.canonicalize().ok()?;
    let mut hash = Sha256::new();
    hash.update(b"humhum-vst3-installation-v1\0");
    hash.update(std::env::consts::ARCH.as_bytes());
    hash.update([0]);
    hash.update(class_id.as_bytes());
    hash.update([0]);
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        for unit in canonical.as_os_str().encode_wide() {
            hash.update(unit.to_le_bytes());
        }
    }
    #[cfg(not(windows))]
    hash.update(canonical.as_os_str().as_encoded_bytes());
    Some(format!("{:x}", hash.finalize()))
}

pub struct Vst3WorkerManager {
    pub(crate) adapters: RwLock<crate::vst3_adapters::registry::AdapterRegistry>,
    sample_rate: std::sync::atomic::AtomicU32,
    blobs: RwLock<BlobStore>,
    blob_staging_dir: tempfile::TempDir,
    probe_cache: Mutex<VecDeque<(String,humhum_schema::vst3_adapter::ProbeInstrumentReply)>>,
    rt_instances: Mutex<Vec<RtInstance>>,
    pending_rt: Mutex<PendingProjectPlugins>,
    hydration_cv: Condvar,
    dispatcher: Mutex<Option<RealtimeVst3Dispatcher>>,
    catalog: Mutex<Vec<Vst3PluginDescriptor>>,
    failures: Mutex<PublishedFailures>,
    telemetry_log_dir: Mutex<Option<PathBuf>>,
}

mod probe;

impl Vst3WorkerManager {
    pub fn new(sample_rate: u32, scratch:&Path) -> std::io::Result<Self> {
        let blob_staging_dir = humhum_paths::scratch(scratch)?;
        Ok(Self {
            adapters: RwLock::default(),
            sample_rate: std::sync::atomic::AtomicU32::new(sample_rate.max(8_000)),
            blobs: RwLock::new(BlobStore::new()),
            blob_staging_dir,
            probe_cache: Mutex::default(),
            rt_instances: Mutex::new(Vec::new()),
            pending_rt: Mutex::default(),
            hydration_cv: Condvar::new(),
            dispatcher: Mutex::new(None),
            catalog: Mutex::new(Vec::new()),
            failures: Mutex::default(),
            telemetry_log_dir: Mutex::new(None),
        })
    }

    // Some plug-ins accept state before their asynchronous engine is ready.
    // Only poll on the loading thread, before publishing any audio slot. Do
    // not retain the registry lock across IPC or delay unrelated components.
    fn wait_for_initialization(
        &self,
        process: &Vst3WorkerProcess,
        slot: u32,
        class_id: &str,
    ) -> Result<u64, String> {
        let names = self
            .adapters
            .read()
            .map_err(|_| "VST3 adapter registry lock poisoned")?
            .initializing_parameter_names(class_id);
        if names.is_empty() {
            return Ok(0);
        }
        let start = std::time::Instant::now();
        loop {
            for (index, name) in names.iter().enumerate() {
                let parameter = process
                    .get_parameter(slot, index as u32)
                    .map_err(|e| format!("VST3 {class_id} readiness check failed: {e}"))?;
                if parameter.name != *name {
                    return Ok(start.elapsed().as_millis() as u64);
                }
            }
            if start.elapsed() >= Duration::from_secs(30) {
                return Err(format!(
                    "VST3 {class_id} is still initializing after 30 seconds"
                ));
            }
            std::thread::sleep(Duration::from_millis(75));
        }
    }

    pub fn set_blob_store(&self, blobs: BlobStore) {
        if let Ok(mut guard) = self.blobs.write() {
            *guard = blobs;
        }
    }

    #[must_use]
    pub fn blob_store(&self) -> BlobStore {
        self.blobs
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    pub(crate) fn wait_for_active_hydration(&self, timeout: Duration) {
        if let Ok(pending) = self.pending_rt.lock()
            && !pending.loading.is_empty()
        {
            let _ = self
                .hydration_cv
                .wait_timeout_while(pending, timeout, |state| !state.loading.is_empty());
        }
    }

    pub(crate) fn take_needs_plan_refresh(&self) -> bool {
        self.pending_rt
            .lock()
            .is_ok_and(|mut pending| std::mem::replace(&mut pending.needs_plan_refresh, false))
    }

    /// Prefer the selected installation. After relocation a ClassID must match exactly once.
    pub(crate) fn resolve_plugin_config(&self, mut config: Vst3PluginConfig) -> Vst3PluginConfig {
        if !config.plugin_path.is_empty() || config.installation_id.is_empty() {
            return config;
        }
        let catalog = self.list_plugins();
        let mut compatible = catalog.iter().filter(|item| {
            item.is_instrument == config.is_instrument
                && item.installation_id.is_some()
                && config.class_id.as_ref().map_or_else(
                    || item.plugin_id == config.plugin_id,
                    |id| item.class_id.as_ref().is_some_and(|other| other.eq_ignore_ascii_case(id)),
                )
                && Path::new(&item.path).is_absolute()
                && Path::new(&item.path).exists()
        });
        let chosen = compatible.clone()
            .find(|item| item.installation_id.as_ref() == Some(&config.installation_id))
            .or_else(|| compatible.next().filter(|_| compatible.next().is_none()));
        if let Some(item) = chosen {
            config.plugin_path.clone_from(&item.path);
            config.plugin_id.clone_from(&item.plugin_id);
            config.class_id.clone_from(&item.class_id);
        }
        config
    }

    /// A DAWproject export may need a worker to convert a raw state chunk to a preset.
    /// Only enrich the temporary export snapshot, including bypassed and frozen devices.
    pub(crate) fn resolve_interchange_devices(&self, project: &mut ProjectState) {
        let bind = |config: &mut Vst3PluginConfig| {
            *config = self.resolve_plugin_config(config.clone());
        };
        for track in &mut project.tracks {
            if let SoundSource::ExternalVst3(config) = &mut track.source {
                bind(config);
            }
        }
        for slot in project.tracks.iter_mut().flat_map(|track| &mut track.dsp_chain)
            .chain(&mut project.master.dsp_chain) {
            if let DspKind::ExternalVst3(config) = &mut slot.kind {
                bind(config);
            }
        }
    }

    pub fn set_telemetry_log_dir(&self, dir: Option<PathBuf>) {
        if let Ok(mut target) = self.telemetry_log_dir.lock() {
            *target = dir;
        }
    }

    pub(super) fn telemetry_log_dir(&self) -> Option<PathBuf> {
        self.telemetry_log_dir
            .lock()
            .ok()
            .and_then(|dir| dir.clone())
    }

    pub fn set_sample_rate(&self, next: u32) {
        self.sample_rate
            .store(next, std::sync::atomic::Ordering::Release);
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate.load(std::sync::atomic::Ordering::Acquire)
    }

    fn attach_audio(&self, process: &Arc<Vst3WorkerProcess>) -> Result<Arc<RealtimeVst3Slot>, String> {
        let mut dispatcher = self.dispatcher.lock().map_err(|_| "VST3 dispatcher lock poisoned")?;
        if dispatcher.is_none() {
            *dispatcher = Some(RealtimeVst3Dispatcher::start().map_err(|error| error.to_string())?);
        }
        dispatcher.as_ref().ok_or("VST3 dispatcher did not start")?
            .attach(Arc::clone(process)).map_err(|error| error.to_string())
    }

    pub(super) fn start_instance_timed(
        &self,
        mut config: Vst3PluginConfig,
        sample_rate: u32,
    ) -> Result<(RtInstance, InstanceStartTimings), (String, u64)> {
        if config.plugin_path.is_empty() {
            return Err((unlinked_plugin(&config), 0));
        }
        let spawn_started = std::time::Instant::now();
        let process = Arc::new(
            Vst3WorkerProcess::spawn_single_slot(sample_rate)
                .map_err(|error| (error.to_string(), spawn_started.elapsed().as_millis() as u64))?,
        );
        let spawn_ms = spawn_started.elapsed().as_millis() as u64;
        let blobs = self.blob_store();
        let (class_id, latency_samples, buses, mut load) =
            load_plugin_timed(&process, 0, &config, &blobs, self.blob_staging_dir.path(), false)
                .map_err(|err| (err, spawn_ms))?;
        load.load_plugin_ms += self.wait_for_initialization(&process, 0, &class_id)
            .map_err(|err| (err, spawn_ms))?;
        config.class_id = Some(class_id);
        let audio = self.attach_audio(&process).map_err(|err| (err, spawn_ms))?;
        Ok((
            RtInstance {
                config: Arc::new(config),
                process,
                audio,
                latency_samples,
                buses,
                parameter_steps: None,
            },
            InstanceStartTimings { spawn_ms, load },
        ))
    }

    fn start_instance(&self, config: Vst3PluginConfig, sample_rate: u32) -> Result<RtInstance, String> {
        self.start_instance_timed(config, sample_rate)
            .map(|(instance, _)| instance)
            .map_err(|(err, _)| err)
    }

    pub(crate) fn reclaim_retired_audio(&self) {
        if let Ok(dispatcher) = self.dispatcher.lock() && let Some(dispatcher) = dispatcher.as_ref() {
            dispatcher.reclaim_retired();
        }
    }

    pub fn set_cached_catalog(&self, mut plugins: Vec<Vst3PluginDescriptor>) {
        plugins.sort_by_cached_key(|plugin| {
            (plugin.name.to_lowercase(), plugin.installation_id.clone())
        });
        if let Ok(mut catalog) = self.catalog.lock() {
            *catalog = plugins;
        }

    }

    pub fn merge_discovered_plugins(&self, incoming: &[Vst3PluginDescriptor]) {
        if incoming.is_empty() {
            return;
        }
        let dedup_key = |plugin: &Vst3PluginDescriptor| -> String {
            if let Some(id) = plugin.installation_id.as_deref() {
                return format!("id:{id}");
            }
            let normalized_path = if cfg!(windows) {
                plugin.path.replace('/', "\\").to_ascii_lowercase()
            } else {
                plugin.path.clone()
            };
            format!("uid:{normalized_path}::{}", plugin.plugin_uid)
        };
        if let Ok(mut catalog) = self.catalog.lock() {
            let mut positions: HashMap<String, usize> = catalog
                .iter()
                .enumerate()
                .map(|(idx, item)| (dedup_key(item), idx))
                .collect();
            for plugin in incoming {
                let key = dedup_key(plugin);
                if let Some(&idx) = positions.get(&key) {
                    catalog[idx] = plugin.clone();
                } else {
                    positions.insert(key, catalog.len());
                    catalog.push(plugin.clone());
                }
            }
            catalog.sort_by_cached_key(|plugin| {
                (plugin.name.to_lowercase(), plugin.installation_id.clone())
            });
        }
    }

    #[must_use]
    pub fn list_plugins(&self) -> Vec<Vst3PluginDescriptor> {
        self.catalog.lock().map(|c| c.clone()).unwrap_or_default()
    }

    pub(crate) fn list_standard_programs(
        &self,
        cfg: &Vst3PluginConfig,
        version: &str,
    ) -> Result<Vec<Vst3Program>, String> {
        let worker =
            Vst3WorkerProcess::spawn_single_slot(self.sample_rate()).map_err(|error| error.to_string())?;
        load_adapter_component(&worker, 0, cfg, version, true)?;
        worker.list_programs().map_err(|error| error.to_string())
    }

    pub(crate) fn capture_standard_instrument(
        &self,
        cfg: &Vst3PluginConfig,
        version: &str,
        selection: StandardInstrumentSelection,
    ) -> Result<(String, humhum_schema::vst3_adapter::InstrumentProbe,u64), String> {
        let worker =
            Vst3WorkerProcess::spawn_single_slot(self.sample_rate()).map_err(|error| error.to_string())?;
        load_adapter_component(&worker, 0, cfg, version, true)?;
        let out_file = tempfile::Builder::new()
            .suffix(".bin")
            .tempfile_in(self.blob_staging_dir.path())
            .map_err(|error| error.to_string())?;
        let captured = worker
            .prepare_instrument_to_file(selection, out_file.path())
            .map_err(|error| error.to_string())?;
        if captured.byte_len == 0 {
            return Err("VST3 component did not provide its instrument state".into());
        }
        let hash = self.blob_store()
            .put_file(out_file.path())
            .map_err(|error| error.to_string())?;
        // Capture before playing notes. This preparation worker never enters the RT graph.
        // PrepareInstrument leaves its single slot disabled. Reset clears the
        // program-selection block and publishes READY before the isolated probe.
        let started=std::time::Instant::now();
        let probe = match worker.reset_plugin(0) {
            Ok(()) => self.measure_instrument(Arc::new(worker), cfg),
            Err(e) => humhum_schema::vst3_adapter::InstrumentProbe::Unavailable { error: e.to_string() },
        };
        Ok((hash, probe,started.elapsed().as_millis() as u64))
    }

    pub(crate) fn capture_adapter_startup_state(
        &self,
        cfg: &Vst3PluginConfig,
        expected_version: &str,
        source: &Path,
        substitute: &Path,
    ) -> Result<String, String> {
        let process =
            Vst3WorkerProcess::spawn_with_file_view(self.sample_rate(), source, substitute)
                .map_err(|error| error.to_string())?;
        let info = load_adapter_component(&process, 0, cfg, expected_version, true)?;
        if info.scoped_file_reads == 0 {
            return Err("VST3 component did not open the requested startup file".into());
        }
        let out_file = tempfile::Builder::new()
            .suffix(".bin")
            .tempfile_in(self.blob_staging_dir.path())
            .map_err(|error| error.to_string())?;
        let state = process
            .get_state_chunk_to_file(0, out_file.path())
            .map_err(|error| error.to_string())?;
        if state.byte_len == 0 {
            return Err("VST3 component did not provide its startup state".into());
        }
        self.blob_store()
            .put_file(out_file.path())
            .map_err(|error| error.to_string())
    }

    pub(crate) fn run_adapter_editor_file(
        &self,
        cfg: &Vst3PluginConfig,
        expected_version: &str,
        file: &Path,
    ) -> Result<Vst3WorkerProcess, String> {
        let process = Vst3WorkerProcess::spawn_with_editor_file(self.sample_rate(), file)
            .map_err(|error| error.to_string())?;
        let blobs = self.blob_store();
        load_adapter_state(&process, 0, cfg, &blobs, self.blob_staging_dir.path(), expected_version, true)?;
        process
            .deliver_editor_file()
            .map_err(|error| error.to_string())?;
        Ok(process)
    }

    // A disposable worker isolates round-robin counters, sustain and sample tails
    // from the instance that will be published to the playback graph.
    pub(crate) fn probe_instrument(
        &self, config: &Vst3PluginConfig, expected_version: &str,
    ) -> humhum_schema::vst3_adapter::InstrumentProbe {
        let load = || -> Result<_, String> {
            let process = Arc::new(Vst3WorkerProcess::spawn_single_slot(self.sample_rate()).map_err(|e| e.to_string())?);
            load_adapter_state(&process, 0, config, &self.blob_store(), self.blob_staging_dir.path(), expected_version, true)?;
            Ok(self.measure_instrument(process, config))
        };
        load().unwrap_or_else(|error| humhum_schema::vst3_adapter::InstrumentProbe::Unavailable { error })
    }

    fn measure_instrument(&self, process: Arc<Vst3WorkerProcess>, config: &Vst3PluginConfig)
        -> humhum_schema::vst3_adapter::InstrumentProbe
    {
        use humhum_schema::vst3_adapter::InstrumentProbe;
        let run = || -> Result<InstrumentProbe, String> {
            if let Some(cid) = &config.class_id {
                self.wait_for_initialization(&process, 0, cid)?;
            }
            probe::check_load(Vst3AudioBridge::with_worker(process), self.sample_rate())
        };
        run().unwrap_or_else(|error| InstrumentProbe::Unavailable { error })
    }

    pub(crate) fn stage_adapter_state(
        &self,
        config: &Vst3PluginConfig,
        expected_version: &str,
    ) -> Result<RtInstance, String> {
        let process = Arc::new(
            Vst3WorkerProcess::spawn_single_slot(self.sample_rate()).map_err(|error| error.to_string())?,
        );
        let blobs = self.blob_store();
        let (latency_samples, buses) = load_adapter_state(
            &process,
            0,
            config,
            &blobs,
            self.blob_staging_dir.path(),
            expected_version,
            false,
        )?;
        if let Some(cid) = &config.class_id {
            self.wait_for_initialization(&process, 0, cid)?;
        }
        let audio = self.attach_audio(&process)?;
        Ok(RtInstance {
            config: Arc::new(config.clone()),
            process,
            audio,
            latency_samples, buses,
            parameter_steps: None,
        })
    }

    fn active_failures(&self, project: &ProjectState) -> Result<Vec<PluginLoadFailure>, String> {
        let failures = self.failures.lock().map_err(|_| "VST3 load diagnostics lock poisoned")?;
        Ok(if failures.project_id == Some(project.id) { failures.plugins.clone() } else { Vec::new() })
    }

    fn skipped_ids(&self, project: &ProjectState) -> Result<HashSet<PluginInstanceId>, String> {
        let failures = self.active_failures(project)?;
        if failures.is_empty() {
            return Ok(HashSet::new());
        }
        let configs = self.playback_configs(project)?;
        Ok(failures.into_iter()
            .filter(|failure| configs.iter().any(|config| config == failure.config.as_ref()))
            .map(|failure| failure.config.instance_id)
            .collect())
    }

    pub(crate) fn skipped_labels(&self, project: &ProjectState) -> Result<Vec<String>, String> {
        let ids = self.skipped_ids(project)?;
        if ids.is_empty() { return Ok(Vec::new()); }
        Ok(collect_playback_vst3_configs(project, true, false).iter().filter(|cfg| ids.contains(&cfg.instance_id))
            .map(|cfg| format!("{} · {} ({})", plugin_track(project, cfg.instance_id), cfg.plugin_name, cfg.instance_id)).collect())
    }

    pub(crate) fn prepare_rt(
        &self,
        project: &ProjectState,
        staged: Option<RtInstance>,
    ) -> Result<PreparedRt, String> {
        self.prepare_rt_with_options(
            project,
            staged,
            Vst3OpenOptions {
                progressive: false,
                lazy_dormant: false,
            },
            &HashSet::new(),
        )
    }

    pub(crate) fn prepare_rt_group(&self, project: &ProjectState, staged: Vec<RtInstance>) -> Result<PreparedRt, String> {
        self.prepare_instances(project, staged, false, Vst3OpenOptions {progressive:false, lazy_dormant:false}, &HashSet::new())
            .map(|(prepared, _)| prepared)
    }

    pub(crate) fn prepare_rt_with_options(
        &self,
        project: &ProjectState,
        staged: Option<RtInstance>,
        options: Vst3OpenOptions,
        engaged_tracks: &HashSet<TrackId>,
    ) -> Result<PreparedRt, String> {
        self.prepare_instances(project, staged.into_iter().collect(), false, options, engaged_tracks)
            .map(|(prepared, _)| prepared)
    }

    fn playback_configs(&self, project: &ProjectState) -> Result<Vec<Vst3PluginConfig>, String> {
        let configs: Vec<Vst3PluginConfig> = collect_playback_vst3_configs(project, true, true)
            .into_iter()
            .map(|cfg| self.resolve_plugin_config(cfg))
            .collect();
        if configs.iter().filter(|config| !config.plugin_path.is_empty()).count() > MAX_VST3_SLOTS {
            return Err(format!("VST3 plugin limit ({MAX_VST3_SLOTS}) exceeded"));
        }
        Ok(configs)
    }

    fn current_instances(&self) -> Result<Vec<RtInstance>, String> {
        self.rt_instances.lock().map(|instances| instances.clone()).map_err(|_| "VST3 RT instances lock poisoned".into())
    }

    fn prepare_instances(
        &self,
        project: &ProjectState,
        mut staged: Vec<RtInstance>,
        recovering: bool,
        options: Vst3OpenOptions,
        engaged_tracks: &HashSet<TrackId>,
    ) -> Result<(PreparedRt, bool), String> {
        let configs = self.playback_configs(project)?;
        let prior_failures = self.active_failures(project)?;
        let dormant_ids = dormant_plugin_ids(project, options.lazy_dormant, engaged_tracks);
        let (currently_loading, previously_dormant) = {
            let pending = self
                .pending_rt
                .lock()
                .map_err(|_| "VST3 pending state lock poisoned")?;
            if pending.project_id == Some(project.id) {
                (
                    pending
                        .loading
                        .iter()
                        .map(|c| c.instance_id)
                        .collect::<HashSet<_>>(),
                    pending
                        .dormant
                        .iter()
                        .map(|c| c.instance_id)
                        .collect::<HashSet<_>>(),
                )
            } else {
                (HashSet::new(), HashSet::new())
            }
        };
        let routed_instances: HashSet<PluginInstanceId> = project
            .audio_routes
            .iter()
            .filter_map(AudioRoute::instance_id)
            .collect();
        let mut failures = Vec::new();
        let current = self.current_instances()?;
        let sample_rate = project.global.sample_rate;
        let mut instances = Vec::with_capacity(configs.len());
        let mut loading = Vec::new();
        let mut dormant = Vec::new();
        let mut newly_enqueued = Vec::new();
        let automated = automated_instances(project);
        let mut recovered = false;
        for config in configs {
            let id = config.instance_id;
            let mut instance = if let Some(index) = staged.iter().position(|instance| instance.config.instance_id == id) {
                let instance = staged.swap_remove(index);
                if !instance.matches(&config, sample_rate) {
                    return Err("staged VST3 configuration changed".into());
                }
                instance
            } else if let Some(previous) = current.iter().find(|instance| {
                instance.config.instance_id == id && instance.matches(&config, sample_rate)
            }) {
                if recovering && previous.process.requires_rt_recovery() {
                    match self.start_instance(config, sample_rate) {
                        Ok(instance) => {
                            recovered = true;
                            let stats = previous.audio.stats();
                            tracing::info!(%id, previous_pid = previous.process.worker_pid(), new_pid = instance.process.worker_pid(),
                                missed_blocks = stats.missed_blocks, late_blocks = stats.late_blocks,
                                worker_faults = stats.worker_faults, "recovered VST3 instance");
                            instance
                        }
                        Err(error) => {
                            tracing::warn!(%error, %id, "VST3 instance recovery failed");
                            previous.clone()
                        }
                    }
                } else {
                    previous.clone()
                }
            } else if currently_loading.contains(&id) {
                loading.push(Arc::new(config));
                continue;
            } else if let Some(failure) = prior_failures.iter().find(|failure| failure.config.as_ref() == &config) {
                failures.push(failure.clone());
                continue;
            } else if config.plugin_path.is_empty() {
                // A newly activated device (e.g. thaw) must play before committing the edit.
                // Existing missing devices were accounted for in prior_failures above.
                if !config.installation_id.is_empty() {
                    return Err(unlinked_plugin(&config));
                }
                let message = unlinked_plugin(&config);
                failures.push(PluginLoadFailure { config: Arc::new(config), message });
                continue;
            } else if dormant_ids.contains(&id)
                && (previously_dormant.contains(&id) || !current.iter().any(|i| i.config.instance_id == id))
            {
                dormant.push(Arc::new(config));
                continue;
            } else if options.progressive
                && !recovering
                && previously_dormant.contains(&id)
                && !routed_instances.contains(&id)
            {
                let arc = Arc::new(config.clone());
                loading.push(arc);
                newly_enqueued.push(config);
                continue;
            } else {
                self.start_instance(config, sample_rate)?
            };
            instance.refresh_metadata(automated.contains(&id))?;
            instances.push(instance);
        }

        let mut spawn_gen = None;
        let hydration_status = {
            let mut pending = self
                .pending_rt
                .lock()
                .map_err(|_| "VST3 pending state lock poisoned")?;
            if pending.project_id != Some(project.id) {
                pending.generation = pending.generation.wrapping_add(1);
                pending.project_id = Some(project.id);
                pending.queue.clear();
                pending.batch_completed = 0;
                pending.batch_total = 0;
                pending.active_runner = false;
                pending.next_slot_order = 0;
            }
            if !newly_enqueued.is_empty() {
                if !pending.active_runner {
                    pending.batch_completed = 0;
                    pending.batch_total = 0;
                }
                for cfg in newly_enqueued {
                    let order = pending.next_slot_order;
                    pending.next_slot_order += 1;
                    pending.queue.push_back((order, cfg));
                    pending.batch_total += 1;
                }
                if !pending.active_runner {
                    pending.active_runner = true;
                    spawn_gen = Some(pending.generation);
                }
            }
            pending.loading.clone_from(&loading);
            pending.dormant.clone_from(&dormant);
            pending.hydration_status()
        };

        Ok((
            PreparedRt::with_deferred(
                project.id,
                instances,
                failures,
                loading,
                dormant,
                hydration_status,
                spawn_gen,
            ),
            recovered,
        ))
    }

    pub(crate) fn snapshot_rt_for_state(&self, project: &ProjectState) -> Result<PreparedRt, String> {
        let configs = self.playback_configs(project)?;
        let automated = automated_instances(project);
        let sample_rate = project.global.sample_rate;
        let current = self.current_instances()?;
        let (loading_map, dormant_map, hydration_status) = {
            let pending = self
                .pending_rt
                .lock()
                .map_err(|_| "VST3 pending state lock poisoned")?;
            if pending.project_id == Some(project.id) {
                (
                    pending
                        .loading
                        .iter()
                        .map(|c| (c.instance_id, Arc::clone(c)))
                        .collect::<HashMap<_, _>>(),
                    pending
                        .dormant
                        .iter()
                        .map(|c| (c.instance_id, Arc::clone(c)))
                        .collect::<HashMap<_, _>>(),
                    pending.hydration_status(),
                )
            } else {
                (HashMap::new(), HashMap::new(), None)
            }
        };
        let prior_failures = self.active_failures(project)?;
        let mut instances = Vec::with_capacity(configs.len());
        let mut loading = Vec::new();
        let mut dormant = Vec::new();
        let mut failures = Vec::new();
        for config in configs {
            let id = config.instance_id;
            if let Some(mut existing) = current
                .iter()
                .find(|inst| inst.config.instance_id == id && inst.matches(&config, sample_rate))
                .cloned()
            {
                let needed_steps = existing.parameter_steps.is_none() && automated.contains(&id);
                let _ = existing.refresh_metadata(automated.contains(&id));
                if needed_steps
                    && existing.parameter_steps.is_some()
                    && let Ok(mut live) = self.rt_instances.lock()
                    && let Some(slot) = live.iter_mut().find(|inst| {
                        inst.config.instance_id == id
                            && Arc::ptr_eq(&inst.process, &existing.process)
                    })
                {
                    slot.parameter_steps.clone_from(&existing.parameter_steps);
                }
                instances.push(existing);
            } else if let Some(cfg) = loading_map.get(&id) {
                loading.push(Arc::clone(cfg));
            } else if let Some(cfg) = dormant_map.get(&id) {
                dormant.push(Arc::clone(cfg));
            } else if let Some(failure) = prior_failures
                .iter()
                .find(|f| f.config.instance_id == id)
            {
                failures.push(failure.clone());
            } else if config.plugin_path.is_empty() {
                failures.push(PluginLoadFailure {
                    message: unlinked_plugin(&config),
                    config: Arc::new(config),
                });
            }
        }
        Ok(PreparedRt::with_deferred(
            project.id,
            instances,
            failures,
            loading,
            dormant,
            hydration_status,
            None,
        ))
    }

    pub(crate) fn wake_dormant_tracks(
        &self,
        project: &ProjectState,
        track_ids: Option<&HashSet<TrackId>>,
        progressive: bool,
    ) -> Result<Option<PreparedRt>, String> {
        let to_wake: Vec<Vst3PluginConfig> = {
            let mut pending = self
                .pending_rt
                .lock()
                .map_err(|_| "VST3 pending state lock poisoned")?;
            if pending.project_id != Some(project.id) || pending.dormant.is_empty() {
                return Ok(None);
            }
            let mut woken = Vec::new();
            let mut remaining = Vec::new();
            for cfg in pending.dormant.drain(..) {
                let matches_track = match track_ids {
                    None => true,
                    Some(ids) => plugin_track_owner(project, cfg.instance_id)
                        .is_some_and(|track| ids.contains(&track.id)),
                };
                if matches_track {
                    woken.push((*cfg).clone());
                } else {
                    remaining.push(cfg);
                }
            }
            pending.dormant = remaining;
            if woken.is_empty() {
                return Ok(None);
            }
            if progressive {
                if !pending.active_runner {
                    pending.batch_completed = 0;
                    pending.batch_total = 0;
                }
                for cfg in woken {
                    pending.loading.push(Arc::new(cfg.clone()));
                    let order = pending.next_slot_order;
                    pending.next_slot_order += 1;
                    pending.queue.push_back((order, cfg));
                    pending.batch_total += 1;
                }
                let spawn_gen = if !pending.active_runner {
                    pending.active_runner = true;
                    Some(pending.generation)
                } else {
                    None
                };
                drop(pending);
                let mut snap = self.snapshot_rt_for_state(project)?;
                snap.spawn_hydration_generation = spawn_gen;
                return Ok(Some(snap));
            }
            woken
        };

        let sample_rate = project.global.sample_rate;
        let automated = automated_instances(project);
        let mut started = Vec::with_capacity(to_wake.len());
        let mut failed = Vec::new();
        for cfg in to_wake {
            let id = cfg.instance_id;
            match self.start_instance(cfg.clone(), sample_rate) {
                Ok(mut inst) => {
                    inst.refresh_metadata(automated.contains(&id))?;
                    started.push(inst);
                }
                Err(message) => failed.push(PluginLoadFailure {
                    config: Arc::new(cfg),
                    message,
                }),
            }
        }
        if let Ok(mut current) = self.rt_instances.lock() {
            for inst in started {
                if !current
                    .iter()
                    .any(|existing| existing.config.instance_id == inst.config.instance_id)
                {
                    current.push(inst);
                }
            }
        }
        if !failed.is_empty()
            && let Ok(mut failures) = self.failures.lock()
            && failures.project_id == Some(project.id)
        {
            failures.plugins.extend(failed);
        }
        self.hydration_cv.notify_all();
        self.snapshot_rt_for_state(project).map(Some)
    }

    pub(crate) fn monitor_stats(&self) -> Result<HashMap<PluginInstanceId, humhum_schema::query::MonitorPluginStats>, String> {
        let instances = self.rt_instances.lock().map_err(|_| "VST3 instance state poisoned")?;
        Ok(instances.iter().map(|instance| {
            let stats = instance.audio.stats();
            (instance.config.instance_id, humhum_schema::query::MonitorPluginStats {
                reported_latency_samples: instance.latency_samples, missed_blocks: stats.missed_blocks,
                late_blocks: stats.late_blocks, worker_faults: stats.worker_faults,
            })
        }).collect())
    }

    pub(crate) fn publish_rt(&self, prepared: PreparedRt) {
        let project_id = prepared.failures.project_id;
        let sample_rate = self.sample_rate();
        let active_deferred_cfgs: HashMap<PluginInstanceId, &Vst3PluginConfig> = prepared
            .loading
            .iter()
            .chain(&prepared.dormant)
            .map(|c| (c.instance_id, c.as_ref()))
            .collect();
        let retired = {
            let Ok(mut current) = self.rt_instances.lock() else {
                return;
            };
            let mut next_instances = prepared.instances;
            // Preserve only instances that finished hydrating with the EXACT matching config while an edit
            // was preparing against the same project; stale configs (e.g. after undo/redo) must retire.
            let same_project = self
                .pending_rt
                .lock()
                .is_ok_and(|pending| pending.project_id == project_id);
            if same_project {
                for existing in current.iter() {
                    let id = existing.config.instance_id;
                    if let Some(expected_cfg) = active_deferred_cfgs.get(&id)
                        && existing.matches(expected_cfg, sample_rate)
                        && !next_instances.iter().any(|i| i.config.instance_id == id)
                    {
                        next_instances.push(existing.clone());
                    }
                }
            }
            let previous = std::mem::replace(&mut *current, next_instances);
            if let Ok(mut failures) = self.failures.lock() {
                let mut merged_failures = prepared.failures;
                if failures.project_id == project_id {
                    for existing_fail in &failures.plugins {
                        let id = existing_fail.config.instance_id;
                        if let Some(expected_cfg) = active_deferred_cfgs.get(&id)
                            && existing_fail.config.as_ref() == *expected_cfg
                            && !merged_failures
                                .plugins
                                .iter()
                                .any(|f| f.config.instance_id == id)
                        {
                            merged_failures.plugins.push(existing_fail.clone());
                        }
                    }
                }
                *failures = merged_failures;
            }
            previous
        };
        retire_instances_async(retired);
    }

    pub fn prepare_offline_bounce(
        &self,
        project: &ProjectState,
    ) -> Result<(Option<Arc<Vst3AudioBridge>>, Vst3CompileContext), String> {
        self.prepare_offline_sources(project, HashSet::new())
    }

    pub(crate) fn prepare_offline_sources(
        &self, project: &ProjectState, deferred: HashSet<PluginInstanceId>,
    ) -> Result<(Option<Arc<Vst3AudioBridge>>, Vst3CompileContext), String> {
        let mut context = Vst3CompileContext { deferred, skipped: self.skipped_ids(project)?, ..Default::default() };
        let mut configs: Vec<Vst3PluginConfig> = collect_playback_vst3_configs(project, false, false)
            .into_iter()
            .map(|cfg| self.resolve_plugin_config(cfg))
            .collect();
        configs.retain(|cfg| !context.skipped.contains(&cfg.instance_id) && !context.deferred.contains(&cfg.instance_id));
        if let Some(missing)=configs.iter().find(|c|c.plugin_path.is_empty()){
            return Err(unlinked_plugin(missing))
        }
        if configs.is_empty() {
            return Ok((None, context));
        }
        if configs.len() > MAX_VST3_SLOTS {
            return Err(format!("VST3 plugin limit ({MAX_VST3_SLOTS}) exceeded"));
        }
        let process = Arc::new(
            Vst3WorkerProcess::spawn_with_slots(project.global.sample_rate, configs.len())
                .map_err(|error| error.to_string())?,
        );
        let automated = automated_instances(project);
        let blobs = self.blob_store();
        for (slot, config) in configs.iter().enumerate() {
            let (class_id, latency, buses) = load_plugin(
                &process,
                slot as u32,
                config,
                &blobs,
                self.blob_staging_dir.path(),
                true,
            )?;
            self.wait_for_initialization(&process, slot as u32, &class_id)?;
            context.buses.insert(config.instance_id, buses);
            context.slots.insert(config.instance_id, (slot, latency));
            if automated.contains(&config.instance_id) {
                context.automation_parameters.insert(config.instance_id, parameter_steps(&process, slot as u32)?);
            }
        }
        Ok((
            Some(Arc::new(Vst3AudioBridge::with_worker(process))),
            context,
        ))
    }

    pub(crate) fn needs_rt_recovery(&self) -> bool {
        self.rt_instances.lock().is_ok_and(|instances| {
            instances
                .iter()
                .any(|instance| instance.process.requires_rt_recovery())
        })
    }

    pub(crate) fn prepare_rt_recovery(
        &self,
        project: &ProjectState,
    ) -> Result<Option<PreparedRt>, String> {
        self.prepare_instances(
            project,
            Vec::new(),
            true,
            Vst3OpenOptions {
                progressive: true,
                lazy_dormant: true,
            },
            &HashSet::new(),
        )
        .map(|(prepared, recovered)| recovered.then_some(prepared))
    }

    pub(crate) fn read_adapter_input_state_to_file(
        &self,
        instance_id: PluginInstanceId,
        destination: &Path,
    ) -> Result<u64, String> {
        let (proc, slot) = self.lookup_rt_slot(instance_id)?;
        let state = proc
            .get_state_chunk_to_file(slot as u32, destination)
            .map_err(|error| error.to_string())?;
        Ok(state.byte_len)
    }

    pub(crate) fn capture_state_blob(
        &self,
        instance_id: PluginInstanceId,
    ) -> Result<(String, u32, RtInstance), String> {
        let (process, slot) = self.lookup_rt_slot(instance_id)?;
        let out_file = tempfile::Builder::new()
            .suffix(".bin")
            .tempfile_in(self.blob_staging_dir.path())
            .map_err(|error| error.to_string())?;
        let info = process
            .get_state_chunk_to_file(slot as u32, out_file.path())
            .map_err(|error| error.to_string())?;
        let state_blob = self
            .blob_store()
            .put_file(out_file.path())
            .map_err(|error| error.to_string())?;
        let instances = self
            .rt_instances
            .lock()
            .map_err(|_| "VST3 RT instances lock poisoned")?;
        let mut captured = instances
            .iter()
            .find(|instance| {
                instance.config.instance_id == instance_id
                    && Arc::ptr_eq(&instance.process, &process)
            })
            .cloned()
            .ok_or_else(|| format!("VST3 instance {instance_id} changed during state capture"))?;
        drop(instances);
        Arc::make_mut(&mut captured.config).state_blob = Some(state_blob.clone());
        captured.latency_samples = info.latency_samples;
        captured.parameter_steps = None;
        Ok((state_blob, info.latency_samples, captured))
    }

    pub fn list_parameters(
        &self,
        instance_id: PluginInstanceId,
        param_id: Option<u32>,
    ) -> Result<Vec<Vst3ParamInfo>, String> {
        let (proc, slot_idx) = self.lookup_rt_slot(instance_id)?;
        if let Some(id) = param_id {
            proc.find_parameter(slot_idx as u32, id).map(|parameter| parameter.into_iter().collect()).map_err(|e| e.to_string())
        } else {
            proc.list_parameters(slot_idx as u32).map_err(|e| e.to_string())
        }
    }

    /// Stage the edit on a private worker. A failed readback, compile or version check
    /// then drops the candidate while playback keeps its original instrument.
    pub(crate) fn prepare_parameters(&self, id: PluginInstanceId, changes: &[(u32, Option<u32>, f32)])
        -> Result<(Vec<Vst3ParamInfo>, String, u32, RtInstance), String> {
        let (_, _, original) = self.capture_state_blob(id)?;
        let mut staged = self.start_instance((*original.config).clone(), original.process.sample_rate())?;
        let mut observed = Vec::with_capacity(changes.len());
        for &(index, param_id, value) in changes {
            let param = match param_id {
                Some(id) => staged
                    .process
                    .find_parameter(0, id)
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| format!("unknown parameter ID {id}"))?,
                None => staged
                    .process
                    .get_parameter(0, index)
                    .map_err(|e| e.to_string())?,
            };
            let value = humhum_schema::numeric::plugin_value(value, param.step_count)?;
            let result = Self::set_parameter(&staged.process, 0, param.index, value)?;
            if param_id.is_some() && result.param_id != param_id { return Err("parameter identity changed during write".into()); }
            observed.push(result);
        }
        let out_file = tempfile::Builder::new()
            .suffix(".bin")
            .tempfile_in(self.blob_staging_dir.path())
            .map_err(|error| error.to_string())?;
        let state = staged.process.get_state_chunk_to_file(0, out_file.path()).map_err(|error| error.to_string())?;
        if state.byte_len == 0 { return Err("plugin returned an empty state after parameter edit".into()); }
        let state_blob = self
            .blob_store()
            .put_file(out_file.path())
            .map_err(|error| error.to_string())?;
        Arc::make_mut(&mut staged.config).state_blob = Some(state_blob.clone());
        let config = (*staged.config).clone();
        drop(staged);
        let restored = self.start_instance(config, original.process.sample_rate())?;
        for p in &mut observed {
            let actual = restored.process.get_parameter(0, p.index).map_err(|e| e.to_string())?;
            if actual.param_id != p.param_id || !actual.value.is_finite() || !p.value.is_finite() || (actual.value - p.value).abs() > 0.0001 {
                return Err(format!("{} changed after saving and reloading ({} → {}). No changes committed.", p.name, p.value, actual.value));
            }
            *p = actual;
        }
        Ok((observed, state_blob, restored.latency_samples, restored))
    }

    fn set_parameter(
        proc: &Vst3WorkerProcess,
        slot: u32,
        param_index: u32,
        normalized_value: f32,
    ) -> Result<Vst3ParamInfo, String> {
        proc.set_parameter(slot, param_index, normalized_value)
            .map_err(|error| error.to_string())?;
        // VST3 controllers can acknowledge before the processor consumes the change.
        // SAFETY: the staging process is private and has not been published to playback.
        let silence = [0.0; 64];
        let mut left = [0.0; 64];
        let mut right = [0.0; 64];
        unsafe {
            proc.process_slot_rt(slot as usize, silence.len(), &[], &silence, &silence,
                &mut left, &mut right, 0, 120.0, 0, 0.0, 10_000)
        }.map_err(|e|format!("Failed to deliver parameter to staged processor: {e:?}"))?;
        // Keep the readback on the writing process. Recovery may recreate the same
        // project instance ID with the older, persisted parameter value.
        let observed = proc.get_parameter(slot, param_index).map_err(|error| {
            format!("VST3 worker accepted the write, but live readback failed: {error}. Inspect the live state before retrying.")
        })?;
        if !proc.is_alive() {
            return Err("VST3 worker exited during parameter readback. Inspect the live state before retrying.".into());
        }
        Ok(observed)
    }

    pub fn shutdown(&self) {
        if let Ok(mut pending) = self.pending_rt.lock() {
            pending.generation = pending.generation.wrapping_add(1);
            pending.project_id = None;
            pending.loading.clear();
            pending.dormant.clear();
            pending.queue.clear();
            pending.active_runner = false;
            self.hydration_cv.notify_all();
        }
        let instances = self
            .rt_instances
            .lock()
            .map(|mut instances| std::mem::take(&mut *instances));
        if let Ok(instances) = instances
            && !instances.is_empty()
        {
            std::thread::scope(|scope| {
                for instance in instances {
                    scope.spawn(move || {
                        instance.process.shutdown();
                    });
                }
            });
        }
    }

    pub(crate) fn lookup_loaded_rt_slot(
        &self,
        instance_id: PluginInstanceId,
    ) -> Option<Result<(Arc<Vst3WorkerProcess>, usize), String>> {
        let instances = match self.rt_instances.lock() {
            Ok(guard) => guard,
            Err(_) => return Some(Err("VST3 RT instances lock poisoned".into())),
        };
        let instance = instances
            .iter()
            .find(|instance| instance.config.instance_id == instance_id)?;
        let process = Arc::clone(&instance.process);
        drop(instances);
        if !process.is_alive() {
            return Some(Err(format!("VST3 instance {instance_id} is recovering")));
        }
        Some(Ok((process, 0)))
    }

    pub(crate) fn lookup_rt_slot(
        &self,
        instance_id: PluginInstanceId,
    ) -> Result<(Arc<Vst3WorkerProcess>, usize), String> {
        if let Some(found) = self.lookup_loaded_rt_slot(instance_id) {
            return found;
        }

        // Wait if this instance is currently hydrating in the background, or wake it on demand if dormant.
        let dormant_to_wake = {
            let mut pending = self
                .pending_rt
                .lock()
                .map_err(|_| "VST3 pending state lock poisoned")?;
            if pending.loading.iter().any(|c| c.instance_id == instance_id) {
                let (waited, timeout) = self
                    .hydration_cv
                    .wait_timeout_while(pending, Duration::from_secs(90), |state| {
                        state.loading.iter().any(|c| c.instance_id == instance_id)
                    })
                    .map_err(|_| "VST3 pending state lock poisoned")?;
                if timeout.timed_out() {
                    return Err(format!(
                        "VST3 instance {instance_id} is still loading in the background"
                    ));
                }
                pending = waited;
            }
            if let Some(pos) = pending
                .dormant
                .iter()
                .position(|c| c.instance_id == instance_id)
            {
                Some(pending.dormant.remove(pos))
            } else {
                drop(pending);
                None
            }
        };

        if let Some(found) = self.lookup_loaded_rt_slot(instance_id) {
            return found;
        }

        if let Some(cfg) = dormant_to_wake {
            let started = self.start_instance((*cfg).clone(), self.sample_rate())?;
            let process = Arc::clone(&started.process);
            if let Ok(mut instances) = self.rt_instances.lock()
                && !instances
                    .iter()
                    .any(|i| i.config.instance_id == instance_id)
            {
                instances.push(started);
            }
            if let Ok(mut pending) = self.pending_rt.lock() {
                pending.needs_plan_refresh = true;
            }
            self.hydration_cv.notify_all();
            return Ok((process, 0));
        }

        Err(format!("VST3 instance {instance_id} is not loaded"))
    }

    pub(crate) fn lookup_rt_slot_in(
        &self,
        project: &ProjectState,
        instance_id: PluginInstanceId,
    ) -> Result<(Arc<Vst3WorkerProcess>, usize), String> {
        let err = match self.lookup_rt_slot(instance_id) {
            Ok(found) => return Ok(found),
            Err(err) => err,
        };
        let not_loaded = self.rt_instances.lock().is_ok_and(|instances| {
            !instances.iter().any(|instance| instance.config.instance_id == instance_id)
        });
        if not_loaded {
            if let Some(track) = plugin_track_owner(project, instance_id)
                && project.fully_frozen(track)
            {
                return Err(format!(
                    "VST3 instance {instance_id} is on frozen track '{}'; thaw the track before opening or editing the plugin",
                    track.name
                ));
            }
            if let Ok(failures) = self.active_failures(project)
                && let Some(failure) = failures.iter().find(|f| f.config.instance_id == instance_id)
            {
                return Err(format!(
                    "VST3 instance {instance_id} failed to load: {}",
                    failure.message
                ));
            }
        }
        Err(err)
    }

    pub(crate) fn ensure_current(
        &self,
        instance_id: PluginInstanceId,
        process: &Arc<Vst3WorkerProcess>,
    ) -> Result<(), String> {
        let instances = self
            .rt_instances
            .lock()
            .map_err(|_| "VST3 RT instances lock poisoned")?;
        if instances.iter().any(|instance| {
            instance.config.instance_id == instance_id && Arc::ptr_eq(&instance.process, process)
        }) {
            Ok(())
        } else {
            Err(format!(
                "VST3 instance {instance_id} changed while processing the request"
            ))
        }
    }
}

fn load_adapter_state(
    process: &Vst3WorkerProcess,
    slot: usize,
    cfg: &Vst3PluginConfig,
    blobs: &BlobStore,
    staging_dir: &Path,
    expected_version: &str,
    offline: bool,
) -> Result<(u32, Vst3Buses), String> {
    let class_id = cfg
        .class_id
        .as_ref()
        .ok_or("missing CID in staged VST3 config")?;
    let initial = initial_state_for_config(cfg, blobs, staging_dir, true)?
        .ok_or("missing adapter VST3 state")?;
    let (info, _) = process
        .load_plugin_with_state(LoadPluginSpec {
            slot_idx: slot as u32,
            plugin_path: cfg.plugin_path.clone(),
            plugin_uid: None,
            class_id: Some(class_id.clone()),
            expected_version: Some(expected_version.to_owned()),
            is_offline: offline,
            initial_state: Some(initial),
        })
        .map_err(|e| e.to_string())?;
    if &info.class_id != class_id || info.version != expected_version {
        return Err(format!(
            "VST3 Worker loaded unexpected identity {} version {}",
            info.class_id, info.version
        ));
    }
    Ok((info.latency_samples, info.buses))
}

fn load_adapter_component(
    process: &Vst3WorkerProcess,
    slot: usize,
    cfg: &Vst3PluginConfig,
    expected_version: &str,
    offline: bool,
) -> Result<humhum_worker_ipc::LoadedPluginInfo, String> {
    let class_id = cfg
        .class_id
        .as_ref()
        .ok_or("missing CID in staged VST3 config")?;
    let info = process
        .load_plugin_with_class_id(
            slot as u32,
            cfg.plugin_path.clone(),
            None,
            Some(class_id.clone()),
            offline,
        )
        .map_err(|e| e.to_string())?;
    if &info.class_id != class_id || info.version != expected_version {
        return Err(format!(
            "VST3 Worker loaded unexpected identity {} version {}",
            info.class_id, info.version
        ));
    }
    Ok(info)
}

impl Drop for Vst3WorkerManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[must_use]
pub fn collect_vst3_configs(project: &ProjectState) -> Vec<Vst3PluginConfig> {
    collect_playback_vst3_configs(project, false, true)
}

fn unlinked_plugin(config: &Vst3PluginConfig) -> String {
    format!("{} 的 VST3 安装缺失或不唯一，请扫描并重新关联", config.plugin_name)
}

fn retire_instances_async(retired: Vec<RtInstance>) {
    let mut detach = Vec::new();
    for instance in retired {
        if Arc::strong_count(&instance.process) == 1 {
            detach.push(instance);
        } else {
            drop(instance);
        }
    }
    if !detach.is_empty() {
        let _ = std::thread::Builder::new()
            .name("humhum-vst3-retire".into())
            .spawn(move || {
                drop(detach);
            });
    }
}

fn clip_has_playable_content(clip: &humhum_schema::Clip) -> bool {
    if clip.muted {
        return false;
    }
    match &clip.content {
        ClipContent::Audio(audio) => !audio.file_path.is_empty(),
        ClipContent::Symbolic(sym) => {
            !sym.notes.is_empty()
                || !sym.midi_events.is_empty()
                || sym.drummer.is_some()
                || sym.vocal.is_some()
        }
    }
}

pub(crate) fn dormant_plugin_ids(
    project: &ProjectState,
    lazy_dormant: bool,
    engaged_tracks: &HashSet<TrackId>,
) -> HashSet<PluginInstanceId> {
    if !lazy_dormant {
        return HashSet::new();
    }
    let mut pre_fader_sources = HashSet::new();
    let mut routed_targets = HashSet::new();

    for track in &project.tracks {
        for send in &track.sends {
            if send.pre_fader {
                pre_fader_sources.insert(track.id);
            }
            if !track.mixer.mute {
                routed_targets.insert(send.target_bus);
            }
        }
        if !track.mixer.mute
            && let OutputTarget::Bus { bus_id } = track.mixer.output_target
        {
            routed_targets.insert(bus_id);
        }
    }
    for route in &project.audio_routes {
        match *route {
            AudioRoute::PluginOutput { target_bus, .. } => {
                routed_targets.insert(target_bus);
            }
            AudioRoute::Sidechain {
                source_track,
                pre_fader: true,
                ..
            }
            | AudioRoute::Cue {
                source_track,
                pre_fader: true,
                ..
            } => {
                pre_fader_sources.insert(source_track);
            }
            _ => {}
        }
    }

    let active_automated: HashSet<PluginInstanceId> = project
        .automation
        .iter()
        .filter(|lane| !lane.points.is_empty())
        .filter_map(|lane| match lane.target {
            AutomationTarget::Vst3Parameter { instance_id, .. } => Some(instance_id),
            _ => None,
        })
        .collect();

    let mut dormant = HashSet::new();
    for track in &project.tracks {
        if project.fully_frozen(track) || engaged_tracks.contains(&track.id) {
            continue;
        }
        let muted_without_prefader = track.mixer.mute && !pre_fader_sources.contains(&track.id);
        let empty_source_track = matches!(track.kind, TrackKind::Instrument | TrackKind::Audio)
            && !track.clips.iter().any(clip_has_playable_content)
            && !routed_targets.contains(&track.id);
        if muted_without_prefader || empty_source_track {
            let allow_automated_sleep = muted_without_prefader;
            if let SoundSource::ExternalVst3(cfg) = &track.source
                && !cfg.installation_id.is_empty()
                && (allow_automated_sleep || !active_automated.contains(&cfg.instance_id))
            {
                dormant.insert(cfg.instance_id);
            }
            for slot in &track.dsp_chain {
                if let DspKind::ExternalVst3(cfg) = &slot.kind
                    && !cfg.installation_id.is_empty()
                    && (allow_automated_sleep || !active_automated.contains(&cfg.instance_id))
                {
                    dormant.insert(cfg.instance_id);
                }
            }
        }
    }
    dormant
}

fn collect_playback_vst3_configs(
    project: &ProjectState,
    include_unlinked: bool,
    include_bypassed: bool,
) -> Vec<Vst3PluginConfig> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for track in &project.tracks {
        if project.fully_frozen(track) { continue; }
        if let SoundSource::ExternalVst3(cfg) = &track.source
            && (include_unlinked || !cfg.installation_id.is_empty())
            && seen.insert(cfg.instance_id)
        {
            out.push(cfg.clone());
        }
        for slot in &track.dsp_chain {
            if (include_bypassed || slot.enabled)
                && let DspKind::ExternalVst3(cfg) = &slot.kind
                && (include_unlinked || !cfg.installation_id.is_empty())
                && seen.insert(cfg.instance_id)
            {
                out.push(cfg.clone());
            }
        }
    }
    for slot in &project.master.dsp_chain {
        if (include_bypassed || slot.enabled)
            && let DspKind::ExternalVst3(cfg) = &slot.kind
            && (include_unlinked || !cfg.installation_id.is_empty())
            && seen.insert(cfg.instance_id)
        {
            out.push(cfg.clone());
        }
    }
    out
}

fn plugin_track(project: &ProjectState, id: PluginInstanceId) -> &str {
    plugin_track_owner(project, id).map_or("Master", |track| track.name.as_str())
}

fn plugin_track_owner(project: &ProjectState, id: PluginInstanceId) -> Option<&humhum_schema::Track> {
    project.tracks.iter().find(|track| {
        matches!(&track.source, SoundSource::ExternalVst3(cfg) if cfg.instance_id == id)
            || track.dsp_chain.iter().any(|slot| matches!(&slot.kind, DspKind::ExternalVst3(cfg) if cfg.instance_id == id))
    })
}

#[must_use]
pub fn find_plugin_name(project: &ProjectState, instance_id: PluginInstanceId) -> Option<String> {
    collect_vst3_configs(project)
        .into_iter()
        .find(|c| c.instance_id == instance_id)
        .map(|c| c.plugin_name)
}

#[must_use]
pub fn default_vst3_search_paths() -> Vec<String> {
    let mut dirs = Vec::new();
    let mut push_if_exists = |p: PathBuf| {
        if p.is_dir() {
            let s = p.to_string_lossy().into_owned();
            if !dirs.iter().any(|e: &String| e.eq_ignore_ascii_case(&s)) {
                dirs.push(s);
            }
        }
    };

    push_if_exists(PathBuf::from(r"C:\Program Files\Common Files\VST3"));
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        push_if_exists(
            PathBuf::from(local_app)
                .join("Programs")
                .join("Common")
                .join("VST3"),
        );
    }
    if let Ok(extra) = std::env::var("HUMHUM_VST3_PATHS") {
        for part in extra.split(';') {
            let trimmed = part.trim();
            if !trimmed.is_empty() {
                push_if_exists(PathBuf::from(trimmed));
            }
        }
    }
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_worker_ipc::ShmMidiEvent;

    #[test]
    #[ignore = "requires HUMHUM_TEST_REPLIKA pointing at the installed Replika.vst3"]
    fn replika_parameters_survive_each_cold_reload() {
        let plugin = std::env::var("HUMHUM_TEST_REPLIKA").unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("staged.bin");
        let load = || {
            let proc = Vst3WorkerProcess::spawn_single_slot(48_000).unwrap();
            proc.load_plugin(0, plugin.clone(), None, false).unwrap();
            proc
        };
        let mut proc = load();
        let mut expected = Vec::new();
        for (id, value) in [(2, 1.0), (3, 0.208), (10, 0.28), (11, 0.70)] {
            let index = proc.find_parameter(0, id).unwrap().unwrap().index;
            let observed = Vst3WorkerManager::set_parameter(&proc, 0, index, value).unwrap();
            assert!((observed.value - value).abs() < 0.005);
            expected.push((id, observed.value));
            proc.get_state_chunk_to_file(0, &path).unwrap();
            drop(proc);
            proc = load();
            proc.set_state_file(0, &path).unwrap();
            for &(pid, target) in &expected {
                let actual = proc.find_parameter(0, pid).unwrap().unwrap();
                assert!((actual.value - target).abs() < 0.005,
                    "{} after edit {id}: expected {target}, restored {}", actual.name, actual.value);
            }
        }
    }

    #[test]
    fn playback_recovers_only_the_failed_vst3_instance() {
        let plugin =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-assets/vst3/Dexed.vst3");
        if !plugin.exists() {
            return;
        }
        let installed = Vst3WorkerProcess::scan_file(
            plugin.to_string_lossy().into_owned(),
            std::time::Duration::from_secs(10),
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("scan the installed Dexed test fixture");
        let dexed = installed
            .iter()
            .find(|descriptor| descriptor.is_instrument && descriptor.name == "Dexed")
            .expect("Dexed fixture did not expose its instrument component");
        let mut state = humhum_state::create_demo_project();
        for track in state.tracks.iter_mut().take(2) {
            track.source = SoundSource::ExternalVst3(Vst3PluginConfig {
                instance_id: PluginInstanceId::new(),
                plugin_id: dexed.plugin_id.clone(),
                installation_id:"test".into(), plugin_path: dexed.path.clone(),
                class_id: dexed.class_id.clone(),
                plugin_name: "Dexed".into(),
                vendor: String::new(),
                is_instrument: true,
                reported_latency_samples: 0,
                state_blob: None,
                instrument_selection: None,
            });
        }
        let manager = Vst3WorkerManager::new(state.global.sample_rate,&std::env::temp_dir()).unwrap();
        let prepared = manager.prepare_rt(&state, None).unwrap();
        let first = Arc::clone(&prepared.instances[0].process);
        let second = Arc::clone(&prepared.instances[1].process);
        assert_ne!(first.worker_pid(), second.worker_pid());
        manager.publish_rt(prepared);

        let render = |process: &Arc<Vst3WorkerProcess>| {
            let bridge = Vst3AudioBridge::with_worker(Arc::clone(process));
            let note = ShmMidiEvent {
                sample_offset: 0,
                status: 0x90,
                data1: 60,
                data2: 105,
                _pad: 0,
            };
            let mut left = [0.0; 512];
            let mut right = [0.0; 512];
            let _ = bridge.process_slot(
                0,
                512,
                &[note],
                &[],
                &[],
                &mut left,
                &mut right,
                true,
                true,
                false,
                120.0,
                0,
                0.0,
            );
            left.into_iter().any(|sample| sample.abs() > 0.001)
        };
        assert!(render(&first));
        first.kill();
        assert!(!render(&first));
        assert!(render(&second));

        let repaired = manager.prepare_rt_recovery(&state).unwrap().unwrap();
        assert_ne!(
            repaired.instances[0].process.worker_pid(),
            first.worker_pid()
        );
        assert!(Arc::ptr_eq(&repaired.instances[1].process, &second));
        assert!(render(&repaired.instances[0].process));
    }

    #[test]
    fn merge_discovered_plugins_publishes_incrementally_and_deduplicates() {
        let manager = Vst3WorkerManager::new(48_000,&std::env::temp_dir()).unwrap();
        let plugin = |id: Option<&str>, uid: &str, name: &str, path: &str, version: &str| {
            Vst3PluginDescriptor {
                plugin_id: uid.to_owned(),
                plugin_uid: uid.to_owned(),
                class_id: Some("5653544E694B386B6F6E74616B742038".to_owned()),
                installation_id: id.map(str::to_owned),
                name: name.to_owned(),
                vendor: "Vendor".to_owned(),
                category: "Instrument|Synth".to_owned(),
                version: version.to_owned(),
                path: path.to_owned(),
                is_instrument: true,
                num_inputs: 0,
                num_outputs: 2,
            }
        };

        let existing = plugin(Some("inst-a"), "uid-a", "Alpha", "C:\\VST3\\Alpha.vst3", "1.0");
        manager.set_cached_catalog(vec![existing]);

        let incoming_new = plugin(Some("inst-b"), "uid-b", "Beta", "C:\\VST3\\Beta.vst3", "1.0");
        let incoming_update = plugin(Some("inst-a"), "uid-a", "Alpha", "C:\\VST3\\Alpha.vst3", "1.1");
        let incoming_no_id = plugin(None, "uid-c", "Gamma", "C:\\VST3\\Gamma.vst3", "1.0");
        manager.merge_discovered_plugins(&[incoming_new, incoming_update, incoming_no_id]);

        let listed = manager.list_plugins();
        assert_eq!(listed.len(), 3);
        assert_eq!(listed[0].name, "Alpha");
        assert_eq!(listed[0].version, "1.1");
        assert_eq!(listed[1].name, "Beta");
        assert_eq!(listed[2].name, "Gamma");

        // Updating an entry without installation_id deduplicates by path + plugin_uid
        let updated_no_id = plugin(None, "uid-c", "Gamma", "c:/vst3/gamma.vst3", "2.0");
        manager.merge_discovered_plugins(&[updated_no_id]);
        let listed = manager.list_plugins();
        assert_eq!(listed.len(), 3);
        assert_eq!(listed[2].version, if cfg!(windows) { "2.0" } else { "1.0" });
    }

    #[test]
    fn collect_configs_keeps_bypassed_effects_for_rt_and_skips_them_for_offline() {
        use humhum_schema::{
            AudioClip, Clip, ClipContent, ClipId, DspNodeId, DspSlot, freeze::FrozenOutput,
        };

        let mut state = humhum_state::create_demo_project();
        let make_fx = |instance_id: PluginInstanceId, name: &str| Vst3PluginConfig {
            instance_id,
            plugin_id: name.into(),
            installation_id:"test".into(), plugin_path: format!("C:\\VST3\\{name}.vst3"),
            class_id: Some("00000000000000000000000000000001".into()),
            plugin_name: name.into(),
            vendor: "TestVendor".into(),
            is_instrument: false,
            reported_latency_samples: 0,
            state_blob: None,
            instrument_selection: None,
        };

        let enabled_fx_id = PluginInstanceId::new();
        let bypassed_fx_id = PluginInstanceId::new();
        let master_bypassed_id = PluginInstanceId::new();
        let frozen_fx_id = PluginInstanceId::new();

        state.tracks[0].dsp_chain.push(DspSlot {
            id: DspNodeId::new(),
            enabled: true,
            kind: DspKind::ExternalVst3(make_fx(enabled_fx_id, "EnabledEq")),
        });
        state.tracks[0].dsp_chain.push(DspSlot {
            id: DspNodeId::new(),
            enabled: false,
            kind: DspKind::ExternalVst3(make_fx(bypassed_fx_id, "BypassedEq")),
        });
        state.master.dsp_chain.push(DspSlot {
            id: DspNodeId::new(),
            enabled: false,
            kind: DspKind::ExternalVst3(make_fx(master_bypassed_id, "MasterBypassedLim")),
        });
        state.tracks[1].dsp_chain.push(DspSlot {
            id: DspNodeId::new(),
            enabled: true,
            kind: DspKind::ExternalVst3(make_fx(frozen_fx_id, "FrozenEq")),
        });
        state.frozen_outputs.push(FrozenOutput {
            track_id: state.tracks[1].id,
            instance_id: None,
            bus_index: 0,
            sample_rate: 48_000,
            frames: 48_000,
            stale: false,
            clip: Clip {
                id: ClipId::new(),
                name: "Frozen".into(),
                start_beat: 0.0,
                duration_beats: 2.0,
                muted: false,
                content: ClipContent::Audio(AudioClip {
                    generation: None,
                    file_path: "frozen.wav".into(),
                    trim_start_sec: 0.0,
                    gain_db: 0.0,
                    fade_in_ms: 0.0,
                    fade_out_ms: 0.0,
                    source_window: None,
                    warp: None,
                }),
            },
        });

        let rt_ids: Vec<_> = collect_playback_vst3_configs(&state, true, true)
            .into_iter()
            .map(|c| c.instance_id)
            .collect();
        assert!(rt_ids.contains(&enabled_fx_id));
        assert!(rt_ids.contains(&bypassed_fx_id));
        assert!(rt_ids.contains(&master_bypassed_id));
        assert!(!rt_ids.contains(&frozen_fx_id));

        let offline_ids: Vec<_> = collect_playback_vst3_configs(&state, false, false)
            .into_iter()
            .map(|c| c.instance_id)
            .collect();
        assert_eq!(offline_ids, vec![enabled_fx_id]);
        assert_eq!(
            find_plugin_name(&state, bypassed_fx_id).as_deref(),
            Some("BypassedEq")
        );

        let err = Vst3WorkerManager::new(48_000,&std::env::temp_dir()).unwrap()
            .lookup_rt_slot_in(&state, frozen_fx_id)
            .err()
            .expect("frozen track plugin must not be loaded");
        assert!(err.contains("frozen track"), "unexpected error: {err}");
    }

    #[test]
    fn bypassed_vst3_effect_keeps_rt_worker_alive_and_lookupable() {
        use humhum_compiler::{CompiledNodeKind, compile_with_options};
        use humhum_schema::{DspNodeId, DspSlot};

        let plugin =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-assets/vst3/modEQ.vst3");
        if !plugin.exists() {
            return;
        }
        let installed = Vst3WorkerProcess::scan_file(
            plugin.to_string_lossy().into_owned(),
            std::time::Duration::from_secs(10),
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("scan the installed modEQ test fixture");
        let eq = installed
            .iter()
            .find(|descriptor| !descriptor.is_instrument)
            .expect("modEQ fixture did not expose an effect component");

        let mut state = humhum_state::create_demo_project();
        let instance_id = PluginInstanceId::new();
        let slot_id = DspNodeId::new();
        state.tracks[0].dsp_chain.push(DspSlot {
            id: slot_id,
            enabled: true,
            kind: DspKind::ExternalVst3(Vst3PluginConfig {
                instance_id,
                plugin_id: eq.plugin_id.clone(),
                installation_id:"test".into(), plugin_path: eq.path.clone(),
                class_id: eq.class_id.clone(),
                plugin_name: eq.name.clone(),
                vendor: eq.vendor.clone(),
                is_instrument: false,
                reported_latency_samples: 0,
                state_blob: None,
                instrument_selection: None,
            }),
        });

        let manager = Vst3WorkerManager::new(state.global.sample_rate,&std::env::temp_dir()).unwrap();
        let prepared = manager.prepare_rt(&state, None).unwrap();
        manager.publish_rt(prepared);

        let (proc_before, slot_before) = manager.lookup_rt_slot(instance_id).unwrap();
        assert_eq!(slot_before, 0);
        let pid_before = proc_before.worker_pid();

        let target_slot = state.tracks[0]
            .dsp_chain
            .iter_mut()
            .find(|slot| slot.id == slot_id)
            .unwrap();
        target_slot.enabled = false;

        let prepared_bypassed = manager.prepare_rt(&state, None).unwrap();
        let plan = compile_with_options(
            &state,
            2,
            &HashMap::new(),
            Some(&prepared_bypassed.context),
            true,
        )
        .unwrap();
        assert!(!plan.nodes.iter().any(|node| matches!(
            node.kind,
            CompiledNodeKind::Vst3Effect { instance_id: id, .. } if id == instance_id
        )));

        manager.publish_rt(prepared_bypassed);
        let (proc_after, slot_after) = manager.lookup_rt_slot(instance_id).unwrap();
        assert_eq!(slot_after, 0);
        assert_eq!(proc_after.worker_pid(), pid_before);
    }

    #[test]
    fn prepare_project_open_uses_single_slot_shm_single_pass_restore_and_records_telemetry() {
        let plugin =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-assets/vst3/Dexed.vst3");
        if !plugin.exists() {
            return;
        }
        let installed = Vst3WorkerProcess::scan_file(
            plugin.to_string_lossy().into_owned(),
            std::time::Duration::from_secs(10),
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("scan the installed Dexed test fixture");
        let dexed = installed
            .iter()
            .find(|descriptor| descriptor.is_instrument && descriptor.name == "Dexed")
            .expect("Dexed fixture did not expose its instrument component");

        // Capture a valid hosted state blob first.
        let capture_dir = tempfile::tempdir().unwrap();
        let capture_bin = capture_dir.path().join("dexed.bin");
        let capture_worker = Vst3WorkerProcess::spawn_single_slot(48_000).unwrap();
        assert_eq!(capture_worker.max_slots(), 1);
        capture_worker
            .load_plugin_with_class_id(0, dexed.path.clone(), None, dexed.class_id.clone(), true)
            .unwrap();
        let captured = capture_worker.get_state_chunk_to_file(0, &capture_bin).unwrap();
        assert!(captured.byte_len > 0);
        drop(capture_worker);

        let blobs = BlobStore::new();
        let blob_hash = blobs.put_file(&capture_bin).unwrap();

        let mut state = humhum_state::create_demo_project();
        let instance_id = PluginInstanceId::new();
        state.tracks[0].source = SoundSource::ExternalVst3(Vst3PluginConfig {
            instance_id,
            plugin_id: dexed.plugin_id.clone(),
            installation_id:"test".into(), plugin_path: dexed.path.clone(),
            class_id: dexed.class_id.clone(),
            plugin_name: "Dexed".into(),
            vendor: dexed.vendor.clone(),
            is_instrument: true,
            reported_latency_samples: 0,
            state_blob: Some(blob_hash),
            instrument_selection: None,
        });

        let log_dir = tempfile::tempdir().unwrap();
        let manager = Vst3WorkerManager::new(state.global.sample_rate,&std::env::temp_dir()).unwrap();
        manager.set_blob_store(blobs);
        manager.set_telemetry_log_dir(Some(log_dir.path().to_path_buf()));

        let prepared = manager.prepare_project_open(&state, None).unwrap();
        assert_eq!(prepared.instances.len(), 1);
        assert_eq!(prepared.instances[0].process.max_slots(), 1);
        manager.publish_rt(prepared);

        let (proc_rt, slot_rt) = manager.lookup_rt_slot(instance_id).unwrap();
        assert_eq!(slot_rt, 0);
        let SoundSource::ExternalVst3(config) = &state.tracks[0].source else { unreachable!() };
        let probe = manager.probe_keys(
            SoundSource::ExternalVst3(config.clone()),
            humhum_schema::ProjectVersion {
                session_id: "test".into(), branch: "main".into(), revision: 1, sequence: 1, head_commit: "test".into(),
            },
            state.global.sample_rate,
            &humhum_schema::vst3_adapter::ProbeInstrumentArgs {
                track_id: state.tracks[0].id, pitches: vec![60, 72], velocities: Some(vec![64, 100]),
                channel: None, controls: vec![], duration_ms: None, gap_ms: None,
            },
        ).unwrap();
        assert_eq!(probe.responses.len(), 4);
        assert!(probe.responses.iter().any(|r| r.onset_ms.is_some() && r.peak_dbfs > -80.));
        assert!(Arc::ptr_eq(&proc_rt, &manager.lookup_rt_slot(instance_id).unwrap().0));
        let bridge = Vst3AudioBridge::with_worker(proc_rt);
        let note = ShmMidiEvent {
            sample_offset: 0,
            status: 0x90,
            data1: 60,
            data2: 105,
            _pad: 0,
        };
        let mut left = [0.0; 512];
        let mut right = [0.0; 512];
        bridge
            .process_slot(
                0, 512, &[note], &[], &[], &mut left, &mut right, true, true, false, 120.0, 0, 0.0,
            )
            .unwrap();
        assert!(left.into_iter().any(|sample| sample.abs() > 0.001));

        let jsonl_path = log_dir.path().join("logs").join("vst3_project_load.jsonl");
        let raw = std::fs::read_to_string(jsonl_path).expect("telemetry jsonl written");
        let record: serde_json::Value = serde_json::from_str(raw.trim()).unwrap();
        assert_eq!(record["plugins_total"], 1);
        assert_eq!(record["spawned_count"], 1);
        assert_eq!(record["failed_count"], 0);
        assert_eq!(record["plugins"][0]["plugin_name"], "Dexed");
        assert_eq!(record["plugins"][0]["has_state_blob"], true);
        assert_eq!(record["plugins"][0]["outcome"], "loaded");
    }

    #[test]
    fn resolve_plugin_config_relinks_moved_paths_and_leaves_unlinked_empty() {
        let dir = tempfile::tempdir().unwrap();
        let catalog_vst3 = dir.path().join("CatalogSynth.vst3");
        std::fs::write(&catalog_vst3, b"stub").unwrap();
        let manager = Vst3WorkerManager::new(48_000,&std::env::temp_dir()).unwrap();
        manager.set_cached_catalog(vec![Vst3PluginDescriptor {
            plugin_id: "uid-cat".into(),
            plugin_uid: "uid-cat".into(),
            class_id: Some("11112222333344445555666677778888".into()),
            installation_id: Some("inst-cat".into()),
            name: "CatalogSynth".into(),
            vendor: "Vendor".into(),
            category: "Instrument".into(),
            version: "1.0".into(),
            path: catalog_vst3.to_string_lossy().into_owned(),
            is_instrument: true,
            num_inputs: 0,
            num_outputs: 2,
        }]);

        let make_cfg = |uid: &str, path: &str, cid: Option<&str>, name: &str| Vst3PluginConfig {
            instance_id: PluginInstanceId::new(),
            plugin_id: uid.into(),
            installation_id: path.into(), plugin_path:String::new(),
            class_id: cid.map(str::to_owned),
            plugin_name: name.into(),
            vendor: "Vendor".into(),
            is_instrument: true,
            reported_latency_samples: 0,
            state_blob: None,
            instrument_selection: None,
        };

        // 1. Unlinked empty path must remain empty.
        let unlinked = manager.resolve_plugin_config(make_cfg(
            "uid-cat",
            "",
            Some("11112222333344445555666677778888"),
            "CatalogSynth",
        ));
        assert!(unlinked.plugin_path.is_empty());

        // 2. Stale path with matching class_id relinks from catalog and refreshes stale path-bound UID.
        let relinked_cid = manager.resolve_plugin_config(make_cfg(
            "VST3-CatalogSynth-deadbeef-11223344",
            "missing",
            Some("11112222333344445555666677778888"),
            "CatalogSynth",
        ));
        assert_eq!(Path::new(&relinked_cid.plugin_path), catalog_vst3.as_path());
        assert_eq!(relinked_cid.plugin_id, "uid-cat");

        let mut other=manager.list_plugins()[0].clone();
        other.installation_id=Some("another".into());
        manager.set_cached_catalog(vec![manager.list_plugins()[0].clone(),other]);
        let ambiguous=manager.resolve_plugin_config(make_cfg("uid","missing",Some("11112222333344445555666677778888"),"CatalogSynth"));
        assert!(ambiguous.plugin_path.is_empty());
        let selected=manager.resolve_plugin_config(make_cfg("uid","inst-cat",Some("11112222333344445555666677778888"),"CatalogSynth"));
        assert_eq!(Path::new(&selected.plugin_path),catalog_vst3.as_path());
    }

    #[test]
    fn dormant_plugin_ids_respects_mute_empty_prefader_and_engaged_rules() {
        use humhum_schema::SendRoute;

        let mut state = humhum_state::create_demo_project();
        let active_inst = PluginInstanceId::new();
        let muted_inst = PluginInstanceId::new();
        let empty_inst = PluginInstanceId::new();
        let prefader_muted_inst = PluginInstanceId::new();
        let bus_id = state.tracks[3].id;
        state.tracks[3].kind = TrackKind::Bus;

        let cfg = |id: PluginInstanceId| {
            SoundSource::ExternalVst3(Vst3PluginConfig {
                instance_id: id,
                plugin_id: "kontakt".into(),
                installation_id:"test".into(), plugin_path: r"C:\VST3\Kontakt 8.vst3".into(),
                class_id: None,
                plugin_name: "Kontakt 8".into(),
                vendor: "NI".into(),
                is_instrument: true,
                reported_latency_samples: 0,
                state_blob: None,
                instrument_selection: None,
            })
        };

        // Track 0: active with notes
        state.tracks[0].source = cfg(active_inst);
        // Track 1: muted without pre-fader send -> dormant
        state.tracks[1].source = cfg(muted_inst);
        state.tracks[1].mixer.mute = true;
        // Track 2: unmuted but zero clips -> dormant unless armed/monitored
        state.tracks[2].source = cfg(empty_inst);
        state.tracks[2].clips.clear();

        let range = humhum_schema::BeatRange { start_beat: 0.0, end_beat: 16.0 };
        let preview = |s: &ProjectState| idle_preview_sources(s, &HashMap::new(), range).unwrap();
        assert!(preview(&state).is_empty());
        for track in &mut state.tracks[..3] {
            if let SoundSource::ExternalVst3(cfg) = &mut track.source {
                cfg.instrument_selection = Some(humhum_schema::project::Vst3InstrumentSelection {
                    instrument_id: "preset".into(), name: "Preset".into(),
                });
            }
        }
        // The demo bass has no clips, but BassFollowChordRoot generates MIDI.
        assert!(!preview(&state).contains(&empty_inst));
        state.constraints.clear();
        let idle = preview(&state);
        assert!(idle.contains(&empty_inst));
        assert!(!idle.contains(&active_inst));
        if let SoundSource::ExternalVst3(cfg) = &mut state.tracks[2].source {
            cfg.reported_latency_samples = 64;
        }
        assert!(!preview(&state).contains(&empty_inst));
        let dormant = dormant_plugin_ids(&state, true, &HashSet::new());
        assert!(!dormant.contains(&active_inst));
        assert!(dormant.contains(&muted_inst));
        assert!(dormant.contains(&empty_inst));

        // Arming/monitoring Track 2 keeps it awake.
        let engaged = HashSet::from([state.tracks[2].id]);
        let dormant_engaged = dormant_plugin_ids(&state, true, &engaged);
        assert!(!dormant_engaged.contains(&empty_inst));

        // Adding a pre-fader send on muted Track 1 keeps it awake because pre-fader taps bypass mute.
        state.tracks[1].source = cfg(prefader_muted_inst);
        state.tracks[1].sends.push(SendRoute {
            target_bus: bus_id,
            gain_db: -6.0,
            pre_fader: true,
        });
        let dormant_prefader = dormant_plugin_ids(&state, true, &HashSet::new());
        assert!(!dormant_prefader.contains(&prefader_muted_inst));

        // Setting lazy_dormant = false disables all dormancy.
        assert!(dormant_plugin_ids(&state, false, &HashSet::new()).is_empty());
    }
}
